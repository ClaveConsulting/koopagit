# Revision Graph: load off the UI thread, stop rebuilding every node on each click, cull to the viewport

Issue: #41

## Goal

The Revision Graph (`/command:revisiongraph`) stays usable in a repository with tens of thousands
of tags and branches. Today it has four costs, all in
`crates/koopagit-dialogs/src/revgraph.rs`, `crates/koopagit-ui/ui/revgraph.slint` and
`crates/koopagit-core/src/revgraph.rs`:

1. `State::load` runs `git log --simplify-by-decoration --all` on the UI thread. It runs before the
   window shows, and again on F5, on each View toggle and after a Delete or Switch.
2. `refresh` runs `graph_model` on every click. That reruns the layout, rebuilds the edges path
   string and installs a new `VecModel`, so Slint destroys and recreates every node element.
3. The view instantiates one node element (a `Rectangle`, a `DynMenuArea` with its repeaters, a
   `TouchArea` and two `Text`s) for every node of the graph.
4. `revgraph::layout` calls `history::graph`, which computes and stores the graph lines of every
   row, although the layout only uses each row's lane and width. `handle` clones the whole node
   list for every menu action.

After this item, the graph loads on a worker thread with a loading state, a click updates only the
rows whose selection changed, only the nodes near the viewport exist as elements, the layout
computes only lanes, and menu actions clone only what they use. What the graph shows and how its
menus, clicks, zoom and keys behave stay the same.

## Design

### 1. Loading on a worker thread

- The dialog uses `crate::worker::LatestWorker` (as the Log and the file diff do). Its request is
  the `RgOptions` to load with. `init` runs `Repo::discover(&workdir)` on the worker thread and
  keeps the result (`Option<Repo>`).
- `work` runs `repo.revision_graph(&options)` and then builds the whole view data on the worker
  thread: the layout, one `GraphNode` per node (position, title, labels, subject, kind, `selected`
  false, `index`), the edges path string, and the graph's width and height. It sends one message
  with the `Vec<RgNode>` and this view data. A failed discover or a failed `git log` gives an empty
  graph, as `unwrap_or_default()` does today.
- Every load goes through one function, `start_load`, on the UI thread. It is called when the
  dialog opens, on F5 (`reload`), on each View toggle, and from the callback of
  `run_git_then_reload`. It:
  - submits the current options to the worker;
  - clears the nodes, the selection, the cached view data and the shown nodes; sets the edges to
    `M 0 0` and the graph size to one node (`NODE_W` by `NODE_H`), as an empty graph gets today;
    invalidates the menu cache;
  - sets a new `loading` property on the dialog to true, and sets the status text to
    `Loading...` (the text the Log dialog shows while it loads);
  - sets the View menu's check marks from the options at once, so a toggle shows its new state
    while the load runs.
- When the worker's message arrives (only the newest request's message is applied, by
  `LatestWorker`), the UI thread stores the nodes and the view data, sets the edges, width and
  height, fills the shown nodes for the current viewport (section 3), sets `loading` to false and
  sets the status text as today (`<n> node(s)`, with `, <k> selected` when nodes are selected).
- The window shows right away: `run` no longer loads before `crate::window::run`.
- While a load runs there are no nodes, so no node can be clicked and no node menu opens. The Git
  menu's entries are disabled because nothing is selected. Exit, Escape, zoom, scrolling keys and
  "Save graph as..." keep working.
- A toggle or F5 during a load starts a new load with the newest options. The older load's result
  is dropped.

### 2. Clicks update only the changed rows

- The dialog keeps, per load, the view data built by the worker: `rows: Vec<GraphNode>` (all
  nodes), the edges string, the width and the height. Nothing in this cache is rebuilt until the
  next load.
- The dialog sets one `Rc<VecModel<GraphNode>>` as the `nodes` property once, when it is created.
  It never sets a new model after that. A load and a viewport change edit this model in place.
- `refresh` is split. The part that sets edges, size and the model runs only when a load lands.
  A new function, `show_selection`, sets `one-selected`, `two-selected` and the status text.
- A click computes the new selection as today (Ctrl or Cmd adds, at most two, the oldest dropped).
  Then one function, `apply_selection(rows, shown, first, old, new)`, updates the cache and the
  model:
  - for each node index in `old` but not in `new`, and in `new` but not in `old`, it sets
    `rows[i].selected`;
  - when that node is shown (its index is inside the shown range, section 3), it calls
    `set_row_data` for that one row of the model;
  - it touches no other row, and it never resets the model.
- Because the clicked element is no longer destroyed, a right-click on an unselected node selects
  it and opens the menu on the same element. Today the right-click first replaces the whole model,
  and the menu opens on an element that was just removed.

### 3. Only the nodes near the viewport exist

- The layout gives each node its own row, and node `i` is in row `i`. Its top is
  `i * (NODE_H + ROW_GAP)` at zoom 1. So the nodes in view are always one run of consecutive
  indices, whatever the graph's width.
- `GraphNode` gets a new field, `index: int`: the node's index in the whole graph. In
  `revgraph.slint`, the `for` loop uses `n.index` instead of the repeater's `i` for
  `menu-for`, `menu-chosen`, `node-clicked` and `node-double-clicked`.
- `revgraph.slint` gets two `out` properties, `view-top` and `view-bottom`: the top and bottom of
  the visible area in graph coordinates at zoom 1. They are
  `(-view.content-y - 20px) / root.zoom` and `view-top + view.visible-height / root.zoom`. It gets
  a callback `viewport-changed()`, called from `changed` handlers on `view.content-y`,
  `view.visible-height` and `root.zoom`.
- Rust keeps the shown range `first..last`. A pure function
  `window_for(top, bottom, count, current) -> Option<Range<usize>>` decides whether it changes:
  - the needed rows are `floor(top / pitch)` to `ceil(bottom / pitch) + 1`, where
    `pitch = NODE_H + ROW_GAP`, clamped to `0..count`;
  - when the needed rows lie inside `current`, it returns `None` and nothing changes;
  - otherwise it returns the needed rows widened by their own length above and below (one more
    viewport of rows on each side), clamped to `0..count`.
  So the model changes about once per viewport height scrolled, not on every scroll step. At the
  smallest zoom (0.2) in a 640 px high window, about 135 nodes exist as elements.
- When the range changes and the old and new ranges overlap, the model is edited at its ends: rows
  that left the range are removed, and rows that entered it are inserted, from `rows`. Elements in
  the overlap stay. When the ranges do not overlap, the model's contents are replaced with
  `set_vec` (the model object stays the same).
- On a load, the range is computed from the current `view-top` and `view-bottom`.
- The edges stay one `Path` with one path string for the whole graph, built once per load on the
  worker thread. Culling the edges is not part of this item.

### 4. Lighter layout and menu actions

- `koopagit-core/src/history.rs` gets `pub fn lanes(commits) -> Vec<(usize, usize)>`: each
  commit's lane and the row's width, as `graph` assigns them, without building the lines. `graph`
  and `lanes` share one lane-assignment function, so they cannot drift apart. `graph` stays as it
  is for the Log.
- `revgraph::layout` uses `lanes`. Its edge list is built without a `Vec` per node.
  `RgLayout` keeps its shape (`cells`, `edges`, `columns`).
- `handle` no longer clones `st.nodes`. It clones the selection (at most two indices) and the
  labels of the first selected node, and reads revision ids through `st.rev(i)` as now.

### 5. Divergence

TortoiseGit loads the graph in the background too (`CRevisionGraphDlg::StartWorkerThread`). While
its load runs, it ignores F5, the View toggles' reload, Exit and mouse input, and a toggle changes
only its check mark. KoopaGit starts a new load with the newest options on F5 or a toggle, and Exit
closes the window. The build adds this to the Revision graph row of `docs/divergences.md`, with the
reason: the toggle's check mark and the graph then always agree.

## How the build checks it

- The existing tests pass: `menu_follows_upstream_order_and_conditions`,
  `model_positions_and_edges` (moved to the new function that builds the view data, with the same
  checks), the core tests `folds_unlabeled_chains_but_keeps_forks_and_tags` and
  `real_repository`, the Log's `lanes_never_shift_sideways`, and `revision_graph_keys` in
  `crates/koopagit-dialogs/tests/keyboard_log.rs`.
- A unit test in `revgraph.rs` covers selection: with a test model that wraps a `VecModel` and
  records each `set_row_data` row and each reset, changing the selection from node 1 to node 3
  records rows 1 and 3 only and no reset; a Ctrl-click adding node 5 records row 5 only; a
  selected node outside the shown range changes `rows` but records no model call.
- A unit test covers `window_for`: inside the current range gives `None`; scrolling past it gives
  the needed rows plus one viewport on each side; both ends clamp to `0..count`; an empty graph
  gives an empty range.
- A unit test covers the in-place range change: after moving the range down by a few rows, the
  model holds exactly the new range's nodes in order, and the rows of the overlap were not
  removed and re-inserted.
- A core test checks that `lanes` gives the same lane and width as `graph` for the commits of
  `lanes_never_shift_sideways` and of the revgraph core tests.
- A new live test, `crates/koopagit-dialogs/tests/revgraph_live.rs` (one test in its own binary,
  like `log_live.rs`, using `spin_until` from `tests/common`), opens the dialog through a new
  `revgraph::open_for_test(workdir)` on a small repository with a tag and a branch:
  - right after opening, `loading` is true and the status text is `Loading...`;
  - `spin_until` the node model is not empty; then `loading` is false;
  - it keeps the `nodes` model (`get_nodes()`), invokes `node-clicked` on a node, and checks that
    `get_nodes()` is still the same model, that the clicked row is selected and that the status
    text says `1 selected`;
  - it invokes `toggle-all-tags` and checks that the check mark changed at once and that the graph
    loads again.

## Out of scope

- Culling or splitting the edges path.
- The overview pane, the filter dialog and other gaps already listed in `docs/divergences.md`.
- Speeding up `git log` itself or `history::graph`'s lane search.

## To-dos

None.

## Decisions

### Decision 1: How does the graph load off the UI thread?

- **`LatestWorker`, as the Log does.** One worker thread per dialog; the newest request wins and
  older results are dropped on both threads.
- **A thread per load.** Simple, but two quick toggles could land in the wrong order unless the
  dialog tracks generations itself.

**Recommended:** `LatestWorker`.
**Chosen:** `LatestWorker`.
**Why:** it already solves ordering and dropped results, and the Log and file diff use it.

### Decision 2: What does the window show while a load runs?

- **An empty graph, `Loading...` in the status line, and a `loading` property.** Nothing can be
  clicked, so no action can use a node index from the old graph.
- **The old graph, with clicks and menus blocked until the new one lands.** Less blank time on F5,
  but every node handler needs a `loading` guard, and the old selection must stay valid.

**Recommended:** the empty graph with `Loading...`.
**Chosen:** the empty graph with `Loading...`.
**Why:** it is the simpler of the two and cannot act on a stale node. `Loading...` is the text the
Log dialog already uses.

### Decision 3: What happens on F5 or a View toggle during a load?

- **Start a new load with the newest options; the old result is dropped.**
- **Ignore it, as TortoiseGit does.** The toggle's check mark would then disagree with the graph
  until the next reload.

**Recommended:** start a new load.
**Chosen:** start a new load.
**Why:** the issue asks for loading on each View toggle, and the check mark and graph always agree.
The divergence is recorded in `docs/divergences.md`.

### Decision 4: Where are the nodes culled to the viewport?

- **In Rust: the `nodes` model holds only a range of rows near the viewport.** Slint reports the
  viewport through `changed` handlers; each node carries its graph index.
- **In Slint: `if` inside the `for` loop.** The repeater still makes one instance per node, so the
  cost per node stays.
- **A `ListView`.** It culls rows, but it owns its scrolling, cannot hold the edges `Path` behind
  the nodes, and does not follow the zoom.

**Recommended:** in Rust.
**Chosen:** in Rust.
**Why:** it is the only option that makes the element count depend on the window size and not on
the graph size, and one row per node makes the range a simple run of indices.

### Decision 5: How often does the shown range change?

- **Only when the needed rows leave the shown range; the new range has one viewport of margin on
  each side.** The model changes about once per viewport height scrolled.
- **On every scroll step, to exactly the visible rows.** Fewer elements, but a model edit on every
  arrow key or wheel step.

**Recommended:** the range with margin.
**Chosen:** the range with margin.
**Why:** it keeps scrolling smooth and still bounds the element count by the window size.

### Decision 6: How does the layout avoid computing graph lines?

- **A `lanes` function beside `graph`, sharing one lane-assignment function.**
- **A flag on `graph`.** Every Log caller would pass a flag it does not need.
- **A separate copy of the lane code for the revision graph.** It could drift from the Log's lanes.

**Recommended:** `lanes` sharing the lane code.
**Chosen:** `lanes` sharing the lane code.
**Why:** the Log keeps its call unchanged, and one lane algorithm serves both.

### Decision 7: Are the edges culled too?

- **No: one path string per load, built on the worker thread.**
- **Yes: rebuild the path for the shown rows when the range changes.** Edges that span many rows
  would need their own range test.

**Recommended:** no.
**Chosen:** no.
**Why:** the issue asks for node culling and for not rebuilding the path on each click. Both are
met, and building the path once per load off the UI thread removes its cost from clicks and
scrolling.
