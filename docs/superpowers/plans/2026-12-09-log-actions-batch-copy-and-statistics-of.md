# Log actions: batch Copy and Statistics off the UI thread — task plan

**Goal**: Log actions cost work in proportion to the selection or the jump, with every result
unchanged except that Selection History no longer jumps to the wrong commit.

**Spec**: `docs/superpowers/specs/2026-12-09-log-actions-batch-copy-and-statistics-of-design.md`

## Drift

- `Git::output_with_input` decodes standard output to a `String`. The spec parses
  `git cat-file --batch` as raw bytes by each header's size. A sibling
  `Git::output_bytes_with_input` (raw standard output) is added in core, and `output_with_input`
  is built on it. The `cat-file` call uses the raw one; the other stdin calls keep
  `output_with_input`.
- `git diff-tree --stdin -m --first-parent` (git 2.43) prints a merge's header once per parent
  diff, as the single-commit call prints both diffs. A repeated header for the same commit
  appends to that commit's segment instead of starting a new one, so the result equals
  `Repo::commit_changes`.
- `show_combined_diff` is also called from `reflog.rs`. It moves off the UI thread there as well,
  because the function itself changes.

## Global constraints

- Every action's result is unchanged (clipboard text, jump target rows, menus, statistics values).
- `COPY_CHUNK = 1000`; `EXTRA_CHUNK` stays 1000; `SELECTION_HISTORY_MAX = 1000`.
- Status text: `Collecting statistics... <done> of <total> commits`; "Loading..." still wins.
- No new dependencies. Tests use a small LCG for pseudo-random sequences.
- `LateRefresh` itself and the Sync dialog's own cycles are unchanged.
- Verification: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
  `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/src/logtools.rs`: `jump` with per-jump id maps and id-based history.
- `crates/koopagit-dialogs/src/selection.rs`: `Selection` stored as runs, `changed_rows`, model test.
- `crates/koopagit-dialogs/src/log.rs`: history as ids, compact `picked`, `menu_input_for`,
  ref-menu cache, Statistics worker, `copy_generation`, weak refresh and `on_current`.
- `crates/koopagit-ui/ui/log.slint`: `ref-menu-opening` callback and `statistics-progress`.
- `crates/koopagit-dialogs/src/logactions.rs`: `CopyNeeds`, `fetch_copy_extra`, background copy,
  background combined diff, reference test.
- `crates/koopagit-dialogs/src/sync.rs`: `copy_generation` field.
- `crates/koopagit-core/src/git_cli.rs`: `output_bytes_with_input`.
- `crates/koopagit-dialogs/src/worker.rs`: `live_sinks()`.
- `crates/koopagit-dialogs/tests/log_release.rs`: release test.
- `docs/divergences.md`: Statistics progress in the status line.

## Tasks

### Task 1: the jump bar and Selection History

Deliverable: "(FF)", parent and Selection History jumps look rows up in maps built once per jump,
and Selection History stores capped commit ids resolved at jump time. Spec Part 3 and Part 5.
Files: `logtools.rs`, `log.rs`. Interfaces: `logtools::jump(entries: &[&LogEntry], current: usize,
kind: usize, up: bool, history: &[&str]) -> Option<usize>`; `State.history: VecDeque<String>`;
`SELECTION_HISTORY_MAX`. `on_jump` returns when the current row is not below `visible.len()`.
Tests: the 50,000-entry chain for Tag (FF) and Branch (FF), the shorter-reload history case, and
`jump_bar` with ids.

### Task 2: selection as runs

Deliverable: `Selection` keeps sorted disjoint non-adjacent runs with a cached length, with the
same public behaviour, plus `changed_rows`. Spec Part 6, "`Selection` as runs". Files:
`selection.rs`, `log.rs` (free `changed_rows` removed, the call uses the method). Interfaces:
`Selection::rows() -> impl DoubleEndedIterator<Item = usize>`,
`Selection::changed_rows(&self, other: &Selection) -> Vec<usize>`. Tests: existing tests, the
model test against a `BTreeSet` over 2,000 operations, `changed_rows` against the symmetric
difference, and one run after a Shift extension to row 99,999.

### Task 3: the selection request and right-click

Deliverable: `show_selection` sends at most four `Picked`, and `menu_input_for` builds no map over
every visible row. Spec Part 6, "The request to the selection worker" and "Right-click". Files:
`log.rs`. Interfaces: a private `compact_picked(sel: &Selection, entry: impl Fn(usize) ->
Option<&LogEntry>) -> Vec<Picked>`. Tests: compact `picked` against the full list through
`revision_pair` and `[p]` patterns; `menu_input_for` against a test-only copy of the map code.

### Task 4: the ref-label menu

Deliverable: the ref-label menu is built once per open through a `MenuCache`. Spec Part 4. Files:
`log.slint`, `log.rs`. Interfaces: Slint `callback ref-menu-opening()`; `ref_menu_cache:
Rc<MenuCache>`.

### Task 5: Statistics on a worker

Deliverable: Statistics collects paths on a `LatestWorker<StatsWork>` with progress in the status
line, borrowing the entries through the `Arc`. Spec Part 2 and Documentation. Files: `log.rs`,
`log.slint`, `docs/divergences.md`. Interfaces: `StatsWork { entries, visible, workdir }`,
`StatsMsg::{Progress { done, total }, Done(Statistics)}`, a private
`stats_work(req, emit, chunk)`; `load_extra` and `load_extra_in` removed. Slint
`in property <string> statistics-progress`. Tests: the Statistics worker test (Done equals
`statistics`, a Progress per chunk of 2, stale sends nothing).

### Task 6: batched Copy off the UI thread

Deliverable: Copy fetches notes, tag info and paths only for the formats that print them, with
batched `git` runs on a background job, newest copy wins; "Unified diff with" a merge runs in a
background job. Spec Part 1. Files: `logactions.rs`, `log.rs`, `sync.rs`, core `git_cli.rs`.
Interfaces: `CopyNeeds { notes, tags, paths }`, `CopyNeeds::of(action, reflog)`,
`CopyExtra { notes, tag_info, paths }`, `fetch_copy_extra(workdir, ids, tagged, needs)` with a
private chunked variant, `copy_commit(&self, e, extra: Option<&CopyExtra>)`,
`LogActions.copy_generation: Rc<Cell<u64>>`, `Git::output_bytes_with_input`. Tests: the real
repository reference test for every action and both `reflog` values, chunk size 2, and the
`CopyNeeds` table.

### Task 7: release with the dialog

Deliverable: dropping the Log drops its state and workers. Spec Part 7. Files: `log.rs`,
`worker.rs`, `tests/log_release.rs`. Interfaces: `worker::live_sinks() -> usize`; a local
`Rc<RefCell<Option<Weak<dyn Fn()>>>>` replaces the Log's `LateRefresh`; `on_current` holds a
`Weak` of `show_file`. Test: the release integration test, plus any further cycle it shows broken
with a `Weak`.

## Spec coverage

Part 1: task 6. Part 2: task 5. Part 3: task 1. Part 4: task 4. Part 5: task 1. Part 6: tasks 2
and 3. Part 7: task 7. Tests: in each task. Documentation: task 5. To-dos: none.
