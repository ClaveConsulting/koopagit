# Revision Graph: worker load, in-place selection, viewport culling — task plan

## Goal

Make the Revision Graph load on a worker thread, update only changed rows on a click, instantiate only
nodes near the viewport, and make the layout and menu actions cheaper.

## Spec

`docs/superpowers/specs/2026-12-09-revision-graph-load-off-the-ui-thread-st-design.md` (issue #41).
Sections are cited as "spec 1" to "spec 5" for its Design subsections, and "Checks" for "How the build checks it".

## Drift

The tree matches the spec. Two small notes:

- The spec says the Log shows `Loading...` while it loads. The Log dialog's Rust code has no such text, so
  the build uses the literal `Loading...` as the spec states it.
- The spec's `apply_selection(rows, shown, first, old, new)` has both `shown` and `first`, but `first` is
  the start of `shown`. The build passes the model (through a small row-sink trait), `rows`, `shown`, `old`
  and `new`. The trait lets tests record each model call and each reset, which Checks asks for.

## Global constraints

- Product name in window titles stays "KoopaGit"; command name stays `/command:revisiongraph`.
- Node size 170 x 46, column gap 40, row gap 26 (`NODE_W`, `NODE_H`, `COL_GAP`, `ROW_GAP`); pitch is `NODE_H + ROW_GAP`.
- The loading status text is exactly `Loading...`; a loaded graph shows `<n> node(s)` and `, <k> selected`.
- An empty or failed graph has edges `M 0 0` and size `NODE_W` by `NODE_H`.
- The dialog sets its `nodes` model once and never replaces it.
- The shown range is `first..last`; node `i` sits in row `i` at top `i * pitch` at zoom 1.
- At most two nodes are selected; Ctrl or Cmd adds, the oldest is dropped.
- Verification for every task: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`.
- `graph` keeps its signature and behaviour for the Log.

## File list

- `crates/koopagit-core/src/history.rs`: one shared lane-assignment function used by `graph` and the new `lanes`.
- `crates/koopagit-core/src/revgraph.rs`: `layout` uses `lanes` and builds its edge list in one `Vec`.
- `crates/koopagit-dialogs/src/revgraph.rs`: worker load, view-data builder, cached rows, one model, row sink,
  selection update, window function and range change, lighter `handle`, `open_for_test`.
- `crates/koopagit-ui/ui/revgraph.slint`: `index` field, `loading` property, view-top and view-bottom
  properties, `viewport-changed` callback, loops use `n.index`.
- `crates/koopagit-dialogs/tests/revgraph_live.rs`: the live test (new binary).
- `docs/divergences.md`: Revision graph row notes the background load and the F5 or toggle behaviour.

## Tasks

### Task 1: lanes without graph lines in the core

Deliverable: `history::lanes` returns each commit's lane and row width with the same assignment as `graph`,
and `revgraph::layout` uses it. Implements spec 4 (first and second bullets). Files: `history.rs`, `revgraph.rs` (core).
Produces: `lanes(commits) -> Vec<(usize, usize)>`, the pair being lane then width. `RgLayout` is unchanged.
Test first: a core test that compares `lanes` with `graph` for the commits of `lanes_never_shift_sideways`,
`all_branches_graph_is_coherent` and the merge case; existing core tests must pass unchanged.

### Task 2: worker load, one model, in-place selection, lighter handle

Deliverable: the dialog opens at once, shows `Loading...`, loads on a `LatestWorker`, keeps one model and
updates only the rows whose selection changed; `handle` does not clone the nodes. The shown range is the
whole graph in this task. Implements spec 1, spec 2, spec 4 (third bullet), spec 5 and the live test in Checks.
Files: dialogs `revgraph.rs`, `revgraph.slint` (`index`, `loading`, loops use `n.index`), `revgraph_live.rs`, `divergences.md`.
Produces for task 3: the row-sink trait over the model, `State.rows`, `State.shown`, a function that fills
the model for a range, `open_for_test(workdir)`, `build_view(nodes) -> view data` (the moved
`model_positions_and_edges` test), and `apply_selection`.
Tests first: the selection test with a recording row sink (1 to 3 touches rows 1 and 3 only; Ctrl-click 5
touches row 5 only; a node outside the shown range changes `rows` and records no model call); the live test.

### Task 3: only nodes near the viewport exist

Deliverable: the model holds only the rows near the viewport and follows scrolling and zoom.
Implements spec 3. Files: `revgraph.slint` (`view-top`, `view-bottom`, `viewport-changed`, `changed`
handlers), dialogs `revgraph.rs`.
Produces: `window_for(top, bottom, count, current) -> Option<Range<usize>>` and an in-place range change
that removes and inserts at the model's ends, or replaces the contents with `set_vec` when ranges do not overlap.
On a load the range comes from the current `view-top` and `view-bottom`.
Tests first: `window_for` cases (inside gives `None`; scrolling past gives needed rows plus one viewport each
side; clamping; empty graph) and the range-change test (the model holds exactly the new range in order and
overlap rows are not removed or re-inserted). The live test also checks the model is smaller than the graph for a tall graph if feasible.

## Spec coverage check

- Spec 1 (worker load, `start_load`, loading state, toggles, F5): task 2.
- Spec 2 (cache, one model, `show_selection`, `apply_selection`, right-click on the same element): task 2.
- Spec 3 (index field, view properties, `window_for`, in-place edits): task 3 (the `index` field in task 2).
- Spec 4 (`lanes`, lighter layout, `handle` without clone): tasks 1 and 2.
- Spec 5 (divergence note): task 2.
- Checks: existing tests stay green in every task; the new tests are placed in the tasks above.

## Review and to-dos

The spec lists no to-dos and the diff has no files the contract's `paths.todos` names.
