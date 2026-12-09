# Explorer extension hardening: task plan

## Goal

The Windows Explorer extension survives panics, drops stale overlays after one second, does not hold
a lock while computing status, and launches dialogs without a console window.

## Spec

`docs/superpowers/specs/2026-12-09-explorer-shell-extension-panic-guard-at--design.md`. Issue #38.

## Drift

None found. `overlay_for_path(path, &OverlaySettings)` and `OverlaySettings: Clone` match the spec.
`windows` and `windows-core` are both at 0.101, and the `x86_64-pc-windows-msvc` target is installed,
so the Explorer crate can be type-checked and its tests compiled from this machine (they cannot run).

## Global constraints

- Caught panic gives `E_UNEXPECTED`; `DllMain` gives `BOOL(0)`.
- Status cache TTL 1 second; settings cache TTL 2 seconds.
- `Expiring::new` is `const`; an entry is fresh when `now.saturating_duration_since(stored_at) < ttl`.
- `CREATE_NO_WINDOW` is `0x0800_0000`. `DETACHED_PROCESS` is not set. No `windows_subsystem` attribute.
- Poisoned locks are recovered with `into_inner`.
- Verify: `cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked`, and a Windows-target check of `koopagit-explorer`.

## File list

- `crates/koopagit-shell/src/expiring.rs` (new): generic one-entry cache with expiry, and its unit tests.
- `crates/koopagit-shell/src/lib.rs`: export `pub mod expiring`.
- `crates/koopagit-shell/src/actions.rs`: `spawn_detached` calls a private `hide_console`.
- `crates/koopagit-explorer/src/lib.rs`: `guard` and `guard_hresult`, guarded entry points, expiring caches, free `insert_nodes` with rollback, tests.
- `docs/divergences.md`: "Status cache" row additions.
- `crates/koopagit-explorer/README.md`: cache bullet and a new panic/console bullet.

## Tasks

### Task 1: the expiring cache

Deliverable: `Expiring<K, V>` with `new`, `get` and `put`, tested without sleeping.
Spec: Part 2, Tests 1.
Files: `expiring.rs`, `lib.rs` of `koopagit-shell`.
Produces: `koopagit_shell::expiring::Expiring`, with `const fn new(ttl: Duration)`,
`get(&self, &K, Instant) -> Option<&V>` and `put(&mut self, K, V, Instant)`.

### Task 2: no console window for launched programs

Deliverable: `spawn_detached` sets `CREATE_NO_WINDOW` on Windows through `hide_console`, a no-op elsewhere.
Spec: Part 5. No automated test (creation flags cannot be read back); existing `actions.rs` tests stay green.
Files: `actions.rs` of `koopagit-shell`.

### Task 3: the hardened Explorer extension and docs

Deliverable: every COM method and DLL export runs inside `guard`, `guard_hresult` or `catch_unwind`;
`cached_overlay` and `overlay_settings` use `Expiring` with no lock held during computation;
`insert_nodes` is a free function that rolls back failed inserts and destroys a failed popup.
Docs updated.
Spec: Parts 1, 3, 4, Documentation, Tests 2.
Files: `koopagit-explorer/src/lib.rs`, `docs/divergences.md`, `koopagit-explorer/README.md`.
Produces: private `guard`, `guard_hresult`, `insert_nodes`, `cached_overlay`, `overlay_settings`.
Tests are `#[cfg(test)]` in the Explorer crate; they run only on Windows, so here they are compiled
with `cargo check --tests --target x86_64-pc-windows-msvc` and `cargo clippy` for that target.

## Spec walk

Goal 1 and Part 1: Task 3. Goal 2, 3 and Part 2, 3: Tasks 1 and 3. Goal 4 and Part 4: Task 3.
Goal 5 and Part 5: Task 2. Documentation: Task 3. Tests 1: Task 1. Tests 2: Task 3. Tests 3: Tasks 1 and 2.
To-dos: none.
