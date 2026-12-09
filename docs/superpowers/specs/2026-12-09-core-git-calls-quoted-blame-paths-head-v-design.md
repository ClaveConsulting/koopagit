# Core git calls: quoted blame paths, HEAD vs a file named HEAD, date-parse panic, swallowed errors, optional locks

Issue: #39

## Goal

Seven small robustness defects in how `koopagit-core` calls git and reads its output are fixed. Each fix has a regression test. Nothing a person sees in a dialog changes, except that these cases now work or report an error instead of failing silently:

- Blame works on a file with a non-ASCII name, or a name with `"` or `\`.
- Amend and the Revision Graph's "current branch" work when the work tree has a file or folder named `HEAD`.
- A strange timezone token or a subject with a control character cannot crash or garble the Log, Reflog and Browse References lists.
- A revision, ref or file name that starts with `-` is never read as a git option.
- A git failure is no longer reported as "not an ancestor" or as an empty list.
- Read-only git calls do not take optional locks, and the diff viewer reports a failed index refresh.
- Reading the changed files of a huge commit is no longer quadratic.

The line numbers in the issue are from commit 7b9fe6d. `koopagit-core` has not changed since, so they still hold.

## Design

### 1. Quoted paths in blame and clean output

Git quotes a path C-style (`"a\"b.txt"`, `"\303\274.txt"`) when it has special characters. With `core.quotepath=false` it still quotes names that contain `"`, `\` or control characters, but leaves non-ASCII bytes as they are.

- A new public helper `unquote_path(s: &str) -> String` in `crates/koopagit-core/src/git_cli.rs` undoes the quoting. When `s` starts and ends with `"` (and is at least 2 characters long), it removes the quotes and decodes `\a \b \t \n \v \f \r \" \\` and three-digit octal escapes `\ooo` into bytes. It turns the bytes into a `String` with `String::from_utf8_lossy`. Any other input is returned unchanged.
- `Repo::blame` (`blame.rs`) runs `git -c core.quotepath=false blame --porcelain …`. `parse_porcelain` stores `unquote_path(value)` for the `filename` key.
- `misccmds::parse_clean_dry_run` applies `unquote_path` to the path after `Would remove ` (before it strips a trailing `/`). The caller in `crates/koopagit-dialogs/src/fileops.rs` already passes `-c core.quotepath=false`.
- The Blame viewer's "Blame previous revision" and open-file actions (`crates/koopagit-dialogs/src/viewers.rs`) use `BlameCommit::filename`. They need no change: they now get the real path.

Tests:
- `unquote_path` unit tests: plain text, `"a\"b.txt"`, `"a\\b.txt"`, `"\303\274.txt"` (gives `ü.txt`), a lone `"`.
- `parse_porcelain` with `filename "a\"b.txt"` gives `a"b.txt`.
- `parse_clean_dry_run` with `Would remove "a\\b.txt"` gives `a\b.txt`.
- A live blame test commits `ü.txt` and checks that `filename` is `ü.txt`. (Names with `"` or `\` are tested only through the parsers, since Windows does not allow them as file names.)

### 2. A file or folder named `HEAD`

A literal `HEAD` with no `--` after it fails with `fatal: ambiguous argument 'HEAD': both revision and filename` when the work tree has an entry named `HEAD`.

- `Repo::head_message` (`commit.rs`) runs `git log -1 --format=%B HEAD --`.
- `revgraph::log_args` ends with `--` after the scope (`--all`, `--branches` or `HEAD`), for all three scopes.

Tests: a fixture repository with an untracked file named `HEAD` in the work tree. `head_message()` returns the last message. `revision_graph` with `RgScope::CurrentBranch` returns `Ok`. A `log_args` unit test checks that the last argument is `--`.

### 3. Date parsing and field separators

- `history::parse_raw_date` uses checked slicing (`z.get(1..3)`, `z.get(3..5)`). A token that is 5 bytes long but not ASCII gives offset 0 and never panics.
- A subject can contain the unit separator `\x1f`. Today it shifts the text after it into the date field. The subject moves to the last field of each record, and the parser splits with a limit, so the last field keeps any `\x1f`. This is how `revgraph::log_args` and its parser already handle `%s`.
  - `FOR_EACH_REF_FORMAT` becomes `%(refname)`, `%(objectname)`, `%(*objectname)`, `%(creatordate:raw)`, `%(authorname)%(taggername)`, `%(upstream:short)`, `%(contents:subject)`, joined by `%1f` and ended by `%1e`. `parse_for_each_ref` splits each record with `splitn(7, US)`.
  - `REFLOG_FORMAT` becomes `--format=%H%x1f%gD%x1f%cd%x1f%gs%x1e`. `parse_reflog` splits with `splitn(4, US)`.
  - A subject with the record separator `\x1e` still ends its record early. The rest of it then forms a junk record. The parsers skip a record whose first field is not a ref name starting with `refs/` (`parse_for_each_ref`) or not a hexadecimal object id (`parse_reflog`), so the junk record does not show as a ref or reflog entry.
- `RefInfo` and `ReflogEntry` keep their fields. Only the order of fields in git's output changes. Both constants are used only inside `history.rs`.

Tests: `parse_raw_date("1700000000 +0é0")` returns `(1700000000, 0)`. `parse_for_each_ref` and `parse_reflog` read a record whose subject contains `\x1f` with the right time, author and subject. A subject containing `\x1e` adds no extra entry.

### 4. Arguments that start with `-`

A revision or ref that a caller passes to a read-only command comes after `--end-of-options`. A path passed to `git lfs lock` or `git lfs unlock` comes after `--`.

| Place | Today | After |
| --- | --- | --- |
| `extras.rs` `changed_files` | `merge-base <r1> <r2>` | `merge-base --end-of-options <r1> <r2>` |
| `extras.rs` `rev_summary` | `log -1 --format=… <rev> --` | `log -1 --format=… --end-of-options <rev> --` |
| `extras.rs` `resolve_commit` | `rev-parse --verify --quiet <rev>^{commit}` | `rev-parse --verify --quiet --end-of-options <rev>^{commit}` |
| `extras.rs` `tree_entries` | `ls-tree -r -t -l -z --full-tree <rev>` | `ls-tree -r -t -l -z --full-tree --end-of-options <rev>` |
| `history.rs` `commit_changes`, `commit_numstat` | `diff-tree … --first-parent <commit>` | `diff-tree … --first-parent --end-of-options <commit>` |
| `fileops.rs` `rebase_commits` | `rev-list … <upstream>..<branch> --` | `rev-list … --end-of-options <upstream>..<branch> --` |
| `fileops.rs` `is_ancestor` | `merge-base --is-ancestor <a> <d>` | `merge-base --is-ancestor --end-of-options <a> <d>` |
| `remote.rs` `commits_between` | `log -z --format=… <range> --` | `log -z --format=… --end-of-options <range> --` |
| `listops.rs` `checkout_from` | `checkout <rev> -- <paths>` | `checkout --end-of-options <rev> -- <paths>` |
| `listops.rs` `lfs_lock` | `lfs lock <path>`, `lfs unlock <path>` | `lfs lock -- <path>`, `lfs unlock -- <path>` |
| `listops.rs` `blob_at` | `show <rev>:<path>` | `show --end-of-options <rev>:<path>` |
| `tools.rs` `short_id` | `rev-parse --short <rev>^{}` | `rev-parse --short --end-of-options <rev>^{}` |
| `tools.rs` `extract_blob` | `show <rev>:<path>` | `show --end-of-options <rev>:<path>` |
| `blame.rs` `previous_files` | `rev-list --parents -n 1 <commit>` | `rev-list --parents -n 1 --end-of-options <commit>` |
| `blame.rs` `blame` | `blame --porcelain … <rev> -- <path>` | `blame --porcelain … --end-of-options <rev> -- <path>` (only when a revision is given) |
| `commands.rs` `stash_apply` | `stash apply <ref>` | `stash apply --end-of-options <ref>` (only when a ref is given) |

`checkout` with `--end-of-options` is already in `OLD_GIT_SEPARATORS` (`git_cli.rs`). `compat_args` drops the separator on git older than 2.44, unless the next argument starts with `-`. The other commands accept `--end-of-options` in git 2.34, the oldest git the project supports (Ubuntu 22.04). The build checks each new command form with git 2.34, for example in a `ubuntu:22.04` container, when the machine has Docker. If git 2.34 rejects a form, the build adds the command to `OLD_GIT_SEPARATORS` with the first release that accepts it, as `checkout` and `reset` are listed, and adds a `compat_args` test for it.

Tests:
- Builder unit tests: `checkout_from`, `lfs_lock` (the existing assertion becomes `lfs lock -- x`) and `stash_apply`.
- Live tests that pass `--output=<temp dir>/x` as the revision to `commit_changes` and to `rev_summary`. Each returns an error or `None`, and the file `<temp dir>/x` does not exist. Without the fix, git reads it as the `--output` option and writes the file.

### 5. Failures are not turned into "empty"

- `Repo::is_ancestor` returns `Result<bool>`. Exit code 0 is `Ok(true)` and exit code 1 is `Ok(false)`. Any other exit code, or a failure to start git, is an error that carries git's stderr (`Error::GitFailed`).
- `Repo::config_set_local` with an empty value accepts exit code 0, and exit code 5 (the key is not set). Any other exit code is `Error::GitFailed`.
- `Repo::numstat` (`commit.rs`), `Repo::commit_numstat` (`history.rs`) and `Repo::commits_between` (`remote.rs`) return `Result<…>` and pass a git failure on.

Callers in `koopagit-dialogs` decide what an error means, in code that says so:

- `refbrowse.rs` `ask_delete`: an error shows the "not merged" warning, as `false` does today. Deleting is the risky side, so the warning stays.
- `rebase.rs` `condition` and `svn.rs`: an error counts as "not an ancestor", as today. The rebase dialog then offers a normal rebase, and SVN Rebase does not fast-forward.
- `workingtree.rs`, `log.rs`, `commit.rs` and `fileops.rs` callers of `numstat`: an error leaves the "Lines added" and "Lines removed" columns empty, as today. A repository with no commits yet has no `HEAD` to compare with, and that is a normal case.
- `push.rs` and `sync.rs` already handle the `Result` of `config_set_local`. They need no change.
- `commits_between` has no callers outside its tests.

Tests: `is_ancestor` with a missing ref is an error, and with two unrelated commits is `Ok(false)`. `config_set_local(key, "")` on a key that is not set is `Ok`. On a key with no section (`nosection`) it is an error. `numstat`, `commit_numstat` and `commits_between` with a missing revision are errors. The existing tests change to the new return types.

### 6. Optional locks and the viewer's index refresh

- `Git::command` (`git_cli.rs`) sets `GIT_OPTIONAL_LOCKS=0` beside the other environment variables. Every git call goes through it, so each long-lived window's read-only calls are covered, including windows added later.
- `Repo::changed_files` (`extras.rs`) runs `update-index -q --unmerged --refresh` and returns the error when it fails, for example when another process holds `index.lock`. `--unmerged` stops a conflicted index from failing the refresh. Without it, the Compare dialog would show an error during every merge conflict.

Tests: a unit test reads `Git::command(…).get_envs()` and finds `GIT_OPTIONAL_LOCKS` set to `0`. A live test creates `.git/index.lock` and checks that `changed_files` against the working tree returns an error. A live test with a merge conflict checks that `changed_files` against the working tree still succeeds.

### 7. `parse_name_status_z` on huge commits

`parse_name_status_z` (`history.rs`) keeps its de-duplication: the first record for a path wins, and the order stays the same. It records the paths it has seen in a `HashSet<String>` instead of scanning the list for each record.

Tests: a record list with a duplicate path keeps the first one. A list of 80,000 distinct records gives 80,000 entries. That test has no time limit, so it cannot be flaky.

## To-dos

None.

## Decisions

### Decision 1: Where does the C-style unquoting live?

- **One public helper in `git_cli.rs`.** Blame, clean and any later parser share it.
- **Inline in each parser.** Two copies of the same escape table.

**Recommended:** one helper in `git_cli.rs`.
**Chosen:** one helper in `git_cli.rs`.
**Why:** the two parsers need the same rules, and `git_cli.rs` already holds the helpers that deal with git's command line and output.

### Decision 2: How does a subject with `\x1f` stay out of the other fields?

- **Move the subject to the last field and split with a limit.** The same as `revgraph::log_args` does today.
- **Use NUL as the separator.** Git rejects NUL in commit messages but not always in tag messages, and `for-each-ref` has no `-z`.
- **Parse the fixed fields from both ends.** The author name is free text too, so the middle is still ambiguous.

**Recommended:** the subject last, split with a limit.
**Chosen:** the subject last, split with a limit.
**Why:** it is the pattern the code already uses, and it keeps the date and author fields correct whatever the subject holds.

### Decision 3: Which git calls get `GIT_OPTIONAL_LOCKS=0`?

- **Every call, set in `Git::command`.** One line. Mutating commands take the locks they need either way, since those locks are not optional.
- **Only read-only calls, through a separate constructor.** Each read-only call site must choose it, and a new one can forget.

**Recommended:** every call.
**Chosen:** every call.
**Why:** an optional lock is only git's opportunistic index refresh, which no KoopaGit operation relies on. Setting it in one place covers every window, including ones added later.

### Decision 4: What does the diff viewer do when the index refresh fails?

- **Return the error, and refresh with `--unmerged`.** The Compare dialog shows why the list cannot be trusted. A conflicted index does not fail.
- **Keep ignoring it.** The list may show files as changed that are not.

**Recommended:** return the error, with `--unmerged`.
**Chosen:** return the error, with `--unmerged`.
**Why:** the issue asks that the result is not ignored, and without `--unmerged` the refresh fails on every merge conflict.

### Decision 5: What do the dialogs do with the new errors?

- **Keep today's visible behaviour, written out at each caller.** The warning before deleting a branch still shows. Line-count columns stay empty when git fails.
- **Show an error box at each caller.** A repository with no commits would show an error in the Commit dialog for its line counts.

**Recommended:** keep today's visible behaviour, written out at each caller.
**Chosen:** keep today's visible behaviour, written out at each caller.
**Why:** the core no longer hides failures, so each dialog now decides on purpose. The safe choice for each one is what it does today.

### Decision 6: Keep or drop the de-duplication in `parse_name_status_z`?

- **Keep it, with a `HashSet`.** The same output as today, in linear time.
- **Drop it.** Simpler, but a path listed twice by git would show twice in the Log dialog.

**Recommended:** keep it, with a `HashSet`.
**Chosen:** keep it, with a `HashSet`.
**Why:** it fixes the cost without any change in what the Log dialog shows.

### Decision 7: How is git older than 2.44 handled for the new separators?

- **Check each form against git 2.34, and list any it rejects in `OLD_GIT_SEPARATORS`.** The existing mechanism, with its existing tests.
- **Add the separators without a check.** A Linux user with the distribution's git could see a command fail.

**Recommended:** check against git 2.34, and list rejects in `OLD_GIT_SEPARATORS`.
**Chosen:** check against git 2.34, and list rejects in `OLD_GIT_SEPARATORS`.
**Why:** the issue asks the build to follow the git-version handling in `compat_args`, and Ubuntu 22.04's git 2.34 is the oldest git the project supports.
