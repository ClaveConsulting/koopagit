# Log actions: batch Copy and Statistics off the UI thread, fix the quadratic tag jump, uncached ref menu and Selection History indices

Issue: #47

## Goal

Actions in the Log window cost work in proportion to the selection or the jump, not one `git`
process per commit or one scan of the list per step. Every action gives the same result as
today, with one deliberate exception: "Selection History" no longer jumps to the wrong commit
after the list changed (Part 5).

Seven parts, in one branch:

1. **Copy** (`logactions.rs`): "Copy to clipboard" and Ctrl+C fetch notes, tag info and changed
   paths only for the formats that print them, with a fixed number of batched `git` runs, on a
   background thread. "Unified diff with" a merge also runs its `git` off the UI thread.
2. **Statistics** (`log.rs`, `log.slint`): runs on a worker with progress in the status line,
   and reads the loaded entries through the shared `Arc` instead of cloning them.
3. **"(FF)" jumps** (`logtools.rs`): one id map per jump instead of a scan of every row per step.
4. **Ref-label menu** (`log.rs`, `log.slint`): built once per open through a `MenuCache`.
5. **Selection History** (`log.rs`, `logtools.rs`): stores commit ids, is capped, and is
   resolved against the list at jump time. The current row is bounds-checked.
6. **Selection** (`selection.rs`, `log.rs`): Shift+arrow, the row flags and the request to the
   selection worker cost work in proportion to what changed. Right-click builds no maps over
   every visible row.
7. **Release** (`log.rs`, `worker.rs`): the Log's state and workers are dropped with the dialog.

Out of scope: the quadratic de-duplication in `parse_name_status_z` (the core git robustness
item), the Sync dialog's own `LateRefresh` cycles, the message pane's "Copy all information to
clipboard", and the way a Selection History jump records itself in the history (unchanged).

Line numbers in the issue are from commit 7b9fe6d. The code they name now sits at:
`logactions.rs` `run` (Copy arms) and `copy_commit`, `show_combined_diff`; `log.rs`
`on_copy_selection`, `on_statistics`, `on_ref_menu`, `on_jump`, `show_selection`, `install`,
`menu_input_for`, `files_refresh`; `logtools.rs` `jump`; `selection.rs` `click`.

## Part 1: Copy

### Which formats need `git`

`copy_text` (`menus/log.rs`) reads these fields:

| Action | `notes` | `tag_info` | `paths` |
|---|---|---|---|
| `CopyFull`, not reflog | yes | yes | yes |
| `CopyNoPaths`, not reflog | yes | yes | no |
| `CopyFull` / `CopyNoPaths`, reflog | no | no | no |
| `CopySha`, `CopyAuthorsFull`, `CopyAuthorNames`, `CopyAuthorEmails`, `CopySubjects`, `CopyMessages`, `CopyRefNames` | no | no | no |

A private `struct CopyNeeds { notes: bool, tags: bool, paths: bool }` is derived from the action
and `self.reflog` by this table. When none is needed, `run` builds every `CopyCommit` on the UI
thread with no `git` call and no repository discovery, then copies as today. Today even
"SHA-1" runs `git notes show` once per commit.

### The batched fetch

`fn fetch_copy_extra(workdir: &Path, ids: &[String], tagged: &[String], needs: CopyNeeds) ->
HashMap<String, CopyExtra>` runs on the background thread.
`struct CopyExtra { notes: String, tag_info: String, paths: Vec<String> }`. A commit missing from
the map gets empty fields, as a failed per-commit call does today. Ids are handled in chunks of
`COPY_CHUNK = 1000`. Each `git` call that takes ids on standard input uses
`Git::output_with_input`, which writes the input from its own thread.

- **Notes** (when `needs.notes`): `git notes list` once. It prints `<note blob> <commit>` for
  every note in the default notes ref, resolved as `git notes show` resolves it. The blobs of the
  selected commits are read with one `git cat-file --batch` per chunk. Its output is parsed as
  raw bytes by the size in each `<oid> blob <size>` header, and each note is decoded with
  `git_cli::decode` and `trim_end()`ed, as `run` and today's code do. This gives the same text as
  `git notes show <id>` without depending on `notes.displayRef`.
- **Tag info** (when `needs.tags`, for the selected commits that carry a `Tag` label, as today):
  one `git for-each-ref` per argument chunk (`chunk_args`), with one `--points-at <id>` per
  tagged commit, the format `%(objectname)%00%(*objectname)%00%(refname:short)%0a%(contents)%00`
  and the pattern `refs/tags`. A record belongs to commit X when its `objectname` or
  `*objectname` is X. Each record adds `<refname:short>\n<contents>\n` (what today's call prints
  for one ref) to X's text, in output order, which is refname order as today. The text is then
  `trim_end()`ed.
- **Paths** (when `needs.paths`, working-tree row excluded as today): one
  `git diff-tree --stdin -r --root --name-status -M -z -m --first-parent` per chunk, with the
  ids on standard input. These are `Repo::commit_changes`'s flags without `--no-commit-id`, so
  each commit's diff is the same. The output is split at the commit header tokens: a token in the
  position of a status letter whose first word is a full hexadecimal object id starts a new
  commit (a trailing `\n` or ` (from <parent>)` after the id is ignored). Each commit's segment
  goes through `parse_name_status_z`, and the lines are formatted exactly as `copy_commit` does
  today: `<Action>: <path>` or `<Action>: <path> (from <old>)`.

`copy_commit` becomes `fn copy_commit(&self, e: &LogEntry, extra: Option<&CopyExtra>) ->
CopyCommit`. It runs no `git` and no `Repo::discover`. Body, date, refs and the other fields are
built as today.

### Running off the UI thread

- When any need is set, `run` builds the id lists on the UI thread and calls
  `crate::worker::background`. The job runs `fetch_copy_extra`. Its `done` closure, on the UI
  thread, builds the `CopyCommit`s, calls `copy_text` and copies, falling back to `show_text` as
  today.
- `LogActions` gets a field `copy_generation: Rc<Cell<u64>>` (set to `Rc::default()` in
  `log.rs` and `sync.rs`). Each copy increases it and remembers its value. `done` does nothing
  when a newer copy started since, so the clipboard always ends with the newest copy.
- The selected entries are cloned once into the job as today (`selected_entries`). The Log's
  Ctrl+C and both dialogs' menus go through `run`, so all of them get this.

### "Unified diff with" a merge

`show_combined_diff` runs its `git diff-tree -p` in `crate::worker::background`. The "There are
no changes after the merge." message or the patch window opens in `done`, as today.

## Part 2: Statistics

- A fourth `LatestWorker<StatsWork>` in the Log. `StatsWork { entries: Arc<Vec<LogEntry>>,
  visible: Vec<usize>, workdir: PathBuf }`. `on_statistics` takes `st.entries.clone()` (the
  `Arc`) and `st.visible.clone()`. No `LogEntry` is cloned.
- The worker skips the working-tree row and walks the ids in chunks of `EXTRA_CHUNK`. Before each
  chunk it checks `emit.is_stale()` and stops without sending when stale. It calls
  `load_extra_chunk`, adds each path line to a `HashSet<Box<str>>`, drops the chunk's map, and
  sends `StatsMsg::Progress { done, total }`. At the end it calls `logtools::statistics` with
  `&LogEntry` references into the `Arc` and the set's size, and sends `StatsMsg::Done(Statistics)`.
  Statistics was the only caller of `load_extra` and `load_extra_in`, so both are removed. Their
  test `extra_loader_covers_every_chunk` is replaced by the Statistics worker test below.
- `log.slint` gets `in property <string> statistics-progress`. While it is not empty:
  - the status line shows it instead of `info-text` (`loading` still wins with "Loading...");
  - the Statistics button and Alt+T are disabled.
- The UI thread sets it to `Collecting statistics... 0 of <total> commits` when it submits, to
  `Collecting statistics... <done> of <total> commits` on each `Progress`, and to `""` on `Done`,
  before it calls `show_statistics`. The window, its title and its values are unchanged.
- The result is for the list as it was when Statistics was clicked. A reload or a filter while it
  runs does not change it. Closing the Log drops the worker, so the request turns stale.

## Part 3: "(FF)" jumps

In `logtools::jump`, one pass over `entries` builds, as needed by the kind:

- `index: HashMap<&str, usize>`: the first row of each id (`entry().or_insert(row)`), for
  "Parent 1", "Parent 2", "Tag (FF)" / "Branch (FF)" down, and "Selection History".
- `child: HashMap<&str, usize>`: for each first parent, the first row whose first parent it is,
  for "Tag (FF)" / "Branch (FF)" up.

The walks then look up each step in a map. The first row is what `position` finds today, so every
jump lands on the same row. The maps are built once per jump: building one is the same cost as
the single `position` scan today, and nothing has to be invalidated when the list changes.

## Part 4: the ref-label menu

- `log.slint` gets `callback ref-menu-opening()`. The ref label's right-press handler calls it
  right before `ref-menu-area.show(...)`.
- `log.rs` holds a `ref_menu_cache: Rc<MenuCache>`. `on_ref_menu_opening` invalidates it.
  `on_ref_menu` returns `ref_menu_cache.get(0, || ...)` with today's builder. The builder (the
  `rev-parse FETCH_HEAD` call, the branch lookup and the history entries) now runs once per open
  instead of once per menu block. The entries and their ids are unchanged.

## Part 5: Selection History

- `State.history` becomes `VecDeque<String>` of commit ids. The working-tree row is stored as
  its id, the empty string.
- `show_selection` pushes the current row's id when it differs from the last one, as today with
  rows. Past `SELECTION_HISTORY_MAX = 1000` entries the oldest is dropped.
- The history is kept across filters and reloads: ids stay valid there, where row numbers did
  not.
- `logtools::jump` takes `history: &[&str]` (ids). For "Selection History" it finds the last
  history position holding the current row's id. Going up, it walks back from that position;
  going down, forward. It takes the first id that `index` (Part 3) finds in the list, so an id
  that is filtered out or gone after a reload is skipped. None found gives `None`, and the Log
  shows "No matching revision found." as today.
- `on_jump` bounds-checks: when `st.sel.current()` is not below `st.visible.len()`, it returns
  without a jump. This covers the email-text search as well, which indexes `rows[i]` itself.
  Every row a jump returns comes from the current list, so `select_only` never gets a row out of
  range.

## Part 6: selection cost

### `Selection` as runs

`Selection` stores its rows as sorted, disjoint, non-adjacent half-open ranges
(`runs: Vec<Range<usize>>`) with a cached `len`. Its public API and behaviour stay the same for
every caller (Log, Sync, Rebase, Worktree, Repo Browser, file lists):

- `rows()` iterates the runs' rows in order and returns `impl DoubleEndedIterator<Item = usize>`.
- `len()` is the cached count. `is_empty()`, `current()`, `toggled()` are unchanged.
- `contains()` is a binary search over the runs.
- `is_contiguous()` is `runs.len() == 1`.
- A Shift click without Ctrl sets one run `a..b+1`. A Ctrl+Shift click merges that run into the
  others. A Ctrl click inserts or removes one row, merging or splitting runs.
- `select_only`, `select_all`, `step` and `clamp` keep their meaning. `select_all` is one run.
- New: `pub fn changed_rows(&self, other: &Selection) -> Vec<usize>`, the sorted rows whose
  membership differs, computed by merging the two run lists. Its cost is the number of runs plus
  the number of rows returned. `log.rs`'s free `changed_rows` is removed and its test moves.
- `Clone` copies the runs. Derived `PartialEq` stays correct because the runs are normalised.

`show_selection`'s `changed_rows` and `st.shown = st.sel.clone()` therefore cost the change and
the number of runs, not the number of selected rows.

### The request to the selection worker

`revision_pair` (core `compare.rs`) only reads whether the working-tree row is picked, the number
of commits up to three, the first two commits and the last one. `show_selection` builds `picked`
from at most four rows: the working-tree row when selected, the first two selected commits and
the last selected commit (taken from the back of `rows()`), in list order, without duplicates.
`revision_pair`, `wc_only` and the notes match see the same pattern as with every row, so the
files, the pair and the "between" note are the same.

### Right-click

`menu_input_for` (shared with Sync) no longer builds `ids` and `parent_of` over every row:

- It collects the selected commits' parent ids into a small set, then makes one pass over `rows`
  that records the subject of each row whose id is in the set and is not the working-tree row. The
  pass stops once every parent is found. Parent labels are built from that map as today.
- `parent_of` for `combine_ok` is built from the selected entries only (id to first parent).
  `combine_ok` only asks about selected ids, so its answer is the same.

## Part 7: release with the dialog

Today `files_menu` holds its host's `refresh`, which holds `files_refresh`, which holds
`show_selection`, which holds `files_menu`. `files_menu`'s `on_current` closure holds `show_file`,
which holds the selection worker, whose `apply` closure (kept in `worker.rs`'s `SINKS` until the
worker drops) holds `files_menu`. Nothing in the Log is ever dropped.

- `log.rs` replaces its `LateRefresh` with a local `Rc<RefCell<Option<Weak<dyn Fn()>>>>`. It
  stores `Rc::downgrade(&show_selection)`, and every caller (the file list host's `refresh`, the
  Changed Files menu's reload, `show_file`'s pending reload) upgrades before calling.
- `files_menu.set_on_current` gets a closure holding `Weak` of `show_file`. The diff pane's
  `on_options_changed` keeps its strong clone, so the dialog keeps `show_file` alive.
- `worker.rs` gets `#[doc(hidden)] pub fn live_sinks() -> usize`, the number of `SINKS` entries
  on this thread.
- The release test (below) decides. Any further cycle it shows is broken the same way: the
  closure that closes the loop holds a `Weak` of what the dialog already keeps alive.

`LateRefresh` itself and the Sync dialog are unchanged.

## Tests

`logtools.rs`:

- **Tag (FF) on a long chain.** 50,000 entries on one first-parent chain, newest first, a tag
  on the newest and the oldest. "Tag (FF)" down from row 0 gives the last row, and up from the
  last row gives row 0. "Branch (FF)" the same with branch labels. A merge's second parent is not
  followed. The test only asserts the rows. Before this change it would run for minutes.
- **Selection History after a shorter reload.** History `[a, b, c, d]`. A new list `[d, a]`
  (b and c gone): up from d gives a's row. Down from a gives d's row. With a list `[a]` and the
  current row 0, up gives `None`. A current row past the end gives `None` without a panic.
- `jump_bar` keeps its cases, with the history passed as ids.

`selection.rs`:

- The existing tests pass unchanged.
- **Same as a set.** A test-only model keeps a `BTreeSet` with today's `click`, `right_click`,
  `select_only`, `select_all`, `step` and `clamp`. A fixed pseudo-random sequence of 2,000
  operations (a small LCG, no new dependency) on lists of 1 to 40 rows is applied to both. After
  each, `to_vec`, `len`, `contains` for every row, `current`, `toggled` and `is_contiguous` agree.
- `changed_rows` equals the symmetric difference of the two `to_vec` sets for the pairs of states
  the sequence above produces.
- A Shift extension from row 0 to row 99,999 keeps one run.

`log.rs`:

- **Compact `picked`.** For selections of 0 to 6 rows, with and without the working-tree row,
  toggled or not, contiguous or not, `revision_pair` of the compact list equals `revision_pair`
  of the full list, and `[p]` patterns match the same way.
- **`menu_input_for`.** Parent labels and `combine_ok` are the same as a test-only copy of
  today's map-based code, for a selection whose parents are visible, one whose parent is not, and
  HEAD, HEAD~1, HEAD~2.
- **Statistics worker.** On a repository with three commits, the worker's `Done` equals
  `logtools::statistics` over the same entries with the old file count, and with a chunk size of
  2 (a private parameter, as `load_extra_in` has) it sends a `Progress` per chunk. A stale request
  sends nothing.

`logactions.rs` (real repository in a temp dir):

- Commits: a root commit, an add, a modify, a rename (`git mv` plus an edit under the rename
  threshold), an empty commit (`--allow-empty`) and a merge. A note on two commits, one with a
  trailing blank line. A lightweight tag and an annotated tag on one commit, and an annotated tag
  on another.
- A test-only copy of today's `copy_commit` (per-commit `git`) is the reference. For every
  action of the table and both `reflog` values, `copy_text` over the batched `CopyCommit`s equals
  `copy_text` over the reference ones.
- With `COPY_CHUNK` set to 2 for the test (a private parameter), the result is the same.
- `CopyNeeds` for every action and both `reflog` values equals the table in Part 1. An action
  with no need starts no background job.

New integration test binary `crates/koopagit-dialogs/tests/log_release.rs`, one test, in the
pattern of `log_live.rs`:

- Record `worker::live_sinks()`. Open the Log on a three-commit repository with
  `log::open_for_test`, show it, and wait until HEAD's files are listed. Hide and drop it. Spin
  until `live_sinks()` is back to the recorded count.

`log_live.rs`, `log_reload_live.rs`, `log_filter_live.rs`, `keyboard_log.rs` and the Sync tests
keep passing.

## Documentation

`docs/divergences.md`, the Statistics row: add that KoopaGit shows the data collection's progress
in the Log's status line, where TortoiseGit shows a progress window.

## To-dos

None.

## Decisions

### Decision 1: How does Copy fetch notes, tag info and paths for many commits?

- **One batched run per kind of data.** `git notes list` plus `git cat-file --batch` for notes,
  one `git for-each-ref` with several `--points-at` for tags, and `git diff-tree --stdin` with
  `commit_changes`'s flags for paths. Each gives byte-identical results to today's per-commit
  call.
- **One `git log --no-walk --stdin` with `%N` and `--name-status`.** One process, but `%N`
  follows `notes.displayRef`, which `git notes show` does not, and the diff options of `git log`
  for merges differ by git version. Results could change.

**Recommended:** one batched run per kind of data.
**Chosen:** one batched run per kind of data.
**Why:** the issue requires unchanged results, and the number of processes no longer grows with
the selection: at most four per 1,000 commits instead of up to three per commit.

### Decision 2: Where does a Copy that needs `git` run?

- **A background job, with a counter so only the newest copy reaches the clipboard.** No new
  long-lived thread. Works the same in the Log and the Sync dialog.
- **A `LatestWorker` per `LogActions`.** Also newest-wins, but each dialog keeps one more thread
  for a rare action.
- **On the UI thread, batched.** Simplest, but a large selection still freezes the window.

**Recommended:** a background job with a counter.
**Chosen:** a background job with a counter.
**Why:** the issue asks for the work off the UI thread, and copying is rare enough that a thread
per copy costs nothing.

### Decision 3: How does Statistics show its progress?

- **In the Log's status line, with the Statistics button disabled.** No new window. The person
  sees `Collecting statistics... 3000 of 12000 commits`.
- **A progress window with Cancel, as TortoiseGit.** Closer to TortoiseGit, but KoopaGit's
  progress window runs `git` commands and shows their output. A second kind of progress window
  is a larger change than this item.

**Recommended:** the status line.
**Chosen:** the status line.
**Why:** the Log already reports its own background work there ("Loading...", "Filtering..."),
and the statistics window itself is unchanged. The divergence is recorded.

### Decision 4: How long does the "(FF)" jump's id map live?

- **Built once per jump.** One pass over the rows, the same cost as today's single `position`.
  Nothing to invalidate.
- **Cached per filter result.** A repeated jump skips the pass, but the cache must follow every
  install and reload.

**Recommended:** once per jump.
**Chosen:** once per jump.
**Why:** a jump is a click, and one linear pass is far below what a person notices. The quadratic
part was the scan per step, which both options remove.

### Decision 5: What happens to Selection History when the list changes?

- **Ids, kept across filters and reloads, capped at 1,000, hidden ids skipped at jump time.**
  Back and forward still work after F5 or a filter.
- **Ids, cleared on every filter and reload.** Simplest, but F5 loses the history.

**Recommended:** kept, capped and skipped.
**Chosen:** kept, capped and skipped.
**Why:** an id names the same commit in every list, so keeping it is safe. The cap bounds the
memory of a long session.

### Decision 6: How does Shift+arrow stop costing the whole selection?

- **`Selection` stores runs of rows.** Shift ranges, select-all, clone and the changed-row diff
  cost the number of runs. One type change, with the API unchanged.
- **Keep the `BTreeSet` and update it incrementally.** Shift steps get cheaper, but cloning the
  selection for the row flags and diffing it stay proportional to the selection.

**Recommended:** runs.
**Chosen:** runs.
**Why:** it fixes all three costs the issue names at their source, and every dialog that uses
`Selection` gains without changes. A model-based test guards the behaviour.

### Decision 7: How does the ref-label menu know a new open started?

- **A `ref-menu-opening` callback before `show`.** The menu is built once per open and is always
  current, as today.
- **Invalidate only after a reload or a ref switch.** No Slint change, but a fetch from another
  window would leave "FETCH_HEAD" greyed out until then.

**Recommended:** the callback.
**Chosen:** the callback.
**Why:** it keeps today's always-fresh menu and costs one line of Slint.

### Decision 8: How is the Log's reference cycle broken?

- **`Weak` where the loop closes.** The late-bound refresh and the file list's `on_current` hold
  `Weak`. Drop order does not matter, and dialogs opened without `run` (tests) are released too.
- **Clear the late-bound refresh in `finish`.** Small, but `finish` only runs from `run`, and the
  worker cycle through `on_current` remains.

**Recommended:** `Weak`.
**Chosen:** `Weak`.
**Why:** it breaks every loop the release test finds, whichever way the dialog closes.
