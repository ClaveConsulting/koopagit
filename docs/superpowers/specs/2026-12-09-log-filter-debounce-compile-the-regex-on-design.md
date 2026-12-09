# Log filter: debounce, compile the regex once, filter off the UI thread, bound the paths/notes cache

Issue: #36

## Goal

Typing in the Log's filter box stays responsive with 100k+ commits loaded. For the same text,
fields and options, the filter shows exactly the rows it shows today.

Six parts, in one branch:

1. **Debounce** (`log.slint`, `log.rs`): typing and option toggles wait for a pause before the
   list is filtered, as in TortoiseGit. Enter, Escape and clearing the text filter at once.
2. **Matcher** (`crates/koopagit-core/src/history.rs`): the filter is compiled once per change
   into a `LogMatcher`. The regex is built once, the needle is lowercased once, and matching
   allocates nothing for ASCII text.
3. **Worker** (`log.rs`): a non-empty filter runs on its own `LatestWorker`. Only the newest
   request's result reaches the list.
4. **Paths and notes**: loaded on that worker in chunks of 1000 commits, one `git` process per
   chunk.
5. **Cache**: the paths and notes live on the worker, stored compactly, for one loaded history
   only. A reload clears them, and so does unticking both "Paths" and "Notes".
6. **Settings**: `UseRegexFilter` and `FilterCaseSensitively` are saved when their value changes,
   not on every keystroke.

Out of scope: Statistics (it keeps loading paths synchronously through `load_extra`, which now
reads in chunks), persisting the ticked fields (`SelectedLogFilters`), and the other dialogs'
filter boxes.

## Part 1: debounce

TortoiseGit (`CLogDlg::OnEnChangeSearchedit`, `OnClickedInfoIcon`, `PreTranslateMessage`):
typing arms `LOGFILTER_TIMER` with 1000 ms; an empty text filters at once; Enter kills the timer
and filters at once; toggling a filter option arms the same 1000 ms timer when a text is entered.

KoopaGit does the same:

- `log.slint` gets a new callback `filter-edited()`. The filter box's `edited` calls it, and so
  does every checkbox in the filter popup (Subject, Messages, Paths, Authors, Emails, SHA-1,
  Refname, Notes, "Use regular expression", "Case-sensitive").
- `filter-changed()` stays for "filter now": the box's `accepted` (Enter) and Escape clearing the
  text keep calling it.
- In `log.rs`, one `slint::Timer` belongs to the Log.
  - `on_filter_edited`: first saves the options if they changed (Part 6). Then, when the filter
    text is empty, it stops the timer and filters at once. Otherwise it (re)starts the timer as a
    single shot of 1000 ms that filters when it fires. Each new edit restarts the wait.
  - `on_filter_changed`: stops the timer and filters at once.
- "Filters" here means `request_filter(After::SelectFirst)` (Part 3). It replaces today's
  `apply_filter(); select row 0; show_selection()`.

## Part 2: the matcher

In `history.rs`:

```rust
/// A compiled Log filter: built once per filter change, then used for every entry.
#[derive(Debug, Clone)]
pub struct LogMatcher { /* fields: FilterFields, how: Regex(regex::Regex) | Plain { .. } */ }

impl LogFilter {
    /// `Ok(None)` for an empty text; `Err(message)` for an invalid regular expression.
    pub fn matcher(&self) -> Result<Option<LogMatcher>, String>;
}

impl LogMatcher {
    /// Whether the Paths or Notes field is ticked.
    pub fn needs_extra(&self) -> bool;
    /// `paths` holds the commit's changed paths, one per line; `notes` its notes.
    pub fn matches(&self, e: &LogEntry, paths: Option<&str>, notes: Option<&str>) -> bool;
}
```

- `LogFilter::compile`, `LogFilter::matches` and `LogFilter::matches_with` are removed. Their only
  callers are `apply_filter` and the tests, which move to the matcher.
- **Regex**: built as today, with `RegexBuilder::new(text).case_insensitive(!case_sensitive)`, once
  in `matcher()`. The same error text as today.
- **Plain, case-sensitive**: `s.contains(text)`, as today.
- **Plain, case-insensitive**: `matcher()` stores `needle = text.to_lowercase()` once. For each
  field `s`:
  - When `s.is_ascii()`, an allocation-free search: does `needle` occur in `s` when each byte of
    `s` is ASCII-lowercased? A needle with non-ASCII bytes never matches an ASCII field.
  - Otherwise, today's `s.to_lowercase().contains(&needle)`. This keeps results identical for
    every input, including the final-sigma rule of `str::to_lowercase`, which a per-character
    lowercase would break.
- **Fields**: the same fields, in the same order, as today's `matches_with`. Paths match when any
  line of `paths` matches. `None` paths or notes match nothing, and `Some("")` notes are matched
  as the empty string, as today.

## Part 3: filtering on a worker

### State

- `State.entries` becomes `Arc<Vec<LogEntry>>`. It is only ever replaced whole, so the filter
  request takes a cheap clone. Readers keep indexing it as before.
- `State.load: u64` counts installed and pending histories. It increases by one for each
  `HistoryMsg::Loaded`.
- `State.pending: Option<PendingLoad>` holds a loaded history (load number, entries, graph, head,
  repo state) that waits for its filter result.
- `State.after: After` is the follow-up of the newest filter request. `After::SelectFirst`
  selects row 0 when there is one. `After::RestoreRow` selects the highlighted or HEAD row, as
  the load does today. Both then call `show_selection()`.
- `State.extra` is removed (the cache moves to the worker, Part 5).

### `request_filter(after)`

Replaces `apply_filter`. On the UI thread:

1. Builds the `LogFilter` from the controls as today, and calls `matcher()` once. It sets
   `filter_error` from the result.
2. Sets `st.after = after`. The newest entries are `pending`'s when a load is pending, else
   `st.entries`.
3. **Empty text** (`Ok(None)`): every entry is visible. It installs at once (below), draws the
   loaded graph, and submits `FilterWork::Idle` to the filter worker.
4. **Invalid regex** (`Err`): only the working-tree row is visible, as today. It installs at once
   with no graph, shows `Invalid regular expression: <error>`, and submits `FilterWork::Idle`.
5. **Valid, non-empty**: it submits `FilterWork::Filter` with the load number, the newest
   entries, the matcher and the workdir, and sets the info text to `Filtering...`. The list keeps
   its current rows until the result arrives.

`FilterWork::Idle { load, keep_extra }` does no filtering. Submitting it makes any running
filter stale, and it lets the worker drop its cache (Part 5). `keep_extra` is true when Paths or
Notes is ticked.

### The worker

A third `LatestWorker` next to the selection and history workers. For `FilterWork::Filter`:

1. Ensures paths and notes are loaded when `matcher.needs_extra()` (Parts 4 and 5). When it turns
   stale while loading, it stops and sends nothing.
2. Walks the entries in order. The working-tree row is always visible. Every other entry is
   visible when `matcher.matches(e, paths, notes)`. It checks `emit.is_stale()` every 1024
   entries and stops without sending when stale.
3. Sends `FilterMsg { load, visible: Vec<usize> }`.

### Installing a result

On the UI thread, for a `FilterMsg` (the worker already drops stale ones) or for the synchronous
cases of `request_filter`:

- When `load` is the pending load's number, the pending history becomes the current one:
  `entries`, `graph`, `head` and `repo_state` are replaced, and `set_loading(false)` is called.
- When `load` is neither the pending nor the current load number, the result is dropped.
- Then, as `apply_filter` does today: set `visible`, `draw_graph` (true only for an empty text),
  `graph_width`, the row height, clear `sel` and `shown`, invalidate the menu cache, set the info
  text, drop the borrow and reset the rows model.
- Then run `st.after`.

### The history load

`HistoryMsg::Loaded` no longer writes `State` directly. It increases `load`, stores the history in
`pending` (replacing an older pending one), and calls `request_filter(After::RestoreRow)`. With an
empty filter text this installs at once, as today. With a filter text, the old list and `loading`
stay until the filtered new list is installed, so `visible` never indexes into the wrong
entries. A failed load keeps today's handling.

### Labels

`on_labels_changed` no longer filters. Labels only change which ref chips a row shows. It sets
`st.labels`, resets the rows model, keeps the selection, and calls `show_selection()`, as today.

## Part 4: loading paths and notes in chunks

- `load_extra_chunk(workdir, ids: &[&str]) -> HashMap<String, Extra>` runs today's command
  (`git log --no-walk=unsorted --stdin --name-only --format=%x1e%H%x1f%N%x1d`) for at most
  `EXTRA_CHUNK = 1000` ids, and parses its output as today. The output of one chunk is the most
  that is held as one `String`.
- `Extra` becomes `struct Extra { paths: Box<str>, notes: Box<str> }`. `paths` holds the trimmed,
  non-empty lines of `--name-only`, joined with `\n`. Notes are trimmed as today.
- A failed `git` run gives an empty map for that chunk, as today's whole-list run does.
- `load_extra(workdir, ids)` stays for Statistics. It calls `load_extra_chunk` for each chunk and
  merges the maps.

## Part 5: the cache

The filter worker owns the cache:

```rust
struct ExtraCache {
    load: u64,
    /// One slot per entry of that load, by entry index.
    slots: Vec<Slot>,
}
enum Slot { NotLoaded, Missing, Loaded(Extra) }
```

- A request whose `load` differs from the cache's clears it and sizes `slots` to the entries.
  An edited note is therefore never matched by its old text after a reload.
- `FilterWork::Idle` with a different `load`, or with `keep_extra` false, drops the cache.
  `FilterWork::Filter` whose matcher does not need paths or notes drops it as well. One use of
  the Paths filter does not keep every path list for the life of the window.
- Loading fills the `NotLoaded` slots of non-working-tree entries, chunk by chunk, checking
  `emit.is_stale()` before each chunk. Chunks already loaded stay, so a newer request for the same
  load reuses them.
- An id that a chunk's output does not name becomes `Missing`. It is matched with no paths and no
  notes, as today, and is not asked for again in this load.
- The cache keys by entry index, so it stores no commit id strings.

## Part 6: saving the options

`UseRegexFilter` and `FilterCaseSensitively` are written when their value changes, as TortoiseGit
does on toggle. The handler keeps the last saved pair. When the pair from the controls differs,
it sets both keys and calls `settings.save()`. Typing never reads or writes the settings file.

## Tests

Core (`history.rs`):

- `filter_fields_and_case` moves to `LogFilter::matcher()` and `LogMatcher::matches`, with the
  same cases. An invalid regex gives `Err`; paths are passed as one line per path.
- **Same results as today.** A test-only copy of today's `matches_with` logic is the reference.
  For a set of fields and needles, the matcher agrees with it in all four modes (plain or regex,
  case-sensitive or not). The set includes ASCII text, "Straße", "İstanbul", the Kelvin sign
  (U+212A), a Greek word ending in `Σ`, an empty notes string, and a regex `^$`.
- `matcher()` gives `Ok(None)` for an empty text.

Dialogs (`log.rs` unit tests):

- `load_extra_chunk` reads the paths and notes of two commits (the existing
  `extra_loader_reads_paths_and_notes`, adapted). `load_extra` with more ids than one chunk
  (the chunk size is a parameter of a private helper, set to 2 in the test) returns every id.
- `ExtraCache`: a request for a new load clears the slots. `Idle` with `keep_extra` false drops
  them. An id missing from the output becomes `Missing` and is not asked for again.

Dialogs (new integration test binary `crates/koopagit-dialogs/tests/log_filter_live.rs`, one
test, in the pattern of `log_reload_live.rs`):

- A repository with three commits and a note `old note` on one of them.
- Tick "Notes", set the text `old note`, and invoke `filter-changed`. Wait until the list shows
  that commit (plus the working-tree row when there is one).
- Replace the note with `git notes add -f -m "new note"`, invoke `refresh`, and wait until
  loading ends. The list no longer shows the commit for `old note`. With the text `new note`, it
  does.
- Debounce: set the text to the subject of another commit and invoke `filter-edited`. Right after,
  the rows are unchanged. After `settle_for(1300)`, the list shows that commit.

`keyboard_log.rs` keeps passing: Escape still calls `filter-changed`. `log_live.rs` and
`log_reload_live.rs` keep passing (no filter text, so the synchronous path applies).

## To-dos

None.

## Decisions

### Decision 1: How long does typing wait before the list is filtered?

- **1000 ms, as TortoiseGit.** `SetTimer(LOGFILTER_TIMER, 1000, nullptr)`. Enter and an empty
  text filter at once.
- **About 250 ms, as the issue suggests.** Feels quicker, but diverges from TortoiseGit and would
  need an entry in `docs/divergences.md`.

**Recommended:** 1000 ms.
**Chosen:** 1000 ms.
**Why:** TortoiseGit is the spec, and Enter still filters at once for anyone who does not want
to wait. The issue's "about 250 ms" did not name a reason to differ.

### Decision 2: Do the filter popup's checkboxes filter at once or after the wait?

- **After the wait, as TortoiseGit.** `OnClickedInfoIcon` arms the same timer. Ticking several
  fields in a row filters once.
- **At once, as KoopaGit does today.** Each tick costs a full filter run, and ticking Paths starts
  a paths load straight away.

**Recommended:** after the wait.
**Chosen:** after the wait.
**Why:** it matches TortoiseGit and avoids a paths load for each of several quick ticks.

### Decision 3: How does case-insensitive plain matching avoid a new String per field?

- **An ASCII fast path with today's lowercase as the fallback.** No allocation for ASCII fields.
  Identical results for every input.
- **A case-insensitive regex of the escaped needle.** Simple, but regex case folding differs from
  `str::to_lowercase` for some characters (for example a final sigma), so results could change.
- **Lowercased copies of every field, kept with the entries.** Fast to match, but doubles the
  memory of the loaded history.

**Recommended:** the ASCII fast path.
**Chosen:** the ASCII fast path.
**Why:** the issue requires identical results, and commit text, refs and paths are mostly ASCII.

### Decision 4: What does the list show while a filter runs on the worker?

- **The previous rows, with `Filtering...` in the status line.** The list and its indices always
  agree, and the person sees that work is in progress.
- **An empty list until the result arrives.** Simpler, but the list flashes empty on every
  keystroke pause and every reload with a filter.

**Recommended:** the previous rows.
**Chosen:** the previous rows.
**Why:** it keeps the list stable, and with Paths ticked on a large history the load can take
seconds, so the status line tells the person something is happening.

### Decision 5: How does a reload with an active filter reach the list?

- **Keep the loaded history pending until its filter result arrives, then install both at once.**
  `visible` never points into a different history.
- **Install the history at once and show an empty list until the result arrives.** Simpler, but
  the list flashes empty and the restored row cannot be chosen until later anyway.

**Recommended:** pending until filtered.
**Chosen:** pending until filtered.
**Why:** it keeps today's look (old list while `loading`, then the new list) and the restored row
logic runs once, on the installed list.

### Decision 6: Where does the paths/notes cache live, and when is it cleared?

- **On the filter worker, by entry index of one load, cleared on reload and when neither Paths
  nor Notes is ticked.** No commit id keys, no data on the UI thread, and an edited note is
  reloaded after F5.
- **A size-capped LRU map on the UI thread.** Bounded, but a capped cache must reload paths on
  every filter run of a history larger than the cap, so large histories gain nothing.

**Recommended:** on the worker, per load.
**Chosen:** on the worker, per load.
**Why:** it settles the issue's three cache points (cleared on reload, not kept after use, stored
compactly) without changing results or reloading paths on each keystroke.

### Decision 7: How many commits does one paths/notes `git` run cover?

- **1000 ids per run.** Bounds the output held in memory per run, and a stale request stops
  within one chunk.
- **One run for all ids, streamed.** One process, but a stale request cannot stop it without
  killing the process.

**Recommended:** 1000 ids per run.
**Chosen:** 1000 ids per run.
**Why:** it gives the worker a natural point to check for a newer request, and process start-up
is small next to the diff work of 1000 commits.

### Decision 8: When are `UseRegexFilter` and `FilterCaseSensitively` saved?

- **When their value changes, as TortoiseGit.** TortoiseGit writes them on toggle in
  `OnClickedInfoIcon`.
- **When the dialog closes, in `finish`.** One write, but a crash loses the change, and TortoiseGit
  does not do this.

**Recommended:** when the value changes.
**Chosen:** when the value changes.
**Why:** it matches TortoiseGit and still never touches the settings file while typing.
