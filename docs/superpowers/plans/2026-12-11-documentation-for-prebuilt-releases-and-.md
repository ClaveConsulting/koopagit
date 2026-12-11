# Documentation for prebuilt releases and the Windows install: task plan

## Goal

Make README.md, CHANGELOG.md, CONTRIBUTING.md and docs/divergences.md describe the prebuilt release flow that the installers, `koopagit update` and the release workflow now implement.

## Spec

`docs/superpowers/specs/2026-12-11-documentation-for-prebuilt-releases-and--design.md`. The plan cites its sections and does not restate them.

## Drift

The tree matches the spec's "What is there today" section. The line numbers are the same as in commit f604c8d. Every claim in the spec was checked against `install.sh`, `install.ps1`, `integrations/macos/install.sh`, `scripts/release-notes.sh`, `.github/workflows/release.yml`, `scripts/package-release.sh` and `crates/koopagit-proc/src/update.rs`, and none disagrees with the code. 

After the review, `main` moved: v0.1.0 was released (commit cb58fa6). Its changelog commit already renamed `## [Unreleased]` to `## [0.1.0] - 2026-12-11`, wrote its own prebuilt-release entries, and rewrote the README Status note. This build keeps `main`'s CHANGELOG.md as it is, because the 0.1.0 section is the published release notes and must not change. The CHANGELOG items of the spec are therefore not built. The README Status note keeps the spec's text (Decision 1). The CONTRIBUTING release steps stay valid for later releases.

## Global constraints

- Documentation only. No script, program, workflow or test changes.
- Product name is "KoopaGit". Identifiers (`koopagit`, `KOOPAGIT_VERSION`, `--from-source`, `-FromSource`) keep their exact spelling.
- The step list for a prebuilt install is Check → Setup → Prepare → Install → Finish. A build from source adds Build before Install.
- Platform names are exactly `windows-x64`, `macos-arm64`, `macos-x86_64` and `linux-x86_64`.
- Markdown tables keep the same number of cells in every row. Every link target exists.
- The "Installer" row of docs/divergences.md and the README's "Manual install" steps are not changed, except the one sentence in Decision "Manual install".
- Prose follows the README's current style: 80-column wrapping in README, CHANGELOG and CONTRIBUTING.

## File list

- `README.md`: the Status note, the Install section (items 1 to 12 of the spec) and one sentence in "Manual install".
- `CHANGELOG.md`: not changed (see Drift).
- `CONTRIBUTING.md`: a new "Releasing" section between "Before you open a pull request" and "License".
- `docs/divergences.md`: the `update (command line)` row.
- `docs/superpowers/plans/2026-12-11-documentation-for-prebuilt-releases-and-.md`: this plan.

## Tasks

### Task 1: Prebuilt release documentation

Deliverable: the four documents describe prebuilt installs, the Windows install entry, `koopagit update` for a prebuilt installation, and the release steps.

Spec sections: README (Status note, Install items 1 to 12, Manual install), CHANGELOG, CONTRIBUTING, docs/divergences.md, Checks.

Files: `README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/divergences.md`.

Interfaces produced: none for later tasks. This is the last task of the item.

There is no failing unit test for prose. The test cycle is a check script run before and after the edit. It confirms that every table row has the right number of cells, that each option, environment variable and message the new text names appears in the installers or `update.rs`, and that each link target exists. Then the full `verify` command runs, as for every change.

## Spec walk

- Status note: Task 1. Install items 1 to 12: Task 1. Manual install: Task 1.
- CHANGELOG, CONTRIBUTING, divergences: Task 1.
- Checks: the check script in Task 1, then `verify`.
- To-dos: none.
