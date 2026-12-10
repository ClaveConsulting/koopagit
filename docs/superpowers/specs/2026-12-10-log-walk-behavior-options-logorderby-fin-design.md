# Log: Walk Behavior options, LogOrderBy, /findtext switches and the full filter menu

Issue: #81

## Goal

The Log dialog chooses and filters what it walks the way TortoiseGit does
(`docs/spec/spec-dialogs.md` §2.2 and §1.6). Five parts, in one branch:

1. **Walk Behavior** (`log.slint`, `log.rs`, `crates/koopagit-core/src/log.rs`): the menu gains
   "Follow renames", "Full history", a separator, "Compressed Graph" and "Show labeled commits
   only", after "First Parent" and "No merges". Each maps to upstream's git options or list
   filter, and is disabled where upstream disables it.
2. **Order** (`crates/koopagit-core/src/log.rs`, `log.rs`): the `LogOrderBy` setting picks
   `--topo-order`, `--date-order`, `--author-date-order` or git's default order.
3. **Command line** (`log.rs`): `/findtext`, `/findregex` and `/findtype:N` prefill and apply
   the filter, with `/findstring:`.
4. **Filter menu** (`log.slint`, `log.rs`, `crates/koopagit-core/src/history.rs`): gains "Tag
   Info", "Toggle filters" and "All". The ticked fields are saved in `SelectedLogFilters`.
5. **All Branches** (`log.slint`, `log.rs`): a three-state checkbox. Checked means all
   branches, the middle state means local branches or basic refs.

The mapping from the options to the walk's git arguments is a pure function with unit tests.

Out of scope: the Bug-IDs filter field (the Log has no bug-ID column, so upstream hides it too),
roll-up (collapse and expand) of hidden commits in the compressed graph, a settings page for
`LogOrderBy` (upstream has none either; it is a registry value only), and accelerator letters
inside the Walk Behavior menu.

The issue's line numbers are from commit 62a9153. #29, #36 and #47 have landed since. Each
point was re-checked against the current tree: the walk is still always `--topo-order`
(`Repo::log_cancellable`), the Walk Behavior popup still has two checkboxes, only `/findstring`
is read, only `UseRegexFilter` and `FilterCaseSensitively` are saved, and "All Branches" is a
two-state `CheckBox`.

## Upstream behaviour (read from TortoiseGit's source)

- `CLogDlg::OnBnClickedWalkBehaviour` (`LogDlg.cpp:3355`) builds the menu in this order: First
  Parent, No merges, Follow renames, Full history, separator, Compressed Graph, Show labeled
  commits only. "Follow renames" is enabled only when the dialog's path is a file. The button
  shows as pressed while any of the six is on.
- The six options live in members that start `false` / `0` (`LogDlg.h:235-250`). Upstream never
  writes them to the registry: every Log opens with all six off.
- Turning "Follow renames" on clears every all-branch mode (All, basic refs, local branches),
  unchecks "All Branches" and disables it, and disables "Show Whole Project"
  (`OnBnClickedFollowRenames`). The ref label's right-click entries "All", "All basic refs" and
  "All local branches" are greyed out while it is on (`LogDlg.cpp:1386-1391`). The Graph column
  is hidden while it is on (`CGitLogListBase::Refresh`).
- When the walk runs, `--follow` is dropped for a directory or no path, and a `--follow` walk
  drops every all-branch mode (`GitLogListBase.cpp:2670-2676`).
- `CGit::GetLogCmd` (`Git.cpp:1028`) passes `--full-history` with Full history, and `--parents`
  otherwise (TortoiseGit issue #3728). The order comes from `LogOrderBy`: 1 (the default)
  `--topo-order`, 2 `--date-order`, 3 `--author-date-order`, anything else no order option.
- "Compressed Graph" and "Show labeled commits only" are not git options. They set the list's
  `m_ShowFilter` (`OnBnClickedCompressedGraph`). Labeled commits keeps HEAD and every commit
  with a ref label whose kind the View > Labels menu shows. Compressed Graph also keeps merges
  (more than one parent) and fork points (more than one child among the loaded commits).
  Toggling a View > Labels entry reloads while either is on (`HandleShowLabels`).
- `LogCommand::Execute`: `/findtext` and `/findregex` are switches without a value. The regex
  choice starts from `UseRegexFilter`; `/findtext` turns it off, then `/findregex` turns it on.
  The choice is not saved. `/findtype` is a bitmask of filter fields (`GitLogListBase.h:58-71`).
- The filter menu (`LogDlg.cpp:2204-2310`): Subject, Messages, Paths, Authors, Emails, SHA-1,
  Refname, Tag Info, Notes, [Bug-IDs], separator, Toggle filters, All, separator, Use regular
  expression, Case-sensitive. "Toggle filters" sets the selection to `~selection & 0xFFFF`. "All"
  sets it to `0xFFFF`. Every choice in the menu writes `SelectedLogFilters`, default `0xFFFF`.
  The cue text lists every ticked field except Tag Info.
- "Tag Info" matches the text of each annotated tag that points at the commit: its name, tagger
  and message (`CLogDlgFilter`, `CGit::GetTagInfo`).
- "All Branches" (`OnBnClickedAllBranch`): a click on a checked or middle-state box unchecks it.
  A click on an unchecked box checks it (all branches). The click writes
  `LogDialog\AllBranch\<repo>` at once, so Logs opened afterwards start the same way.

## Part 1: Walk Behavior

### The menu

`walk-popup` in `log.slint` lists, in order:

1. "First Parent" (exists)
2. "No merges" (exists)
3. "Follow renames". Enabled only when the Log was opened for a single file, which is when
   `file_log` in `log.rs` is `Some`.
4. "Full history"
5. a separator line, as in the filter popup
6. "Compressed Graph"
7. "Show labeled commits only"

Items 6 and 7 are one setting with three values: `show-filter: int` (0 all commits, 1
compressed graph, 2 labeled commits only). Ticking one sets its value. Unticking it sets 0. So
ticking "Compressed Graph" while "Show labeled commits only" is on switches from 2 to 1.

Every toggle reloads the history, as First Parent and No merges do today. The "Walk Behavior"
button is `primary` while any of the six is on. None of the six is saved: every Log opens with
all of them off.

### Follow renames and the other controls

While "Follow renames" is on:

- The ref mode becomes HEAD (or the explicit range, if one is shown) when it was All, Local
  branches or Basic refs. The ref label shows the branch again, as after unchecking "All
  Branches".
- "All Branches" is unchecked and disabled. Alt+A does nothing.
- "Show Whole Project" is disabled. Its check stays as it was.
- The ref label menu shows "All", "All basic refs" and "All local branches" greyed out. The menu
  is built when it opens (the #47 callback), so it reads the current state.
- The Graph column has zero width and no graph is drawn (`draw_graph` false), as upstream hides
  it.

Turning it off enables "All Branches" and "Show Whole Project" again. The ref mode stays HEAD.

`LogOptions.follow` is set only when "Follow renames" is on, the Log is for a single file, and
"Show Whole Project" is unchecked. So with "Show Whole Project" checked the walk has no path and
does not follow, as upstream drops `--follow` without a file path.

### The walk options

`LogOptions` in `crates/koopagit-core/src/log.rs` gains three fields. `Default` keeps today's
behaviour, so the Sync dialog and Log actions that build `LogOptions` are unchanged:

```rust
pub struct LogOptions {
    // ... existing fields ...
    /// Walk Behavior "Follow renames" (`--follow`). Ignored unless `paths` holds one path.
    pub follow: bool,
    /// Walk Behavior "Full history" (`--full-history` instead of `--parents`).
    pub full_history: bool,
    /// `LogOrderBy`.
    pub order: LogOrder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogOrder {
    /// No order option: git's default, newest first by commit date.
    Default,
    #[default]
    Topo,
    Date,
    AuthorDate,
}

impl LogOrder {
    /// `LogOrderBy`: 1 topo, 2 date, 3 author date, any other value git's default.
    pub fn from_setting(value: u32) -> LogOrder;
}
```

### The mapping: a pure function

```rust
/// How [`Repo::log_cancellable`] walks for `options`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalkCommand {
    /// The incremental gix walk (`Repo::topo_walk`).
    Plain,
    /// `git <args>`: one commit per output line, the id first, then the
    /// parents git lists when `args` holds `--parents`.
    Git(Vec<String>),
}

pub fn walk_command(options: &LogOptions) -> WalkCommand;
```

Rules, in this order:

1. `follow` counts only when `options.paths.len() == 1`. A following walk drops `all_branches`
   and `revs` (upstream: "follow does not work with all branches").
2. **Plain** when there are no paths, `no_merges` is off, there is no range, no `revs`, no
   `until`, the order is `Topo` and the walk does not follow. This is today's condition plus the
   order. Full history needs no check: without paths it changes nothing.
3. Otherwise **Git**. A following walk runs `git log`, because `git rev-list` rejects
   `--follow`. Every other walk runs `git rev-list`, as today. The arguments, in upstream's
   order:

   | Argument | When |
   |---|---|
   | `log --no-show-signature --format=%H %P` | following, with `--parents` |
   | `log --no-show-signature --format=%H` | following, with Full history |
   | `rev-list` | not following |
   | `--all` | `all_branches` |
   | the `revs` (`--branches`, ...) | not `all_branches` and `revs` is not empty |
   | `--first-parent` | `first_parent` |
   | `--no-merges` | `no_merges` |
   | `--full-history`, else `--parents` | `full_history` |
   | `--follow` | following |
   | `--max-age=<since>` | `since` |
   | `--min-age=<until>` | `until` |
   | `-n<limit>` | `limit` |
   | `--topo-order` / `--date-order` / `--author-date-order` / nothing | `order` |
   | `--end-of-options` and the range or `HEAD` | not `all_branches` and `revs` is empty |
   | `--` and the paths | always |

   `--no-show-signature` keeps a `log.showSignature` config from adding lines to the output. The
   `%H %P` format prints the same "id parents" line that `rev-list --parents` prints.

`log_cancellable` calls `walk_command`. For `Plain` it runs `log_plain` as today. For `Git` it
keeps today's check: with no range, no `revs` and no all-branch mode, an unborn HEAD gives no
commits. Then it runs the command with `run_cancellable` and reads each line with a pure parser:

```rust
/// `id parent parent ...` lines; empty lines skipped.
pub(crate) fn parse_walk_output(out: &str) -> Vec<(String, Vec<String>)>;
```

### Which parents an entry lists

- With `--parents` (Full history off), an entry's `parents` are the ones git lists. With paths
  these are rewritten parents: the nearest ancestors that touch the paths. The graph of a file's
  Log connects its commits, as upstream draws it.
- With `first_parent`, only the first listed parent is kept. Git prints every parent even with
  `--first-parent`, and the plain walk already keeps only the first.
- With Full history, parents are read from the commit object, as today.

The Log's actions that use `parents` (Parent 1 and Parent 2 jumps, the merge marks, "Compare
with previous revision") therefore see the rewritten parents in a path-limited Log, as upstream's
`m_ParentHash` does.

### Compressed Graph and Show labeled commits only

These filter the loaded list. They do not change the walk. In
`crates/koopagit-core/src/history.rs`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShowFilter {
    #[default]
    All,
    /// "Compressed Graph": labeled commits, merges and fork points.
    Compressed,
    /// "Show labeled commits only".
    Labeled,
}

/// The entries `filter` keeps, in order, each with the parents its graph
/// row draws: its nearest kept ancestors, first reached first.
pub fn show_filter(
    entries: Vec<LogEntry>,
    filter: ShowFilter,
    head: Option<&str>,
    label_shown: &dyn Fn(RefKind) -> bool,
) -> (Vec<LogEntry>, Vec<Vec<String>>);
```

- An entry is kept when it is HEAD, or has a ref label of a kind `label_shown` accepts. With
  `Compressed` it is also kept when it lists more than one parent, or when more than one loaded
  entry lists it as a parent. The "Working tree changes" row is always kept.
- `ShowFilter::All` keeps every entry, and each graph parent list equals the entry's `parents`.
- An entry's own `parents` stay as loaded, so actions on a kept commit act on its real parents.
  Only the graph uses the rewritten list. The graph parents of a kept entry are found by walking
  its `parents` through dropped entries until kept entries are reached. Parents outside the
  loaded list stay as they are (the graph treats them as today).

`load_history` in `log.rs` gets the filter and the View > Labels state in `HistoryReq`, calls
`show_filter` after the walk and after the working-tree row is inserted, and builds the graph
from the graph parents. While the filter is not `All`, toggling a View > Labels entry reloads
the history instead of only redrawing.

## Part 2: the order

`build` in `log.rs` reads `LogOrderBy` once (`settings.dword("LogOrderBy", 1)`) and passes
`LogOrder::from_setting` in every `LogOptions` the Log builds. Only `Topo` uses the incremental
gix walk. The other orders run `git rev-list` with their option, and git stops at `-n` and
`--max-age` itself.

## Part 3: the command line

In `build`, after the filter settings are read:

- `/findstring:<text>` sets the filter text (as today).
- The regex choice starts from `UseRegexFilter`. `inv.has("findtext")` turns it off, then
  `inv.has("findregex")` turns it on. Both are switches: a value after them is ignored.
- `/findtype:N` with N > 0 sets the filter fields from N's bits for this Log only, through
  `FilterFields::from_bits`. `/findtype:0` sets every field (the automation table's "0 = all").
  Without `/findtype`, the fields come from `SelectedLogFilters`.
- None of these is saved. The "options as last saved" value in `on_filter_edited` starts from
  the settings, not from the dialog, so today a `/findregex` would be written on the first
  keystroke. It now starts from the dialog's values after the switches. Only a click on "Use
  regular expression" or "Case-sensitive" writes them, as upstream does.
- When the text is not empty, the Log filters the first loaded history with it. This already
  happens: the first load ends in `request_filter`.

## Part 4: the filter menu

### Fields as upstream's bitmask

`FilterFields` in `history.rs` gains `tag_info: bool` and keeps the bits it does not show:

```rust
pub struct FilterFields {
    // ... existing fields ...
    /// Annotated tag text (`LOGFILTER_ANNOTATEDTAG`).
    pub tag_info: bool,
    /// Bits of `SelectedLogFilters` no field shows (Bug-IDs, unused bits),
    /// kept so saving does not lose them.
    pub other_bits: u32,
}

impl FilterFields {
    pub const ALL_BITS: u32 = 0xFFFF;
    pub fn from_bits(bits: u32) -> FilterFields;
    pub fn bits(self) -> u32;
    /// "Toggle filters": `!bits & 0xFFFF`.
    pub fn toggled(self) -> FilterFields;
}
```

The bits: Messages `0x1`, Paths `0x2`, Authors `0x4`, SHA-1 `0x8`, Subject `0x40`, Refname
`0x80`, Emails `0x100`, Notes `0x200`, Tag Info `0x400`. Every other bit goes to `other_bits`.
`from_bits(b).bits() == b` for every `b`. `FilterFields::default()` stays as it is; only the
Log's starting value changes (below).

### The popup

`filter-popup` lists: Subject, Messages, Paths, Authors, Emails, SHA-1, Refname, Tag Info,
Notes, separator, "Toggle filters", "All", separator, "Use regular expression",
"Case-sensitive". "Toggle filters" and "All" are plain rows that act on click, not checkboxes.
The popup stays open after them, as it does after a checkbox. They call new callbacks
`filter-toggle-fields()` and `filter-all-fields()`. `log.rs` sets the field properties from
`toggled()` or `from_bits(ALL_BITS)`, then runs the same path as a field checkbox
(`filter-edited`). The cue text is unchanged: it lists the ticked fields without Tag Info, as
upstream.

### Saving

- The Log starts with `FilterFields::from_bits(settings.dword("SelectedLogFilters", 0xFFFF))`,
  unless `/findtype` is given. A first-time user therefore filters every field, as in
  TortoiseGit. Today's start (no Emails, Paths or Notes) goes.
- A click on a field, "Toggle filters" or "All" writes `SelectedLogFilters` at once with
  `bits()`. `log.rs` keeps the current `other_bits` in the state, so a saved Bug-IDs bit
  survives.
- Typing never writes it.

### Tag Info

`LogMatcher::matches` takes a fourth input, the commit's tag text (`Option<&str>`), and
`FilterFields::tag_info` matches it like Notes. `LogMatcher::needs_tag_info()` says when it is
needed.

The text comes from one `git for-each-ref refs/tags` run per loaded history, on the filter
worker, the first time a filter needs it. It is kept with the paths and notes cache (the #36
`ExtraCache`) and cleared with it on a reload. Only annotated tags count (a non-empty
`%(*objectname)`), keyed by the commit they peel to. Each tag adds:

```
tag <name>
tagger <name> <email>

<message>
```

Several tags on one commit are joined with a blank line. The parser is a pure function in
`history.rs` with unit tests, and `Repo::tag_infos()` runs git and calls it.

## Part 5: All Branches

- The checkbox is drawn like `TriCheck` in `remote_widgets.slint`: a filled square for the
  middle state. The Log uses its own click rule, so the build either adds a click-rule property to
  that component or adds a Log variant with the same look. `log.slint` replaces
  `all-branches: bool` with `all-branches-state: int` (0 unchecked, 1 checked, 2 middle).
- The state follows the ref mode: All gives 1, Local branches and Basic refs give 2, every
  other mode gives 0. `apply_mode` and `build` set it wherever they set `all_branches` today.
- A click, or Alt+A: from 1 or 2 to 0 (ref mode HEAD), from 0 to 1 (ref mode All). Then the
  history reloads, and `LogDialog\AllBranch\<repo>` is written at once (0, 1, 2 local, 3 basic,
  as `finish` writes today). `finish` keeps writing it on close.
- Disabled while "Follow renames" is on (Part 1).

## Tests

Unit tests (pure, no repository):

- `walk_command`: Plain for today's plain case; each option adds its argument in the table's
  order; Full history replaces `--parents`; each order gives its option and `Default` gives
  none; a non-topo order is never Plain; `follow` with one path gives the `git log` command with
  `--follow`, drops `--all` and `revs`, and keeps the range; `follow` with zero or two paths is
  ignored.
- `LogOrder::from_setting`: 1, 2, 3 and other values.
- `parse_walk_output`: ids alone, ids with parents, empty lines.
- `show_filter`: on a fixture list with merges, forks, tags, a branch and HEAD. `All` changes
  nothing. `Labeled` keeps HEAD and labeled commits, and drops a label whose kind is hidden.
  `Compressed` also keeps merges and fork points. Graph parents skip dropped commits and are
  deduplicated. A kept entry's own `parents` are unchanged. The working-tree row is kept.
- `FilterFields`: `from_bits(b).bits() == b` over a range of values, including `0x20`
  (Bug-IDs) and `0xFFFF`; `toggled` gives `!b & 0xFFFF`; each named bit sets its field.
- The tag text parser: an annotated tag, a lightweight tag (ignored), two tags on one commit.
- `LogMatcher`: Tag Info matches the tag text only when ticked.

Repository tests (temporary repos, as the existing `log.rs` tests):

- Follow: a file renamed, then changed. A Log of the new name with `follow` lists all three
  commits; without it, two.
- Full history and `--parents`: a path-limited Log, with no limit, over a history where commits
  that do not touch the path sit between ones that do. Without Full history, every listed parent
  is itself an entry of the Log. With Full history, each entry's parents equal the commit
  object's.
- Date order: two branches with interleaved commit dates give `git log --date-order`'s order.
- First Parent on the `rev-list` path lists one parent per entry.

Dialog tests (`open_for_test`, as existing Log dialog tests):

- "Follow renames" disabled when the Log is for a directory, enabled for a file.
- Turning it on resets an All mode to HEAD, sets the All Branches state to 0 and disables the
  box.
- The All Branches state is 2 for Local branches and Basic refs, and a click from 2 gives 0.
- A field click, "Toggle filters" and "All" write `SelectedLogFilters`, and a saved `0x20`
  survives a click on another field.
- `/findtype:4` ticks only Authors and writes nothing. `/findregex` turns regex on and writes
  nothing.

## Documentation

- `docs/spec/spec-dialogs.md` §2.2: "Compressed Graph" is a list filter (labeled commits, merges
  and fork points), not `--simplify-by-decoration`. §1.6: `/findtext` and `/findregex` are
  switches without a value.
- `docs/divergences.md`, section "Log, RefLog, Browse References, Reset", three new rows:
  - **`/findtype`.** TortoiseGit applies `/findtype` to the first filter only. Its menu keeps
    showing the saved fields, and the next re-filter uses the saved fields. KoopaGit shows the
    `/findtype` fields in the menu and uses them until the person changes the menu, which then
    saves them. Reason: upstream's results change while typing, with no visible cause.
  - **Tag Info text.** TortoiseGit's tag text includes the tagger date in the Log's date format.
    KoopaGit's has the tag name, tagger name, email and message, without the date. Reason: the
    worker has no date format, and searching a formatted date is not what the field is for.
  - **Compressed Graph roll-up.** TortoiseGit's commit menu offers "Toggle roll-up" while
    Compressed Graph is on, to show or hide the commits between two kept ones. KoopaGit has no
    such entry: hidden commits stay hidden until the option is turned off. Reason: roll-up is
    not implemented in KoopaGit (as the RefLog row already records).

## To-dos

None.

## Decisions

### Decision 1: Are the Walk Behavior options saved?

- **Not saved.** Every Log opens with all six off, as upstream's members start.
- **Saved per repository.** A person's choice survives a new Log, but no TortoiseGit user
  expects it.

**Recommended:** not saved.
**Chosen:** not saved.
**Why:** the issue asks to save them "the way upstream saves them", and upstream does not save
them at all (`LogDlg.h:235-250`, no `CRegDWORD`).

### Decision 2: What do "Compressed Graph" and "Show labeled commits only" do?

- **Filter the loaded list, as upstream.** Keep HEAD, labeled commits and, for Compressed
  Graph, merges and fork points.
- **Pass `--simplify-by-decoration` to git.** Fewer commits read, but git keeps different
  commits (it ignores the View > Labels state and keeps decorated commits only).

**Recommended:** filter the loaded list.
**Chosen:** filter the loaded list.
**Why:** upstream sets `m_ShowFilter`, never `LOG_INFO_SIMPILFY_BY_DECORATION`, from these
items, so only the list filter gives the same rows.

### Decision 3: How is the graph drawn when commits are hidden?

- **Through the nearest kept ancestors.** Each kept commit's lane joins the kept commits it
  descends from, and its own `parents` stay real for actions.
- **Only direct parents.** Simplest, but most lanes end in the air because the parents are
  hidden.

**Recommended:** the nearest kept ancestors.
**Chosen:** the nearest kept ancestors.
**Why:** a compressed graph exists to show how branches and merges connect; lanes that end at
every hidden commit show nothing.

### Decision 4: Which parents does an entry list after `--parents`?

- **The parents git lists.** In a path-limited Log they are the rewritten parents, as upstream
  stores them, and the graph connects.
- **The commit object's parents, as today.** `--parents` is passed but its output is ignored.

**Recommended:** the parents git lists.
**Chosen:** the parents git lists.
**Why:** `--parents` is in upstream's command for exactly this (TortoiseGit issue #3728).
Passing it and ignoring the result would map the option without its effect.

### Decision 5: How does "Follow renames" walk?

- **`git log --follow` for following walks only.** Every other walk keeps `git rev-list`.
- **`git log` for every git walk.** One command shape, but every walk becomes sensitive to
  `log.*` config.
- **The gix walk with rename detection.** No git process, but it means writing rename tracking.

**Recommended:** `git log --follow` for following walks only.
**Chosen:** `git log --follow` for following walks only.
**Why:** `git rev-list` rejects `--follow` (checked with git 2.x), and only following walks need
`git log`. They are always single-file Logs. `--no-show-signature` and a fixed `--format` keep
the output to one "id parents" line per commit.

### Decision 6: How does `LogOrderBy` reach the walk?

- **Only `Topo` uses the gix walk.** Other orders run `git rev-list` with their option.
- **Teach the gix walk date and author-date order.** Keeps the incremental walk for every order,
  at the cost of a second ordering algorithm and its tests.

**Recommended:** only `Topo` uses the gix walk.
**Chosen:** only `Topo` uses the gix walk.
**Why:** topo is the default and stays fast. Git already stops at `-n` and `--max-age` for the
others, so their Logs still stop early.

### Decision 7: What does `/findtype` do to the filter menu?

- **Its fields replace the menu's ticks for this Log, unsaved.** What the menu shows is what
  filters.
- **Upstream's way.** The first filter uses `/findtype`, while the menu shows the saved fields
  and the next re-filter uses them.

**Recommended:** replace the ticks for this Log.
**Chosen:** replace the ticks for this Log.
**Why:** upstream's results change on the first keystroke with no visible cause. The divergence
is recorded in `docs/divergences.md`.

### Decision 8: What does a first-time Log filter?

- **Every field (`0xFFFF`), upstream's default for `SelectedLogFilters`.**
- **Today's fields** (no Emails, Paths, Notes or Tag Info).

**Recommended:** every field.
**Chosen:** every field.
**Why:** the setting now exists with upstream's name, so it takes upstream's default. Paths and
Notes load in chunks on the filter worker since #36, so the cost stays off the UI thread.

### Decision 9: Where does the Tag Info text come from?

- **One `git for-each-ref refs/tags` per loaded history, on the filter worker, when first
  needed.**
- **A `git cat-file` per tagged commit while filtering.** Simple, but one process per tag.

**Recommended:** one `for-each-ref` per loaded history.
**Chosen:** one `for-each-ref` per loaded history.
**Why:** one process covers every tag. It lives in the cache #36 already clears on a reload.

### Decision 10: How is the three-state "All Branches" checkbox built?

- **Reuse `TriCheck`'s look with the Log's click rule.** Same drawing as the three-state
  boxes in other dialogs.
- **Keep the two-state `CheckBox` and show the middle state only in the ref label.** No new
  widget, but it is not upstream's control.

**Recommended:** reuse `TriCheck`'s look.
**Chosen:** reuse `TriCheck`'s look.
**Why:** the issue asks for upstream's tri-state box, and the workspace already draws one.
