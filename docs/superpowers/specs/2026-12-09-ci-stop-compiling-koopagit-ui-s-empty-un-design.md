# CI: stop compiling koopagit-ui's empty unit-test harness

Issue: #15

## Goal

`cargo clippy --workspace --all-targets` and `cargo test --workspace` compile `koopagit-ui` once, as a library. They no longer compile it a second time as a unit-test harness. This cuts the macOS CI time, which is 45–65 minutes today.

## Change

In `crates/koopagit-ui/Cargo.toml`, add a `[lib]` section before `[dependencies]`:

```toml
[lib]
test = false
doctest = false
```

A short comment above it says why: the crate has no tests, and the generated code is 47 MB. Nothing else changes. `src/lib.rs` is the crate's only source file. It has no tests and no doctests, so no test is lost.

## To-dos

None.

## Decisions

### Decision 1: How do we stop the second compile?

- **`[lib]` with `test = false` and `doctest = false`.** Cargo skips the test-harness build and the doctest run for this crate only.
- **Exclude the crate in CI (`--exclude koopagit-ui`).** Clippy would then skip the crate's lints, and `cargo test` would need the flag too. Every workflow would need to change.

**Recommended:** the `[lib]` section.
**Chosen:** the `[lib]` section.
**Why:** it is one place, needs no workflow change, and the library is still linted and built as a dependency of `koopagit-dialogs`.
