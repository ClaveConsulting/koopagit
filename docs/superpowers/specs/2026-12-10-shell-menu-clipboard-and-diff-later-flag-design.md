# Shell menu: clipboard and "Diff later" flags, SimpleContext, ShellMenuAccelerators, per-item NoContextPaths, Shift in Nautilus

Issue: #72

## Goal

The file-manager context menu follows the parts of `docs/spec/spec-shell.md` it skips today:

1. `ITEMIS_PATCHINCLIPBOARD`, `ITEMIS_PATHINCLIPBOARD` and `ITEMIS_HASDIFFLATER` are computed.
   "Review/apply single patch" applies a patch from the clipboard, and "Diff later" /
   "Diff with ..." behave as upstream.
2. "Diff later" can be cleared with Ctrl held at the click, as upstream. The menu emits
   `forget-diff`.
3. `SimpleContext` (§3.2) and `ShellMenuAccelerators` (§1.2) are read and applied.
4. `NoContextPaths` skips only the matching items (§3.2), instead of hiding the whole menu.
5. Nautilus reports Shift, so the Shift-only entries are reachable on Linux.
6. `/alternative` is decided when the entry is clicked, from the Shift key at that moment.
7. The "Enable drag context menu" check box, which nothing reads, is no longer shown.
8. Environment variables are expanded in `OverlayIncludeList` and `OverlayExcludeList` (§2.3).

Each rule has a unit test in `koopagit-shell`.

## Upstream behaviour (read from TortoiseGit's source)

Read from `src/TortoiseShell/MenuInfo.cpp` and `src/TortoiseShell/ContextMenu.cpp` on `master`.
Where this differs from the issue text, upstream wins (CLAUDE.md: TortoiseGit is the spec).

- **The menu table never tests the clipboard flags.** The ApplyPatch row is
  `{PATCHFILE|ONLYONE, 0}, {EXTENDED|ONLYONE, FOLDER}`, exactly as `menu.rs` has it today.
  `PATHINCLIPBOARD` appears only in the commented-out ClipPaste row. `HASDIFFLATER` is set in
  `QueryContextMenu` when `DiffLater` is not empty, and no row reads it. So a patch on the
  clipboard does not make "Review/apply single patch" appear. It changes what the entry does
  when it is shown.
- **`Initialize`** registers the clipboard format `TGIT_UNIFIEDDIFF`. When it is available,
  `PATCHINCLIPBOARD` is set, for a selection of items only (not for a background click).
  `PATHINCLIPBOARD` is set when `CF_HDROP` is available, both for items and for the background
  folder.
- **`NoContextPaths`** is checked per item: `if (str.empty() || !IsContextPathAllowed(str)) continue;`
  skips that item. A background folder that is not allowed is cleared (`folder_.clear()`). The
  menu is empty only when no item and no folder remain.
- **`SimpleContext`**: in the item loop, a directory gets no status lookup. Its status is normal
  when it has an admin dir (it is inside a work tree). The background folder is not affected.
- **`InvokeCommand`** reads the keys with `GetAsyncKeyState` at the click:
  - Diff, PrevDiff, ConflictEditor: Shift held adds ` /alternative`.
  - DiffLater: Ctrl held clears the stored path and launches nothing. Otherwise, with nothing
    stored, it stores the path. With a path stored, it launches `diff /path:<sel> /path2:<stored>`
    (plus ` /alternative` with Shift) and then clears the stored path.
  - ApplyPatch: when `PATCHINCLIPBOARD` is set and `PATCHFILE` is not, it reads the
    `TGIT_UNIFIEDDIFF` data as narrow bytes up to the first NUL, writes them to a new temp file,
    and starts TortoiseGitMerge with `/diff:<temp>`, plus `/patchpath:<folder>` when FOLDERINGIT
    and `/wc` when INVERSIONEDFOLDER, as for a selected patch file.
- **`ShellMenuAccelerators=0`** removes `&` from top-level labels and from the submenu caption.
  Labels inside the submenu keep theirs.
- **`EnableDragContextMenu`** is read only by the right-drag menu, which KoopaGit does not have.

## Design

### Part 1: alternate actions chosen at the click

A menu item can carry up to two more actions besides its default one:

- `Node::Item` gains `shift_action: Option<Action>` and `ctrl_action: Option<Action>`.
- `Node::Item` gets a method `action_for(&self, keys: Keys) -> &Action`, where
  `Keys { shift: bool, ctrl: bool }`. Ctrl held and a `ctrl_action` present: that action.
  Otherwise Shift held and a `shift_action` present: that action. Otherwise the default action.
  Ctrl wins over Shift, as upstream's DiffLater tests Ctrl first.
- The menu JSON item gains `"shiftInvoke": [...]` and `"ctrlInvoke": [...]`, each present only
  when the item has that action. `"invoke"` stays the default.
- The menu never adds `/alternative` when it is built. The `flags & EXTENDED` tests that add it
  in `make_node` are removed.

Which items get which actions:

| Row | Default action | `shift_action` | `ctrl_action` |
|---|---|---|---|
| Diff | `launch diff ...` | the same plus `/alternative` | none |
| PrevDiff | `launch prevdiff ...` | the same plus `/alternative` | none |
| ConflictEditor | `launch conflicteditor ...` | the same plus `/alternative` | none |
| DiffLater, nothing stored | `remember-diff <path>` | none | `forget-diff` |
| DiffLater, a path stored ("Diff with ...") | `diff-remembered` + the diff launch | the same plus `/alternative` | `forget-diff` |

New `Action` variants and their `invoke` kinds:

- `Action::ForgetDiff` is `["forget-diff"]`. The kind already exists in `invoke_with`.
- `Action::DiffRemembered(Invocation)` is `["diff-remembered", <the launch arguments>]`.
  `invoke_with` launches it like `launch`, then removes `DiffLater` and saves the settings.
- The `launch` kind no longer looks at `DiffLater`. Today it clears the stored path whenever a
  `diff` has `/path2` equal to it, which also fires for the Diff row with two items selected.

**Windows** (`crates/koopagit-explorer/src/com.rs`): `MenuEntry` keeps the whole `Node::Item`
actions. `InvokeCommand` reads `GetAsyncKeyState(VK_SHIFT) & 0x8000` and
`GetAsyncKeyState(VK_CONTROL) & 0x8000`, as upstream, and runs `action_for(keys)`. The `windows`
dependency gains the `Win32_UI_Input_KeyboardAndMouse` feature.

**macOS** (`integrations/macos/FinderSync/FinderSync.swift`): `makeItem` stores the three
arrays per item. `menuAction` reads `NSEvent.modifierFlags` at the click. Shift is `.shift`.
Ctrl is `.control` or `.command`, following the "Ctrl means Ctrl or Cmd" rule the dialogs
use. It sends the chosen array to the host app as today.

**Linux**: see Part 2.

### Part 2: Shift and Ctrl in Nautilus

`integrations/nautilus/koopagit_nautilus.py` reads the keyboard state from GDK 4. Nautilus 43
and later (the versions nautilus-python 4.x supports) run GTK 4 in the same process:

```python
try:
    gi.require_version("Gdk", "4.0")
    from gi.repository import Gdk
except (ImportError, ValueError):
    Gdk = None
```

- `_keys()` returns `None` when GDK is missing or there is no display, seat or keyboard. Otherwise
  it returns `(shift, ctrl)` from
  `Gdk.Display.get_default().get_default_seat().get_keyboard().get_modifier_state()`, testing
  `Gdk.ModifierType.SHIFT_MASK` and `CONTROL_MASK`. Any exception counts as `None`.
- **Building the menu** (`get_file_items`, `get_background_items`): `--extended` is sent when
  Shift is held. When `_keys()` is `None`, `--extended` is always sent. This is what upstream's
  Windows 11 menu does, which always passes `CMF_EXTENDEDVERBS`, so the Shift-only entries stay
  reachable. It also means `HideMenusForUnversionedItems` never hides the menu there, as on
  upstream's Windows 11 menu.
- **The click**: the `activate` handler calls `_keys()` again and picks the array by the rule of
  Part 1: `ctrlInvoke` when Ctrl is held and it exists, else `shiftInvoke` when Shift is held and
  it exists, else `invoke`. When `_keys()` is `None`, it uses `invoke`.
- The helper stays the only place that decides the menu. The script only chooses between the
  arrays the helper gave.

### Part 3: the clipboard flags

`actions::query_menu` takes a `MenuQuery` in place of its `extended: bool`:

```rust
pub struct MenuQuery {
    pub extended: bool,
    /// The clipboard holds TortoiseGit's patch format (`TGIT_UNIFIEDDIFF`).
    pub patch_in_clipboard: bool,
    /// The clipboard holds copied files (`CF_HDROP`).
    pub paths_in_clipboard: bool,
}
```

`selection::analyse` takes the same flags (with `simple_context`, Part 5) in one options
struct. It sets `PATCHINCLIPBOARD` when `patch_in_clipboard` and at least one item is selected.
It sets `PATHINCLIPBOARD` when `paths_in_clipboard`, for items and for a background click.

**ApplyPatch** (`S::ApplyPatch` in `make_node`):

- `PATCHFILE` set: as today, `/diff:<first>` plus `/patchpath` and `/wc` by their rules.
- `PATCHFILE` not set and `PATCHINCLIPBOARD` set: a new
  `Action::ApplyClipboardPatch { patchpath: Option<PathBuf>, wc: bool }`, with `patchpath` and
  `wc` by the same rules. Its invoke array is `["apply-clipboard-patch", "/patchpath:<dir>"?, "/wc"?]`.
- Otherwise: `/patchpath:<first>`, as today.

**Applying the patch**: a new public function in `actions.rs`,
`apply_clipboard_patch(patch: &[u8], args: &[OsString], temp_dir: &Path, merge_exe: &Path)`. It
keeps the bytes up to the first NUL (as upstream's narrow-string read does), writes them to a new
file in `temp_dir` named like the path files (`git<pid>-<nanos>.tmp`), and starts the merge
viewer with `/diff:<file>` followed by `args`. KoopaGitMerge deletes `/diff` inputs from the
KoopaGit temp folder when its window closes. An empty patch is an error and starts nothing.

- **Windows**: in `QueryContextMenu`, `IsClipboardFormatAvailable` with
  `RegisterClipboardFormatW("TGIT_UNIFIEDDIFF")` and with `CF_HDROP` fill `MenuQuery`. In
  `InvokeCommand`, for `ApplyClipboardPatch`, the DLL opens the clipboard, reads the
  `TGIT_UNIFIEDDIFF` data (`GetClipboardData`, `GlobalLock`, `GlobalSize`), closes it, and calls
  `apply_clipboard_patch` with `koopagit-merge.exe` next to the DLL and the KoopaGit temp folder.
  The `windows` dependency gains the `Win32_System_DataExchange` and `Win32_System_Memory`
  features (`CF_HDROP` comes from `Win32_System_Ole`, already present).
- **Helper**: `koopagit-shell invoke apply-clipboard-patch [args...]` reads the patch bytes from
  standard input and calls `apply_clipboard_patch`. The usage text lists the new kinds
  `diff-remembered` and `apply-clipboard-patch`. `invoke_with` itself returns an error for
  `apply-clipboard-patch`, because it has no patch bytes.
- **Linux and macOS**: Nautilus and Finder do not report the clipboard, so both flags stay
  unset there. No program on those systems writes the `TGIT_UNIFIEDDIFF` format, KoopaGit
  included, and no menu entry reads `PATHINCLIPBOARD`. This is recorded in
  `docs/divergences.md` (see Documentation).

### Part 4: "Diff later" and `HASDIFFLATER`

- `query_menu` sets `HASDIFFLATER` on the selection's flags when the `DiffLater` setting is not
  empty.
- The DiffLater row's node uses the flag: with `HASDIFFLATER`, the label is
  `Diff with "<stored path compacted to 39 chars>"` and the actions are those of the "a path
  stored" row in Part 1. Without it, the label is `Diff later` and the actions are those of the
  "nothing stored" row. `MenuSettings::diff_later` still holds the path for the label and the
  launch.
- When `HASDIFFLATER` is set but `diff_later` is `None` (a caller built the flags by hand), the
  row behaves as "nothing stored".

### Part 5: `SimpleContext`

- `query_menu` reads `SimpleContext` (DWORD, default 0) and passes it to `analyse`.
- In `analyse`, when it is set and the first selected item is a directory, the status lookup
  (`folder_status`) is skipped. The status is `Normal` when a repository was found for the item,
  so the flags are those of a normal versioned folder. The admin-dir mask, `FOLDER` and the
  repository info are computed as today.
- Files and the background folder are not affected.
- A new key `keys::SIMPLE_CONTEXT = "SimpleContext"` goes in `koopagit-core/src/settings.rs`.

### Part 6: `ShellMenuAccelerators`

- `MenuSettings` gains `accelerators: bool`, read from `ShellMenuAccelerators` (DWORD, default
  1; new key `keys::SHELL_MENU_ACCELERATORS`).
- `ContextMenu` gains `submenu_label: String`. `build` fills it with `SUBMENU_LABEL`
  (`&KoopaGit`), or with the label without access keys when `accelerators` is false.
  `ContextMenu::default()` keeps `SUBMENU_LABEL`.
- When `accelerators` is false, `build` removes the access keys from every top-level label
  (after the `Git ` prefix is added). Labels in the submenu keep theirs, as upstream.
- Removing access keys: a single `&` is dropped, and `&&` stays `&&`, so Windows still shows a
  literal `&` (a branch name in "Commit -> ..."). This is a new function beside
  `strip_accelerators`, which turns `&&` into `&` for menus that have no access keys.
- The Windows extension uses `menu.submenu_label` for the popup. `menu_json` uses it too
  (stripped as today). On macOS and Linux nothing changes on screen, since their labels already
  have no access keys.

### Part 7: per-item `NoContextPaths`

`query_menu` changes its early exits to upstream's:

1. Each selected item that matches `NoContextPaths`, or lies inside a `.git` directory, is
   dropped from the selection. The other items keep their order.
2. A background folder that matches `NoContextPaths` is dropped (treated as no background).
   A background folder inside a `.git` directory still gives an empty menu (§1.1 exit 8).
3. When no item and no background folder remain, the menu is empty.
4. The analysis, the flags and the commands see only the remaining items. Selecting `a`, `b`
   where `b` matches gives the menu of `a` alone, with `ONLYONE`.

`pathfilter::is_no_context_path` keeps its matching rules.

### Part 8: overlay path lists expand environment variables

`PathFilter::new(include, exclude)` expands environment variables in each entry before it is
parsed. A second constructor takes the lookup, for tests:
`PathFilter::with_env(include, exclude, lookup: impl Fn(&str) -> Option<String>)`.

- `%NAME%` is expanded on every platform (upstream uses `ExpandEnvironmentStrings`).
- `$NAME` and `${NAME}` are also expanded on Linux and macOS, the shells' own syntax there.
  `NAME` is ASCII letters, digits and `_`, not starting with a digit.
- An unknown variable is left as written, as `ExpandEnvironmentStrings` does. `%%` and a lone
  `$` stay as they are.
- Expansion happens before the trailing `?` / `*` / separator rules, so `%HOME%/src?` is a
  single-folder entry.

### Part 9: the "Enable drag context menu" check box

The check box is removed from the Context Menu settings page
(`crates/koopagit-dialogs/src/settings/pages.rs`). The `EnableDragContextMenu` value in
`settings.ini` is left as it is. Any settings test that counts that page's options is updated.

### Tests

All in `koopagit-shell` unless noted. Each rule above has at least one:

- `menu.rs`: Diff, PrevDiff and ConflictEditor have a `shift_action` with `/alternative` and a
  default without it, whether or not `EXTENDED` is set. DiffLater without `HASDIFFLATER`:
  `RememberDiffPath` plus `ctrl_action` `ForgetDiff`. With `HASDIFFLATER` and a stored path: the
  "Diff with" label, `DiffRemembered`, a Shift variant with `/alternative`, and `ForgetDiff` on
  Ctrl. `action_for` picks Ctrl over Shift over the default.
- `menu.rs`: ApplyPatch with `EXTENDED|ONLYONE|PATCHINCLIPBOARD` on a file gives
  `ApplyClipboardPatch` with `wc` when `INVERSIONEDFOLDER`. With `PATCHFILE` too, the patch file
  wins. Without either, `/patchpath:<first>`.
- `menu.rs`: `accelerators = false` removes `&` from top labels and `submenu_label`, keeps `&&`,
  and leaves submenu labels alone.
- `actions.rs`: the JSON item has `shiftInvoke` / `ctrlInvoke` only when present.
  `diff-remembered` clears `DiffLater` and starts the launcher (the fake-launcher pattern of
  `launch_passes_non_utf8_paths_byte_for_byte`). `launch` with a `diff` whose `/path2` equals
  the stored path no longer clears it. `apply_clipboard_patch` writes the bytes up to the first
  NUL to a new temp file and passes `/diff:<file>` then the given arguments to a fake merge
  viewer; an empty patch is an error.
- `actions.rs` / `selection.rs`: `query_menu` with a `NoContextPaths` match on one of two items
  builds the menu of the other one; with a matching background folder and no items, an empty
  menu; `HASDIFFLATER` set from `DiffLater`. `PATCHINCLIPBOARD` set only with items;
  `PATHINCLIPBOARD` for items and background.
- `selection.rs`: an untracked directory inside a repository, selected alone. With
  `SimpleContext` its flags include `INGIT|NORMAL|FOLDERINGIT`. Without it, `INGIT` and
  `FOLDERINGIT` are not set, as today.
- `pathfilter.rs`: `%W%/keep` and (on Unix) `$W/keep` and `${W}/keep` expand through the
  lookup; an unknown `%NOPE%` stays as written; `%W%/only?` stays single-folder.
- `bin/koopagit-shell.rs`: `invoke apply-clipboard-patch` reads standard input (a test with the
  built binary, `KOOPAGIT_MERGE` pointing to a fake viewer, on Unix).
- `integrations/nautilus/test_koopagit_nautilus.py`: a stub `Gdk` with a settable modifier
  state. Shift held sends `--extended`; no GDK sends `--extended`; neither key held sends
  neither. At the click: Ctrl picks `ctrlInvoke`, Shift picks `shiftInvoke`, a missing array
  falls back to `invoke`, and no GDK uses `invoke`.
- `koopagit-dialogs`: the Context Menu page has no `EnableDragContextMenu` option.

### Documentation

`docs/divergences.md`, Shell integration table:

- **Accelerators** row: add that `ShellMenuAccelerators=0` removes access keys from top-level
  labels and the submenu name on Windows, and that a literal `&&` stays (upstream's removal also
  eats it).
- **Right-drag menu** row: add that the "Enable drag context menu" check box is not shown.
- New row **Shift and Ctrl in Nautilus**: Nautilus's menu API carries no key state, so the
  extension reads GTK's keyboard state when the menu opens and when an entry is clicked. Where
  GTK cannot report it, the menu always shows the Shift-only entries (as upstream's Windows 11
  menu does), and Shift and Ctrl at the click have no effect.
- New row **Ctrl on macOS**: Control or Command at the click acts as Ctrl.
- New row **Clipboard patch and copied files**: read on Windows only (`TGIT_UNIFIEDDIFF`,
  `CF_HDROP`). Nautilus and Finder do not report the clipboard; nothing there writes the
  format, and no entry reads copied files.
- New row **Overlay path lists**: `$NAME` and `${NAME}` are expanded on Linux and macOS
  besides `%NAME%`.

`integrations/nautilus/README.md`, "Differences from Explorer": one sentence on Shift and Ctrl.

### Out of scope

- Writing the `TGIT_UNIFIEDDIFF` format from KoopaGit's own dialogs.
- The right-drag menu itself.
- A settings-page control for `SimpleContext` or `ShellMenuAccelerators`. Both are plain
  `settings.ini` values, which the Advanced page lists once they are set.

## To-dos

None.

## Decisions

### Decision 1: How does an extension apply the keys held at the click?

- **Alternate invoke arrays per item.** The menu gives `shiftInvoke` and `ctrlInvoke` beside
  `invoke`; the extension picks one. The rule lives in the pure menu builder.
- **Key options on the helper's `invoke`.** The extension passes `--shift` / `--ctrl`, and the
  helper rewrites the action.

**Recommended:** alternate invoke arrays per item.
**Chosen:** alternate invoke arrays per item.
**Why:** the menu builder already decides every action, and its tests cover it without a
process. The menu then really emits `forget-diff`, and the Windows DLL, which never runs the
helper, uses the same data.

### Decision 2: Is `/alternative` still added when the menu is built with Shift?

- **No; only at the click.** As upstream's `GetAsyncKeyState` in `InvokeCommand`.
- **Yes, as a fallback** where the click carries no key state.

**Recommended:** no; only at the click.
**Chosen:** no; only at the click.
**Why:** upstream never decides it at build time. Every platform now reads the keys at the
click. Where Nautilus cannot, the menu is always built as extended, so a build-time fallback
would turn the alternative tool on for every diff.

### Decision 3: How does Nautilus learn about Shift and Ctrl?

- **GDK 4's keyboard modifier state**, read in-process when the menu opens and at the click,
  with the Windows 11 rule (always extended) when GDK cannot report it.
- **Always extended, never reading keys.**
- **A new setting** that turns the Shift-only entries on.

**Recommended:** GDK 4's keyboard modifier state, with the always-extended fallback.
**Chosen:** GDK 4's keyboard modifier state, with the always-extended fallback.
**Why:** Nautilus 43+ runs GTK 4 in the extension's process, so the real key state is one call
away and behaves like Explorer. The fallback follows upstream's own Windows 11 menu instead of
inventing a setting.

### Decision 4: Does a patch on the clipboard make "Review/apply single patch" appear?

- **No; it changes what the entry does**, as upstream's table and `InvokeCommand` do.
- **Yes**, as the issue's wording suggests.

**Recommended:** no; it changes what the entry does.
**Chosen:** no; it changes what the entry does.
**Why:** upstream's ApplyPatch row never tests `PATCHINCLIPBOARD`. Parity with TortoiseGit is
the project's rule.

### Decision 5: Which platforms read the clipboard?

- **Windows only.** Explorer reads `TGIT_UNIFIEDDIFF` and `CF_HDROP` as upstream.
- **All three.** Nautilus and Finder also report the formats to the helper.

**Recommended:** Windows only.
**Chosen:** Windows only.
**Why:** on Linux and macOS nothing writes `TGIT_UNIFIEDDIFF`, and no entry reads copied
files, so the reports would change nothing. GTK 4 reads clipboard data only asynchronously,
which a synchronous menu provider cannot wait for.

### Decision 6: How does "Diff with ..." clear the stored path?

- **Its own invoke kind, `diff-remembered`.**
- **Keep matching `/path2` against the stored path** inside `launch`.

**Recommended:** its own invoke kind.
**Chosen:** its own invoke kind.
**Why:** the match also fires for the Diff row when the second selected file happens to be
the stored one. Upstream clears the path only from the DiffLater entry.

### Decision 7: What does `NoContextPaths` do to a background folder?

- **Drop the folder**; the menu is empty only when nothing else remains.
- **Empty menu**, as today.

**Recommended:** drop the folder.
**Chosen:** drop the folder.
**Why:** upstream clears `folder_` and keeps going. With no items selected the result is the
same empty menu, and with items it matches upstream.

### Decision 8: What does `ShellMenuAccelerators=0` do to `&&`?

- **Keep `&&`** so a literal `&` still shows.
- **Copy upstream's removal**, which also eats one `&` of `&&`.

**Recommended:** keep `&&`.
**Chosen:** keep `&&`.
**Why:** upstream's result shows a branch name like `a&b` with an underlined `b`, which is a
bug, not a choice. The difference is recorded in `docs/divergences.md`.

### Decision 9: The "Enable drag context menu" check box: hide it or mark it not available?

- **Hide it.**
- **Show it disabled with a "not available" note.**

**Recommended:** hide it.
**Chosen:** hide it.
**Why:** the settings pages have no disabled state for a single option, and the Right-drag
menu divergence row already says the menu does not exist. The stored value is kept.

### Decision 10: Which variable syntax do the overlay path lists expand?

- **`%NAME%` everywhere, plus `$NAME` and `${NAME}` on Linux and macOS.**
- **`%NAME%` only.**

**Recommended:** both syntaxes, the Unix ones only on Linux and macOS.
**Chosen:** both syntaxes, the Unix ones only on Linux and macOS.
**Why:** `%NAME%` keeps lists written for TortoiseGit working. Users of Linux and macOS write
`$HOME`, and `$` is rare in Windows paths, which is why it is not expanded there.

### Decision 11: Does `SimpleContext` skip the background folder's status too?

- **No; selected directories only.**
- **Yes, every directory.**

**Recommended:** selected directories only.
**Chosen:** selected directories only.
**Why:** upstream applies it only inside the item loop of `Initialize`.
