# Temp files: unique names for extracted blobs, stream to disk, clean up old files

Issue: #26

## Goal

The temporary files KoopaGit writes for diffs and viewers are correct, and they do not pile up:

1. Every extracted blob gets its own file. `src/a/mod.rs` and `src/b/mod.rs` at the same revision never share a temp path, and two launcher processes running at once never write the same file.
2. `git show` output goes straight to the file. The blob is never held in memory as a whole.
3. When `git show` fails for a reason other than "the path does not exist at that revision", the caller gets an error. Only a missing path gives an empty file (`DiffNull`).
4. Temp files are removed. KoopaGitMerge deletes its temp inputs when its window closes. The launcher removes stale files from the KoopaGit temp directory when it starts (TortoiseGit's `DeleteOldTempFiles`). The conflict editor removes its `.BASE`/`.LOCAL`/`.REMOTE` files on every exit path.
5. Settings > Saved Data > "Temp files" > "Clear" leaves alone the files that a running KoopaGit process still uses.

Hook temp files (`crates/koopagit-core/src/hooks.rs`) are out of scope. So are files written outside `<system temp>/koopagit` (`subadd.rs`, `pick.rs`, `fileops.rs`).

## Upstream behaviour (TortoiseGit)

- `CTempFiles::GetTempFilePath` names a file `<name>-<short hash>.<nnn><.ext>`, where `nnn` is a 3-digit hex counter. It creates the file with `CREATE_NEW` and raises the counter until the create succeeds. Two files with the same name therefore get different paths.
- `CTempFiles::DeleteOldTempFiles` runs in `TortoiseProc.cpp` after `cmd->Execute()`. It walks the TortoiseGit temp directory and deletes each file whose creation time is more than one day ago (`864000000000` × 100 ns). It removes directories only when they are empty.
- TortoiseGitMerge's `/deletebasetheirsmineonclose` deletes the base, theirs and mine files when the window closes.

## Design

### The temp directory layout

The KoopaGit temp root stays `<system temp>/koopagit` (`tools::temp_dir()`). Each KoopaGit process that writes temp files gets its own **session directory** under it: `s<pid>-<nanoseconds since the Unix epoch>`. The process creates it the first time it needs it, and creates nothing when it writes no temp file.

A session directory holds a file named `.lock`. The process that creates the directory opens `.lock` and takes a shared lock on it (`std::fs::File::lock_shared`). It keeps the handle open until it exits. A session is **in use** while any process holds a lock on its `.lock`. A cleaner tests this with an exclusive `try_lock`: success means nobody uses the session, and `WouldBlock` means someone does. The operating system drops the lock when a process exits or crashes, so a dead process never keeps a session alive.

A new module `crates/koopagit-core/src/tempfiles.rs` owns this layout. It offers:

- the current process's session directory, created and locked on first use;
- a way to create a new, unique file in it from a name (below);
- a way to claim the session that holds a given path: when the path is inside a session directory, take a shared lock on that session's `.lock` and keep it until the returned guard is dropped;
- the purge and the Clear described below. Both take the root directory and the current time as arguments, so tests can run them on a test directory and pretend that time has passed.

### Unique names for extracted blobs

`Repo::extract_blob(rev, rel_path)` creates its file in the session directory, named like upstream: `<stem>-<rev>.<nnn><.ext>`.

- `<stem>` and `<.ext>` come from the file name of `rel_path`, so tools still see the right extension. A path without an extension gets no `<.ext>`.
- `<rev>` is the caller's revision text, made safe for a file name. Every character outside `A-Z a-z 0-9 . _ -` becomes `_`. A revision of 12 or more hex digits is cut to its first 8. Any other revision is cut to 32 characters. This replaces the `rev-parse --short` call, so one extraction runs one `git` process (two only when `git show` fails, see below).
- `<nnn>` is a 3-digit lower-case hex counter starting at `000`. The file is created with `create_new`, and the counter goes up while the name exists. After `fff` the extraction fails with the `io` error.

Two blobs with the same file name now get different counters, so they never share a path. The session directory also differs per process, so parallel launchers never touch each other's files.

`diffcmd::diff_with_head` writes its `empty` file through the same function (name `empty`). It no longer shares one `empty` file between processes.

The other writers into the temp root move into the session directory, with a unique name from the same function:

- `temp_message_file` in `crates/koopagit-dialogs/src/lib.rs` (`msg.txt`);
- `show_patch_text` in `crates/koopagit-dialogs/src/logactions.rs` (`<id>.diff`);
- "View effective config" in `crates/koopagit-dialogs/src/settings/mod.rs` (`effective-config.txt`);
- "Create restore copy" in `crates/koopagit-dialogs/src/filelist_actions.rs`. Its copies go to `<session>/restore/<rel>` instead of `restore-<pid>/<rel>`. They need no counter: one process has one copy per path.

The duplicate `temp_dir()` functions in `settings/mod.rs`, `lib.rs` and `logactions.rs` go away in favour of `koopagit_core::tools::temp_dir()`. The pathfile that `koopagit-shell` writes stays a loose file in the temp root. The launcher deletes it on `/deletepathfile`, and the purge removes any that are left.

### Streaming and errors

`extract_blob` runs `git show <rev>:<rel_path>` with its standard output set to the newly created file and its standard error piped. It waits for the process and reads standard error only.

When `git show` fails, the function checks whether the path is missing at that revision. It runs `git ls-tree -z --full-tree <rev> -- <rel_path>`:

- That command succeeds with empty output: the path does not exist at that revision. The file is truncated to zero bytes and returned. This is `DiffNull`, as before.
- Anything else: the file is deleted, and the function returns a new error, `Error::Extract { path, rev, dest, stderr }`. Its text is upstream's (RC:4062), followed by git's message on a new line: `Failed to checkout file "<path>" of revision <rev> to "<dest>".`

The check runs only after a failure, and it does not read git's message text. So it works in every locale and costs nothing on success.

`Repo::extract_stage(stage, rel_path, kind)` keeps its file next to the working-tree file (`<path>.<KIND><.ext>`, like `GetMergeTempFile`). It streams the same way. On failure it runs `git ls-files -s -z -- <rel_path>`. When that succeeds and lists no entry with this stage, the stage is missing (for example, no BASE in an add/add conflict), and the file is left empty. Any other failure deletes the file and returns `Error::Extract` with `:<stage>` as the revision.

`listops::blob_at`, which returns the whole blob as a `Vec<u8>`, is replaced by `listops::save_blob(git, rev, path, dest)`. It streams `git show` into `<dest>.koopagit-tmp` next to `dest`, then renames it over `dest`. On failure it deletes the `.koopagit-tmp` file, leaves `dest` as it was, and returns `Error::GitFailed` as `blob_at` did. Its callers in `filelist_actions.rs` (the two "Save revision to" actions, now around lines 1035 and 1044) call `save_blob` for a revision and `std::fs::copy` for the working tree, instead of reading the contents into memory first.

### KoopaGitMerge removes its temp inputs

When `koopagit-merge` starts, it claims the session of each input path that is inside a session directory: `/base`, `/mine`, `/theirs` and `/diff` (or `/patchfile`). It holds those claims until it exits, so Clear sees those sessions as in use.

When its window closes, it deletes each of those inputs that lies inside the KoopaGit temp root. This applies to the two-way diff, the conflict editor and the unified-diff view. It never deletes a file outside the temp root, so a working-tree file passed as `/mine` is safe. `/deletebasetheirsmineonclose` keeps its upstream meaning: it also deletes inputs outside the temp root (the conflict editor's `.BASE`/`.LOCAL`/`.REMOTE` files next to the working-tree file).

Each viewer deletes the files when its window closes, whether `window::run` returns `Ok` or an error. Today `run_conflict` (`crates/koopagit-dialogs/src/viewers.rs`, around line 917) returns early on an error from `window::run` and leaves its files behind. The cleanup moves before the `?`, so the files are removed on both paths.

An external diff or merge tool gets the same temp files but deletes nothing. Its files stay until the purge, as in TortoiseGit.

### The purge at launcher start

`koopagit-proc` starts the purge on a background thread right after `platform::init()`, before it parses the command. The command never waits for it, and an error in it is ignored. It looks only at the entries directly inside the temp root:

- **A session directory** (a directory whose name starts with `s` and that holds a `.lock` file): removed with everything in it when nobody uses it (the exclusive `try_lock` succeeds) and the directory was last modified more than one day ago. The lock is released before the removal, since Windows cannot delete an open file.
- **Any other entry**: a loose file (the old flat layout's blobs, `empty`, `msg-*.txt`, `*.diff`, `effective-config.txt`, pathfiles) or a directory (the old `restore-<pid>`). It is removed when it was last modified more than one day ago. A directory is removed with its contents.

The age is the last modification time, not the creation time. Linux file systems do not always report a creation time, and tests can set a modification time. The threshold is one day, as upstream.

### Settings > "Temp files" > Clear

Clear removes the same entries as the purge, without the age limit. Every entry goes, except a session directory that some process still uses. The Settings process's own session, when it has one, is in use too, so Clear keeps it.

The count beside the button is the number of entries that Clear would remove. That is every entry in the temp root except the sessions in use. The button stays disabled when the count is 0.

An external tool that still has a file open from an ended session can lose that file, as in TortoiseGit. KoopaGit cannot see which files an external tool has open.

### Divergences

`docs/divergences.md` gets these rows:

- **Temp file purge** (Settings and tools table). TortoiseGit deletes temp files older than one day by creation time, after the command runs, and removes only empty directories. KoopaGit purges when the launcher starts, on a background thread. It uses the last modification time, removes old directories with their contents, and never removes a session directory a running KoopaGit process holds. Reason: the launcher of a long-lived dialog would otherwise purge only when the dialog closes. Linux does not always report creation times. A dialog left open for days must keep its restore copies.
- **Temp files Clear** (Settings dialog table). TortoiseGit deletes every file it can. KoopaGit skips the files of running KoopaGit processes. Reason: the issue asks for it, and Linux and macOS do not stop the deletion of an open file the way Windows does.
- **KoopaGitMerge temp inputs** (Diff, merge and blame viewers table). TortoiseGitMerge deletes its inputs only with `/deletebasetheirsmineonclose`. KoopaGitMerge also deletes, on close, every input that lies inside the KoopaGit temp directory. Reason: diff temp files are removed at once instead of a day later. Files outside the temp directory are deleted only with the switch, as upstream.

### Tests

In `koopagit-core`:

- Two files with the same name in different directories (`src/a/mod.rs` and `src/b/mod.rs`, with different contents) at the same revision extract to different paths. Each file has its own content, and both end in `.rs`. Extracting the same path twice also gives two different paths.
- A path missing at a revision gives an empty file. A revision that does not exist gives `Error::Extract`, and no file is left in the session directory.
- A stage missing from a conflict gives an empty file from `extract_stage`.
- `save_blob` writes the blob to `dest`. On a bad revision, an existing `dest` keeps its old content and no `.koopagit-tmp` file is left.
- The purge on a test root, with "now" set two days ahead: an old loose file, an old `restore-123` directory with a file in it, and an old unused session directory are removed. A session directory with a shared lock held by the test is kept. With "now" set to the real time, recent entries are all kept.
- Clear on a test root removes unused entries of any age and keeps a session directory with a held lock. The count matches what Clear removes.

The existing test `extracts_blobs_and_history` in `tools.rs` keeps passing (the name still starts with `a-`).

## To-dos

None.

## Decisions

### Decision 1: How does each extracted blob get a unique path?

- **A session directory per process, and upstream's `<stem>-<rev>.<nnn><.ext>` name created with `create_new` inside it.** The counter separates same-named files. The directory separates processes and tells the cleaner who owns a file.
- **A hash of the full repository path and file path in the name.** It separates directories, but two processes extracting the same file would still write one path. It gives the cleaner no owner to check.
- **A new subdirectory per extraction.** It keeps the plain file name, at the cost of a directory per file and no owner to check.

**Recommended:** a session directory per process with upstream's counter name.
**Chosen:** a session directory per process with upstream's counter name.
**Why:** it matches TortoiseGit's naming, covers both collisions in the issue, and gives the purge and Clear a clear owner for every file.

### Decision 2: How does KoopaGit know that a running process still uses a temp file?

- **A shared lock on a `.lock` file in each session directory.** The owner and any KoopaGitMerge viewer that reads from it hold the lock. A cleaner takes it exclusively with `try_lock`. The operating system drops it when a process dies.
- **The process id in the directory name, checked against running processes.** Process ids are reused, and checking them needs code for each platform.
- **Age only, like upstream.** It cannot meet goal 5: Clear would still delete the files of a running dialog.

**Recommended:** a shared lock on `.lock`.
**Chosen:** a shared lock on `.lock`.
**Why:** `std::fs::File::lock_shared` and `try_lock` work the same on Windows, macOS and Linux (the workspace needs Rust 1.92, and they are stable since 1.89). A crashed process never blocks cleanup.

### Decision 3: How does extraction tell "path missing" from other `git show` failures?

- **After a failure, run `git ls-tree -z --full-tree <rev> -- <path>` (or `git ls-files -s` for a stage).** Empty output on success means the path is missing. Anything else is an error.
- **Read git's message ("does not exist in").** It costs no second process, but the text depends on the git version. The wrapper sets `LC_ALL=C`, but a message change in a later git would break it quietly.
- **Check with `git cat-file -e` before every extraction.** It adds a process to every extraction, which the issue asks to avoid.

**Recommended:** `ls-tree` or `ls-files` after a failure.
**Chosen:** `ls-tree` or `ls-files` after a failure.
**Why:** it costs nothing on success, and it does not depend on git's message text.

### Decision 4: When and what does the launcher purge?

- **At start, on a background thread: entries older than one day by modification time, skipping sessions in use.** This is upstream's threshold, and the command never waits.
- **After the command, like upstream.** A launcher that opens a long-lived dialog would purge only when the dialog closes. A launcher that crashes would never purge.
- **At start, all entries of ended processes regardless of age.** Files handed to an external diff tool by a launcher that has already exited would disappear while the tool still reads them.

**Recommended:** at start, on a background thread, older than one day, skipping sessions in use.
**Chosen:** at start, on a background thread, older than one day, skipping sessions in use.
**Why:** the issue asks for the purge at launcher start. The one-day age keeps external tools' files safe, as upstream does.

### Decision 5: Who deletes a viewer's temp inputs?

- **KoopaGitMerge deletes, on close, every input inside the KoopaGit temp root, without a switch.** `/deletebasetheirsmineonclose` keeps its upstream meaning for files outside the root.
- **The launcher passes `/deletebasetheirsmineonclose` for two-way diffs too.** The switch would then delete a working-tree file passed as `/mine`, so the launcher would need a new KoopaGit-only switch per side.

**Recommended:** KoopaGitMerge deletes its inputs inside the temp root on close.
**Chosen:** KoopaGitMerge deletes its inputs inside the temp root on close.
**Why:** only KoopaGit writes into its temp root, so the rule is safe. It needs no new command-line switch, and it never touches a working-tree file.

### Decision 6: How does "Save revision to" avoid holding the blob in memory?

- **Stream `git show` into `<dest>.koopagit-tmp`, then rename it over `dest`.** A failure leaves `dest` as it was.
- **Stream straight into `dest`.** A failure would leave `dest` truncated or half-written.

**Recommended:** stream into a sibling file, then rename.
**Chosen:** stream into a sibling file, then rename.
**Why:** it keeps today's guarantee that a failed save does not damage an existing file.
