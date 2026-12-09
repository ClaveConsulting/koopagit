# Plan: split long git path lists into chunks (#31)

## Goal

Every builder that appends a list of paths, hashes or refspecs to one `git` command line splits the list into several command lines, each within a length budget.

## Spec

`docs/superpowers/specs/2026-12-09-git-path-lists-pass-paths-via-stdin-chun-design.md`. The plan cites its sections ("Design", "Builders that change", "Callers that change", "Tests") and does not restate them.

## Drift

None found so far. The spec's list of builders and callers matches the tree. If a caller differs when it is reached, the spec's intent (chunks, same step order, first error shown) governs, and this section is updated.

## Global constraints

- Splitting only. No stdin route, no new git option, no version check (Decision 1).
- Budgets: `WINDOWS_ARGS_BUDGET = 30_000`, `UNIX_ARGS_BUDGET = 128 * 1024`; `ARGS_BUDGET` follows `cfg(windows)`. Both constants are always compiled.
- Argument cost: UTF-8 bytes + 3, plus 1 per `"` and `\`. A line's cost is the sum over prefix and items.
- An item above the budget gets its own line. Items are never dropped or changed. Order is kept.
- Every chunk repeats the whole prefix, including `--`. All chunks of one step run before the next step.
- No entry in `docs/divergences.md`.
- Cherry Pick `/revs:` and launcher `/path:` arguments stay as they are and are named in the PR text.
- Verify: `cargo fmt --all --check`, clippy with `-D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-core/src/git_cli.rs`: `chunk_args`, `chunk_args_within`, the budget constants, `Git::run_all`, and their tests.
- `crates/koopagit-core/src/commit.rs`: `task` and `plan_index` chunk every step; the large real-git test.
- `crates/koopagit-core/src/fileops.rs`: `with_paths`, `add`, `resolve`, `revert`, `resolve_using` chunk; tests updated.
- `crates/koopagit-core/src/listops.rs`: `with_paths`, `set_index_flag`, `add_executable`, `checkout_from`, `unstage_if_present`, `clear_index_flags`, `resolve_side` chunk; tests updated.
- `crates/koopagit-core/src/misccmds.rs`: `add_executable_args` chunks; test updated.
- `crates/koopagit-dialogs/src/fileops.rs`, `extras.rs`, `filelist_actions.rs`: pass chunks as job commands and use `Git::run_all` for direct calls.
- `crates/koopagit-dialogs/src/logactions.rs`, `refbrowse.rs`, `menus/refbrowse.rs`: split Bisect skip and remote tag/branch deletion with `chunk_args`.

## Tasks

### Task 1: the splitting helper and `run_all`

Deliverable: `chunk_args`, `chunk_args_within`, the budget constants and `Git::run_all` in `git_cli.rs`, with unit tests for small budgets, the Windows budget (with an independent Windows quoting function) and the Unix budget. Implements "The splitting helper" and "Running several command lines". Produces `chunk_args(prefix: &[String], items: &[String]) -> Vec<Vec<String>>` and `Git::run_all(commands) -> Result<()>`.

### Task 2: chunked builders in core and their callers

Deliverable: the builders in `commit.rs`, `fileops.rs`, `listops.rs` and `misccmds.rs` return chunks, and every caller in `koopagit-dialogs` compiles and passes chunks (job commands, `run_all`, silent Resolve). The real-git test with 2,500 files (commit, then revert) is added. Implements "Builders that change", "Callers that change" (file paths) and the commit/revert test. Kept in one task because a changed return type breaks every caller until all are updated. Produces builders returning `Vec<Vec<String>>` where they returned `Vec<String>`.

### Task 3: hash and refspec lists

Deliverable: Bisect skip, remote tag deletion and remote branch deletion split their lists with `chunk_args`. Implements "Hash and refspec lists". The PR text names the Cherry Pick and `/path:` launcher limits.

## Spec walk

Helper and `run_all`: task 1. Builders and callers: task 2. Hash and refspec lists: task 3. Old git: nothing to build (chunks need no version check). Tests: tasks 1 and 2. Docs: no change. Out of scope and To-dos: nothing to build.
