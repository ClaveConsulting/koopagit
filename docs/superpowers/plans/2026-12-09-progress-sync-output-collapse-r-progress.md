# Plan: Progress / Sync output, collapse `\r` lines, coalesce updates, cap the buffer

## Goal

Git output in the progress dialog and the Sync dialog stays small and cheap: `\r` progress lines are
overwritten, the UI refreshes at most every 100 ms, retained output is capped, and split UTF-8
characters decode correctly.

## Spec

`docs/superpowers/specs/2026-12-09-progress-sync-output-collapse-r-progress-design.md` (issue #25).
The spec has one phase.

## Drift

None found. The tree matches the spec's description: `OutputBuffer` lives in `progress.rs`, and
`sync.rs` imports it from there and has its own reader loop and `push_text`.

## Global constraints

- `output.rs` has no Slint dependency and is unit-tested directly.
- Cap default 2 MiB, key `GitOutputLimitinKiB`, clamped to 16 KiB..=100 MiB (16..=102400 KiB).
- Truncation marker: `"\n\n...\n"` then `"[Output truncated at about N KiB]\n"`, N = retained bytes / 1024.
- UI refresh timer: repeated `slint::Timer`, 100 ms, shows the text only when it changed.
- Reader threads never call `upgrade_in_event_loop` for output.
- Lines the dialog writes (`push_line`) are always appended, also after truncation.
- Do not touch `progress.slint`, `sync.slint`, or the Rebase dialog.
- No new divergence from TortoiseGit, so `docs/divergences.md` is unchanged.
- Each task ends with fmt, clippy `-D warnings` and tests passing.

## File list

- `crates/koopagit-dialogs/src/output.rs` (new): `OutputBuffer`, `Utf8Decoder`, `spawn_reader`, `output_limit`, and their unit tests.
- `crates/koopagit-dialogs/src/lib.rs`: declares `pub mod output`.
- `crates/koopagit-dialogs/src/progress.rs`: drops its `OutputBuffer`, uses the shared reader, the limit and a 100 ms timer per window.
- `crates/koopagit-dialogs/src/sync.rs`: uses the shared buffer and reader, one window-long timer, clears the log on Pull/Push.

## Tasks

### Task 1: the shared output module

Deliverable: `output.rs` with the buffer (`\r` overwrite state across reads, byte cap with marker,
changed flag), the UTF-8 decoder, the reader spawner and the limit reader, with both dialogs
switched to the new buffer type so the `\r` and split-character fixes are live.
Spec sections: "A shared output module", "Tests".
Files: `output.rs`, `lib.rs`, `progress.rs`, `sync.rs` (imports and reader loops only).
Interfaces for later tasks: `OutputBuffer::new(limit)`, `Default`, `push_str`, `push_line`, `clear`,
`text`, `take_changed` returning `Option<String>`; `Utf8Decoder::new`, `decode`, `finish`;
`spawn_reader(reader, push)` returning a join handle; `output_limit(&Settings)` returning bytes.

### Task 2: the progress dialog refreshes on a timer

Deliverable: the progress dialog reads the limit once, shows output through a 100 ms timer kept
per window id, and the final event-loop closure sets the full text and stops the timer.
Spec sections: "Coalesced UI updates" (Progress dialog), "What does not change".
Files: `progress.rs`.
Interfaces: none for later tasks.

### Task 3: the Sync dialog refreshes on a timer and clears per operation

Deliverable: the Sync dialog builds its buffer from `output_limit`, shows output through one
timer kept in its state, drops `push_text`, sets the text once more when a command ends, and clears
the log when Pull/Fetch or Push is pressed (not on the continued calls).
Spec sections: "Coalesced UI updates" (Sync dialog), "Sync clears its log per operation".
Files: `sync.rs`.
Interfaces: none.

## Spec walk

Goal 1 and 4 and the tests: task 1. Goal 2: tasks 2 and 3. Goal 3: tasks 1 (cap), 3 (clear).
Upstream behaviour, decisions 1 to 6: tasks 1 to 3 as above. To-dos: none.
