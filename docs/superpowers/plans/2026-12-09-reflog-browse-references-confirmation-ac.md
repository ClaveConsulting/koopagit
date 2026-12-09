# Plan: a confirmed action acts only on the entries it asked about (#24)

## Goal

RefLog and Browse References run a confirmed Delete, Revert or Clear stash only on the entries the question named, or on nothing.

## Spec

`docs/superpowers/specs/2026-12-09-reflog-browse-references-confirmation-ac-design.md`. The plan cites its sections and does not restate them.

## Drift

None found. The line numbers in the issue are from an older commit, and the tree matches the spec's description. One detail: the spec says each dialog's `Pending` enum "keeps its variants". The `None` variant goes away, because the shared type holds an optional value. The other variants stay.

## Global constraints

- The answer buttons, question texts and commands that run stay as they are today.
- The refusal text is exactly: "The current view seems to be out of date. Please refresh, e.g. by pressing F5 and recheck the selection." It is shown as an error.
- Every notice withdraws a pending question first. Only the question itself sets one (spec, "Both dialogs").
- A reload withdraws a pending question and clears the notice bar. A reload with nothing pending leaves the notice bar alone.
- Revert and Clear stash have no answer-time check (spec, RefLog table).
- `confirm.rs` has no Slint and no git code.
- Product name stays "KoopaGit". Identifiers stay lowercase `koopagit`.
- `verify` from `autopilot.yml` must pass: `cargo fmt --all --check`, clippy with `-D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/src/confirm.rs` (new): the generic pending-question type and the shared out-of-date notice text.
- `crates/koopagit-dialogs/src/lib.rs`: declare `pub mod confirm`.
- `crates/koopagit-dialogs/src/reflog.rs`: store identity in the pending action, withdraw on notice and reload, check a delete against the repository when answered, tests.
- `crates/koopagit-dialogs/src/refbrowse.rs`: the same for pending deletes, tests.
- `docs/divergences.md`: one sentence in the "Questions inside dialogs" row.

## Tasks

### Task 1: the shared pending-question type

Deliverable: `confirm.rs` with a generic `Confirm<T>` and the out-of-date notice constant. Implements spec "Design", first bullet, and "Tests", `confirm.rs` bullet.

Files: `confirm.rs`, `lib.rs`.

Produces: `Confirm<T>` with `ask(T)`, `withdraw() -> bool` (true when a question was pending), and `answer(button: i32) -> Option<T>` (always clears; hands the value back only for button 0). `Default` gives an empty one. Also `OUT_OF_DATE`, the refusal text.

### Task 2: RefLog confirmations

Deliverable: RefLog stores selectors and ids, withdraws on any notice and on reload, and re-reads the reflog before a delete. Implements spec "RefLog" and the RefLog test bullet.

Files: `reflog.rs`.

Produces: `Pending` without `None`: `Delete` holds the ref name and the entries, `Revert` holds commit ids and the parent, `ClearStash`. `State` holds a `Confirm<Pending>`. `Actions::notice` withdraws, then shows. `Actions::confirm` shows, then asks. `resolve_delete(&Pending, &[ReflogEntry]) -> Option<Vec<ReflogEntry>>` is pure.

### Task 3: Browse References confirmations, and the divergence note

Deliverable: the same guarantees for pending ref deletes, and the documentation sentence. Implements spec "Browse References", its test bullet and "Documentation".

Files: `refbrowse.rs`, `docs/divergences.md`.

Produces: `ask_delete` takes `&[RefInfo]`. `resolve_delete(&Pending, &[RefInfo]) -> Option<Vec<RefLeaf>>` is pure. The reload closure holds a weak handle to clear the notice bar.

## Spec coverage

- Goal, "Both dialogs": tasks 2 and 3 (tasks 1 for the shared rules).
- RefLog table: task 2. Browse References table: task 3.
- Design and Tests: tasks 1, 2 and 3 by file.
- Documentation: task 3. Out of scope and To-dos: nothing to build.
