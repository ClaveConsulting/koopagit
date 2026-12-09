# Explorer shell extension: panic guard at the COM boundary, expiring overlay cache, no console window for launched dialogs

Issue: #38

## Goal

The Windows Explorer extension (`crates/koopagit-explorer`) cannot take Explorer down, cannot keep
a stale overlay forever, and does not make Explorer's threads wait on each other:

1. A panic inside any COM method or DLL export is caught and turned into a failure `HRESULT`. It
   never unwinds out of an `extern "system"` function, which would abort Explorer.
2. The overlay of the most recently queried path expires after one second. After a file changes
   and the person presses F5, the overlay is computed again.
3. The overlay cache lock is not held while a status is computed. The overlay settings are read
   from disk at most once every two seconds, not once for every path that misses the cache.
4. When a popup submenu cannot be inserted into Explorer's menu, the popup menu is destroyed
   instead of leaked.
5. A dialog started from Explorer does not open a console window. `koopagit-proc` stays a console
   program, so it still prints help and errors when it runs from a terminal.

The crate keeps building on the `windows-latest` CI job. The expiry logic is platform-neutral, lives
in `koopagit-shell`, and has unit tests that run on every platform.

Line numbers below are from `main` at cd7a2e6. #30 (status once per repository) is merged, and
`overlay_for_path(path, &OverlaySettings)` keeps the signature this spec relies on.

## Upstream behaviour (TortoiseGit)

- `CShellExt::IsMemberOf` keeps the last path and its status in `g_filepath` / `g_filestatus`,
  because Explorer asks every overlay handler about the same path in turn. Upstream has no expiry
  on this pair. It relies on TGitCache, which KoopaGit does not have (`docs/divergences.md`,
  "Status cache" row), so KoopaGit needs its own expiry.
- `ShellCache` re-reads its registry values only after `REGISTRYTIMEOUT` (2000 ms) has passed.
- TortoiseGitProc is a GUI program, so starting it never opens a console window. KoopaGit's
  `koopagit-proc` is also a terminal CLI (`docs/divergences.md`, "Subcommand syntax" row), so it
  must stay a console program.

## Design

### Part 1: panic guard

In `crates/koopagit-explorer/src/lib.rs`, two private helpers:

- `fn guard<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T>` runs `f`
  inside `std::panic::catch_unwind(AssertUnwindSafe(f))`. A panic gives `Err(E_UNEXPECTED.into())`.
- `fn guard_hresult(f: impl FnOnce() -> HRESULT) -> HRESULT` does the same for functions that
  return a bare `HRESULT`. A panic gives `E_UNEXPECTED`.

Every COM method and every DLL export runs its whole body inside one of them:

| Function | Helper | On panic |
|---|---|---|
| `IShellIconOverlayIdentifier::IsMemberOf`, `GetOverlayInfo`, `GetPriority` | `guard` | `E_UNEXPECTED` |
| `IShellExtInit::Initialize` | `guard` | `E_UNEXPECTED` |
| `IContextMenu::QueryContextMenu` | `guard_hresult` | `E_UNEXPECTED` |
| `IContextMenu::InvokeCommand`, `GetCommandString` | `guard` | `E_UNEXPECTED` |
| `IClassFactory::CreateInstance`, `LockServer` | `guard` | `E_UNEXPECTED` |
| `DllGetClassObject`, `DllCanUnloadNow` | `guard_hresult` | `E_UNEXPECTED` |
| `DllMain` | `catch_unwind` directly | `BOOL(0)`: the DLL load fails cleanly |

Functions that cannot panic today (`GetPriority`, `LockServer`, `DllCanUnloadNow`, `DllMain`) are
wrapped too, so the rule is "every entry point", with no exceptions to check in review.

The default panic hook stays. In Explorer it writes to a missing standard error, which does nothing.
The workspace builds with unwinding panics (no `panic = "abort"` in any profile), which
`catch_unwind` needs. The build keeps it that way.

The crate's existing behaviour stays: poisoned locks are recovered with `into_inner`
(`ContextMenuHandler_Impl::state`, the overlay cache below), so a panic that was caught does not
cause a second one on the next call.

### Part 2: expiring cache (platform-neutral)

New module `crates/koopagit-shell/src/expiring.rs`, exported as `pub mod expiring` from
`crates/koopagit-shell/src/lib.rs`:

```rust
/// One cached value for one key, valid for `ttl` after it was stored.
pub struct Expiring<K, V> { ttl: Duration, entry: Option<(K, V, Instant)> }

impl<K: PartialEq, V> Expiring<K, V> {
    pub const fn new(ttl: Duration) -> Self;
    /// The stored value when `key` matches and `now` is less than `ttl` after it was stored.
    pub fn get(&self, key: &K, now: Instant) -> Option<&V>;
    /// Replaces the entry, whatever it held.
    pub fn put(&mut self, key: K, value: V, now: Instant);
}
```

- An entry is fresh when `now.saturating_duration_since(stored_at) < ttl`. A `now` earlier than
  `stored_at` (another thread stored a later time) counts as fresh.
- `new` is `const`, so the cache can sit in a `static Mutex`.
- The caller passes `now`, so tests control time without sleeping.

### Part 3: overlay cache in the Explorer extension

`crates/koopagit-explorer/src/lib.rs:81-96` changes to:

```rust
const STATUS_TTL: Duration = Duration::from_secs(1);
const SETTINGS_TTL: Duration = Duration::from_secs(2);
static LAST_STATUS: Mutex<Expiring<PathBuf, Option<Overlay>>> = Mutex::new(Expiring::new(STATUS_TTL));
static OVERLAY_SETTINGS: Mutex<Expiring<(), OverlaySettings>> = Mutex::new(Expiring::new(SETTINGS_TTL));
```

`cached_overlay(path)`:

1. Lock `LAST_STATUS`. When `get(path, Instant::now())` hits, return the value. Release the lock.
2. Get the settings from `overlay_settings()`.
3. Compute `overlay_for_path(path, &settings)` with no lock held.
4. Lock `LAST_STATUS` again, `put(path, overlay, Instant::now())`, release, and return the overlay.

`overlay_settings()`:

1. Lock `OVERLAY_SETTINGS`. When `get(&(), now)` hits, clone the value and release the lock.
2. Otherwise release the lock, run `OverlaySettings::from_settings(&Settings::load_default())`,
   then lock again, `put((), settings.clone(), now)`, and return it.

Two threads that miss the cache for the same path at the same time each compute the status once.
The last one to finish stores its result. Both results are correct, so this needs no extra lock.

Both locks recover a poisoned mutex with `into_inner`, as the code does today.

The context menu keeps calling `Settings::load_default()` once per `QueryContextMenu` and once per
`InvokeCommand`. That is once per menu open, not once per file, and `InvokeCommand` saves the
"Diff later" path, so it must see the current file.

### Part 4: menu insertion

`insert_nodes` (`crates/koopagit-explorer/src/lib.rs:218-271`) becomes a free function
`fn insert_nodes(menu: HMENU, pos: u32, nodes: &[Node], first_id: u32, last_id: u32, actions: &mut Vec<Action>) -> u32`.
It never used `self`, and a free function can be tested.

For every node, `pos` advances only when `InsertMenuW` succeeds:

- **Separator**: on failure, nothing else happens.
- **Item**: the action is pushed before the insert, so its id is `first_id + actions.len()`. On
  failure, the action is popped again. The command ids stay contiguous, and the count that
  `QueryContextMenu` returns matches the items that exist.
- **Submenu**: the length of `actions` is noted before the children are inserted. When the outer
  `InsertMenuW` fails, `DestroyMenu(popup)` runs (it also destroys the popup's own items), and
  `actions` is truncated back to the noted length.

### Part 5: no console window for launched programs

In `crates/koopagit-shell/src/actions.rs:131-140`, `spawn_detached` builds the `Command` and
passes it to a private `hide_console(&mut Command)` before `spawn`:

- Under `#[cfg(windows)]`, it calls `std::os::windows::process::CommandExt::creation_flags` with
  `CREATE_NO_WINDOW` (`0x0800_0000`, a local constant).
- Under `#[cfg(not(windows))]`, it does nothing.

`DETACHED_PROCESS` is not set (Decision 3). With `CREATE_NO_WINDOW`, `koopagit-proc` gets a
console that nobody sees. Each `git` process it starts inherits that hidden console, so no window
appears for those either.

This path serves both the Explorer extension (`invoke_with`) and `koopagit-shell invoke`. The flag
applies to both, so a launch from Nautilus or Finder is unchanged (no-op off Windows).

`koopagit-proc` and `koopagit-merge` get no `windows_subsystem` attribute. `koopagit-proc` must
stay usable from a terminal. `koopagit-merge` is only started through `spawn_detached` from the
shell, or by `koopagit-proc`, whose hidden console it inherits.

### Documentation

- `docs/divergences.md`, "Status cache" row, KoopaGit column, gains one sentence: "The Windows
  extension keeps the last path's overlay for one second, and re-reads the overlay settings at
  most every two seconds." The Reason column gains: "Without a cache process, nothing else tells
  the extension that a file changed."
- `crates/koopagit-explorer/README.md`, "Behaviour": the cache bullet says the one-entry cache
  expires after one second. A new bullet says that a panic in any COM method returns
  `E_UNEXPECTED` instead of unwinding into Explorer, and that launched programs start with
  `CREATE_NO_WINDOW`.

### Tests

1. `koopagit-shell`, `expiring.rs` unit tests (run on every platform):
   - `get` on a new cache is `None`;
   - after `put(k, v, t)`, `get(&k, t)` and `get(&k, t + ttl - 1ms)` return `v`;
   - `get(&k, t + ttl)` and later return `None`;
   - `get` with another key returns `None`;
   - a second `put` replaces the first key and value;
   - `get(&k, earlier than t)` returns `v`.
2. `koopagit-explorer`, `#[cfg(test)]` unit tests (run on the `windows-latest` CI job):
   - `guard` passes `Ok` and `Err` through unchanged, and turns a panicking closure into
     `Err` with code `E_UNEXPECTED`;
   - `guard_hresult` passes an `HRESULT` through and turns a panic into `E_UNEXPECTED`;
   - `insert_nodes` into a menu from `CreatePopupMenu`, with a separator, two items and a
     submenu of two items: returns `pos + 4`, `actions` has four entries, and
     `GetMenuItemCount` is 4;
   - `insert_nodes` into an invalid menu handle with one item and one submenu of two items:
     returns `pos` unchanged and leaves `actions` empty.
3. The existing tests in `koopagit-shell` (`actions.rs` tests included) pass unchanged.

The console-window change has no automated test: a `Command`'s creation flags cannot be read back.
It is checked by review and by the Windows build.

## To-dos

None.

## Decisions

### Decision 1: Where does the expiry logic live?

- **A generic `Expiring<K, V>` in `koopagit-shell`.** Builds and is tested on every platform. The
  Explorer crate uses it for both the status and the settings.
- **Inside `koopagit-explorer`.** The whole crate is `#![cfg(windows)]`, so its tests run only on
  the Windows CI job.

**Recommended:** a generic `Expiring<K, V>` in `koopagit-shell`.
**Chosen:** a generic `Expiring<K, V>` in `koopagit-shell`.
**Why:** the issue asks for unit tests on the extracted platform-neutral logic. `koopagit-shell` is
where shared shell-integration logic already lives, and one type serves both caches.

### Decision 2: How long do the two caches live?

- **Status 1 second, settings 2 seconds.** Explorer asks the nine handlers about one path within
  milliseconds, so one second keeps the cache useful and makes F5 show the change. Two seconds
  for settings matches upstream's `REGISTRYTIMEOUT`.
- **Both 1 second.** Simpler, but reads the settings file twice as often for no gain.

**Recommended:** status 1 second, settings 2 seconds.
**Chosen:** status 1 second, settings 2 seconds.
**Why:** the issue asks for "about a second" for the status, and upstream re-reads its settings
every two seconds.

### Decision 3: Which creation flags does `spawn_detached` set on Windows?

- **`CREATE_NO_WINDOW` only.** The child gets a hidden console. The `git` processes it starts
  inherit it, so no window opens for them either.
- **`CREATE_NO_WINDOW` and `DETACHED_PROCESS`.** The flags conflict: Windows ignores
  `CREATE_NO_WINDOW` when `DETACHED_PROCESS` is set. The child then has no console, and every
  console program it starts (`git`, hooks) opens its own visible console window.
- **`windows_subsystem = "windows"` on `koopagit-proc`.** No console ever, but `koopagit-proc
  --help` and errors in a terminal print nothing.

**Recommended:** `CREATE_NO_WINDOW` only.
**Chosen:** `CREATE_NO_WINDOW` only.
**Why:** it is the only option that hides every console window and keeps `koopagit-proc` a working
terminal CLI.

### Decision 4: Which HRESULT does a caught panic return?

- **`E_UNEXPECTED`.** The standard code for an internal failure. It differs from the `E_FAIL` and
  `E_INVALIDARG` the code already returns, so a log tells a panic apart.
- **`E_FAIL`.** Same effect for Explorer, but a panic looks like any other failure.

**Recommended:** `E_UNEXPECTED`.
**Chosen:** `E_UNEXPECTED`.
**Why:** Explorer treats both the same (no overlay, no menu items), and `E_UNEXPECTED` keeps panics
visible when someone debugs the extension.

### Decision 5: Which entry points get the guard?

- **Every COM method and every DLL export.** One rule, nothing to argue about in review.
- **Only the ones that can panic today.** Fewer wrappers, but a later change can add a panic path
  to an unwrapped one.

**Recommended:** every COM method and every DLL export.
**Chosen:** every COM method and every DLL export.
**Why:** the issue asks for every entry point, and the wrapper costs nothing in the trivial ones.

### Decision 6: What does `insert_nodes` do when an insert fails?

- **Roll back: `pos` does not advance, the item's action is popped, and a failed popup is destroyed
  and its children's actions are dropped.** Command ids stay contiguous and match the menu.
- **Only destroy the failed popup.** Fixes the leak, but `QueryContextMenu` still counts ids for
  items that are not in the menu.

**Recommended:** roll back.
**Chosen:** roll back.
**Why:** the extra work is a few lines, and the count Explorer receives then always matches the
items it shows.
