# CI: only save Rust caches from main

Issue: #16

## Goal

In `.github/workflows/ci.yml`, both `Swatinem/rust-cache@v2` steps (the `check` matrix job and the
`msrv` job) get `with: save-if: ${{ github.ref == 'refs/heads/main' }}`. Pushes to `main` save
caches. Pull-request runs still restore main's caches but never write their own.

The repository's Actions cache holds 11.6 GB, over GitHub's 10 GB limit, so entries are evicted.
Each run saves about 3.5 GB, and Dependabot and autopilot PRs save copies scoped to
`refs/pull/N/merge` that no other branch can use. Main-only saving keeps PRs warm and removes the
upload time (about 20 s on macOS) from every PR job.

## Workflow files

- `.github/workflows/ci.yml`: add `with: save-if: ${{ github.ref == 'refs/heads/main' }}` to the
  `Swatinem/rust-cache@v2` step in `check` and in `msrv`. Keep the existing comment about
  Dependabot and the toolchain in `msrv`. Change nothing else.

GitHub refuses autopilot's push of changes to workflow files, so a person pushes and lands the
branch after the build.

## To-dos

- Push the branch and merge it. Who: owner. Due: after the build, as the merge itself. Until then
  PR runs keep saving their own caches.
- After merge, delete the old `refs/pull/*` caches (for example `gh cache delete --all`, or let
  eviction do it). Who: repo-admin. Due: after merge. Until then the cache stays near the limit.

## Decisions

### Decision 1: How is saving limited to main?

- **`save-if` on each rust-cache step.** The documented input; restore stays on for PRs.
- **Remove rust-cache from PR runs.** PRs would lose warm caches.

**Recommended:** `save-if` on each step.
**Chosen:** `save-if` on each step.
**Why:** the issue asks for it, and PRs restore main's caches through the base-branch fallback.

### Decision 2: Which condition?

- **`github.ref == 'refs/heads/main'`.** Matches the push trigger on `main` exactly.
- **`github.event_name == 'push'`.** Equivalent today, but breaks if push triggers widen.

**Recommended:** `github.ref == 'refs/heads/main'`.
**Chosen:** `github.ref == 'refs/heads/main'`.
**Why:** it states the intent, and it stays correct if other triggers are added.
