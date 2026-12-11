# Plan: describe KoopaGit as a homage to TortoiseGit

## Goal

No file that describes KoopaGit today presents it as a clone of TortoiseGit; it is a homage that is free to differ.

## Spec

`docs/superpowers/specs/2026-12-11-describe-koopagit-as-a-homage-to-tortois-design.md`. The plan cites its sections ("The changes", "What stays", "Check when done") and does not restate them.

## Drift

The line numbers in the spec match the tree. One conflict inside the spec: its changelog entry quotes "a clone of TortoiseGit", which its own check grep matches. The entry says the wizard "no longer calls it a clone" instead.

## Global constraints

- Wording only: no behaviour, dialog, setting, command name or test changes.
- Use the new text from the spec exactly, in each entry of "The changes".
- Keep "homage" for the project, "inspired by" in the wizard, and "modelled on" for parts (Decision 5).
- Keep the non-affiliation sentence and the GPL note in `README.md`.
- Do not touch `docs/superpowers/` (except this plan) or `docs/plans/` (Decision 3).
- Do not rename `docs/divergences.md`, the `parity` label or the issue template name (Decision 4).
- Markdown keeps its current wrapping style; `CLAUDE.md` keeps its long lines.

## File list

- `README.md`: opening paragraph, divergences pointer, closing disclaimer.
- `CLAUDE.md`: first line, "TortoiseGit is the reference" section, the list heading.
- `CONTRIBUTING.md`: introduction and the first three ground rules.
- `.github/ISSUE_TEMPLATE/parity.yml`: line 8 text.
- `docs/divergences.md`: introduction and the "Parity." reason cell.
- `docs/spec/spec-keyboard.md`, `spec-dialogs.md`, `spec-settings-remote.md`, `spec-shell.md`: the four headings or sentences that describe KoopaGit.
- `crates/koopagit-ui/ui/extras.slint`: the First Start Wizard's welcome sentence.
- `crates/koopagit-proc/src/main.rs`, `crates/koopagit-dialogs/{Cargo.toml,src/lib.rs}`, `crates/koopagit-merge/Cargo.toml`, `crates/koopagit-explorer/{src/lib.rs,README.md}`, `integrations/macos/README.md`, `integrations/nautilus/README.md`, `docs/architecture.md`: parts named as TortoiseGit's own.
- `CHANGELOG.md`: one entry under Unreleased, Changed.

## Tasks

### Task 1: the project's description in every file

Deliverable: every file that describes the project (README, CLAUDE.md, CONTRIBUTING, issue template, divergences, `docs/spec/` notes, architecture and part descriptions) uses the homage framing, and the wizard text and changelog match.

Spec sections: "The changes" (all entries) and Decisions 1 to 6.

Files: all files in the file list.

Test: the "Check when done" grep prints nothing. It fails before the edits. Interfaces produced: none. Then the workspace `verify` passes.
