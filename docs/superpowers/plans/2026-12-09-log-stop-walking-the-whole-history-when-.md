# Plan: Log stops walking the whole history when a limit applies

**Goal:** opening the Log with a commit limit or a "From" date costs work in proportion to what is
shown, and fast reloads always end with the list that matches the controls.

**Spec:** `docs/superpowers/specs/2026-12-09-log-stop-walking-the-whole-history-when--design.md`

## Drift

- The spec calls the dialog state `LogState`. In the tree it is `State` in
  `crates/koopagit-dialogs/src/log.rs`. The new `graph` and `labels` fields go on `State`.
- The spec says the loader moves the working-tree row insertion off the UI callback. Today the
  graph is computed over `visible` (which includes the working-tree row). The loader computes it
  over all entries after inserting that row, so the unfiltered graph is the same as today.
- `State` also gains `draw_graph`, set by `apply_filter`. The rows model needs it to know whether
  row `r` may use `graph[r]`, because a filtered list draws no graph but keeps the loaded graph.
- The rows model keeps the row height in a cell that `apply_filter` refreshes, so it reads the
  theme's row height at the same moment as before.
- The commit-graph's `committer_timestamp()` is unsigned. Commits with a negative committer time
  cannot be in a commit-graph, so the cast to `i64` is safe.

## Global constraints

- Order is exactly `topo_order(<walk newest-first by committer time>)`, cut at `limit`.
- Several tips start newest committer time first; ties by lowest id (Decision 4).
- A parent older than `since` is not an edge and is never discovered (Decision 3).
- Commits outside the commit-graph, or with no usable graph, have generation `u32::MAX`
  (Decision 2). An error opening the graph counts as no graph.
- With `first_parent`, only the first parent is an edge and only it is listed in `parents`.
- `Repo::log` keeps its signature. `topo_order` stays `pub` and unchanged.
- The cancel check runs once per expanded commit and once per built entry. The `rev-list` path
  polls about every 20 ms and kills and reaps git on cancel.
- A non-zero `rev-list` exit keeps today's `Error::GitFailed` text.
- Only the newest load clears `loading`. A `Cancelled` load sends nothing.
- Every caller that notifies the rows model drops its mutable state borrow first.
- Out of scope: the filter box, the `GraphRow` layout in `history.rs`, and "show all".

## File list

- `crates/koopagit-core/src/error.rs`: the new `Error::Cancelled` variant.
- `crates/koopagit-core/src/log.rs`: the incremental topological walk, `log_cancellable`, the
  cancellable `rev-list` run, and the core tests.
- `crates/koopagit-dialogs/src/log.rs`: the history `LatestWorker`, the loaded graph in `State`,
  the `LogRows` model, and the removal of `LoadToken` and its types.
- `crates/koopagit-dialogs/tests/log_reload_live.rs`: the fast-reload integration test.

## Tasks

### Task 1: the incremental history walk

Deliverable: the plain gix path of `Repo::log` emits commits in today's topological order
incrementally and stops at `limit`, reading messages only for the commits it returns.

Spec sections: Part 1 "When the plain path applies", "Tips", "The order to reproduce",
"Generation numbers", "Algorithm", "Building entries", "Removals"; Tests "Same order as today",
"The limit stops the walk", "Since".

Files: `crates/koopagit-core/src/log.rs`.

Interfaces: a `pub(crate)` function `topo_walk(repo, options, cancelled) -> Result<(Vec<WalkedCommit
ids and parents>, WalkStats)>` where `WalkStats` has an `expanded: usize` counter, used by the tests
and by `Repo::log`. `log_walk` and its unused path filter are removed. The plain path of `log`
calls the walk and then builds entries from one `ref_labels()` call. The cancel closure is
already threaded through as a parameter (always `|| false` in this task) so Task 2 only adds the
public entry point and the checks' error.

Tests: fixture histories with distinct `GIT_COMMITTER_DATE`s (linear, merge with side branch,
criss-cross, several branches and tags with `all_branches`, `first_parent`). Each compares the ids
for every `limit` from 1 to the full length against `topo_order` of a reference newest-first walk,
without a commit-graph, with one, and with commits added on top of the graph. A 300-commit linear
history expands at most 20 commits for `limit: 10` with a graph, and all 300 without. A `since`
date between two commits returns only the newer ones in order, and a clock-skewed newer commit
below an older one is not shown.

### Task 2: cancelling a history load

Deliverable: `Repo::log_cancellable` returns `Err(Error::Cancelled)` as soon as its closure turns
true, on both the plain walk and the `rev-list` path.

Spec sections: Part 1 "Cancellation"; Tests "Cancellation".

Files: `crates/koopagit-core/src/error.rs`, `crates/koopagit-core/src/log.rs`.

Interfaces: `Error::Cancelled` ("cancelled"). `Repo::log_cancellable(&self, options: &LogOptions,
cancelled: &dyn Fn() -> bool) -> Result<Vec<LogEntry>>`. `Repo::log` calls it with `&|| false`.
The `rev-list` path spawns `Git::command` with stdout piped, reads it on a helper thread, polls
`try_wait` and the closure about every 20 ms, and kills and reaps the child on cancel.

Tests: a closure that turns true after 5 calls makes `log_cancellable` fail with `Cancelled` on the
plain path and on a path-filtered (`rev-list`) log. A failing `rev-list` still gives `GitFailed`.

### Task 3: loading history on a latest-wins worker

Deliverable: history loads on one `LatestWorker` that cancels superseded walks, computes the graph
on the worker thread, and applies only the newest result.

Spec sections: Part 2 "reload"; Part 3 the `graph` field and `apply_filter` using the loaded graph;
Tests "Dialog".

Files: `crates/koopagit-dialogs/src/log.rs`, `crates/koopagit-dialogs/tests/log_reload_live.rs`.

Interfaces: a `HistoryReq { workdir, options, with_wc }` request and a `HistoryMsg` result
(`Loaded { entries, head, repo_state, graph }` or `Failed(String)`). `State` gains
`graph: Vec<GraphRow>`. `apply_filter` uses `st.graph` when the filter text is empty and no graph
otherwise. `reload` sets `loading` and submits. `LoadToken`, `LoadResult`, `LoadCallbacks` and
`LOAD_CALLBACKS` are removed.

Tests: `log_reload_live.rs` toggles "All Branches" on, off, on through `set_all_branches` and
`invoke_refresh`, waits for `loading` to be false, settles 150 ms and checks the row count matches
the all-branches history and `loading` stays false. Then F5 twice, and the same checks.

### Task 4: building log rows on demand

Deliverable: the rows list is a custom `slint::Model` that builds each `LogRow` only when Slint
asks for it.

Spec sections: Part 3 "rows" (`labels` field, `LogRows`, `show_selection` with `row_changed`,
`set_rows`).

Files: `crates/koopagit-dialogs/src/log.rs`.

Interfaces: `LogRows { state: Rc<RefCell<State>>, relative: bool, row_height: f32, notify:
ModelNotify }` implementing `Model<Data = LogRow>`, with `reset()` and `row_changed(r)` helpers.
`State` gains `labels: LabelFilter`. `apply_filter` stores `visible` and `labels`, drops its borrow,
then resets the model. `show_selection` calls `row_changed` for each changed row after dropping its
borrow. A unit test builds a `LogRows` over a small `State` and checks `row_data` fields and
`selected`.

## Spec coverage

- Part 1 plain path, tips, order, generations, algorithm, building entries, removals: Task 1.
- Part 1 cancellation: Task 2.
- Part 2 reload: Task 3.
- Part 3 loaded graph in `apply_filter`: Task 3. `LogRows`, labels, `row_changed`: Task 4.
- Core tests: Tasks 1 and 2. Dialog test: Task 3. Existing tests keep passing: every task.
- To-dos: none.
