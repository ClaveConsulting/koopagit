# Task plan: temp files with unique names, streamed to disk, cleaned up

**Goal:** extracted blobs and other KoopaGit temp files get unique per-process paths, are streamed to disk, report real `git show` failures, and are removed by KoopaGitMerge, the launcher purge and a Clear that spares running processes.

**Spec:** `docs/superpowers/specs/2026-12-09-temp-files-unique-names-for-extracted-bl-design.md`

## Drift

- The spec places the "Save revision to" callers "around lines 1035 and 1044" of `filelist_actions.rs`. Line 1035 is the Export action and 1044 is Save As. Both read the whole blob through the private `contents` helper, so both move to `save_blob` (revision) or `std::fs::copy` (working tree), and `contents` goes away.
- `temp_message_file` (lib.rs) is used by commit, refs and log actions to hand a message file to git or the launcher. It moves into the session directory as the spec says; its callers are unchanged.
- `trash_copies` in `filelist_actions.rs` writes `revert-<pid>-<now>` into the temp root and removes it itself. The spec does not list it. It stays as it is; the purge removes any copy left behind.
- `/deletebasetheirsmineonclose` was honoured only in the conflict editor. It now applies to `/base`, `/mine` and `/theirs` in every KoopaGitMerge mode, as upstream; the launcher still passes it only for conflicts.
- Export and Save As of a working-tree file now copy with `std::fs::copy`. A copy onto the same file is skipped, because it would truncate the file; the old read-then-write did not.
- Session claims and the in-use probe unlock explicitly before closing. A child process started at the same moment holds a copy of the handle until it runs its program, so closing alone could keep a session "in use" for a moment.
- The spec says the purge and Clear both take the root and the current time. Clear has no age limit, so it takes only the root; the purge takes the root and "now".

## Global constraints

- Temp root stays `<system temp>/koopagit` (`koopagit_core::tools::temp_dir()`).
- Session directory name: `s<pid>-<nanoseconds since the Unix epoch>`, created on first use only, holding `.lock` with a shared lock kept until exit.
- In use: an exclusive `try_lock` on `.lock` returns `WouldBlock`.
- Unique name: `<stem>-<rev>.<nnn><.ext>`; `<nnn>` is 3-digit lower-case hex from `000`, created with `create_new`; after `fff` the `io` error is returned.
- Revision text: characters outside `A-Z a-z 0-9 . _ -` become `_`; 12 or more hex digits are cut to 8; anything else is cut to 32 characters. No `rev-parse --short` call.
- Error text: `Failed to checkout file "<path>" of revision <rev> to "<dest>".` then git's message on a new line.
- Missing path check after a failure only: `git ls-tree -z --full-tree <rev> -- <rel_path>` (blob) or `git ls-files -s -z -- <rel_path>` (stage).
- `save_blob` streams into `<dest>.koopagit-tmp`, then renames over `dest`; failure leaves `dest` untouched.
- Purge age: more than one day by last modification time, at launcher start, on a background thread, errors ignored.
- KoopaGitMerge never deletes a file outside the temp root unless `/deletebasetheirsmineonclose` is given.
- Hook temp files and files outside the temp root (`subadd.rs`, `pick.rs`, `fileops.rs`) are out of scope.

## File list

- `crates/koopagit-core/src/tempfiles.rs` (new): session directory, unique file creation, session claims, "inside the temp root" test, purge, Clear and its count.
- `crates/koopagit-core/src/lib.rs`: registers `tempfiles`.
- `crates/koopagit-core/src/error.rs`: new `Error::Extract { path, rev, dest, stderr }`.
- `crates/koopagit-core/src/tools.rs`: `extract_blob` and `extract_stage` stream and report errors; `short_id` stays for its other callers if any.
- `crates/koopagit-core/src/listops.rs`: `save_blob` replaces `blob_at`.
- `crates/koopagit-dialogs/src/diffcmd.rs`: `empty` file through the session; `merge_app` claims, deletes temp inputs on close.
- `crates/koopagit-dialogs/src/viewers.rs`: `run_conflict` cleans up on both exit paths.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: Export/Save As stream; restore copies under `<session>/restore/<rel>`.
- `crates/koopagit-dialogs/src/lib.rs`, `logactions.rs`, `settings/mod.rs`: their temp writers use the session; duplicate `temp_dir()` functions removed; Settings Clear and count use the core Clear.
- `crates/koopagit-proc/src/main.rs`: starts the purge thread after `platform::init()`.
- `docs/divergences.md`: three rows (purge, Clear, KoopaGitMerge temp inputs).

## Tasks

### Task 1: session directory and blob extraction

Deliverable: `extract_blob` and `extract_stage` write each blob to its own streamed file and report real failures as `Error::Extract`.
Spec: "The temp directory layout" (session part), "Unique names for extracted blobs" (blob and `empty` parts), "Streaming and errors" (blob and stage parts), the first three Tests bullets.
Files: `tempfiles.rs`, core `lib.rs`, `error.rs`, `tools.rs`, `diffcmd.rs` (`empty`).
Produces: `tempfiles::session_dir() -> io::Result<PathBuf>`; `tempfiles::create_unique(dir, stem, ext) -> io::Result<(PathBuf, File)>` making `<stem>.<nnn><ext>`; `tempfiles::new_file(stem, ext) -> io::Result<(PathBuf, File)>` in the session; `tempfiles::rev_for_name(rev) -> String`; `Error::Extract`.

### Task 2: streamed "Save revision to"

Deliverable: Export and Save As stream a revision to disk through `listops::save_blob`, keeping `dest` intact on failure.
Spec: "Streaming and errors" (`save_blob` paragraph), Decision 6, the `save_blob` Tests bullet.
Files: `listops.rs`, `filelist_actions.rs`.
Produces: `listops::save_blob(git, rev, path, dest) -> Result<()>`.

### Task 3: other temp writers in the session

Deliverable: the message file, patch text, effective config and restore copies are written into the session directory with unique names, and the duplicate `temp_dir()` helpers are gone.
Spec: "Unique names for extracted blobs" (the list of other writers and the `temp_dir()` paragraph).
Files: dialogs `lib.rs`, `logactions.rs`, `settings/mod.rs`, `filelist_actions.rs`.

### Task 4: purge at launcher start and Settings Clear

Deliverable: the launcher removes stale temp entries in the background, and Clear removes everything except sessions in use, with a matching count.
Spec: "The temp directory layout" (in-use test), "The purge at launcher start", "Settings > Temp files > Clear", the first two Divergences rows, the purge and Clear Tests bullets.
Files: `tempfiles.rs`, `koopagit-proc/src/main.rs`, `settings/mod.rs`, `docs/divergences.md`.
Produces: `tempfiles::purge(root, now) -> io::Result<()>`, `tempfiles::clear(root) -> usize`, `tempfiles::clear_count(root) -> usize`, `tempfiles::in_use(session_dir) -> bool`.

### Task 5: KoopaGitMerge removes its temp inputs

Deliverable: `koopagit-merge` claims the sessions of its inputs and deletes inputs inside the temp root when its window closes, on success and on error; the conflict editor's files go with `/deletebasetheirsmineonclose` on both paths.
Spec: "KoopaGitMerge removes its temp inputs", the third Divergences row, Decision 5.
Files: `tempfiles.rs` (`claim`, `is_inside`), `diffcmd.rs`, `viewers.rs`, `docs/divergences.md`.
Produces: `tempfiles::claim(root, path) -> Option<SessionClaim>`, `tempfiles::is_inside(root, path) -> bool`.

## Spec coverage

- Goal 1, Unique names, Decision 1: Task 1 (blobs, `empty`), Task 3 (other writers).
- Goal 2, Streaming: Task 1 (blob, stage), Task 2 (`save_blob`).
- Goal 3, errors, Decision 3: Task 1.
- Goal 4, purge, Decision 4: Task 4. KoopaGitMerge and the conflict editor: Task 5.
- Goal 5, Clear, Decision 2: Task 4 (lock created in Task 1).
- Divergences: Task 4 (two rows), Task 5 (one row).
- To-dos: none.
