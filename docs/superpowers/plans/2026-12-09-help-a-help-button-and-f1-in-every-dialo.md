# Help: a Help button and F1 in every dialog: task plan

## Goal

F1 in every KoopaGit dialog, and a `Help` button where TortoiseGit has one, open the TortoiseGit
manual page of that dialog.

## Spec

`docs/superpowers/specs/2026-12-09-help-a-help-button-and-f1-in-every-dialo-design.md`. The plan
cites its sections and does not restate them.

## Drift

- The spec says `prepare` calls `install_help`. `apply_theme` is the first call every window
  makes, including the ones that skip `prepare`, so `apply_theme` calls `install_help` and
  `prepare` inherits it. `install_help` stays public. This covers the spec's "windows that call
  only `apply_theme`" without a per-call-site edit.
- The spec puts `help-topic` on `KoopaWindow`. Slint does not give Rust a setter for a property
  that a window inherits, so `set_help_topic` would not exist for `FileListDialog` and
  `InputDialog`. Each dialog declares `in-out property <string> help-topic` itself instead
  (`out` for Settings and the First Start wizard, whose topic follows the page). The windows in
  "Windows that get neither" declare none. Behaviour is as the spec describes.
- The Settings page topics come from a `help_topic(id)` table in `settings/pages.rs` that fills
  `Page.help`, so the long `pages()` builder keeps its call shape.
- The Rename and Bisect start topics are the constants `fileops::RENAME_HELP` and
  `misc::BISECT_START_HELP`, so the table test uses the same values the callers pass.

## Global constraints

- The Help button caption is exactly `Help`, no `&` access key, never `primary`, last in its row.
- F1 means `Key.F1` with no Ctrl, Alt, Meta or Shift; it is handled before the access-key check.
- An empty help topic leaves F1 unhandled (rejected), as today.
- The URL is `https://tortoisegit.org/docs/tortoisegit/<page>`; unknown or empty topic gives `index.html`.
- `PAGES` holds the 91 upstream entries, sorted by topic, no duplicates.
- Windows on Windows start the browser with `rundll32 url.dll,FileProtocolHandler <url>`;
  macOS `open`; other Unix `xdg-open`.
- `MessageBox`, `AskPassDialog` and the four viewer windows get no topic.
- Product name rule: user-visible text says "KoopaGit".
- Every task ends with `cargo fmt --check`, clippy `-D warnings` and tests passing.

## File list

- `crates/koopagit-dialogs/src/help.rs` (new): topic table, `page`, `url`, `browser_command`, `open`.
- `crates/koopagit-dialogs/src/lib.rs`: declares `pub mod help`.
- `crates/koopagit-dialogs/src/misc.rs`: `help()` calls `help::open("")`.
- `crates/koopagit-ui/ui/keys.slint`: `HelpBridge`, F1 in `DialogKeys`, `HelpButton`.
- `crates/koopagit-ui/ui/window.slint`: `help-topic` property on `KoopaWindow`.
- `crates/koopagit-ui/ui/dialogs.slint`: exports `HelpBridge`.
- `crates/koopagit-ui/ui/*.slint` (dialog files): per-dialog `help-topic`, `help-topic` binding on
  `DialogKeys`, and the `HelpButton` at the end of the button row.
- `crates/koopagit-dialogs/src/window.rs`: `install_help`, called from `apply_theme`.
- `crates/koopagit-dialogs/src/fileops.rs`: `ListSpec.help_topic`, `input` takes a topic.
- `crates/koopagit-dialogs/src/extras.rs`, `misc.rs`: Rename and Bisect start pass their topics.
- `crates/koopagit-dialogs/src/settings/pages.rs`, `settings/mod.rs`: per-page topic, `page-help-topics`.
- `crates/koopagit-dialogs/tests/help.rs` (new): the table test, scan, modifier and no-topic cases.
- `docs/divergences.md`: the "Help pages" and "Log Help button" rows.
- `CHANGELOG.md`: one line, if the file lists user-visible changes.

## Tasks

### Task 1: the help page table and opener

Deliverable: `help::page`, `url`, `open` and `browser_command` over the upstream table, and
`/command:help` using them. Spec: "Design / The topic table", Decision 2, Decision 6.
Files: `help.rs`, `lib.rs`, `misc.rs`.
Produces: `help::page(&str) -> &'static str`, `help::url(&str) -> String`,
`help::open(&str)`, `help::PAGES`, `help::MANUAL`. Unit tests cover known, unknown and empty
topics, the `#` anchor, the command per platform, and a sorted table without duplicates.

### Task 2: F1 and the shared Help button, wired to Rust

Deliverable: `HelpBridge`, F1 in `DialogKeys`, `HelpButton`, `help-topic` on `KoopaWindow`, and
`install_help` for every window; `ResetDialog` is the first user. Spec: "Slint: keys.slint",
"Slint: window.slint", "Rust: one handler for every window", Decision 3, Decision 1.
Files: `keys.slint`, `window.slint`, `dialogs.slint`, `reset.slint`, `window.rs`,
`tests/help.rs` (first cases).
Produces: the Slint names `HelpBridge.open`, `DialogKeys.help-topic`, `HelpButton.topic`,
`KoopaWindow.help-topic`; the Rust `window::install_help`. Tests: F1 in Reset sends
`HIDD_RESET`; Shift+F1 and Ctrl+F1 send nothing; MessageBox with F1 sends nothing; the Help
button is found by its label and sends the same topic.

### Task 3: Help button and F1 in every dialog that has a button upstream

Deliverable: each window in "Dialogs with a Help button and F1" sets its topic and ends its row
with the Help button. Spec: that table, Decision 4, Decision 5 (Log goes last after OK).
Files: the dialog `.slint` files (`commit`, `log`, `files` for FileList/Clean/Create/Ignore,
`repobrowser`, `export`, `clone`, `pullfetch`, `push`, `extras` for SvnDcommit/SendMail,
`subadd`, `refs`, `applypatch`, `rebase`, `reset`, `refbrowse`, `sync`, `worktree`, `settings`),
`tests/help.rs` rows.
Produces: one row per window in the table test (component, topic, page, has button). Settings
and Add/Revert/Resolve get their default topic here and their per-use topic in task 4.

### Task 4: F1-only windows and the windows shared by several upstream dialogs

Deliverable: F1 opens the right page in the windows without a button, and in the shared windows
for each use. Spec: "Dialogs with F1 only", "Settings pages", "First Start Wizard pages",
"Slint: window.slint" shared windows, "Tests".
Files: `files.slint` (WorkingTree, InputDialog), `log.slint` (Statistics, Notes), `filediff.slint`,
`progress.slint`, `revgraph.slint`, `refbrowse.slint` (DeleteRemoteTag), `extras.slint`
(CommitIsOnRefs, SvnIgnore, FirstStart), `settings.slint`, `fileops.rs`, `extras.rs`, `misc.rs`,
`settings/pages.rs`, `settings/mod.rs`, `tests/help.rs`.
Produces: `ListSpec.help_topic`, `fileops::input(help_topic, …)`, `Page.help`,
`page-help-topics`. Tests: the fileops topics, every settings page topic is in `PAGES`, the
table test's scan of `ui/*.slint` for `inherits KoopaWindow` against the rows and the exclusions.

### Task 5: documentation

Deliverable: the two `docs/divergences.md` rows and a changelog line. Spec: "Documentation".
Files: `docs/divergences.md`, `CHANGELOG.md`.

## Spec coverage check

- What TortoiseGit does, Behaviour: tasks 1, 2, 3.
- Dialog tables: tasks 3 and 4. Settings and wizard pages: task 4.
- Windows that get neither: task 2 (MessageBox test) and task 4 (scan exclusions).
- Design, Tests: tasks 1, 2 and 4. Documentation: task 5. Out of scope: nothing built.
- To-dos: none.
