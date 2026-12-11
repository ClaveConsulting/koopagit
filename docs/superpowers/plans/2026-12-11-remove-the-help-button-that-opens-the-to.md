# Remove the Help button that opens the TortoiseGit docs: task plan

## Goal

No KoopaGit dialog has a Help button, F1 does nothing, and nothing opens the TortoiseGit manual.

## Spec

`docs/superpowers/specs/2026-12-11-remove-the-help-button-that-opens-the-to-design.md`.
The plan cites its sections ("Behaviour after the change", "Code changes", "Tests",
"`docs/divergences.md`", "The #77 spec") and does not restate them.

## Drift

None known when the plan was written. The spec counts 26 `.slint` files with `help-topic`;
the build uses `grep` for the real list. Where the tree differs, the tree is the fact.

## Global constraints

- Product name in text shown to people: "KoopaGit".
- `bits::HELP` (`0x4000_0000_0000_0000`) stays defined in `koopagit-shell` with a comment.
- "Visit our website" in About and the git-not-found website button keep working.
- `koopagit help` and `koopagit help <command>` still print CLI help.
- At the end `grep -rn "tortoisegit.org/docs\|HelpBridge\|HelpButton\|help-topic" crates` finds nothing.
- Each task ends with `cargo fmt`, `clippy -D warnings` and the tests of what it touched passing.

## File list

- `crates/koopagit-dialogs/src/browser.rs` (new): `browser_command` and `open_url`.
- `crates/koopagit-dialogs/src/about.rs`: "Visit our website" calls `open_url`.
- `crates/koopagit-dialogs/src/misc.rs`: delete `help()`, `BISECT_START_HELP`.
- `crates/koopagit-dialogs/src/help.rs`: first shrinks, then is deleted.
- `crates/koopagit-dialogs/src/lib.rs`: module list.
- `crates/koopagit-dialogs/src/window.rs`: no `HelpBridge` bound, no `install_help`.
- `crates/koopagit-dialogs/src/fileops.rs`, `extras.rs`: no help topic arguments.
- `crates/koopagit-dialogs/src/settings/pages.rs`, `settings/mod.rs`: no help topics.
- `crates/koopagit-dialogs/tests/help.rs` (deleted), `tests/no_help_button.rs` (new).
- `crates/koopagit-ui/ui/*.slint`: no `HelpButton`, `help-topic`, `HelpBridge`, F1.
- `crates/koopagit-proc/src/main.rs`, `cli.rs`: no `help` or `rtfm` command; tests.
- `crates/koopagit-shell/src/menu.rs`: no `Help` row; tests.
- `docs/divergences.md`, the #77 spec: updated as the spec says.

## Tasks

### Task 1: the menu entry and the two commands

Deliverable: the context menu has no `Help` entry, `/command:help` and `/command:rtfm` open
About, `koopagit rtfm` is unknown, and the two website buttons use one `browser::open_url`.
Spec sections: Behaviour after the change; `koopagit-proc`; `koopagit-shell`; `browser.rs`; Tests
(menu, main, cli). Files: `browser.rs`, `lib.rs`, `help.rs` (loses `browser_command`),
`about.rs`, `misc.rs`, `main.rs`, `cli.rs`, `menu.rs`. Produces for later tasks:
`koopagit_dialogs::browser::{browser_command, open_url}`.

### Task 2: no Help button and no F1 in any dialog

Deliverable: the Help button, F1, `HelpBridge`, every `help-topic` and `help.rs` are gone, and a
test shows that no window has a `Help` button. Spec sections: Code changes for `koopagit-ui` and
`koopagit-dialogs`; Tests (`no_help_button.rs`). Files: the `.slint` files, `window.rs`,
`fileops.rs`, `extras.rs`, `settings/*`, `lib.rs`, the two test files. The Slint and Rust
changes are one task because the Rust code fails to compile against UI that has changed.

### Task 3: docs

Deliverable: `docs/divergences.md` records the new behaviour, and the #77 spec has its
"Superseded by #147" line. Spec sections: `docs/divergences.md`; The #77 spec.
Files: `docs/divergences.md`, the #77 spec.
