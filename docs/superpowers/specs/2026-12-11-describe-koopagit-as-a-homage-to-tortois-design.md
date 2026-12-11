# Describe KoopaGit as a homage to TortoiseGit, not a faithful clone, in every file

Issue: #148

## Goal

No file that describes KoopaGit today presents it as a clone of TortoiseGit. Wherever the
project describes itself, it is a homage: a Git client that takes its dialogs, workflow and
shell integration from TortoiseGit and is free to differ from it.

This changes wording only. No behaviour, dialog, setting, command name or test changes. The one
user-visible change is the first page of the First Start Wizard.

The rules for contributors and agents keep TortoiseGit as the place to start: a new dialog or
option still begins from what TortoiseGit does. What changes is that TortoiseGit is the
inspiration and the default reference, not a binding spec (Decision 2).

## What is there today

Line numbers are from commit c98926f.

- `README.md:6-10` opens with "A clone of TortoiseGit ... has the same dialogs as TortoiseGit".
  `README.md:380-381` says "Deliberate differences from TortoiseGit are listed in ...".
  `README.md:392-393` says "It reimplements TortoiseGit's behaviour".
- `CLAUDE.md:3` says "A faithful clone of TortoiseGit". `CLAUDE.md:5-10` is the section
  "North star: parity with TortoiseGit": "TortoiseGit is the spec", "Diverge only where the
  platform forces it", "Additions beyond TortoiseGit's feature set are out of scope unless the
  user asks". `CLAUDE.md:12` is headed "What TortoiseGit is (the surface to clone)".
- `CONTRIBUTING.md:3-4` says "KoopaGit is a clone of TortoiseGit". Its ground rules
  (`CONTRIBUTING.md:8-16`) say "TortoiseGit is the spec", "Diverge only when the platform forces
  it" and "No new features".
- `.github/ISSUE_TEMPLATE/parity.yml:8` says "KoopaGit aims to match TortoiseGit. Features
  TortoiseGit doesn't have are out of scope."
- `docs/divergences.md:3-5` says "KoopaGit clones TortoiseGit's behaviour" and "Add to it
  whenever a platform forces a change". `docs/divergences.md:234` gives "Parity." as a reason.
- `docs/spec/spec-keyboard.md:1` is titled "(KoopaGit parity reference)".
  `docs/spec/spec-dialogs.md:650` is headed "Upstream quirks a faithful clone should replicate
  or record". `docs/spec/spec-settings-remote.md:103` says "For a cross-platform clone this
  maps to ...". `docs/spec/spec-shell.md:402` is headed "Notes for a cross-platform clone".
- `crates/koopagit-ui/ui/extras.slint:438`, the First Start Wizard's first page, says "Welcome
  to KoopaGit, a clone of TortoiseGit." No test reads this text.
- Parts named as if they were TortoiseGit's own:
  - `crates/koopagit-proc/src/main.rs:1`: "the TortoiseGitProc launcher".
  - `crates/koopagit-dialogs/Cargo.toml:3`: "Slint dialogs (TortoiseProc's dialogs) for
    KoopaGit."
  - `crates/koopagit-dialogs/src/lib.rs:1`: "Slint implementations of TortoiseProc's dialogs."
  - `docs/architecture.md:8`: "Slint dialogs (TortoiseProc's dialogs)".
  - `crates/koopagit-merge/Cargo.toml:3`: "koopagit's TortoiseGitMerge: ...".
  - `crates/koopagit-explorer/src/lib.rs:1`: "Windows Explorer shell extension: TortoiseGit's
    context menu".
  - `crates/koopagit-explorer/README.md:3`: "providing TortoiseGit's classic Explorer context
    menu".
  - `integrations/macos/README.md:3`: "providing TortoiseGit's context menu and status badges".
  - `integrations/nautilus/README.md:3`: "providing TortoiseGit's context menu and status
    emblems".

The workspace `Cargo.toml`, the installers (`install.sh`, `install.ps1`) and the macOS and
Nautilus packaging carry no clone wording. Their mentions of TortoiseGit compare one behaviour
("Like TortoiseGit's first-start wizard"), and they stay.

## The changes

Each entry gives the new text. Markdown files keep their current line wrapping style (about
80 columns). Where a sentence is quoted in part, the rest of the line stays as it is.

### `README.md`

1. Lines 6-10 become:

   ```markdown
   KoopaGit is a Git client for Windows, macOS and Linux, written in Rust, and a
   homage to [TortoiseGit](https://tortoisegit.org/). It takes its dialogs,
   workflow and file-manager integration from TortoiseGit, and it is free to
   differ from it. It adds file-manager context menus and status icons, and has
   dialogs modelled on TortoiseGit's: Commit, Log, Diff, Merge, Rebase,
   Push/Pull/Fetch, Blame, Settings and the rest. KoopaGitMerge is the diff and
   conflict viewer.
   ```

2. Lines 380-381, the sentence "Deliberate differences from TortoiseGit are listed in
   [docs/divergences.md](docs/divergences.md)." becomes "Where KoopaGit differs from
   TortoiseGit, and why, is listed in [docs/divergences.md](docs/divergences.md)."
3. Lines 392-393 become:

   ```markdown
   KoopaGit is not affiliated with the TortoiseGit project. It is inspired by
   TortoiseGit and follows much of its behaviour, and TortoiseGit is also licensed
   under the GPL.
   ```

   The non-affiliation sentence and the GPL note stay.

### `CLAUDE.md`

1. Line 3 becomes: "A Git client for Windows, macOS and Linux, written in Rust, and a homage to
   [TortoiseGit](https://tortoisegit.org/): it takes TortoiseGit's dialogs, workflow and shell
   integration, and is free to differ from it."
2. Lines 5-10 (the "North star" section) become:

   ```markdown
   ## TortoiseGit is the reference

   TortoiseGit is the inspiration and the default reference. When deciding how a feature should behave, look, or be named, start from what TortoiseGit does: its dialogs, menu entries and ordering, option names, defaults and workflow. Upstream source: https://gitlab.com/tortoisegit/tortoisegit (docs under `doc/`).

   - Differ from TortoiseGit where the platform forces it (e.g. Finder has no overlay-icon API identical to Explorer's) or where the user asks for it. Record every difference in `docs/divergences.md` with the reason.
   - Build features TortoiseGit doesn't have only when the user asks for them.
   ```

3. Line 12, the heading "What TortoiseGit is (the surface to clone)", becomes "What KoopaGit
   takes from TortoiseGit". The numbered list under it stays, including item 4's "Keep the same
   command names so behaviour maps 1:1".
4. The "Settled decisions" section stays as it is.

### `CONTRIBUTING.md`

1. Lines 3-4 become:

   ```markdown
   Thanks for helping! KoopaGit is a homage to [TortoiseGit](https://tortoisegit.org/):
   it takes TortoiseGit's dialogs, workflow and shell integration, and it is free to
   differ from it. Most contributions make some part of KoopaGit work the way
   TortoiseGit does.
   ```

2. The first three ground rules (lines 8-16) become:

   ```markdown
   - **TortoiseGit is the default reference.** Dialogs, menu entries and their
     order, option names, defaults and workflows start from TortoiseGit's. When
     you're not sure how something should behave, check the
     [TortoiseGit source](https://gitlab.com/tortoisegit/tortoisegit) (the manual
     is under `doc/`) and do what it does.
   - **Record every difference.** When KoopaGit differs from TortoiseGit, because
     the platform forces it or on purpose, record the difference and the reason in
     [docs/divergences.md](docs/divergences.md).
   - **Discuss new features first.** For a feature TortoiseGit doesn't have, open
     an issue to discuss it before you start.
   ```

   The fourth rule (KoopaGit's own name, upstream setting keys) stays.

### `.github/ISSUE_TEMPLATE/parity.yml`

Line 8 becomes: "KoopaGit is inspired by TortoiseGit and follows its behaviour by default."
Line 9 (the pointer to `docs/divergences.md`) stays. The template's name "Differs from
TortoiseGit", its description and its `parity` label stay (Decision 4).

### `docs/divergences.md`

1. Lines 3-5 become:

   ```markdown
   KoopaGit is a homage to TortoiseGit. It follows TortoiseGit's behaviour (see
   `docs/spec/`) by default and is free to differ from it. This file lists every
   place where it differs, and why. Add to it whenever KoopaGit differs from
   TortoiseGit.
   ```

   The title "Divergences from TortoiseGit" stays, since the file name and every link to it use
   that word.
2. Line 234, the Reason cell "Parity." becomes "Follows upstream."

### `docs/spec/`

The files under `docs/spec/` describe upstream TortoiseGit, and their titles say so. Only the
four places that describe KoopaGit change:

1. `spec-keyboard.md:1` becomes "# TortoiseGit keyboard spec (reference for KoopaGit)".
2. `spec-dialogs.md:650` becomes "### 3.5 Upstream quirks KoopaGit replicates or records".
3. `spec-settings-remote.md:103`, the sentence "For a cross-platform clone this maps to a
   per-user TortoiseGit config store." becomes "KoopaGit maps this to a per-user config store."
4. `spec-shell.md:402` becomes "## 5. Notes for KoopaGit on other platforms". The notes under
   it stay.

### The First Start Wizard

`crates/koopagit-ui/ui/extras.slint:438`: the first sentence "Welcome to KoopaGit, a clone of
TortoiseGit." becomes "Welcome to KoopaGit, a Git client inspired by TortoiseGit." The rest of
the text stays.

### Parts named as TortoiseGit's own

1. `crates/koopagit-proc/src/main.rs:1` becomes "//! `koopagit-proc /command:<name>
   /path:<path> ...` — KoopaGit's launcher, with TortoiseGitProc's command line."
2. `crates/koopagit-dialogs/Cargo.toml:3` becomes `description = "Slint dialogs for KoopaGit,
   modelled on TortoiseProc's."`
3. `crates/koopagit-dialogs/src/lib.rs:1` becomes "//! Slint dialogs for KoopaGit, modelled on
   TortoiseProc's."
4. `docs/architecture.md:8` becomes "crates/koopagit-dialogs    Slint dialogs (modelled on
   TortoiseProc's)", with the column alignment kept.
5. `crates/koopagit-merge/Cargo.toml:3` becomes `description = "KoopaGitMerge, modelled on
   TortoiseGitMerge: side-by-side diff, conflict editor and patch viewer."`
6. `crates/koopagit-explorer/src/lib.rs:1` becomes "//! Windows Explorer shell extension: a
   context menu modelled on TortoiseGit's". Lines 2-3 stay.
7. `crates/koopagit-explorer/README.md:3-4`: "providing TortoiseGit's classic Explorer context
   menu" becomes "providing a context menu modelled on TortoiseGit's classic Explorer menu".
8. `integrations/macos/README.md:3`: "providing TortoiseGit's context menu and status badges"
   becomes "providing a context menu and status badges modelled on TortoiseGit's".
9. `integrations/nautilus/README.md:3-4`: "providing TortoiseGit's context menu and status
   emblems" becomes "providing a context menu and status emblems modelled on TortoiseGit's".

### `CHANGELOG.md`

Under `## [Unreleased]` → `### Changed`, add one entry after the existing ones:

```markdown
- The First Start Wizard welcomes you to KoopaGit as "a Git client inspired by
  TortoiseGit" instead of "a clone of TortoiseGit".
```

## What stays

These mention TortoiseGit and stay as they are (Decision 1):

- Statements that one part matches TortoiseGit: the `/command:` names and grammar, setting
  names and keys, "TortoiseGitProc-compatible" (`crates/koopagit-proc/Cargo.toml`),
  "TortoiseGit-style dialogs" (`crates/koopagit-proc/src/cli.rs:91`), and comparisons such as
  "like TortoiseGit's first-start wizard".
- Code comments that cite upstream behaviour or source files.
- The About dialog's "Based on TortoiseGit (https://tortoisegit.org/), which is based on
  TortoiseSVN" (`extras.slint`), which is true.
- The titles of the files under `docs/spec/` ("TortoiseGit behavioural spec: ..."), since those
  files describe upstream.
- The "Keyboard parity for ..." module comments in `crates/koopagit-dialogs/tests/keyboard_*.rs`.
  They say what each test checks: that a dialog's keys match upstream's.
- `docs/spec/spec-shell.md:404` ("so the launcher maps 1:1 with TortoiseGitProc"), a settled
  decision about command names.
- `.github/pull_request_template.md`: "Matches TortoiseGit's behaviour, or the divergence is
  recorded" still describes the rule of Decision 2.
- Dated records: everything under `docs/superpowers/` and `docs/plans/ui-gaps.md` (Decision 3).

## Check when done

1. This search, run from the repository root, prints nothing:

   ```sh
   git grep -n -i -E "faithful|clone of \[?TortoiseGit|clones TortoiseGit|parity with TortoiseGit|parity reference|\| Parity\. \||TortoiseGit is the spec|reimplements|surface to clone|cross-platform clone|TortoiseProc's dialogs|koopagit's TortoiseGitMerge|providing TortoiseGit's|the TortoiseGitProc launcher" -- . ':!docs/superpowers' ':!docs/plans'
   ```

2. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`
   and `cargo test --workspace --locked` pass.

## Out of scope

- Renaming `docs/divergences.md`, the `parity` label or the "Differs from TortoiseGit" issue
  template.
- Any change to behaviour, dialogs, settings, command names or tests.
- Rewording the dated records under `docs/superpowers/` and `docs/plans/`.

## To-dos

None.

## Decisions

### Decision 1: Which mentions of TortoiseGit change?

- **Only the framing.** Text that presents KoopaGit, or one of its parts, as a clone of
  TortoiseGit or as TortoiseGit's own thing changes. Text that says one part matches
  TortoiseGit, or that cites upstream, stays.
- **Every mention.** Reword every sentence that names TortoiseGit.

**Recommended:** only the framing.
**Chosen:** only the framing.
**Why:** the issue asks to keep statements that are still true and change only the framing.
Most of the hundreds of mentions in the code cite upstream behaviour, which is still how the
code was written.

### Decision 2: What do the rules for contributors and agents say now?

- **TortoiseGit is the default reference.** Start from TortoiseGit. Differ where the platform
  forces it or the user asks, and record every difference. Build features TortoiseGit lacks
  only on the user's request (agents) or after an issue (contributors).
- **TortoiseGit is only an inspiration.** Drop the rule to start from TortoiseGit and the limit
  on new features.

**Recommended:** TortoiseGit is the default reference.
**Chosen:** TortoiseGit is the default reference.
**Why:** the issue asks for "the inspiration and the default reference for behaviour, not a
binding spec". Agents still need a default to follow, or each session would invent its own
dialogs. The user keeps the decision on new features, as the old rule had it.

### Decision 3: Do the dated records change?

- **No.** The specs and plans under `docs/superpowers/` and the finished plan
  `docs/plans/ui-gaps.md` stay as they were written.
- **Yes.** Reword them too.

**Recommended:** no.
**Chosen:** no.
**Why:** the issue says the records under `docs/superpowers/` stay. `docs/plans/ui-gaps.md`
is the same kind of record: it says it was implemented on 2026-10-13, and it describes no part
of the project today.

### Decision 4: Do the `parity` label and the issue template's name change?

- **No.** Only the template's text changes.
- **Yes.** Rename the label and the template.

**Recommended:** no.
**Chosen:** no.
**Why:** the label exists on GitHub, and renaming it there is a step a session cannot take. The
template's name, "Differs from TortoiseGit", is still true, and `CONTRIBUTING.md` refers to it.

### Decision 5: Which words replace "clone"?

- **"Homage" where the project describes itself, "inspired by" in the wizard, "modelled on"
  for parts.** Each fits where it stands.
- **"Inspired by" everywhere.**

**Recommended:** "homage", "inspired by" and "modelled on", each where it fits.
**Chosen:** "homage", "inspired by" and "modelled on", each where it fits.
**Why:** the issue names the project a homage. One short line in a dialog reads better with
"inspired by". A dialog or menu is "modelled on" an upstream one, which says what it is without
saying it is upstream's.

### Decision 6: Does the CHANGELOG get an entry?

- **Yes, one line** for the First Start Wizard's new text.
- **No.** It is only wording.

**Recommended:** yes, one line.
**Chosen:** yes, one line.
**Why:** the wizard's text is the one change a user sees, and the changelog lists user-visible
changes.
