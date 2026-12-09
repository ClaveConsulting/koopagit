# Plan: CI only saves Rust caches from main

## Goal

Pull-request CI runs restore Rust caches, and only runs on `main` save them.

## Spec

`docs/superpowers/specs/2026-12-09-ci-only-save-rust-caches-from-main-so-th-design.md`
(sections "Goal", "Workflow files", Decisions 1 and 2).

## Drift

None. The tree matches the spec: two `Swatinem/rust-cache@v2` steps, in `check` and `msrv`.

## Global constraints

- The condition is exactly `github.ref == 'refs/heads/main'`, passed as `save-if`.
- Keep the Dependabot comment in `msrv`. Change nothing else.

## File list

- `.github/workflows/ci.yml`: add `with: save-if` to both rust-cache steps.
- `docs/superpowers/plans/2026-12-09-ci-only-save-rust-caches-from-main.md`: this plan.

## Tasks

### Task 1: save-if on both cache steps

Deliverable: both rust-cache steps save only on `main`.
Spec sections: Goal, Workflow files, Decisions 1 and 2.
Files: `.github/workflows/ci.yml`.
Interfaces: none. A workflow file has no code test. The check is that both steps carry the input,
then the contract's `verify` passes.

## To-dos (from the spec)

- Owner pushes and merges the branch, because GitHub refuses autopilot's push of workflow files.
- Repo admin deletes old `refs/pull/*` caches after the merge.
