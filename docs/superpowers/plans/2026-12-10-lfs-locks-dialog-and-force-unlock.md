# LFS Locks dialog and force unlock: task plan

## Goal

`/command:lfslocks` opens an LFS Locks dialog, `lfsunlock` takes `/force`, and lock and unlock of
several paths run as one job with one result line.

## Spec

`docs/superpowers/specs/2026-12-10-lfs-locks-dialog-and-force-unlock-design.md`. This plan cites
its sections (1 to 6) and does not restate them.

## Drift

None found. The spec's line numbers for `misc.rs` and `filelist_actions.rs` match the tree.
`ProgressJob` has 30 construction sites in 15 files (plus two integration tests), so the two new
fields are added to each of them. The spec says `PopMask::LFS_LOCKS_DLG` exists; it does, and it is
unused until task 4.

## Global constraints

- Product name in window titles and message boxes is "KoopaGit". Window name is `LFSLocksDlg`.
- Dialog size is 640x440 preferred, 420x280 minimum, as `FileListDialog`.
- Only `lfsunlock` gets the `force` switch. `lfslock` and `lfslocks` get none.
- Every `git lfs` call uses `--` before the path. Unlock with force is `lfs unlock --force -- <p>`.
- The failure line is `Fail: <k> of <n> commands did not exit cleanly (<ms> ms @ <time>)`. The
  success line is `Success (<ms> ms @ <time>)`. Time comes from `format::now_hms()`.
- Access keys: Select/deselect all `a`, Force `f`, Unlock `u`. Force starts unchecked, not saved.
- No confirmation before Unlock. Enter and Ctrl+Enter do not press Unlock. Double-click does nothing.
- Core crate stays free of GUI and OS dependencies. `serde_json = "1"` is the only new dependency.
- Every task ends with `cargo fmt`, clippy with `-D warnings` and tests passing.

## File list

- `crates/koopagit-core/Cargo.toml`, `Cargo.lock`: add `serde_json`.
- `crates/koopagit-core/src/lfs.rs` (new): `LfsLock`, `parse_locks`, `read_locks`.
- `crates/koopagit-core/src/lib.rs`: declare the module.
- `crates/koopagit-core/src/listops.rs`: `lfs_lock(lock, force, paths)`.
- `crates/koopagit-proc/src/cli.rs`: `force` switch on `lfsunlock`, and its test.
- `crates/koopagit-dialogs/src/progress.rs`: `keep_going`, `launch_on_success`, result line.
- Every file that builds a `ProgressJob`: set the two new fields to `false` and `None`.
- `crates/koopagit-dialogs/src/lfs.rs` (new): `lock_job` and the dialog code `locks(ctx)`.
- `crates/koopagit-dialogs/src/misc.rs`: `lfs` uses `lock_job`; `lfs_locks` is removed.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: LFS menu actions use `lock_job`; `set_lfs_locks`.
- `crates/koopagit-dialogs/src/window.rs`: window name `LFS_LOCKS`.
- `crates/koopagit-ui/ui/files.slint`, `dialogs.slint`: `LfsLocksDialog`.
- `crates/koopagit-proc/src/main.rs`: route `lfslocks` to the dialog.
- `docs/divergences.md`: two rows under "File list context menu".

## Tasks

### Task 1: Reading locks, force unlock command and CLI switch

Deliverable: `lfs::parse_locks` and `read_locks` in core, `listops::lfs_lock` with a `force`
parameter, and `/force` on `lfsunlock`. Spec sections 1, 5 and the parser, listops and cli
checks. Files: core `Cargo.toml`, `Cargo.lock`, `lfs.rs`, `lib.rs`, `listops.rs`; `cli.rs`; the one
existing caller of `lfs_lock` in `filelist_actions.rs` passes `false` for now. Produces
`LfsLock { id, path, owner }`, `parse_locks(&str) -> Result<Vec<LfsLock>, String>`,
`read_locks(&Git) -> Result<Vec<LfsLock>, String>`, and `lfs_lock(lock, force, paths)`.

### Task 2: One job for lock and unlock

Deliverable: `ProgressJob` gets `keep_going` and `launch_on_success`; `lfs::lock_job` builds the
job; `lfslock`, `lfsunlock` and the file list's LFS entries use it. Spec section 2 and the
progress and `lock_job` checks. Files: `progress.rs`, all `ProgressJob` construction sites, new
`dialogs/src/lfs.rs` (with `lock_job` only), `lib.rs`, `misc.rs`, `filelist_actions.rs`.
Produces `lfs::lock_job(git, title, workdir, lock, force, rels, close_on_end) -> ProgressJob`.
`misc::lfs` returns 0 on success and 1 otherwise, and `lfsunlock` passes `has("force")`.

### Task 3: The menu reads a stored lock set

Deliverable: `FileListMenu::set_lfs_locks(Option<HashSet<String>>)`, and `row_info` fills
`lfs_locked` from it. Spec section 4 and the menu check. Files: `filelist_actions.rs`. Produces
`set_lfs_locks`. The test builds the menu in a repository whose git folder has an `lfs` folder.

### Task 4: The LFS Locks dialog

Deliverable: `/command:lfslocks` opens `LfsLocksDialog` with load on a worker, F5, Select/deselect
all, Force, Unlock and the `LFS_LOCKS_DLG` menu; `misc::lfs_locks` is gone; divergence rows are
added. Spec sections 3 and 6. Files: `files.slint`, `dialogs.slint`, `lfs.rs` (adds `locks(ctx)`),
`window.rs`, `main.rs`, `misc.rs`, `docs/divergences.md`. Tests: a keyboard/behaviour test in the
style of `tests/keyboard_lists.rs` for the Slint component (F5 callback, Unlock enabling), plus
unit tests for the row building and the error text.

## Spec walk

Section 1 is task 1. Section 2 is task 2. Section 3 is task 4. Section 4 is task 3 (used by task
4). Section 5 is task 1. Section 6 is task 4. Task boundaries: after task 1 the app is unchanged
except the new switch. After task 2 lock and unlock work as one job. After task 3 nothing changes
for users until task 4 stores a set. Each leaves the app shippable.
