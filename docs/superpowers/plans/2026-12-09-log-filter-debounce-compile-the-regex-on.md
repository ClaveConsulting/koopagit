# Plan: Log filter — debounce, compile once, filter on a worker, bounded paths/notes cache

**Goal**: Typing in the Log's filter box stays responsive with 100k+ commits, and shows exactly the rows it shows today.

**Spec**: docs/superpowers/specs/2026-12-09-log-filter-debounce-compile-the-regex-on-design.md

## Drift

- The spec's "Installing a result" drops a result whose load is "neither the pending nor the current load number", but its State section only names `load` (a counter) and `pending`. The current (installed) load number needs its own field: `State.installed: u64`.
- A pending load installs with `set_loading(false)`. When a newer reload was already submitted, that would clear the loading flag while the newer walk still runs. `State.fetching: bool` is set by `reload` and cleared when the history worker delivers `Loaded` or `Failed`; installing a pending load clears `loading` only when nothing is fetching.
- `apply_filter` today also reads the ref-label checkboxes into `st.labels`. Installing a result keeps doing that, so the first load still picks up the saved label settings.

## Global constraints

- Results identical to today's for every text, field set and option (spec Goal, Part 2).
- Debounce: a single-shot timer of 1000 ms (Decision 1). Enter, Escape and an empty text filter at once. Checkboxes in the filter popup wait too (Decision 2).
- Plain case-insensitive matching: ASCII fast path, `to_lowercase` fallback for non-ASCII fields (Decision 3).
- While a filter runs: previous rows stay, info text `Filtering...` (Decision 4).
- Reload with a filter text: loaded history waits in `pending` until filtered (Decision 5).
- Cache on the filter worker, by entry index of one load; cleared on reload and when neither Paths nor Notes is ticked (Decision 6).
- `EXTRA_CHUNK = 1000` ids per `git log --no-walk=unsorted --stdin --name-only --format=%x1e%H%x1f%N%x1d` run (Decision 7).
- `UseRegexFilter` and `FilterCaseSensitively` saved when their value changes (Decision 8).
- Invalid regex: info text `Invalid regular expression: <error>`, only the working-tree row shown, as today.
- Out of scope: Statistics stays synchronous (through the chunked `load_extra`), `SelectedLogFilters`, other dialogs' filter boxes.

## File list

- `crates/koopagit-core/src/history.rs`: `LogMatcher` and `LogFilter::matcher()`; old `compile`/`matches`/`matches_with` removed; tests, including a reference copy of the old logic.
- `crates/koopagit-dialogs/src/log.rs`: compact `Extra`, chunked loading, `ExtraCache`, the filter worker, `request_filter` and installing results, pending loads, the debounce timer, option saving, unit tests.
- `crates/koopagit-ui/ui/log.slint`: the `filter-edited()` callback, called by the box's `edited` and every filter checkbox.
- `crates/koopagit-dialogs/tests/log_filter_live.rs`: new integration test binary (notes cache after reload, debounce).

## Tasks

### Task 1: the compiled filter matcher and chunked paths/notes loading

Deliverable: the filter is compiled once per change into a `LogMatcher`, and paths and notes are loaded in chunks of 1000 into a compact `Extra`; the list still filters on the UI thread.

Spec: Part 2, Part 4; Tests "Core" and the `load_extra_chunk`/`load_extra` tests.

Files: `history.rs`, `log.rs`.

Interfaces: `LogFilter::matcher(&self) -> Result<Option<LogMatcher>, String>`; `LogMatcher::needs_extra(&self) -> bool`; `LogMatcher::matches(&self, e: &LogEntry, paths: Option<&str>, notes: Option<&str>) -> bool`. In `log.rs`: `struct Extra { paths: Box<str>, notes: Box<str> }`; `load_extra_chunk(workdir: &Path, ids: &[&str]) -> HashMap<String, Extra>`; `load_extra(workdir: &Path, ids: &[String]) -> HashMap<String, Extra>` over a private `load_extra_in(workdir, ids, chunk)`; `EXTRA_CHUNK`. `apply_filter` calls `matcher()` once and `State.extra` holds the new `Extra` for now (Task 2 removes it). Statistics counts distinct paths from the `paths` lines.

### Task 2: filtering on a worker with a per-load paths/notes cache

Deliverable: a non-empty filter runs on its own `LatestWorker`; only the newest result reaches the list, a reload with a filter keeps the old list until the new one is filtered, and paths/notes live on the worker for one load.

Spec: Part 3 (State, `request_filter`, the worker, installing a result, the history load, labels), Part 5; Tests "Dialogs" `ExtraCache` cases; the notes-after-reload half of the live test.

Files: `log.rs`, `tests/log_filter_live.rs`.

Interfaces: `State.entries: Arc<Vec<LogEntry>>`, `State.load`, `State.installed`, `State.fetching`, `State.pending: Option<PendingLoad>`, `State.after: After` (`SelectFirst`, `RestoreRow`); `State.extra` removed. `FilterWork::{Idle { load, keep_extra }, Filter { load, entries, matcher, workdir }}`, `FilterMsg { load, visible }`. `ExtraCache { load, slots: Vec<Slot> }`, `Slot::{NotLoaded, Missing, Loaded(Extra)}`, with helpers for a new request (reset when the load differs), `Idle` (drop), filling chunk by chunk with a stale check, and reading one entry's paths/notes. A pure `run_filter(cache, load, entries, matcher, chunk, load_chunk, stale) -> Option<Vec<usize>>` used by the worker and the tests. A UI-side `request_filter(After)` closure replacing `apply_filter`, and an `install` closure for both the synchronous and the worker results. `on_filter_changed` calls `request_filter(After::SelectFirst)` (debounce comes in Task 3). `on_labels_changed` no longer filters.

### Task 3: debounced typing and option saving

Deliverable: typing and filter checkboxes wait 1000 ms before filtering; Enter, Escape and an empty text filter at once; the two options are saved only when they change.

Spec: Part 1, Part 6; the debounce half of the live test.

Files: `log.slint`, `log.rs`, `tests/log_filter_live.rs`.

Interfaces: Slint `callback filter-edited()`; one `slint::Timer` owned by the Log; the last saved `(regex, case)` pair kept by the handler.

## Spec coverage

- Part 1: Task 3. Part 2: Task 1. Part 3: Task 2. Part 4: Task 1. Part 5: Task 2. Part 6: Task 3.
- Tests: core tests in Task 1; `load_extra_chunk`/`load_extra` in Task 1; `ExtraCache` in Task 2; live test in Tasks 2 and 3; `keyboard_log.rs`, `log_live.rs` and `log_reload_live.rs` run in every task's verify.

## To-dos

None.
