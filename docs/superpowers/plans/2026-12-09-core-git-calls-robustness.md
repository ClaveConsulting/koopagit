# Core git calls robustness: task plan

## Goal

Fix seven robustness defects in how `koopagit-core` calls git and reads its output, each with a regression test.

## Spec

`docs/superpowers/specs/2026-12-09-core-git-calls-quoted-blame-paths-head-v-design.md`. Sections are cited as "Design 1" to "Design 7".

## Drift

Design 4, `blame`: `git blame --end-of-options <rev> -- <path>` fails on every git release tried (2.34, 2.36, 2.40, 2.43, 2.45, 2.47, 2.49, 2.56), so it cannot go into `OLD_GIT_SEPARATORS` either. The build keeps `<rev> -- <path>` and makes `Repo::blame` return `Error::InvalidCommandLine` for a revision that starts with `-`. The intent (a revision is never read as an option) holds. The `stash apply`, `merge-base`, `log`, `rev-parse`, `ls-tree`, `diff-tree`, `rev-list`, `show` forms all pass on git 2.34.

Otherwise the tree matches the spec: `koopagit-core` has not changed since the issue's line numbers. One note: `pullfetch.rs` has its own inline `is_ancestor` closure that calls git directly. The spec does not list it, so it stays as it is.

## Global constraints

- Product name in user-visible text stays "KoopaGit"; identifiers stay lowercase `koopagit`.
- `koopagit-core` has no GUI or OS dependencies.
- `unquote_path` decodes `\a \b \t \n \v \f \r \" \\` and three-digit octal escapes, then uses `String::from_utf8_lossy`.
- `GIT_OPTIONAL_LOCKS=0` is set in `Git::command` for every call.
- `changed_files` refreshes with `update-index -q --unmerged --refresh` and returns the error.
- Dialog behaviour does not change visibly: errors map to today's `false` or empty result, written out at each caller (Design 5).
- New `--end-of-options` forms are checked with git 2.34. A rejected form is added to `OLD_GIT_SEPARATORS` with a `compat_args` test.
- Every change ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`.

## File list

- `crates/koopagit-core/src/git_cli.rs`: `unquote_path` helper, `GIT_OPTIONAL_LOCKS`, any `OLD_GIT_SEPARATORS` additions, their tests.
- `crates/koopagit-core/src/blame.rs`: `-c core.quotepath=false`, unquoted `filename`, `--end-of-options` for the revision and in `previous_files`.
- `crates/koopagit-core/src/misccmds.rs`: `parse_clean_dry_run` unquotes paths.
- `crates/koopagit-core/src/commit.rs`: `head_message` with `--`; `numstat` returns `Result`.
- `crates/koopagit-core/src/revgraph.rs`: `log_args` ends with `--`.
- `crates/koopagit-core/src/history.rs`: checked slicing in `parse_raw_date`, subject-last formats with `splitn`, junk-record skipping, `HashSet` de-dup, `--end-of-options` in `commit_changes`, `commit_numstat` returns `Result`.
- `crates/koopagit-core/src/extras.rs`: `--end-of-options` in four commands; `changed_files` refresh with the error returned.
- `crates/koopagit-core/src/fileops.rs`: `rebase_commits` and `is_ancestor` (now `Result<bool>`).
- `crates/koopagit-core/src/remote.rs`: `commits_between` returns `Result`; `config_set_local` accepts only exit codes 0 and 5.
- `crates/koopagit-core/src/listops.rs`: `checkout_from`, `lfs_lock`, `blob_at`.
- `crates/koopagit-core/src/tools.rs`: `short_id`, `extract_blob`.
- `crates/koopagit-core/src/commands.rs`: `stash_apply`.
- `crates/koopagit-core/src/rebase.rs`: test update for `is_ancestor`; `misccmds.rs` test update.
- `crates/koopagit-dialogs/src/{refbrowse,rebase,svn,workingtree,log,commit,fileops}.rs`: handle the new `Result` types, keeping today's visible behaviour.

## Tasks

### Task 1: Quoted paths in blame and clean

Blame and clean-dry-run return real paths for names git quotes. Implements Design 1. Files: `git_cli.rs`, `blame.rs`, `misccmds.rs`. Produces `git_cli::unquote_path(&str) -> String`, public. The unit tests, the `parse_porcelain` test, the `parse_clean_dry_run` test and the live `ü.txt` blame test come first.

### Task 2: A file or folder named HEAD

Amend and the Revision Graph's current-branch scope work with an entry named `HEAD`. Implements Design 2. Files: `commit.rs`, `revgraph.rs`. `head_message` and `log_args` end with `--`.

### Task 3: Date parsing, separators and name-status de-duplication

`parse_raw_date` never panics. Subjects with `\x1f` or `\x1e` cannot garble Reflog or Browse References. `parse_name_status_z` is linear. Implements Design 3 and Design 7. File: `history.rs`. The record formats change field order only; `RefInfo` and `ReflogEntry` keep their fields.

### Task 4: Arguments that start with a dash

Revisions, refs and LFS paths cannot be read as options. Implements Design 4. Files: `extras.rs`, `history.rs`, `fileops.rs`, `remote.rs`, `listops.rs`, `tools.rs`, `blame.rs`, `commands.rs`, `git_cli.rs`. Builder unit tests for `checkout_from`, `lfs_lock` and `stash_apply`; live `--output=<tmp>/x` tests for `commit_changes` and `rev_summary`. After the changes, run each new form in an `ubuntu:22.04` container (git 2.34) through Docker; add rejected forms to `OLD_GIT_SEPARATORS` with a `compat_args` test.

### Task 5: Failures are not turned into empty

`is_ancestor`, `numstat`, `commit_numstat` and `commits_between` return `Result`; `config_set_local` ignores only exit code 5. Implements Design 5. Files: the core files above and the dialog callers. Produces `Repo::is_ancestor -> Result<bool>`, `Repo::numstat`, `Repo::commit_numstat`, `Repo::commits_between` returning `Result`. Each dialog caller states in a comment what the error means.

### Task 6: Optional locks and the viewer's index refresh

Read-only calls take no optional locks, and a failed refresh in the Compare dialog is shown. Implements Design 6. Files: `git_cli.rs`, `extras.rs`. Tests: `get_envs` unit test, a live `index.lock` test, a live merge-conflict test.

## Spec walk

Design 1 is Task 1; Design 2 is Task 2; Design 3 and Design 7 are Task 3; Design 4 is Task 4; Design 5 is Task 5; Design 6 is Task 6. The spec's To-dos section is "None", so the outcome sends none. Decisions 1 to 7 are settled and are followed as written.
