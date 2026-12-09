# Update repository URLs after move from jonassaa/koopagit to ClaveConsulting/koopagit

Issue: #21

## Goal

The repository moved from `github.com/jonassaa/koopagit` to `github.com/ClaveConsulting/koopagit`.
Every link in the tree that points at the repository points at the new location, so the CI badge,
the install one-liners, the clone instruction, the issue and security links and the crate metadata
all name the new home. GitHub redirects most old URLs today, but a redirect stops working as soon
as someone creates a new `jonassaa/koopagit`, and `install.sh` / `install.ps1` clone from the old
URL.

This is a text change only. No Rust code and no behaviour changes.

## Changes

Replace the owner `jonassaa` with `ClaveConsulting` in each repository URL below. Keep the rest of
each URL (path, `.git` suffix, `main` branch, query) exactly as it is.

| File | Line | What |
| --- | --- | --- |
| `Cargo.toml` | 10 | `repository = "https://github.com/ClaveConsulting/koopagit"` (the crates use `repository.workspace = true`, so they follow) |
| `CHANGELOG.md` | 13 | `[Unreleased]` link to `.../commits/main` |
| `README.md` | 3 | CI badge image and its link |
| `README.md` | 27, 34 | `install.sh` and `install.ps1` one-liners |
| `README.md` | 82, 83, 87, 88 | `--check` / `--uninstall` and `-Check` / `-Uninstall` one-liners |
| `README.md` | 111 | "open an issue" link |
| `README.md` | 126 | `git clone` URL |
| `install.sh` | 17, 23 | usage comment and `REPO_URL` |
| `install.ps1` | 17, 47 | usage comment and `$RepoUrl` |
| `SECURITY.md` | 10 | private vulnerability reporting link |
| `.github/ISSUE_TEMPLATE/config.yml` | 4 | security advisories URL |
| `.github/ISSUE_TEMPLATE/parity.yml` | 9 | link to `docs/divergences.md` |

Line numbers are those on `main` at the time of writing. The build matches on the URL text, not on
the line number.

**Leave alone:** `CODE_OF_CONDUCT.md:40` links the maintainer's GitHub profile
(`[@jonassaa](https://github.com/jonassaa)`). That names a person, not the repository.

**Done when:** `grep -rIn -i jonassaa . --exclude-dir=target --exclude-dir=.git --exclude-dir=.autopilot`
prints only `CODE_OF_CONDUCT.md:40` and lines in this spec and its plan under `docs/superpowers/`,
which describe the move. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`
and `cargo test --workspace --locked` pass.

No file under `.github/workflows/` changes. The issue templates under `.github/ISSUE_TEMPLATE/` are
not workflow files.

## To-dos

- Check that private vulnerability reporting is turned on for `ClaveConsulting/koopagit`
  (Settings, then Code security, then Private vulnerability reporting). Who: repo-admin. Due: after
  merge. Until it is on, the security links in `SECURITY.md` and the issue chooser lead to a page
  that does not accept reports.

## Decisions

### Decision 1: How is the owner written?

- **`ClaveConsulting`.** The organisation's name as GitHub shows it and as the issue writes it.
- **`claveconsulting`.** GitHub URLs are case-insensitive, so this also works.

**Recommended:** `ClaveConsulting`.
**Chosen:** `ClaveConsulting`.
**Why:** it matches the issue, the git remote and the merge commits on `main`, and it reads better
in the README.

### Decision 2: Does the change get a CHANGELOG entry?

- **No entry; update only the `[Unreleased]` link.** The project has no release yet and the
  changelog lists no changes so far.
- **Add a "Changed" line under `[Unreleased]`.** Records the move for readers.

**Recommended:** no entry.
**Chosen:** no entry.
**Why:** the `[Unreleased]` section says there are no releases yet and lists no changes, and a
repository move changes nothing a user installs or runs.

### Decision 3: Is a test added that fails on the old URL?

- **No test; the grep in "Done when" is the check.** A one-time move.
- **A test that scans the tree for `jonassaa/koopagit`.** Guards against copy-paste of old links.

**Recommended:** no test.
**Chosen:** no test.
**Why:** the move happens once, and a test that reads files across the repository would be the
only one of its kind in the workspace.
