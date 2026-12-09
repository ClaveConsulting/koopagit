# Task plan: Settings and Sync batch git config reads (#44)

**Goal:** Settings and Sync stop starting a git process per key or per keystroke, and settings.ini
reads back every key and value it writes, without losing keys to a concurrent save or a Clear.

**Spec:** `docs/superpowers/specs/2026-12-09-settings-and-sync-batch-git-config-reads-design.md`

## Drift

- The spec cites line numbers from 50f3254; the tree is at 6a2cc20, which only adds the spec. No
  code drift.
- `options(&d, &repo)` in `sync.rs` resolves the local branch through `repo.local_branches()`. The
  spec's refresh reads the `local-branches` model entry at `local-index` on the UI thread instead;
  the model is filled from the same list when the dialog opens, so the result is the same.
- The settings tests move between pages with a `goto` helper that sets `current` directly. With
  pages filled on first show, `goto` calls the new page-show method, as the page tree's
  `page-selected` handler does.
- Settings: loading the remote list (`reload_remotes`) also reads the Local level again. The
  spec's list of cache drops does not name this. The list comes from a fresh `git remote`, so
  the remote's keys must be fresh too, or a remote added outside the dialog shows empty fields.
  It costs at most one read when the Remote page is first shown.
- Settings save: on a file system without file locks (`ErrorKind::Unsupported`), `save` writes
  without the lock, as before this change, rather than failing.

## Global constraints

- Settings keys keep their upstream TortoiseGit names. Product name "KoopaGit" in user text.
- Batched read: `git config <scope args> --list -z`; Effective has no scope argument.
- Lookup lower-cases the part before the first `.` and after the last `.`; a key with no `.` is
  never found. Last value of a repeated key wins. A value-less key reads as the empty string.
- Sync typing delay: 1000 ms single-shot `slint::Timer`, restarted per keystroke.
- settings.ini header: `# KoopaGit settings (TortoiseGit registry values), format 2`.
- Key escapes (format 2 only): `%` `%25`, `=` `%3D`, control chars below U+0020 as `%XX`, leading
  `#` `%23`, leading `;` `%3B`, leading or trailing space `%20`. `\` stays as it is.
- Value escapes: `\\`, `\n`, `\r`, plus `\t` for a tab and `\s` for an edge space.
- Lock file `<settings file name>.lock`, `File::try_lock`, retry every 20 ms, give up after 5 s with
  an error that says the settings file is locked by another KoopaGit process.
- Verification: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D
  warnings`, `cargo test --workspace --locked`.

## Files

- `crates/koopagit-core/src/gitconfig.rs`: `ConfigMap` and `GitConfig::list`.
- `crates/koopagit-core/src/remote.rs`: `Repo::config_list`, `tracking_branch_in`, the batched
  `tracking_branch` / `push_target`.
- `crates/koopagit-core/src/bugtraq.rs`: `Repo::bugtraq` from one map plus a lazy `.tgitconfig` map.
- `crates/koopagit-core/src/commit.rs`: `Repo::user_identity` from one map.
- `crates/koopagit-core/src/settings.rs`: format 2 escaping, the save lock, `save_where`.
- `crates/koopagit-dialogs/src/settings/mod.rs`: per-level cache, pages filled on first show,
  remote list on first show, Clear through `save_where`.
- `crates/koopagit-dialogs/src/sync.rs`: `compute_refresh`, the refresh worker, the typing timer,
  `ChangeList::show`.
- `crates/koopagit-ui/ui/sync.slint`: the `remote-branch-edited` callback.
- `crates/koopagit-dialogs/tests/keyboard_remote.rs`: the typing test.
- `docs/divergences.md`: the "Settings store" row.

## Tasks

### Task 1: the batched config read

Deliverable: `ConfigMap` parses `git config --list -z` and looks keys up with git's case rules;
`GitConfig::list` and `Repo::config_list` produce it. Spec: "A batched config read", Tests 1 and 2.
Files: `gitconfig.rs`, `remote.rs` (for `Repo::config_list`, next to `config_get`).
Interfaces: `ConfigMap::parse(&str) -> ConfigMap`, `ConfigMap::get(&self, &str) -> Option<&str>`,
`ConfigMap::non_empty(&self, &str) -> Option<String>`, `ConfigMap::default()` (empty),
`GitConfig::list(&self, ConfigScope) -> ConfigMap`, `Repo::config_list(&self) -> ConfigMap`.

### Task 2: the commit-side lookups

Deliverable: `Repo::bugtraq` (at most 2 processes), `tracking_branch`, `push_target` and
`user_identity` (1 process each) read through `ConfigMap`. Spec: "The commit-side lookups",
Test 7. Files: `bugtraq.rs`, `remote.rs`, `commit.rs`.
Interfaces: `pub fn tracking_branch_in(&ConfigMap, local: &str) -> Option<(String, String)>` in
`remote.rs`.

### Task 3: the Settings dialog's config cache

Deliverable: the dialog keeps one `ConfigMap` per level, fills a git page the first time it is
shown, loads the remote list the first time the Remote page is shown, re-reads a level on a
level click and drops the cache after every write. Spec: "The Settings dialog", Test 9.
Files: `settings/mod.rs`.
Interfaces: `State::show_page(&mut self, usize)` (sets `current` and fills on first show), used
by `on_page_selected` and the tests' `goto`; `State::level(&mut self, ConfigScope) -> &ConfigMap`;
`State::drop_config_cache(&mut self)`; `GitPage.filled: bool`.

### Task 4: settings.ini format 2

Deliverable: `save` writes the format 2 header, percent-escaped keys and `\s`/`\t` value escapes;
reading decodes keys only under the header, so old files load as before and the first save
converts them. Spec: "The settings file" (Format 2, Keys, Values, Reading, Saving an old file),
Tests 3 and 4. Files: `settings.rs`.

### Task 5: the settings save lock

Deliverable: `save` holds an exclusive OS lock on `<file>.lock` from before the read to after the
rename, retrying every 20 ms for 5 s. The divergences row is updated for format 2 and the lock.
Spec: "The lock", "`docs/divergences.md`", Test 5. Files: `settings.rs`, `docs/divergences.md`.

### Task 6: Clear saves only the cleared keys

Deliverable: `Settings::save_where` merges only picked keys; `State::clear` saves only the
cleared target's keys and does not save for temp files, log cache or authentication. Spec: "Clear
on the Saved Data page", Tests 6 and 8. Files: `settings.rs`, `settings/mod.rs`.
Interfaces: `Settings::save_where(&mut self, impl Fn(&str) -> bool) -> Result<()>`.

### Task 7: the Sync refresh worker and typing delay

Deliverable: the Remote Branch box's typing restarts a 1000 ms timer; every refresh reads its
inputs on the UI thread and computes on a `LatestWorker`; the first result picks the Out tab when
there are outgoing commits. Spec: "The Sync dialog", Tests 10 and 11. Files: `sync.rs`,
`sync.slint`, `tests/keyboard_remote.rs`.
Interfaces: `RefreshRequest { local_branch, url, remote_branch }`,
`compute_refresh(&Path, &RefreshRequest, impl Fn() -> bool) -> Option<RefreshResult>`,
`ChangeList::show(Vec<ChangedFile>, Option<(String, String)>)`.

## Spec coverage

- Goal 1, "A batched config read": Task 1. "The Settings dialog": Task 3. "The commit-side
  lookups": Task 2.
- Goal 2, "The Sync dialog": Task 7.
- Goal 3, "The settings file" format, keys, values, reading, old files: Task 4.
- Goal 4, "The lock": Task 5.
- Goal 5, "Clear on the Saved Data page": Task 6.
- "`docs/divergences.md`": Task 5. Tests 1-2: Task 1; 3-4: Task 4; 5: Task 5; 6, 8: Task 6;
  7: Task 2; 9: Task 3; 10-11: Task 7.
- To-dos: none, and no operator action is needed.
