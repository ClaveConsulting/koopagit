# Log: stop walking the whole history when a limit applies; drop stale and cancel superseded reloads

Issue: #29

## Goal

Opening the Log on a repository with 1M+ commits and a commit limit or a "From" date costs time
and memory in proportion to what the Log shows, not to the whole history. Fast reloads (F5 twice,
toggling "All Branches") always end with the list that matches the controls.

Three parts, in one branch:

1. **Core walk** (`crates/koopagit-core/src/log.rs`): the plain gix path of `Repo::log` emits
   commits in today's `--topo-order` order incrementally, and stops at the limit. It reads
   message, signatures and refs only for the commits it returns.
2. **Reload** (`crates/koopagit-dialogs/src/log.rs`): history loads on one `LatestWorker`. A
   superseded load stops early and its result never reaches the UI. Only the newest load clears
   `loading`.
3. **Rows**: the graph is computed on the loader thread, and `LogRow` values are built on demand
   by a custom `slint::Model`. Nothing per commit is allocated on the UI thread up front.

Out of scope: the filter box (debounce, regex; a separate item that depends on this one), the
`GraphRow` memory layout in `history.rs`, and "show all" (no limit), which still walks
everything because it shows everything.

## Part 1: the core walk

### When the plain path applies

Unchanged: no paths, no "No merges", no range, no `revs`, no `until`. Everything else keeps
going through `git rev-list --topo-order` (which already stops at `-n` and `--max-age`).

### Tips

The same tips as today: every ref that peels to a commit when `all_branches`, plus HEAD, deduped.
With `since`, a tip whose committer time is older than `since` is dropped. No tips gives an empty
list, as today.

### The order to reproduce

Today the plain path walks all reachable commits newest-first by commit time, then calls
`topo_order`: indegree = number of children in the set; a stack starts with every childless
commit (newest on top); pop a commit, emit it, decrement each parent in list order, push a parent
when its indegree reaches 0. The new walk emits exactly this sequence, cut at `limit`.

### Generation numbers

Each commit gets a generation:

- From the commit-graph (`gix::Repository::commit_graph_if_enabled`, `Commit::generation()`,
  parents and `committer_timestamp()` from the graph too) when the commit is in it.
- `u32::MAX` ("infinite") when there is no usable graph, or the commit is newer than the graph.
  An error opening the graph counts as no graph. Parents and committer time then come from
  decoding the commit object, without building a message string.

A child always has a higher generation than its parents, and infinite counts as higher than any
finite one.

### Algorithm

Two queues, both on lightweight per-commit state (id, parents, generation, committer time,
indegree, discovered, emitted). No `LogEntry` is built during the walk.

- **Explore**: a max-heap by generation, seeded with the tips. Expanding a commit records its
  parent edges: each parent's indegree goes up by one, and the parent is marked discovered and
  queued for exploring if new. With `first_parent`, only the first parent is an edge and only the
  first parent is listed in `LogEntry::parents`, as today's gix walk does. With `since`, a parent
  whose committer time is older than `since` is not an edge and is never discovered (Decision 3).
- **Finalising a commit's indegree**: before the walk relies on commit `p`'s indegree, it expands
  the explore heap while its top has generation `> gen(p)` or is infinite. After that, every child
  of `p` has been expanded, because an unexplored commit is always an ancestor of something in
  the heap.
- **Emit stack**: starts with all tips, sorted by committer time with the newest on top. Ties are
  broken by id, lowest on top (Decision 4). Loop:
  1. Pop a commit `c`. Skip it if it was already emitted.
  2. If `c` came from the initial tip list, finalise its indegree. Skip it when the indegree is
     above 0: a child will push it later, as in the full algorithm.
  3. Emit `c`. Stop when `limit` commits are emitted.
  4. For each parent `p` that is an edge, in list order: finalise `p`'s indegree, decrement it,
     and push `p` when it reaches 0.

  The walk ends when the stack is empty or the limit is reached.

With a commit-graph, the walk explores the commits near the shown ones only. Without one, every
commit is infinite, so exploring covers the whole reachable history once. This is still far
cheaper than today, because it reads no messages and builds no entries. It is also what
`git log --topo-order -n` costs without a commit-graph (Decision 2).

### Building entries

After the walk, for each emitted id in order: decode the commit and build the `LogEntry`
(signatures, subject, message, `refs` from one `ref_labels()` call), as `log_walk` does today.

### Cancellation

- New `Error::Cancelled` variant ("cancelled").
- New `Repo::log_cancellable(&self, options: &LogOptions, cancelled: &dyn Fn() -> bool) ->
  Result<Vec<LogEntry>>`. `Repo::log` calls it with `&|| false`, so `sync.rs` and other callers
  do not change.
- The plain walk checks `cancelled()` once per expanded commit and once per built entry, and
  returns `Err(Error::Cancelled)` as soon as it is true.
- The `rev-list` path spawns git with `Git::command` and stdout piped, reads stdout on a helper
  thread, and polls `try_wait` and `cancelled()` about every 20 ms. On cancel it kills the child,
  reaps it and returns `Cancelled`. A non-zero exit keeps today's `Error::GitFailed` text. Its
  entry-building loop also checks `cancelled()` once per id.

### Removals

- The unused `path_filter` block in `log_walk` goes. The plain path never has paths, and path
  logs already use `rev-list`.
- `log_walk` is replaced by the new walk.
- `topo_order` stays `pub` and unchanged. It is the reference the tests compare against, and
  `history.rs` tests use it.

## Part 2: reload

- A second `LatestWorker` (next to the existing selection worker) loads history. Its request
  carries `workdir`, `LogOptions` and `with_wc`.
- Its work closure, on the worker thread: `Repo::discover_including_bare`, `head_id`, `state`,
  `user_identity`, `log_cancellable(&options, &|| emit.is_stale())`. Then it inserts the
  working-tree row (moved here from the UI callback), computes `history::graph` over all entries,
  and sends the result. A `Cancelled` result sends nothing. Any other error is sent and shown as
  today (`notice_error`, `notice_text`).
- Its apply closure, on the UI thread, runs only for the newest request (the worker drops stale
  messages twice: on send and on arrival). It does what the `LoadToken` callback does today:
  `set_loading(false)`, store entries, head, repo state and the loaded graph, `apply_filter()`,
  restore the highlighted or HEAD row, `show_selection()`.
- `reload` computes the options as today, calls `set_loading(true)` and `submit`s. It no longer
  spawns a thread.
- `LoadToken`, `LoadResult`, `LoadCallbacks` and `LOAD_CALLBACKS` are removed.

With one worker thread, a superseded walk stops at its next cancel check. The worker then takes
only the newest queued request. No two walks hold their own copy of the history at the same time.

## Part 3: rows

- `LogState` gains `graph: Vec<GraphRow>` (from the loader) and `labels: LabelFilter`
  (set by `apply_filter` from the label checkboxes).
- `apply_filter` keeps its filter logic. When the filter text is empty, every entry is visible,
  and it uses the loaded graph as it is. When the text is not empty, the graph is empty, as today.
  `graph_width` is computed from whichever graph is used. It stores `visible`, then resets the
  rows model instead of `set_vec`.
- New `LogRows` model (`impl slint::Model<Data = LogRow>`), holding the shared dialog state, the
  `relative` flag and the row height, plus a `ModelNotify`.
  - `row_count()` is `visible.len()`.
  - `row_data(r)` builds the row exactly as `apply_filter` builds it today: graph paths from
    `graph[r]` (empty when there is no graph row), chips filtered by `labels`, subject, author,
    formatted date, short hash, `is_head`, the working-tree flags, and `selected` from `sel`.
  - It reads the state with `borrow()`. Every caller that notifies the model (reset after a
    filter, `row_changed` for selection changes) drops its mutable borrow first.
- `show_selection` calls `row_changed(r)` for each row in `changed_rows` instead of
  `row_data`/`set_row_data`.
- `dlg.set_rows` gets `ModelRc::new(LogRows)`. Code that read `rows_model` for row content
  reads `LogState` instead.

Slint asks for the rows on screen only, so building a row costs the same as today's per-row
work, but only for about one screen of rows at a time.

## Tests

Core (`crates/koopagit-core/src/log.rs`):

- **Same order as today.** Fixture histories built with distinct `GIT_COMMITTER_DATE`s: a
  linear run, a merge with a side branch, criss-cross merges, several branches and tags with
  `all_branches`, and `first_parent`. For each, compare `log` with `limit` from 1 to the full
  length against `topo_order(<full date-ordered walk>)` truncated to that limit. Run once without
  a commit-graph and once after `git commit-graph write --reachable`. Run once more after adding
  commits on top of the graph, so some commits are in it and some are not.
- **The limit stops the walk.** A test-only counter of expanded commits (a `pub(crate)` walk
  function that returns its statistics). With 300 linear commits and a commit-graph, `limit: 10`
  expands at most 20 commits. Without a commit-graph it expands all 300.
- **Since.** With a date between two commits, only the newer commits come back, in the same order.
  A commit older than `since` stops the walk below it.
- **Cancellation.** `log_cancellable` with a closure that turns true after 5 calls returns
  `Err(Error::Cancelled)`, on the plain path and on the `rev-list` path (with a path filter).
- The existing `walks_history_with_refs_and_filters` test and the `history.rs` tests keep
  passing.

Dialog:

- New integration test binary `crates/koopagit-dialogs/tests/log_reload_live.rs`, one test, in
  the pattern of `log_live.rs`. It uses a repository with a side branch, so "All Branches" shows
  more rows than HEAD. It toggles "All Branches" on, off, on in quick succession, through the same
  path the checkbox uses, and waits until `loading` is false. After `settle_for(150)`, the row
  count still matches the all-branches history and `loading` is still false. Then it presses F5
  twice and checks the same.
- The existing `log_live.rs` keeps passing (it reads rows through `get_rows().row_data`, which
  the new model serves).

## To-dos

None.

## Decisions

### Decision 1: How does the plain path stop early and keep today's order?

- **An incremental topological walk on commit-graph generation numbers.** The algorithm git uses
  for `--topo-order` with a commit-graph. It gives the same order as today's `topo_order`, and
  reads only the commits near the shown ones.
- **Ask `git rev-list --topo-order -n` for the ids, as the other path does.** Less code, but the
  plain gix path exists to avoid a process. Git's incremental walk also orders the initial tips by
  ref order, not by date, so `all_branches` could change order.
- **Walk by commit time and stop once older than the last shown commit.** Cheap, but clock skew
  can put a parent before its child, so the order is not guaranteed.

**Recommended:** the incremental walk on generation numbers.
**Chosen:** the incremental walk on generation numbers.
**Why:** it is the only option that keeps today's order exactly and still stops early.

### Decision 2: What happens to commits the commit-graph does not cover?

- **Treat them as infinite generation.** They are explored first. With no graph at all, this
  explores everything, but reads only ids, parents and times.
- **Use commit time as a stand-in generation.** It stops early without a graph, but clock skew
  breaks the order.

**Recommended:** infinite generation.
**Chosen:** infinite generation.
**Why:** it keeps the order exact, `git log --topo-order` behaves the same way, and git writes the
commit-graph during `gc` by default, so large repositories usually have one.

### Decision 3: How does a "since" date limit the plain walk?

- **Stop at commits older than the date (`--max-age`).** The walk does not go through an older
  commit, so a newer commit reachable only through it is not shown. This is what the `rev-list`
  path and TortoiseGit already do.
- **Keep today's filter after the full walk.** It also shows such clock-skewed commits, but it
  must walk the whole history to find them.

**Recommended:** stop at older commits.
**Chosen:** stop at older commits.
**Why:** it makes the date limit cheap, and matches TortoiseGit and the other path. Without clock
skew, both give the same commits in the same order.

### Decision 4: In what order do several tips start?

- **Newest committer time first, ties by lowest id.** This is today's order in the normal walk,
  with a defined tie-break.
- **Keep the order of gix's walk.** Ties depend on gix's queue internals. With `first_parent`,
  gix ignores the date sort and starts tips in id order.

**Recommended:** newest first, ties by lowest id.
**Chosen:** newest first, ties by lowest id.
**Why:** it is defined without the full walk. It changes today's order only for tips with the
same committer time, and for several tips with "Show only first parent", where it now follows
dates as git does.

### Decision 5: How do reloads drop stale results and stop superseded walks?

- **Load on a `LatestWorker`, and pass its staleness check into the walk.** It reuses the
  generation-checked worker the file and diff pane already use. One thread, newest request wins.
- **Keep one thread per reload and add a generation counter to `LoadToken`.** It drops stale
  results, but superseded walks keep running at the same time, each with its own history.

**Recommended:** a `LatestWorker` with a cancel check.
**Chosen:** a `LatestWorker` with a cancel check.
**Why:** it settles both halves of the issue (stale results and running walks) with code that
already exists and is tested.

### Decision 6: How does the core take a cancel signal?

- **A new `Repo::log_cancellable(options, &dyn Fn() -> bool)` and `Error::Cancelled`.** `log`
  stays as it is for other callers.
- **A cancel field on `LogOptions`.** `LogOptions` is `Clone`, `Default` and `Debug` data. A
  closure field breaks all three.

**Recommended:** `log_cancellable`.
**Chosen:** `log_cancellable`.
**Why:** the core stays free of the dialogs' worker type, and no caller has to change.

### Decision 7: How are the visible rows produced?

- **A custom `slint::Model` that builds each `LogRow` when Slint asks for it, with the graph
  computed on the loader thread.** No per-commit Slint models up front, and the lane walk is off
  the UI thread.
- **Build all `LogRow`s on the loader thread.** `ModelRc` and `SharedString` are not `Send`, so
  this needs a second, plain row type that is converted on the UI thread anyway.

**Recommended:** the custom model, with the graph from the loader.
**Chosen:** the custom model, with the graph from the loader.
**Why:** it removes the up-front cost the issue names and adds no second row type.

### Decision 8: What happens to the unused path filter in `log_walk`?

- **Remove it.** The plain path never has paths, and path logs go through `rev-list`.
- **Use it.** It would duplicate what `rev-list` already does better.

**Recommended:** remove it.
**Chosen:** remove it.
**Why:** it never runs.
