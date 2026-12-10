# Plan: Log Walk Behavior options, LogOrderBy, /findtext switches and the full filter menu

**Goal:** the Log chooses and filters what it walks the way TortoiseGit does: four new Walk
Behavior entries, `LogOrderBy`, the `/findtext`, `/findregex` and `/findtype` switches, the full
filter menu saved in `SelectedLogFilters`, and a three-state "All Branches" box.

**Spec:** `docs/superpowers/specs/2026-12-10-log-walk-behavior-options-logorderby-fin-design.md`

## Drift

- The workspace has three `TriCheck` components (`settings.slint`, `refs.slint`,
  `remote_widgets.slint`). The build extends the exported one in `remote_widgets.slint` with a
  click-rule property, as the spec allows.
- The core test `rev_list_failure_keeps_the_git_error` checks that the failing command starts with
  `rev-list --topo-order`. The spec's argument table moves the order option near the end, so the
  test now checks for `rev-list` and `--topo-order` separately.
- A Slint `CheckBox` that sets its own `checked` breaks a one-way binding. So "Compressed Graph"
  and "Show labeled commits only" are two booleans that untick each other, and `show-filter` is
  an output property derived from them (0, 1 or 2), as the spec describes it.
- The Follow renames toggle, the All Branches click and the filter-field clicks get their own
  callbacks (`follow-renames-toggled`, `all-branches-toggled(int)`, `filter-field-clicked`),
  because each must do more than the shared `refresh` or `filter-edited`.

## Global constraints

- Menu labels exactly: "First Parent", "No merges", "Follow renames", "Full history", separator,
  "Compressed Graph", "Show labeled commits only".
- Filter menu exactly: Subject, Messages, Paths, Authors, Emails, SHA-1, Refname, Tag Info, Notes,
  separator, "Toggle filters", "All", separator, "Use regular expression", "Case-sensitive".
- `LogOrderBy`: 1 (default) topo, 2 date, 3 author date, any other value no order option.
- `SelectedLogFilters` default `0xFFFF`. Bits: Messages `0x1`, Paths `0x2`, Authors `0x4`, SHA-1
  `0x8`, Subject `0x40`, Refname `0x80`, Emails `0x100`, Notes `0x200`, Tag Info `0x400`.
  `from_bits(b).bits() == b`. Toggle is `!bits & 0xFFFF`.
- `LogDialog\AllBranch\<repo>`: 0 none, 1 all, 2 local, 3 basic. Written on the click and on close.
- The six Walk Behavior options are never saved. `/findtext`, `/findregex`, `/findtype` are never
  saved. Typing never writes any setting.
- `LogOptions::default()` keeps today's walk, so Sync and the Log actions do not change.
- Every change ends with `cargo fmt --check`, clippy with `-D warnings`, and `cargo test`.

## File list

- `crates/koopagit-core/src/log.rs`: `LogOptions` fields `follow`, `full_history`, `order`;
  `LogOrder`; `WalkCommand` and `walk_command`; `parse_walk_output`; `log_cancellable` runs them.
- `crates/koopagit-core/src/history.rs`: `ShowFilter` and `show_filter`; `FilterFields` bits,
  `tag_info`, `other_bits`; `LogMatcher` tag text; the tag text parser and `Repo::tag_infos`.
- `crates/koopagit-ui/ui/remote_widgets.slint`: `TriCheck` click-rule property.
- `crates/koopagit-ui/ui/log.slint`: Walk Behavior popup, three-state All Branches, filter popup.
- `crates/koopagit-dialogs/src/log.rs`: the dialog wiring, the history request, the filter worker's
  tag cache, the command-line switches, and the test entry point with paths, switches and settings.
- `crates/koopagit-dialogs/tests/log_walk_live.rs`: dialog tests for Part 1 and Part 5.
- `crates/koopagit-dialogs/tests/log_filter_menu_live.rs`: dialog tests for Part 3 and Part 4.
- `docs/spec/spec-dialogs.md`, `docs/divergences.md`: the documentation section of the spec.

## Tasks

### Task 1: the walk options and their git arguments

Deliverable: `LogOptions` gains `follow`, `full_history` and `order`, and `log_cancellable` walks
through the pure `walk_command` mapping, reading git's listed parents.

Spec: Part 1 "The walk options", "The mapping: a pure function", "Which parents an entry lists";
Part 2 (core side); Tests: the `walk_command`, `LogOrder::from_setting`, `parse_walk_output` unit
tests and the four repository tests.

Files: `crates/koopagit-core/src/log.rs`.

Produces: `LogOrder` (`Default`, `Topo` default, `Date`, `AuthorDate`) with
`LogOrder::from_setting(u32) -> LogOrder`; `WalkCommand::{Plain, Git(Vec<String>)}`;
`walk_command(&LogOptions) -> WalkCommand`; `parse_walk_output(&str) -> Vec<(String,
Vec<String>)>` (crate-private). With `--parents`, the entry lists git's parents; with
`first_parent`, only the first.

### Task 2: the list filter, filter bits and tag text in the core

Deliverable: the pure pieces the dialog needs for Compressed Graph, labeled commits only,
`SelectedLogFilters` and Tag Info.

Spec: Part 1 "Compressed Graph and Show labeled commits only"; Part 4 "Fields as upstream's
bitmask" and "Tag Info"; Tests: `show_filter`, `FilterFields`, tag text parser and `LogMatcher`
unit tests.

Files: `crates/koopagit-core/src/history.rs`; `crates/koopagit-dialogs/src/log.rs` only to pass
`None` as the new fourth `matches` input and fill the two new fields, so the tree builds.

Produces: `ShowFilter::{All, Compressed, Labeled}`; `show_filter(entries, filter, head,
label_shown) -> (Vec<LogEntry>, Vec<Vec<String>>)`; `FilterFields::{ALL_BITS, from_bits, bits,
toggled}`, fields `tag_info` and `other_bits`; `LogMatcher::matches(e, paths, notes, tag)` and
`LogMatcher::needs_tag_info()`; `TAG_INFO_FORMAT`, `parse_tag_infos(&str) -> HashMap<String,
String>`; `Repo::tag_infos() -> Result<HashMap<String, String>>`.

### Task 3: Walk Behavior menu, order and three-state All Branches in the Log

Deliverable: the Log shows and applies the four new Walk Behavior entries, honours
`LogOrderBy`, and draws "All Branches" as a three-state box with upstream's click rule.

Spec: Part 1 "The menu", "Follow renames and the other controls", Compressed Graph wiring in
`load_history`; Part 2; Part 5; Tests: the first three dialog tests; Documentation: the §2.2
note and the "Compressed Graph roll-up" divergence row.

Files: `crates/koopagit-ui/ui/remote_widgets.slint`, `crates/koopagit-ui/ui/log.slint`,
`crates/koopagit-dialogs/src/log.rs`, `crates/koopagit-dialogs/tests/log_walk_live.rs`,
`docs/spec/spec-dialogs.md`, `docs/divergences.md`.

Produces: Log properties `follow-renames`, `follow-enabled`, `full-history`, `compressed-graph`,
`labeled-only`, `show-filter` (out), `all-branches-state`, `all-branches-enabled`; callbacks
`follow-renames-toggled()` and `all-branches-toggled(int)`; `TriCheck.clear-first`;
`log::open_for_test_with(workdir, paths, invocation, settings)` for the dialog tests.

### Task 4: the full filter menu and the /find switches

Deliverable: the filter menu gains Tag Info, "Toggle filters" and "All"; field choices are saved
in `SelectedLogFilters`; `/findtext`, `/findregex` and `/findtype:N` set the filter for this Log
only; Tag Info text is read once per loaded history on the filter worker.

Spec: Part 3; Part 4 "The popup", "Saving", "Tag Info" (dialog side); Tests: the last two dialog
tests; Documentation: the §1.6 note and the `/findtype` and Tag Info divergence rows.

Files: `crates/koopagit-ui/ui/log.slint`, `crates/koopagit-dialogs/src/log.rs`,
`crates/koopagit-dialogs/tests/log_filter_menu_live.rs`, `docs/spec/spec-dialogs.md`,
`docs/divergences.md`.

Produces: Log properties `filter-tag-info`; callbacks `filter-field-clicked()`,
`filter-toggle-fields()`, `filter-all-fields()`.

## Spec coverage

- Part 1 menu, Follow renames controls: Task 3. Walk options and mapping: Task 1. List filter:
  Task 2 (core), Task 3 (dialog).
- Part 2: Task 1 (core), Task 3 (dialog reads `LogOrderBy`).
- Part 3: Task 4. Part 4: Task 2 (core), Task 4 (dialog). Part 5: Task 3.
- Tests: unit and repository tests in Tasks 1 and 2; dialog tests in Tasks 3 and 4.
- Documentation: Tasks 3 and 4. To-dos: none.
