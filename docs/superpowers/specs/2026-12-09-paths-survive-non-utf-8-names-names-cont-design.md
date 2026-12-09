# Paths: survive non-UTF-8 names, names containing * or newlines, and tracked symlinks

Issue: #40

## Goal

File names that are legal on Linux and macOS work from the file manager to git, or fail with a
clear message. Four faults are fixed:

1. A non-UTF-8 argument panics `koopagit-shell`, `koopagit-proc` and `koopagit-merge`
   (`std::env::args()`). One such file in a folder makes `koopagit-shell status` exit 101, and
   Nautilus then shows no emblem in the whole folder.
2. Paths read from git or gix are decoded with a lossy UTF-8 conversion and handed back to git.
   Committing or reverting `caf\xe9.txt` passes `caf\u{FFFD}.txt` to git instead.
3. Path lists are joined and split on `*` and newlines. A name with `*`, a newline or trailing
   spaces is cut into pieces.
4. `Repo::relative_path` canonicalizes the whole path, so a tracked symlink `current ->
   releases/v2` is replaced by its target. A selected path that cannot be mapped into the
   repository is dropped, so the dialog silently widens to the whole work tree.

A full byte-clean path type through every dialog is out of scope: `StatusEntry.path` and the
argument builders in `koopagit-core` are `String` in more than 300 places, and the Slint models
need strings. Instead, a path that is not valid UTF-8 is shown lossily and refused with a clear
error wherever it would be handed back to git (Decision 1). `docs/divergences.md` records the
gap.

Line numbers below are from commit 5595d0c.

## Part 1: arguments are read as `OsString`

1. `koopagit-shell` (`src/bin/koopagit-shell.rs:26`), `koopagit-proc` (`src/main.rs:98`) and
   `koopagit-merge` (`src/main.rs:12`) read `std::env::args_os()`.
   - `koopagit-shell`: the subcommand and the flags (`menu`, `--extended`, `--background`, `--`)
     are compared as `OsStr`. Paths stay `PathBuf` built from the `OsString`. `invoke` and
     `actions::invoke_with` take `&[OsString]`.
   - `koopagit-proc`: `cli::is_upstream_syntax` and `Invocation::parse` take `OsString`
     arguments. The clap form (`cli::parse`) uses clap's `OsString` input
     (`try_get_matches_from` with `OsString`) and reads positional paths with
     `value_parser!(PathBuf)`. A non-UTF-8 value of a non-path option is a usage error, not a
     panic.
   - `koopagit-merge`: passes `args_os()` to `Invocation::parse`.
2. `Invocation` (`crates/koopagit-core/src/launcher.rs`) stores values as `OsString`:
   - `params: BTreeMap<String, OsString>`. Keys stay ASCII and lowercased.
   - `with(key, value: impl Into<OsString>)`.
   - `get(key) -> Option<&str>` keeps its signature and returns the value when it is valid
     UTF-8.
   - New `get_os(key) -> Option<&OsStr>` and `get_path(key) -> Option<PathBuf>`.
   - `parse` takes `IntoIterator<Item = impl Into<OsString>>`. A key is read from the part
     before the first `:` and must be valid UTF-8. A value that is not valid UTF-8 is accepted
     only for a path key, and is an `InvalidCommandLine` error for any other key ("the value of
     /logmsg is not valid UTF-8"). So `get` never hides a value of a non-path key.
   - The path keys are exactly the keys whose value the code turns into a path. The build finds
     them by their readers (`PathBuf::from(inv.get(..))` and the like, for example `path`,
     `pathfile`, `base`, `mine`, `theirs`, `merged`, `diff`). Each such reader switches to
     `get_path`, and the list of path keys in `parse` is that same set, kept as one constant.
   - `to_args() -> Vec<OsString>`. The spawn sites in `koopagit-shell` (`actions.rs`) and in
     the dialogs that start the launcher or the merge viewer pass these to `Command::args`.
3. Every message that shows a path uses `Path::display()` or `to_string_lossy()`. Lossy
   conversion stays only for display.

## Part 2: lossy paths are never handed back to git

1. **One decoder for git output.** `git_cli.rs` (`Git::output`, lines 81-93) and
   `gitconfig.rs` (`output`, lines 100-109) decode stdout and stderr through one shared
   function. It uses `String::from_utf8` and falls back to a lossy conversion only when the
   bytes are not valid UTF-8, so valid output is not copied a second time. Parsing stays
   correct: a lossy conversion never removes NUL, tab or newline bytes.
2. **One check before git runs.** Every git process goes through `Git::command`, so the check
   lives there. `Git::command` returns `Result<Command>`. It refuses any argument that contains
   U+FFFD, the character a lossy conversion puts in place of bytes that are not UTF-8, with a
   new error `Error::UnrepresentablePath { arg }`. Its message reads: "KoopaGit cannot pass
   '<arg>' to git, because the file name is not valid UTF-8 (shown here with �). Use git on the
   command line for this file." `output` and `run` propagate it. The eight direct callers
   (`tools.rs:170`, `tools.rs:192`, `listops.rs:100`, `gitconfig.rs:101`, `sync.rs:728`,
   `repobrowser.rs:472`, `log.rs:246`, `progress.rs:330` in `koopagit-dialogs`) handle the
   `Result` the way each already handles a failed spawn.
3. **`Repo::relative_path` refuses names it cannot carry.** It returns `Result<String>`
   (Part 4 gives the rest of its rules). A path component that is not valid UTF-8 is
   `Error::NonUtf8Path(PathBuf)`, so a selected `caf\xe9.txt` fails before any git command is
   built. The message names the path with `display()`.
4. **Status and lists keep showing the file.** `status.rs:179-204` and the `-z` parsers in
   `history.rs`, `extras.rs`, `commit.rs` and `tools.rs` keep their lossy decoding, so a
   non-UTF-8 file still shows up in the Commit dialog, the Log's file list and the Repo Browser
   with `�` in its name. An action on it (commit, revert, add, diff, blame, show) fails with the
   message from step 2 instead of acting on `caf\u{FFFD}.txt`. An action that does not go
   through git (open, delete to trash, rename on disk) fails with the operating system's "not
   found" error, since no file has that name.
5. The check in step 2 also refuses a real file whose name contains U+FFFD and a message typed
   with U+FFFD that is passed as an argument. Both fail safe, with the same message. The
   divergence entry says so.

## Part 3: path lists that survive `*`, newlines and trailing spaces

### The launcher grammar

1. **Windows keeps TortoiseGit's form.** `with_paths` joins with `*`. `parse` keeps the first
   `/path:` and `paths()` splits it on `*`. `*` cannot appear in a Windows file name.
2. **Other platforms carry one path per argument.** On non-Windows targets (`cfg(not(windows))`):
   - `with_paths` stores the paths as a list. `to_args` renders one `/path:<p>` argument per
     path, in order.
   - `parse` collects every `/path:` argument into that list, in order, and never splits a
     value on `*`. Other repeated keys keep "first one wins".
   - `paths()` returns the list as `PathBuf`s.
   - `get("path")` returns the single path when there is exactly one, and `None` otherwise.
     Code that needs every path calls `paths()`.
3. The menu JSON that `koopagit-shell menu` prints carries `invoke` arguments as JSON strings.
   `json::string` in `crates/koopagit-shell/src/json.rs` gets an `OsStr` variant. On Unix it
   writes the bytes that are valid UTF-8 as today, and each byte that is not as the escape
   `\udcXX` (XX = the byte, 80 to FF). This is the PEP 383 "surrogateescape" form: Python's
   `json.loads` turns it into a lone surrogate, and `subprocess` turns that back into the same
   byte when it calls `koopagit-shell invoke`. macOS file names are always valid UTF-8 (APFS),
   so the Finder Sync extension never sees such an escape.

### The pathfile

1. **Writer.** `pathfile::use_pathfile` (`crates/koopagit-shell/src/pathfile.rs`) reads
   `Invocation::paths()` instead of splitting `/path:` on `*`. It still writes a pathfile when
   there are two or more paths.
   - On Windows it writes TortoiseGit's format, as today: UTF-16LE with BOM, one path per line.
   - On other platforms it writes each path's raw bytes followed by one NUL byte, with no BOM
     and no newline.
   - `write_pathfile` takes `&[PathBuf]`.
2. **Reader.** `Invocation::paths()` (`launcher.rs:130-145`) reads a pathfile by its first
   bytes:
   - It starts with `FF FE`: UTF-16LE lines, as today, with `trim_end` per line. This is
     TortoiseGit's format, and Windows allows no trailing space in a name.
   - Otherwise, when the file contains a NUL byte: NUL-terminated records, each one path, kept
     byte for byte. Empty records are skipped. No trimming. On Windows the records are decoded
     as UTF-8.
   - Otherwise: UTF-8 lines with an optional BOM and `trim_end`, as today.
   A record path always starts with `/`, so a NUL-separated file cannot start with `FF FE`.

### `koopagit-shell status` output

1. Each record is `<overlay-id>\t<path>\0`: the id, a tab, the path's raw bytes and one NUL byte.
   There is no newline. The id never contains a tab, so a reader splits each record at its
   first tab. The path is written as bytes (`OsStrExt::as_bytes` on Unix, lossy UTF-8 on
   Windows) through a locked, buffered `stdout`.
2. The binary's doc comment and `USAGE` text say so.
3. **Nautilus** (`integrations/nautilus/koopagit_nautilus.py`):
   - `_run` takes a `binary` flag. `status` runs without `text=True`. Its output is split on
     `b"\0"`, empty records are skipped, each record is split at the first `b"\t"`, and the path
     is decoded with `os.fsdecode`. The keys then equal the `os.listdir` names joined to the
     folder, which use the same surrogateescape decoding.
   - The path of a file URI is read with `urllib.parse.unquote_to_bytes` and `os.fsdecode`,
     not `unquote`, which replaces bytes that are not UTF-8.
   - `menu` keeps text mode. Its JSON is ASCII-safe because of the `\udcXX` escapes.
4. **Finder Sync** (`integrations/macos/FinderSync/FinderSync.swift:141-147`): the `status`
   output is split on the NUL character instead of `"\n"`, and empty records are skipped. Each
   record is split at the first tab, as today.

## Part 4: a tracked symlink is treated as itself

1. **`Repo::relative_path(path) -> Result<String>`** (`repo.rs:136-145`):
   - Make the path absolute: when the path has a final normal component, canonicalize its
     parent and append that component unchanged. When it has none (`/`, `..`) or the parent
     cannot be canonicalized, canonicalize the whole path, and fall back to the path as given
     when that fails too (as today).
   - Strip the work-tree prefix. When that fails, try the fully canonicalized path once more:
     when it equals the work tree, the result is `""`. This keeps a link that points at a
     repository root, for example `~/proj -> ~/src/proj`, working as it does today.
   - Otherwise the path is outside the tree: `Error::PathOutsideWorkTree(PathBuf)`, with the
     message "'<path>' is not inside the working tree '<workdir>'."
   - Each component must be valid UTF-8, or `Error::NonUtf8Path` (Part 2 step 3).
   - Components are joined with `/`, as today.
2. **One "is this a folder" rule.** A new function in `koopagit-core`,
   `koopagit_core::repo::is_tree_dir(path) -> bool`:
   - Not a symlink: `symlink_metadata(path)` says directory.
   - A symlink whose parent folder is inside a working tree: `false`. The link is an entry of
     that tree, which git stores as a blob.
   - A symlink whose parent folder is in no working tree: `path.is_dir()`, as today.
   It replaces `is_dir()` on a selected path in `Repo::discover` (`repo.rs:27`),
   `Repo::discover_including_bare` (`repo.rs:62`), `path_status_with` (`status.rs:267`,
   `status.rs:281`), `overlay_for_path` (`overlay.rs:145`), `selection.rs` (lines 14, 126, 131,
   137, 170) and `menu.rs` (lines 949, 1176). `Repo::is_bare_repo` keeps `is_dir()`, because it
   inspects a repository's own folders. So an overlay, Revert, Log or Diff on `current` acts on
   the link `current`, and discovery starts at the link's parent folder.
3. **A path that cannot be mapped is an error.** `DialogCtx::rel_paths`
   (`crates/koopagit-dialogs/src/lib.rs:87-92`) returns `Result<Vec<String>>` and stops at the
   first path `relative_path` refuses. Its twelve callers show the error in a message box with
   the dialog's usual title and do not open the dialog, the same way the launcher shows other
   start-up errors. The `filter_map(|p| ctx.repo.relative_path(p))` sites in
   `koopagit-dialogs/src/fileops.rs` (lines 331, 502) and `extras.rs` (line 618) do the same.
   The single-path sites that used `unwrap_or_default()` or `let Some(..) else` (`diffcmd.rs`,
   `subadd.rs`, `filediff.rs`, `fileops.rs`, `extras.rs`) show the error instead of using `""`,
   which means the whole work tree. In `selection.rs:52`, a path that cannot be mapped is
   treated as outside the repository, as `None` is today, because building a menu must not
   fail.
4. **Overlays for a non-UTF-8 name.** `path_status_with` (`status.rs:243`) must not turn
   `NonUtf8Path` into an error or into "no emblem for the whole folder". When `relative_path`
   returns `NonUtf8Path`, it queries the status of the nearest ancestor folder whose relative
   path is valid UTF-8, and picks the entries whose lossy path equals the lossy relative path of
   the selected file, or starts with it followed by `/`. The path never goes back to git or gix
   as a pathspec, so the lossy match is only a lookup. Two names that differ only in bytes that
   are not UTF-8 can then show each other's emblem. The divergence entry says so.
   `PathOutsideWorkTree` keeps today's result, `WcStatus::None`. `Repo::index_flags`
   (`repo.rs:110`) returns `(false, false)` for a path `relative_path` refuses.

## `docs/divergences.md`

In `## Shell integration`:

- The `/pathfile:` row says that on Linux and macOS the pathfile holds NUL-terminated raw bytes
  without a BOM, because a file name there may hold a newline, trailing spaces or bytes that are
  not UTF-8. The launcher still reads TortoiseGit's UTF-16LE format on every platform.
- A new row, "`/path:` lists": on Windows `*` joins paths as in TortoiseGit. On Linux and macOS
  each path is its own `/path:` argument and `*` is part of the name, because `*` is legal in a
  file name there.
- A new row, "Helper status output": `koopagit-shell status` prints NUL-terminated
  `<id>\t<path>` records, and the menu JSON writes bytes that are not UTF-8 as `\udcXX`. There
  is no TortoiseGit counterpart, since its extension runs inside Explorer.
- A new row, "File names that are not UTF-8": KoopaGit shows such a name with `�` and refuses to
  pass it to git, with a clear message, so commit, revert, diff and the other actions on that
  file must be done with git on the command line. The same check refuses a real name or a typed
  message that contains `�` itself. Two such names that differ only in their non-UTF-8 bytes can
  share an emblem. TortoiseGit has no such case on Windows, where names are UTF-16. The reason
  is that a byte-clean path type through every dialog is a larger change than this item.
- A new row, "Symlinks": a symlink inside a working tree is an entry of the tree, never followed,
  for overlays, menus and every dialog. A symlink outside any working tree is followed, so a link
  to a repository still opens it. (TortoiseGit follows Windows' own rules for links; this states
  KoopaGit's.)

## Tests

Tests that need a file name Windows cannot hold are `#[cfg(unix)]`. A test that creates a
non-UTF-8 file name skips itself, with a message, when the file system refuses it (macOS APFS
returns `EILSEQ`).

1. **Arguments, `koopagit-shell`.** An integration test in `crates/koopagit-shell/tests/` runs
   the built binary (`env!("CARGO_BIN_EXE_koopagit-shell")`) with `status` and three paths in
   one repository folder: `caf\xe9.txt` (untracked), `a.txt` (committed and changed) and
   `b.txt` (committed). It exits 0 and prints three NUL-terminated records. The `a.txt` record
   is `modified`, and the `caf\xe9.txt` record carries the exact bytes and the unversioned id.
2. **Arguments, launcher.** `Invocation::parse` accepts a non-UTF-8 `/path:` and returns it
   byte for byte from `paths()`. It refuses a non-UTF-8 `/logmsg:` with `InvalidCommandLine`.
   `cli::parse` with a non-UTF-8 positional path returns that path. `koopagit-merge` is covered
   by the `parse` test, since it only calls `parse`.
3. **No lossy path reaches git.** In a fixture repository with a committed `caf\xe9.txt` that
   was then changed: the status entry's path contains U+FFFD; `Git::run(["add", "--", <that
   path>])` returns `Error::UnrepresentablePath`; and `git status --porcelain -z` shows the file
   still unstaged. `Repo::relative_path` on that file returns `Error::NonUtf8Path`.
4. **Path lists.** On Unix, `Invocation::new("commit").with_paths(["/r/a*b", "/r/line\nbreak",
   "/r/trailing  "])` round-trips through `to_args` and `parse` to the same three paths. Through
   `use_pathfile` it writes a NUL-separated file with no BOM, and `paths()` returns the same
   three paths and deletes the file. The existing UTF-16LE test stays, and a new test reads a
   UTF-16LE pathfile with CRLF line ends. The existing test that splits
   `/path:"C:\repo\a.txt*C:\repo\b"` becomes `#[cfg(windows)]`, and a `#[cfg(not(windows))]`
   twin checks that the same argument gives one path.
5. **Menu JSON and invoke.** `json::string` of an `OsStr` with the bytes `caf\xe9.txt` gives
   `caf\udce9.txt`. `actions::invoke_with` with a `launch` argument list holding
   `/path:<dir>/caf\xe9.txt` passes those exact bytes to the launcher it spawns (a test
   launcher script that writes its arguments to a file). The Nautilus script has no test harness
   today; the build checks its change with `python3 -m py_compile`, and checks once in
   `python3` that `os.fsencode(json.loads('"caf\\udce9.txt"'))` equals `b"caf\\xe9.txt"`.
6. **Symlinks.** In a fixture with a committed `releases/v2/` and a committed symlink
   `current -> releases/v2`: `relative_path("current")` is `"current"`; `is_tree_dir` is false
   for it; `overlay_for_path` on it gives the link's own status (normal, and modified after the
   link is retargeted); `Repo::discover` from it finds the same repository. A symlink outside
   the work tree that points at the repository root maps to `""`.
7. **Unmappable selection.** `DialogCtx::rel_paths` with one path inside the tree and one in
   another folder returns `PathOutsideWorkTree` for the second, instead of a list with one
   entry.

## Out of scope

- A byte-clean path type for `StatusEntry`, the argument builders and the dialogs.
- Windows: file names there are UTF-16 and cannot hold `*`. Only the shared code changes, and
  Windows behaviour stays the same.
- Changes to `.github/workflows/`. None are needed.

## To-dos

None.

## Decisions

### Decision 1: How does a path that is not valid UTF-8 travel from git back to git?

- **Refuse it with a clear error.** Paths stay `String`. Lossy names are shown, and any git
  argument holding U+FFFD is refused before git runs.
- **A byte-clean path type everywhere.** `StatusEntry.path`, `old_path`, the `-z` parsers and
  every argument builder carry bytes, and the dialogs convert for display.
- **A reversible text encoding inside `String`.** For example git's quoted form, decoded back to
  bytes wherever a path is handed to git.

**Recommended:** refuse it with a clear error.
**Chosen:** refuse it with a clear error.
**Why:** the issue allows this when a byte-clean type is too invasive, and it is: `.path` alone
is used more than 300 times in `koopagit-core` and `koopagit-dialogs`. A reversible encoding
needs a decode at every sink, and a sink that forgets acts on the wrong name silently.

### Decision 2: Where does the U+FFFD check run?

- **In `Git::command`, on every argument.** One place, which every git process passes through.
- **Only after `--`.** Misses `rev:path` arguments and commands that take paths without `--`.
- **A flag on each status and list entry.** Precise, but every producer and every action must
  carry and check it.

**Recommended:** in `Git::command`, on every argument.
**Chosen:** in `Git::command`, on every argument.
**Why:** it cannot be bypassed by a new call site. Its only false positive, a real `�` in a name
or message, fails safe with a message that says why.

### Decision 3: How are several paths passed on Linux and macOS?

- **One `/path:` argument per path, and a NUL-separated pathfile for two or more paths.**
- **Keep `*` as the separator, with an escape for a literal `*`.**
- **Always use a pathfile, even for one path.**

**Recommended:** one `/path:` argument per path, and a NUL-separated pathfile for two or more.
**Chosen:** one `/path:` argument per path, and a NUL-separated pathfile for two or more.
**Why:** an argument can hold any byte but NUL, so nothing needs escaping. The menu JSON hop
between `koopagit-shell menu` and `invoke` needs the list before any pathfile exists. Windows
keeps TortoiseGit's `*` form, and a single path stays readable on the command line, as the
existing divergence entry promises.

### Decision 4: How does the launcher tell the two pathfile formats apart?

- **By the first bytes.** `FF FE` is UTF-16LE lines; a NUL byte means NUL records; otherwise
  UTF-8 lines.
- **A new switch, such as `/pathfilez`.**

**Recommended:** by the first bytes.
**Chosen:** by the first bytes.
**Why:** a NUL-separated file of absolute paths starts with `/`, never `FF FE`, and a text file
of paths never holds NUL. No new switch is needed, and TortoiseGit's own command line is
unchanged.

### Decision 5: What does `koopagit-shell status` print?

- **NUL-terminated `<id>\t<path>` records, always.**
- **Keep newline records, and add NUL records behind a `-z` flag.**

**Recommended:** NUL-terminated records, always.
**Chosen:** NUL-terminated records, always.
**Why:** the helper is read only by KoopaGit's own Nautilus and Finder scripts, which change in
the same commit. One format is less to test than two.

### Decision 6: How do non-UTF-8 paths survive the menu JSON?

- **Escape each byte that is not UTF-8 as `\udcXX`.** Python's `json` and `subprocess` turn it
  back into the same byte (PEP 383).
- **Base64 or hex for every path in the JSON.** Both scripts must decode it.

**Recommended:** escape each byte as `\udcXX`.
**Chosen:** escape each byte as `\udcXX`.
**Why:** the Nautilus script needs no decoding code, because Python already uses this form for
file names. Valid names are written exactly as today, and Finder never sees the escape.

### Decision 7: When is a symlink a folder?

- **Never, when its parent is inside a working tree. Followed otherwise.**
- **Never, anywhere.**
- **Always followed (today).**

**Recommended:** never inside a working tree, followed otherwise.
**Chosen:** never inside a working tree, followed otherwise.
**Why:** git stores a link in a tree as a blob, so Revert, Log and Diff must act on the link.
A link from outside any repository, such as `~/proj`, is how people reach a repository, and
"never" would break the menu on it.

### Decision 8: What happens to a selected path that cannot be mapped into the repository?

- **An error in a message box, and the dialog does not open.**
- **Drop it, as today.**

**Recommended:** an error in a message box.
**Chosen:** an error in a message box.
**Why:** dropping the only selected path leaves an empty list, which a dialog reads as the whole
work tree. The context menu is the exception: it treats the path as outside the repository,
because building a menu must not fail.
