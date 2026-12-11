# Remove the Help button that opens the TortoiseGit docs

Issue: #147

## Goal

No KoopaGit dialog has a Help button, and nothing in KoopaGit opens the TortoiseGit manual
(`https://tortoisegit.org/docs/tortoisegit/…`) any more. The code that only served those pages
is deleted, not left unused.

This departs from TortoiseGit on purpose and is recorded in `docs/divergences.md`.

## What is there today

Built by #77 (`docs/superpowers/specs/2026-12-09-help-a-help-button-and-f1-in-every-dialo-design.md`).
Four ways open the TortoiseGit manual:

1. **The Help button.** `HelpButton` in `crates/koopagit-ui/ui/keys.slint` is used 27 times in
   19 `.slint` files (`HelpButton { topic: root.help-topic; }`). It calls `HelpBridge.open(topic)`.
2. **F1.** `DialogKeys` in `keys.slint` sends its `help-topic` to `HelpBridge.open` when F1 is
   pressed with no modifier.
3. **The context menu's `Help` entry.** The `B::HELP` row in `crates/koopagit-shell/src/menu.rs`
   (`"&Help"`, `"Opens the help"`) runs `/command:help`. The same table feeds the Explorer,
   Nautilus and Finder menus and the Settings "Context Menu" page (`settings_entries`).
4. **`/command:help` and `/command:rtfm`.** `crates/koopagit-proc/src/main.rs` runs
   `koopagit_dialogs::misc::help()`, which opens the manual's front page. `rtfm` is also a CLI
   subcommand (`crates/koopagit-proc/src/cli.rs`: "Open the TortoiseGit manual").

The plumbing behind them:

- `crates/koopagit-dialogs/src/help.rs`: `MANUAL`, the topic table `PAGES`, `page`, `url`,
  `open` and `browser_command`.
- `HelpBridge` (exported from `dialogs.slint`), and `window::install_help`, which
  `window::prepare` calls. Every helper in `window.rs` carries a
  `for<'a> HelpBridge<'a>: slint::Global<'a, C>` bound.
- A `help-topic` property on almost every dialog component, bound to its `DialogKeys`. The
  Settings dialog has `page-help-topics`, filled from the `help` field of each page in
  `crates/koopagit-dialogs/src/settings/pages.rs` (`help_topic(id)`). The First Start wizard
  computes `help-topic` from its page.
- Rust that sets topics: `fileops.rs` (`ListSpec::help_topic`, `RENAME_HELP`, the `help_topic`
  argument of `fileops::input`), `misc.rs` (`BISECT_START_HELP`), `extras.rs` (passes
  `RENAME_HELP`), `settings/mod.rs` (`set_page_help_topics`).
- Tests: `crates/koopagit-dialogs/tests/help.rs` (780 lines), the unit tests in `help.rs`,
  `fileops.rs` `file_lists_send_their_help_topic`, and `settings/pages.rs`
  `every_page_has_a_known_help_topic`.

`help::browser_command` is also used for two things that are not the manual: the About dialog's
"Visit our website" (the KoopaGit repository, `about.rs`) and the git-not-found box's website
button (`https://git-scm.com/downloads`, `ask_git_problem` in `main.rs`). Both must keep working.

No other place opens a `tortoisegit.org` address. The About dialog's line "Based on TortoiseGit
(https://tortoisegit.org/) …" is plain text, not a link, and stays.

## Behaviour after the change

- **No Help button** in any dialog. Each button row loses its last button and is otherwise the
  same: "OK, Cancel, Help" becomes "OK, Cancel"; Sync's "Close, Help" becomes "Close"; the Log's
  bottom row ends with OK; Settings ends with Apply.
- **F1 does nothing** in any dialog. It is not handled, as in the viewers and message boxes today.
- **The context menu has no `Help` entry**, on Windows, Linux and macOS. The submenu ends with
  "Settings", "About". The Settings "Context Menu" page no longer lists "Help". The `HELP` bit
  (`0x4000_0000_0000_0000`) stays defined in `menu::bits`, with a comment that no entry uses it,
  so a stored `ContextMenuEntries*` mask keeps its meaning and the bit is not reused.
- **`/command:help` and `/command:rtfm` open About**, as any unknown command does in
  TortoiseGitProc (`Lookup::About`). They show no message. About's "Visit our website" leads to
  the KoopaGit repository.
- **`koopagit rtfm`** in the CLI grammar is an unknown subcommand, and clap reports it as one.
  `koopagit help` and `koopagit help <command>` still print the CLI help.
- "Visit our website" in About and the website button of the git-not-found box open their
  addresses as today. When no browser starts, they show the address in a message box, as today.

## Code changes

### `koopagit-ui`

- `keys.slint`: delete `HelpBridge`, `HelpButton`, the F1 branch of `DialogKeys` and its
  `help-topic` property. Update the comments above `DialogKeys` so they no longer mention F1.
- `dialogs.slint`: export `KeyboardPrefs` only.
- Every `.slint` file that declares `help-topic`, binds `help-topic:` or places a `HelpButton`:
  delete those lines and the `HelpButton` import. This covers the 26 files that `grep -l
  help-topic` lists today, including the shared button row in `refs.slint` (its
  `in property <string> help-topic`), `settings.slint` (`page-help-topics` and its computed
  `help-topic`) and the First Start wizard in `extras.slint` (its computed `help-topic`).

### `koopagit-dialogs`

- Delete `src/help.rs` and `pub mod help;` in `lib.rs`.
- New `src/browser.rs`, `pub mod browser;`:
  - `pub fn browser_command(url: &str) -> std::process::Command`, moved from `help.rs`
    unchanged, with its comment about `rundll32` and its unit test
    `the_browser_command_is_the_platforms_opener`.
  - `pub fn open_url(url: &str)`: spawns `browser_command(url)` detached, and shows
    `msgbox::info("KoopaGit", url)` when that fails. This is the code that `about.rs` and
    `ask_git_problem` repeat today; both call `open_url` instead.
- `window.rs`: delete `install_help` and its call in `prepare`, and drop the `HelpBridge` bound
  from every helper. Update the module comment.
- `misc.rs`: delete `help()` and `BISECT_START_HELP`.
- `fileops.rs`: delete `ListSpec::help_topic` and its three values, `RENAME_HELP`, the
  `help_topic` argument of `input` and the `set_help_topic` calls. Update the callers in
  `fileops.rs`, `misc.rs` and `extras.rs`.
- `settings/pages.rs`: delete the `help` field, `help_topic(id)` and
  `every_page_has_a_known_help_topic`. `settings/mod.rs`: delete the `set_page_help_topics` code.

### `koopagit-proc`

- `main.rs`: remove `help` and `rtfm` from `COMMANDS` and `NO_GIT`, and the
  `("help" | "rtfm", _)` dispatch arm. `ask_git_problem` calls `koopagit_dialogs::browser::open_url`.
- `cli.rs`: remove the `rtfm` spec.

### `koopagit-shell`

- `menu.rs`: remove the `B::HELP` row from the table. Keep `bits::HELP` with the comment above.

## `docs/divergences.md`

- **Subcommand syntax** (Shell integration table): the KoopaGit column ends with "`koopagit
  help` prints CLI help." The clause "so the manual is `koopagit rtfm` (or `/command:help`)" goes.
- **Product name**: drop "; the Help command still opens the TortoiseGit manual" from the
  KoopaGit column, and "the manual describes the same behaviour" from the reason, which becomes
  "Different product."
- **Help pages**: replace the row with a row named **Help**:
  - TortoiseGit: "F1 and a `Help` button in 39 dialogs open the dialog's page of the TortoiseGit
    manual. The context menu has `Help`, and `/command:help` and `/command:rtfm` open the manual."
  - KoopaGit: "No dialog has a Help button, and F1 does nothing. The context menu has no `Help`
    entry. `/command:help` and `/command:rtfm` open About, as an unknown command does."
  - Reason: "The TortoiseGit manual describes TortoiseGit, not KoopaGit, and KoopaGit has no
    manual of its own. Removed at the user's request (#147)."
- **Log Help button** (Log table): delete the row.
- **LFS Locks dialog**: drop `a "Help" button,` from the TortoiseGit column and `no "Help"
  button` from the KoopaGit column. The Help row covers it.

`docs/spec/*.md` describe TortoiseGit itself and keep their `Help` buttons.

## The #77 spec

Under the `Issue: #77` line of
`docs/superpowers/specs/2026-12-09-help-a-help-button-and-f1-in-every-dialo-design.md`, add one
line: "Superseded by #147: KoopaGit has no Help button, F1 does nothing and nothing opens the
TortoiseGit manual (`2026-12-11-remove-the-help-button-that-opens-the-to-design.md`)." The rest of
that spec, and the other older specs that list "Help" in a button row, stay as written: they
record what was built at the time.

## Tests

- Delete `crates/koopagit-dialogs/tests/help.rs`.
- New `crates/koopagit-dialogs/tests/no_help_button.rs`: builds every window of the #77 spec's
  table "Dialogs with a Help button and F1", with the same Rust inputs the old `button_rows` set,
  plus the First Start wizard. Each is shown, and the test asserts that no element has the
  accessible label `Help`. One test, which collects every failure before it asserts, as the old
  table test did.
- `browser.rs`: `the_browser_command_is_the_platforms_opener`, moved.
- `menu.rs`: `folder_outside_repo_offers_clone_and_create` expects `["Settings", "About"]`;
  `repo_background_menu_order_and_separators` drops `"Help"`. New test: `settings_entries()` has
  no entry labelled `Help`, and no row of the table has the bit `bits::HELP`.
- `main.rs`: new test that `lookup("help")` and `lookup("rtfm")` are `Lookup::About`.
- `cli.rs`: new test that `["rtfm"]` fails to parse as an unknown subcommand.
- After the build, `grep -rn "tortoisegit.org/docs\|HelpBridge\|HelpButton\|help-topic" crates`
  finds nothing.

## Out of scope

- A KoopaGit manual, or a Help entry that opens KoopaGit's own documentation.
- The `/?` and `/help` switches of KoopaGitMerge (`diffcmd.rs`), which print command-line usage.
- The help alert of the macOS host app (`integrations/macos/Host/main.swift`).

## To-dos

None.

## Decisions

### Decision 1: What does F1 do?

- **Nothing.** The F1 branch of `DialogKeys` is deleted, so F1 is not handled.
- **Opens KoopaGit's repository page.** Keeps a help key, but the page is a README, not a page per
  dialog.

**Recommended:** nothing.
**Chosen:** nothing.
**Why:** the issue's goal is that nothing opens the TortoiseGit manual, and its notes read F1 the
same way. KoopaGit has no per-dialog documentation for F1 to open, and the About dialog already
links the repository.

### Decision 2: What happens to the context menu's Help entry and to `/command:help` and `/command:rtfm`?

- **Remove the entry and the two commands.** The names then fall through to About, as every
  unknown command does in TortoiseGitProc.
- **Keep them, and open KoopaGit's repository page.** Keeps the menu as upstream's, with a new
  target.
- **Keep the commands as "Command not implemented".** Shows an error before About.

**Recommended:** remove the entry and the two commands.
**Chosen:** remove the entry and the two commands.
**Why:** a Help entry that opens a README is an addition beyond TortoiseGit, which CLAUDE.md
keeps out of scope unless asked. "Not implemented" suggests the command is coming. About is
upstream's own answer to a name it does not run, and its website link leads to the repository.

### Decision 3: What happens to the code that only served the manual?

- **Delete it.** `help.rs`, `HelpBridge`, `HelpButton`, every `help-topic` and the topic
  arguments go. `browser_command` moves to a new `browser.rs` with an `open_url` helper.
- **Keep it unused.** Leaves an easy way back, at the cost of dead code in 26 `.slint` files.

**Recommended:** delete it.
**Chosen:** delete it.
**Why:** the issue asks for deletion, git history keeps the way back, and `open_url` removes the
spawn-or-show-the-address code that `about.rs` and `main.rs` repeat today.

### Decision 4: What does the context-menu mask do with the `HELP` bit?

- **Keep the bit defined, with no entry.** A stored mask keeps its meaning, and the Settings page
  simply no longer lists Help.
- **Delete the bit.** Leaves a hole that a later entry could fill by mistake, and the stored
  value would then switch that entry.

**Recommended:** keep the bit defined, with no entry.
**Chosen:** keep the bit defined, with no entry.
**Why:** `ContextMenuEntries*` are upstream settings keys shared with saved values, so their bits
must not change meaning.

### Decision 5: How are the older specs updated?

- **One "Superseded by #147" line in the #77 spec.** Other specs stay as written.
- **Edit every spec that lists a Help button.** About 13 specs would change.

**Recommended:** one line in the #77 spec.
**Chosen:** one line in the #77 spec.
**Why:** specs record what was decided at the time. The #77 spec is the one that asserts the Help
button and F1, and `docs/divergences.md` records the current behaviour.

### Decision 6: How do the tests guard the removal?

- **A test that no window has a `Help` button, plus menu and command tests.** Reuses the window
  list of the old help test.
- **Only delete the old tests.** With `HelpButton` gone, a new button could still be added by hand.

**Recommended:** the new tests.
**Chosen:** the new tests.
**Why:** the window list already exists with its setups, so the guard is cheap. It catches a
`Help` button that a later dialog copies from upstream's layout.
