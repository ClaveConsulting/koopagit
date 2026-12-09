# Plan: update repository URLs

**Goal**: Every repository link in the tree names ClaveConsulting/koopagit.

**Spec**: docs/superpowers/specs/2026-12-09-update-repository-urls-after-move-from-j-design.md

**Drift**: none. The tree matches the spec's table.

**Global constraints**: Replace only the owner. Keep paths, `.git` suffix and `main`. Leave CODE_OF_CONDUCT.md alone. No workflow file changes. No test, no CHANGELOG entry.

**File list**: Cargo.toml, CHANGELOG.md, README.md, install.sh, install.ps1, SECURITY.md, .github/ISSUE_TEMPLATE/config.yml and parity.yml each get the new owner in their URLs.

## Tasks

### Task 1: the new repository owner in all links
Replace the owner in every URL the spec lists, then check with the spec's grep and run verify.
