# Git path lists: split long path lists into chunks by command-line length

Issue: #31

## Goal

Commit, Add, Revert, Resolve and the file list's index actions work for any number of selected
files. Today each builder puts every path into one `git` command line. On Windows that line is
limited to 32,767 characters, so a commit of a few hundred files can fail with "The filename or
extension is too long". On macOS and Linux the limit is larger (about 1 MiB and 2 MiB, shared
with the environment), so the failure starts at some tens of thousands of files. A commit fails
after earlier index steps already ran, which leaves the index half prepared.

After this item, every builder that appends a list of paths (or hashes, or refspecs) splits the
list into several command lines, each below a length budget. Each command line repeats the same
options and the `--` separator. This is what TortoiseGit's `CMassiveGitTask` /
`CMassiveGitTaskBase::ExecuteCommands` does: it adds items to one command until the next item
would pass its length limit, runs it, and starts the next command.

## Design

### The splitting helper

`crates/koopagit-core/src/git_cli.rs` gets one public function:

```rust
/// `prefix` followed by `items`, split into command lines that each stay within
/// the platform's argument budget. Every line starts with the whole `prefix`.
pub fn chunk_args(prefix: &[String], items: &[String]) -> Vec<Vec<String>>
```

- No items gives no command lines (an empty `Vec`). Callers that today skip an empty list keep
  doing so through this.
- Items keep their order. Each item lands in exactly one line, and the lines in order hold every
  item once.
- The prefix is the arguments after `git`, including the `--` separator where the command has
  one (`["add", "-f", "--"]`, `["push", "--", "origin"]`). Global options that a caller puts
  first (`-c core.quotepath=false`) are part of the prefix too.
- An item whose cost alone passes the budget gets a line of its own. The helper never drops or
  shortens an item. Git then reports the error, as it does today.
- A private `chunk_args_within(prefix, items, budget)` does the work, so tests can pass a small
  budget. `chunk_args` calls it with `ARGS_BUDGET`.

**Cost of one argument**: its UTF-8 length in bytes, plus 3 (a space and two quotes on
Windows), plus 1 for each `"` and `\` in it (the escape Windows quoting may add). The UTF-8
length is never smaller than the UTF-16 length that Windows counts, so one cost function is safe
on every platform. The cost of a line is the sum over the prefix and its items.

**Budget**, as constants in `git_cli.rs`:

- `WINDOWS_ARGS_BUDGET = 30_000`. This leaves 2,767 characters of the 32,767-character limit for
  the git executable's path and for what `compat_args` and `Git::command` add.
- `UNIX_ARGS_BUDGET = 128 * 1024`. macOS allows 1 MiB and Linux at least 2 MiB with a normal
  stack, both shared with the environment, so 128 KiB leaves a wide margin and keeps the number
  of processes low (20,000 paths of 60 bytes make about 10 command lines).
- `ARGS_BUDGET` is `WINDOWS_ARGS_BUDGET` under `cfg(windows)` and `UNIX_ARGS_BUDGET`
  otherwise. Both constants are always compiled, so tests on every platform can check both.

### Running several command lines outside a progress dialog

`Git` gets `run_all`:

```rust
/// Runs each command line in order and stops at the first failure.
pub fn run_all<I>(&self, commands: I) -> Result<()>
where I: IntoIterator<Item = Vec<String>>
```

Callers that today call `git.run(builder(...))` on one path-list command use `run_all` instead.
The progress dialog needs no change: `ProgressJob::commands` is already a list of command lines,
it runs them in order, echoes each one, and stops at the first failure.

### Builders that change

Each builder below returns `Vec<Vec<String>>` (one entry per chunk) where it returned one
`Vec<String>`, or splits each of its command lines where it already returned a list. The order of
the steps stays as it is: all chunks of one step run before the next step starts.

`crates/koopagit-core/src/commit.rs`:

- `task(prefix, paths)` returns `Vec<Vec<String>>` through `chunk_args`. `plan_index` flattens
  the chunks of every step into `IndexPlan::before` and `IndexPlan::after`. `IndexPlan` keeps its
  shape. The step order stays TortoiseGit's: add, update-index --force-remove, update-index, rm,
  rm --cached, reset; then after the commit, add and rm --cached.

`crates/koopagit-core/src/fileops.rs`:

- `with_paths` becomes a chunking helper returning `Vec<Vec<String>>`.
- `add(paths)` and `resolve(paths)` return `Vec<Vec<String>>`.
- `revert(entries)` keeps its return type and splits each of its four steps
  (`rm -f --cached`, `rm -f --ignore-unmatch`, `checkout -f --end-of-options HEAD`, `add -f`).
- `resolve_using(path, theirs)` takes one path and keeps one `checkout-index` line, followed by
  the lines of `add`.
- `remove(path, keep_local)` already runs once per path and does not change.

`crates/koopagit-core/src/listops.rs`:

- `with_paths` becomes a chunking helper returning `Vec<Vec<String>>`.
- `set_index_flag`, `add_executable`, `checkout_from` and `unstage_if_present` return
  `Vec<Vec<String>>`. `clear_index_flags` and `resolve_side` keep their return type and contain
  the chunks of each step in order.
- `add_as_symlink` and `lfs_lock` already run one command per path and do not change.

`crates/koopagit-core/src/misccmds.rs`:

- `add_executable_args(paths)` returns `Vec<Vec<String>>`.

### Callers that change

`crates/koopagit-dialogs/src`:

- `commit.rs`: no change beyond what compiles; it already extends `commands` with
  `plan.before` and `plan.after`.
- `fileops.rs`: the Add post action "Add as Executable (+x)" takes the chunks of
  `add_executable_args`. Add and Resolve pass the chunks of `fileops::add` and
  `fileops::resolve` as the job's commands. The silent Resolve (`/silent`) runs the chunks in
  order and stops at the first failure. It returns 1 when any chunk fails, as it returns 1 today
  when its one command fails. Merge temp files are removed as today.
- `extras.rs`: the Add after a drag copy passes the chunks of `fileops::add`.
- `filelist_actions.rs`: Resolve, Add, Add as Executable, Revert (both the `HEAD` and the
  amend path), Skip worktree, Assume unchanged and their Unflag pass the chunks. The direct
  `git.run(...)` calls on path-list builders (index flags, `unstage_if_present`,
  `checkout_from`) use `Git::run_all`. The first error is shown as today.

Hash and refspec lists, as the issue asks:

- `logactions.rs`, "Bisect skip": `bisect skip <hash>…` is split with `chunk_args`, prefix
  `["bisect", "skip"]`. Several `bisect skip` calls in a row mark the same commits as one call
  does.
- `refbrowse.rs`, deleting remote tags: `push -- <remote> :refs/tags/<t>…` is split with prefix
  `["push", "--", <remote>]`.
- `menus/refbrowse.rs`, deleting remote branches: each remote's
  `push -- <remote> :refs/heads/<b>…` is split the same way.

Not changed, and named in the pull request text as known limits:

- `logactions.rs` and `reflog.rs` "Cherry Pick…" pass the hashes to the launcher as one
  `/revs:<h1>,<h2>,…` argument. That is the launcher's command line, not git's, and it cannot be
  split. On Windows it fails at about 790 selected commits. A fix would pass the list in a file
  and needs its own item.
- Commands that open a dialog with the selected files (`spawn_launcher` with `with_paths`)
  put them in one `/path:` argument. The same limit applies; it is the launcher's command line
  and needs its own item.

### Old git

Splitting uses no new git option, so it works with every git KoopaGit supports, including the
2.34 that Ubuntu 22.04 ships. The `--pathspec-from-file` route, and the version check it would
need, is not built (Decision 1). `compat_args` keeps working per chunk, since each chunk is a
whole command line with the same command words.

### Tests

In `crates/koopagit-core/src/git_cli.rs`:

- `chunk_args_within` with a small budget: an empty item list gives no lines; items fitting the
  budget give one line; more items give several lines, each starting with the whole prefix, each
  within the budget, and their items joined in order equal the input; an item larger than the
  budget gets its own line.
- With `WINDOWS_ARGS_BUDGET`: 2,000 paths of 50 or more characters (more than 100,000
  characters in all) give several lines. Each line's Windows command line, quoted with an
  independent test function (`"` around each argument, `\"` for a quote, doubled backslashes
  before a quote) and with a 260-character executable path in front, stays below 32,767
  UTF-16 units.
- With `UNIX_ARGS_BUDGET`: every line's cost stays within 128 KiB.

In `crates/koopagit-core/src/commit.rs`, a test with the real `git`:

- A repository with one commit gets 2,500 new files, each with a name of about 100 bytes
  (about 250 KB in all). This is more than the budget on every platform, so it splits on
  Windows, macOS and Linux. The names include `a b.txt` (a space), `-dash.txt` (a leading
  dash) and `it's.txt` (a single quote). On every platform except Windows they also include
  `q"uote.txt`, which Windows does not allow in a file name.
- `plan_index` with every row checked gives more than one `add -f` line. Running `before`, then
  `commit`, then `after` with `Git::run` succeeds, and `git ls-files` lists every file.
- A second part modifies all files, runs `fileops::revert` on them through `Git::run_all`, and
  checks that every file has its committed content again.

The existing builder tests keep checking the exact command lines for small lists; their
expected values become a list with one line where the return type changed.

### Docs

No entry in `docs/divergences.md`. On Windows the splitting matches TortoiseGit. On macOS and
Linux, where TortoiseGit does not run, only the size of the chunks differs.

## Out of scope

- Passing paths through stdin (`--pathspec-from-file=- --pathspec-file-nul`,
  `update-index -z --stdin`, `hash-object --stdin-paths`) and a stdin-feeding `Git::command`
  variant (Decision 1).
- "Add as Symlink" running one `hash-object` per path. It does not hit the length limit; it is
  only slow for many files, and the Add dialog offers it for at most 50 files.
- The launcher's own command line (`/revs:`, `/path:`), as listed above.
- Paths that git reads as pathspec magic (a leading `:` or glob characters). This is how git
  treats them today, and chunking does not change it.
- Changes to `.github/workflows/`. None are needed.

## To-dos

None.

## Decisions

### Decision 1: Are paths sent through stdin or split into chunks?

- **Split into chunks by command-line length.** What TortoiseGit's `CMassiveGitTask` does. No
  new git option, no stdin plumbing, and the progress dialog already runs a list of command
  lines.
- **Send through stdin** (`--pathspec-from-file=-`, `update-index --stdin`), with chunks as the
  fallback for git before 2.25. One process per step, but it needs a stdin-feeding
  `Git::command`, a new shape for `ProgressJob` commands, a version check, and both paths
  tested.

**Recommended:** split into chunks by command-line length.
**Chosen:** split into chunks by command-line length.
**Why:** TortoiseGit is the spec, and it splits. Chunking needs no git version check, so the
fallback the issue asks for is the only path. The stdin route would add a second way to run
every command and change the progress dialog's command shape for a speed gain that only shows
with tens of thousands of files.

### Decision 2: Where does the splitting happen?

- **In each builder, through one helper.** The builder knows which arguments are the list and
  which are the fixed prefix.
- **In the progress dialog, for any long command.** It would have to guess where the list
  starts (`checkout -f HEAD -- …` and `push -- <remote> …` differ), and callers that call
  `Git::run` directly would not be covered.

**Recommended:** in each builder, through one helper.
**Chosen:** in each builder, through one helper.
**Why:** only the builder knows the prefix for sure, and one helper in `git_cli.rs` keeps the
budget and cost rules in one place.

### Decision 3: What budget is used on each platform?

- **30,000 on Windows, 128 KiB on macOS and Linux.**
- **30,000 everywhere.** Simpler, but 20,000 files would run about 40 processes per step.

**Recommended:** 30,000 on Windows, 128 KiB on macOS and Linux.
**Chosen:** 30,000 on Windows, 128 KiB on macOS and Linux.
**Why:** Windows needs the small budget. macOS and Linux allow at least 1 MiB, so 128 KiB keeps
a wide margin while running about a quarter as many processes. The constants sit behind
`cfg(windows)` in one place.

### Decision 4: What happens to hash and refspec lists?

- **Split the git command lines (Bisect skip, deleting remote tags and branches); leave the
  launcher's `/revs:` and `/path:` arguments and name them in the pull request.**
- **Also move the launcher arguments into a file.** That changes the launcher's interface and
  is its own item.

**Recommended:** split the git command lines and name the launcher limits in the pull request.
**Chosen:** split the git command lines and name the launcher limits in the pull request.
**Why:** the issue asks to chunk these where it fits and to leave a note otherwise. The git
command lines fit the same helper. The launcher arguments are not git command lines.
