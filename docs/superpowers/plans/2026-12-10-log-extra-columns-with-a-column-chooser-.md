# Plan: Log extra columns with a column chooser, the missing View menu entries, and the Dialogs 1 display settings

**Goal:** the Log shows TortoiseGit's extra columns with a column chooser, the three missing View
menu entries, Gravatar, and honours the Dialogs 1 display settings that are saved but not read.

**Spec:** `docs/superpowers/specs/2026-12-10-log-extra-columns-with-a-column-chooser--design.md`

## Drift

- `build` returns the `finish` closure, but only `run` calls it, and `open_for_test_with` drops
  it. The dialog tests that check what closing writes need it, so a test entry point
  `open_for_test_finish` returns the dialog and its `finish`.
- Today's Log date is `YYYY-MM-DD HH:MM` in the commit's own offset (`short_datetime`). The spec
  replaces it for the Log only; Sync, RefLog, Browse References and the viewers keep
  `short_datetime`.
- The spec names no home for the SVN Rev parser. It goes in `logcolumns.rs` beside the cell
  helpers, as `svn_rev(message) -> String`.
- `git diff-tree --stdin` names no commit whose diff is empty, so the spec's arguments would
  give an empty commit the failure mark. `actions_args` adds `--always`, so such a commit gets
  an empty set.
- `relative_time` stays for the other dialogs, as the spec says; `LogActions` gains a
  `date: Option<DateFormat>` used by the Log's "Copy to clipboard", replacing `relative_dates`.
- `message_cell`, `ref_chips`, `ChipText` and a `parse_upstreams` helper live in `logcolumns.rs`
  beside `svn_rev`, not in `log.rs`. The upstream map holds `(remote, branch)` per local branch,
  not a ref name, so a remote name with a `/` splits correctly against the remote list.
- `hide-paths` is two two-way bound checkbox properties, `hide-unrelated` and `gray-unrelated`
  (at most one is checked); `log.rs` turns them into the 0/1/2 value. A Slint checkbox loses a
  one-way `checked` binding on its first click.
- The Gravatar test counts requests through `gravatar::REQUESTS` (hidden from the docs) and
  points `GravatarUrl` at a closed local port, so no test reaches the network.

## Global constraints

- Column indexes, headers and defaults exactly as the spec's table; default mask `0x30F1`.
- Saved keys: `StatusColumns\Version`, `StatusColumns\logloglistVersion` (both `6`),
  `StatusColumns\logloglist`, `StatusColumns\logloglist_Width` (8 uppercase hex digits per index,
  `7FFFFFFF` default), `StatusColumns\logloglist_Order` (2 uppercase hex digits per index).
  Written only in `finish`.
- Widths clamp to 20..=2000 px. Defaults: SHA-1 80, Actions 90, Author 140, Date 130, Email 180,
  Commit Name 140, Commit Email 180, Commit Date 130, Bug-ID 80, SVN Rev 70; Graph from the lanes.
- Actions bits: `1` modified, `2` added, `4` deleted, `8` renamed, `16` conflicted; `-1` loading,
  `-2` failed. Up to 100 ids per request. Threshold `extras::SIMILARITY`.
- View menu labels exactly: "Hide Unrelated Changed Paths", "Gray Unrelated Changed Paths",
  "Show Unversioned Files", "Labels", "Gravatar". `hide-paths` starts at 2 and is never saved.
- Gravatar: never fetched or read while the check is off. 500 ms wait, 7-day cache, curl with the
  spec's exact arguments, 80 × 80 px box. Default URL
  `https://gravatar.com/avatar/%HASH%?d=identicon`.
- Relative words: `Years ago`, `Months ago`, `Weeks ago`, `Days ago`, `Hours ago`,
  `minutes ago`, `Seconds ago`, `1 Second ago`.
- "Are you sure to reset columns?" with Yes and No in the notice bar. "Could not get rev count".
- Every change ends with `cargo fmt --check`, clippy with `-D warnings`, and `cargo test`.

## File list

- `crates/koopagit-core/src/bugtraq.rs`: `bug_ids`, `has_bug_id_column`.
- `crates/koopagit-core/src/log.rs`: `Actions`, `actions_args`, `parse_actions`,
  `Repo::commit_actions`; `LogOptions::mailmap` and the walk's mapping.
- `crates/koopagit-core/Cargo.toml`: the gix `mailmap` feature.
- `crates/koopagit-dialogs/src/logcolumns.rs` (new): `LogColumn`, `Availability`, `ColumnState`,
  `svn_rev`.
- `crates/koopagit-dialogs/src/gravatar.rs` (new): hash, address, cache and the fetch.
- `crates/koopagit-dialogs/src/format.rs`: `DateFormat`, `local_offset`.
- `crates/koopagit-dialogs/src/filelist.rs`: `abbreviated_rename`, `path_text` reads the setting.
- `crates/koopagit-dialogs/src/log.rs`: the wiring of every part, `details_text`, `describe_args`,
  `message_cell`, `ref_chips`, `is_related`, the actions and picture workers.
- `crates/koopagit-dialogs/src/logactions.rs`: the copy's date format.
- `crates/koopagit-dialogs/src/settings/pages.rs`: "Enable log cache" removed.
- `crates/koopagit-dialogs/Cargo.toml`, `Cargo.lock`: `chrono`, `sys-locale`, `sha2`, `md-5`,
  `image`.
- `crates/koopagit-ui/ui/log.slint`: header and cell repeaters, chooser, View menu, Gravatar box,
  fonts, `labels-right`, `attached` chips.
- `crates/koopagit-ui/ui/common.slint`: `FileList` font properties and kind 7.
- `crates/koopagit-dialogs/tests/log_columns_live.rs`, `log_view_live.rs`: dialog tests.
- `docs/spec/spec-dialogs.md`, `docs/spec/spec-settings-remote.md`, `docs/divergences.md`.

## Tasks

### Task 1: the commit data: actions, Bug-IDs and mailmap

Deliverable: the core can list each commit's A/M/D/R/C marks, a message's Bug-IDs, and walk with
the mailmap; the Log walks with `UseMailmap`.
Spec: Part 1 "Bug-ID extraction", Part 2 "Where the marks come from" (core), Part 5 "Names and
emails". Files: `bugtraq.rs`, core `log.rs`, core `Cargo.toml`, dialogs `log.rs` (one option).
Produces: `Actions` (`u8` bits, `MODIFIED`, `ADDED`, `DELETED`, `RENAMED`, `CONFLICTED`),
`actions_args(u32) -> Vec<String>`, `parse_actions(&str) -> HashMap<String, Actions>`,
`Repo::commit_actions(&[&str]) -> Result<HashMap<String, Actions>>`,
`BugTraq::bug_ids(&str) -> Vec<String>`, `BugTraq::has_bug_id_column() -> bool`,
`LogOptions::mailmap: bool`.

### Task 2: the columns, the column chooser and the Actions marks

Deliverable: the revision list draws the columns of a `ColumnState`, with resize, move, the
right-click chooser, "Reset columns", the saved `StatusColumns` values, and Actions marks loaded
in the background for drawn rows.
Spec: Part 1 (all), Part 2 (all), Tests (column and actions items), Documentation (Actions
column, Message column width, Reset columns rows; §2.2.1).
Files: `logcolumns.rs`, `lib.rs`, `log.rs`, `log.slint`, `tests/log_columns_live.rs`, docs.
Produces: `ColumnState` and `LogColumn` as the spec lists; `svn_rev(&str) -> String`;
`LogRow` fields `actions`, `email`, `commit-name`, `commit-email`, `commit-date`, `bug-id`,
`svn-rev`; `open_for_test_finish(workdir, paths, invocation, settings) -> (LogDialog, Finish)`.

### Task 3: dates and fonts

Deliverable: the Log's dates follow `LogDateFormat`, `UseSystemLocaleForDates` and
`RelativeTimes` in the machine's zone; the message pane, and optionally the lists, use
`LogFontName` and `LogFontSize`.
Spec: Part 5 "Font", "Dates". Files: `format.rs`, `log.rs`, `logactions.rs`, `sync.rs` (its
`LogActions`), `log.slint`, `common.slint`, dialogs `Cargo.toml`, docs (Dates row).
Produces: `DateFormat { short, system_locale, relative, locale }` with `from_settings` and
`format(time, offset, now)`; `local_offset(time) -> i32`.

### Task 4: the message pane: asterisk, describe and branch revision number

Deliverable: the pane shows `* ` prefixes, the `Describe:` line and `Branch RevNo` as set.
Spec: Part 5 "Message pane". Files: `log.rs`, docs (Describe row).
Produces: `DetailsOptions { asterisk, date }`, `details_text(e, &DetailsOptions, notes,
describe, rev_no)`, `DescribeOptions` and `describe_args`.

### Task 5: the Message column: full message, labels on the right, symbolized refs

Deliverable: the Message cell follows `FullCommitMessageOnLogLine`,
`DrawTagsBranchesOnRightSide` and `SymbolizeRefNames`.
Spec: Part 5 "The Message column". Files: `log.rs`, `log.slint`, docs (Symbolized row).
Produces: `message_cell(e, full) -> String`; `ref_chips(...) -> Vec<ChipText>`; the history
message carries `upstreams: HashMap<String, String>` and the remote count.

### Task 6: abbreviated renamings and the hidden log cache option

Deliverable: file lists show `{old => new}` with `AbbreviateRenamings`; Dialogs 1 no longer
shows "Enable log cache".
Spec: Part 5 "File names", "`EnableLogCache`". Files: `filelist.rs`, `settings/pages.rs`, docs
(§1.7, Settings dialog row).
Produces: `abbreviated_rename(old, new) -> String`.

### Task 7: the View menu's unrelated paths and unversioned files

Deliverable: Hide/Gray Unrelated Changed Paths and Show Unversioned Files act on the changed-files
list.
Spec: Part 3 (all but Gravatar). Files: `log.rs`, `log.slint`, `common.slint`,
`tests/log_view_live.rs`, docs (Unrelated row; §2.2 View menu).
Produces: `PathFilter { path, is_dir }`, `is_related(path, old_path, &[PathFilter]) -> bool`;
`LogReq` fields `hide_paths`, `filter`, `unversioned`.

### Task 8: Gravatar

Deliverable: the View menu's "Gravatar" check shows the author's picture beside the message
pane, fetched off the UI thread and cached, and never fetched while off.
Spec: Part 4 (all), Part 3 item 8. Files: `gravatar.rs`, `lib.rs`, `log.rs`, `log.slint`,
dialogs `Cargo.toml`, `tests/log_view_live.rs`, docs (Gravatar row; §2.2).
Produces: `email_hash`, `avatar_url`, `cache_path`, `cache_fresh`, `fetch(email, url, md5,
stale) -> Option<SharedPixelBuffer<Rgba8Pixel>>`.

## Spec coverage

Part 1: Task 2 (Bug-ID parsing in Task 1). Part 2: Tasks 1 and 2. Part 3: Tasks 7 and 8.
Part 4: Task 8. Part 5: Font and Dates Task 3; Message pane Task 4; Message column Task 5;
File names and `EnableLogCache` Task 6; mailmap Task 1. Tests: in each task. Documentation: with
the task that builds each item.
