# Task plan: paths survive non-UTF-8 names, `*` and newlines in names, and tracked symlinks

**Goal:** file names that are legal on Linux and macOS travel from the file manager to git
unchanged, or fail with a clear message.

**Spec:** `docs/superpowers/specs/2026-12-09-paths-survive-non-utf-8-names-names-cont-design.md`

## Drift

- Part 2 step 2 lists eight direct callers of `Git::command`. The tree has ten: `misc.rs:136`
  (`cat`) and `filediff.rs:1008` are also direct callers. All ten handle the new `Result`.
- Part 1 step 2 names the path keys by example. The readers in the tree give this set: `path`,
  `pathfile`, `path2`, `base`, `mine`, `theirs`, `merged`, `diff`, `patchfile`, `outfile`,
  `savepath`, `logmsgfile`, `droptarget`. That is the constant.
- The cli test `builds_the_same_invocation_as_upstream_syntax` compares two positional paths
  with `/path:a.txt*dir`. On non-Windows that upstream form is one path, so the test compares
  with two `/path:` arguments there and keeps the `*` form on Windows.
- The shell's `invoke`, the menu JSON escapes and the pathfile writer must change with
  `Invocation::to_args` to compile, so they moved from Task 4 into Task 1. Task 4 keeps the
  status output, the scripts and the helper's integration test.
- Part 2 step 2 refuses "any argument that contains U+FFFD". An argument that is not valid
  UTF-8 holds a real name's exact bytes, not a lossy one, so the check looks only at arguments
  that are valid UTF-8. Raw names from `Invocation` still reach git unchanged.
- `Error::PathOutsideWorkTree` carries the work tree as a second field, since its message
  names both paths.
- `commit::run` checks the selection once at its start. Its helpers then read the checked list.
- `Invocation` keeps the path list in its own field on every platform. On Windows the list holds
  at most one `*`-joined entry, so Windows behaviour is unchanged.

## Global constraints

- Command names and the `/path:` syntax stay TortoiseGitProc's. Windows keeps `*`-joined paths.
- Lossy conversion only for display (`Path::display()`, `to_string_lossy()`).
- Error text for git: "KoopaGit cannot pass '<arg>' to git, because the file name is not valid
  UTF-8 (shown here with �). Use git on the command line for this file."
- Error text for a path outside the tree: "'<path>' is not inside the working tree '<workdir>'."
- Error text for a non-UTF-8 non-path value: "the value of /<key> is not valid UTF-8".
- Pathfile on non-Windows: raw bytes plus one NUL per path, no BOM. On Windows: UTF-16LE + BOM.
- `koopagit-shell status` record: `<overlay-id>\t<path>\0`, no newline.
- Menu JSON writes a non-UTF-8 byte as `\udcXX` (80 to FF).
- Tests needing names Windows cannot hold are `#[cfg(unix)]`. A test that cannot create a
  non-UTF-8 name skips itself with a message (APFS `EILSEQ`).
- Every change passes `cargo fmt --check`, clippy with `-D warnings`, and `cargo test`.

## File list

- `crates/koopagit-core/src/launcher.rs`: `Invocation` with `OsString` values, path list, path
  keys, pathfile reader by first bytes.
- `crates/koopagit-core/src/error.rs`: `UnrepresentablePath`, `NonUtf8Path`, `PathOutsideWorkTree`.
- `crates/koopagit-core/src/git_cli.rs`: shared output decoder, U+FFFD check in `Git::command`.
- `crates/koopagit-core/src/gitconfig.rs`: uses the shared decoder and the fallible `command`.
- `crates/koopagit-core/src/repo.rs`: `relative_path` returns `Result`, keeps symlinks, `is_tree_dir`.
- `crates/koopagit-core/src/status.rs`: `is_tree_dir`, lookup for non-UTF-8 names.
- `crates/koopagit-core/src/{tools,listops}.rs`: fallible `command` callers.
- `crates/koopagit-proc/src/{main,cli}.rs`: `args_os`, `OsString` clap input, `PathBuf` paths.
- `crates/koopagit-merge/src/main.rs`: `args_os`.
- `crates/koopagit-dialogs/src/*.rs`: path readers use `get_path`; `rel_paths` returns `Result`;
  fallible `command` callers; spawn sites pass `OsString` arguments.
- `crates/koopagit-shell/src/bin/koopagit-shell.rs`: `args_os`, NUL status records.
- `crates/koopagit-shell/src/{actions,pathfile,json,overlay,selection,menu}.rs`: `OsString`
  invoke, NUL pathfile writer, `\udcXX` escapes, `is_tree_dir`.
- `crates/koopagit-shell/tests/status_cli.rs`: runs the built helper on three paths.
- `integrations/nautilus/koopagit_nautilus.py`, `integrations/macos/FinderSync/FinderSync.swift`:
  read NUL records.
- `docs/divergences.md`: the five rows from the spec.

## Tasks

### Task 1: the launcher command line

Deliverable: `Invocation` carries `OsString` values and a path list; `koopagit-proc`,
`koopagit-merge` and `koopagit-shell` read `args_os` without panicking; the shell's `invoke`
passes exact bytes, the menu JSON escapes them, and pathfiles are NUL records outside Windows.
Spec: Part 1 steps 1 to 3; Part 3 "The launcher grammar" 1 to 3; Part 3 "The pathfile";
Tests 2, 4 and 5; divergences rows `/path:` lists and `/pathfile:`.
Files: `launcher.rs`, `koopagit-proc/src/{main,cli}.rs`, `koopagit-merge/src/main.rs`, the
dialog readers of path keys and `with` sites, `koopagit-shell/src/{actions,pathfile,json,menu}.rs`,
`koopagit-shell/src/bin/koopagit-shell.rs` (arguments only), `docs/divergences.md`.
Interfaces: `Invocation::with(key, impl Into<OsString>)`, `get(key) -> Option<&str>`,
`get_os(key) -> Option<&OsStr>`, `get_path(key) -> Option<PathBuf>`,
`parse(impl IntoIterator<Item = impl Into<OsString>>) -> Result<Invocation>`,
`to_args() -> Vec<OsString>`, `paths() -> Result<Vec<PathBuf>>`, `PATH_KEYS: &[&str]`;
`cli::is_upstream_syntax(&[impl AsRef<OsStr>])`, `cli::parse` with `OsString` input;
`actions::invoke(&[OsString], ..)`, `invoke_with(&[OsString], ..)`,
`json::os_string(&OsStr) -> String`, `pathfile::write_pathfile(dir, &[PathBuf])`.

### Task 2: the git argument check

Deliverable: no argument holding U+FFFD reaches git, and git output is decoded in one place.
Spec: Part 2 steps 1, 2, 4 and 5; Test 3 (the `Git::run` part).
Files: `error.rs`, `git_cli.rs`, `gitconfig.rs`, `tools.rs`, `listops.rs`, and in
`koopagit-dialogs` `sync.rs`, `repobrowser.rs`, `log.rs`, `progress.rs`, `misc.rs`, `filediff.rs`.
Interfaces: `Git::command(args) -> Result<Command>`, `Error::UnrepresentablePath { arg }`,
`git_cli::decode(Vec<u8>) -> String`.

### Task 3: symlinks and unmappable paths

Deliverable: a tracked symlink is its own entry everywhere, and a path that cannot be mapped
into the tree is an error instead of the whole work tree.
Spec: Part 2 step 3; Part 4 steps 1 to 4; Tests 3 (`relative_path` part), 6 and 7; divergences
rows "File names that are not UTF-8" and "Symlinks".
Files: `error.rs`, `repo.rs`, `status.rs`, `koopagit-shell/src/{overlay,selection,menu}.rs`,
`koopagit-dialogs/src/{lib,fileops,extras,diffcmd,subadd,filediff,commit,misc,log,workingtree}.rs`,
`docs/divergences.md`.
Interfaces: `Repo::relative_path(path) -> Result<String>`, `repo::is_tree_dir(path) -> bool`,
`Error::NonUtf8Path(PathBuf)`, `Error::PathOutsideWorkTree(PathBuf)`,
`DialogCtx::rel_paths() -> Result<Vec<String>>`.

### Task 4: the shell helper and the file-manager scripts

Deliverable: `koopagit-shell status` prints NUL records with raw path bytes, and the Nautilus
and Finder scripts read them.
Spec: Part 3 `koopagit-shell status` output; Test 1; divergences row "Helper status output".
Files: `koopagit-shell/src/bin/koopagit-shell.rs`, `koopagit-shell/tests/status_cli.rs`,
`koopagit_nautilus.py`, `FinderSync.swift`, `docs/divergences.md`.
Interfaces: none for later tasks.

## Spec coverage

- Part 1: Task 1.
- Part 2: Task 2 (steps 1, 2, 4, 5), Task 3 (step 3).
- Part 3: Task 1 (grammar, menu JSON, pathfile), Task 4 (status output, scripts).
- Part 4: Task 3.
- `docs/divergences.md`: Tasks 1, 3 and 4, each row with the task that makes it true.
- Tests 1 to 7: as listed under each task.
