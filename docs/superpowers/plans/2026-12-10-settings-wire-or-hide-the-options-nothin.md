# Settings: wire or hide the options nothing reads (task plan)

**Goal**: every option a Settings page saves is read by KoopaGit or shown disabled as "not
available", project-level `tgit.*` keys take effect, and the Saved Data, Advanced, Remote,
Colors, Git and Issue Tracker Config pages behave as TortoiseGit's.

**Spec**: `docs/superpowers/specs/2026-12-10-settings-wire-or-hide-the-options-nothin-design.md`

## Drift

- The spec cites `commit.rs:499-504` and `:776-778`; the reads sit at `commit.rs:499-504` and
  `:776-779`. Same code, built to the intent.
- `GitConfig::get(Effective, .., true)` today asks git for the merged value first and only then
  `.tgitconfig`. The build changes it to Local, then Project, then Effective (spec 1.1).
- The Settings dialog's `config_value` mirrors the old order; it follows the new one.
- Reader test (spec 3.9): several files put `#[cfg(test)]` on a single item before their real
  code (`log.rs:44`), so the test cuts a file at its first `#[cfg(test)]` module, not line.
- Reader test: git's own keys (`core.autocrlf`, `core.safecrlf`, `core.quotepath`) and the
  proxy and SSH keys, which Settings Apply turns into `http.proxy` and `core.sshCommand`, have
  no reader by name. A third table, `READ_ELSEWHERE`, names who uses them.
- Reader test: `RevGraphUseLocalForCur` (Colors 1) and `DiffViewer` (the unified-diff viewer)
  have no reader; they go into the "another item's" table under the areas spec 3.9 names.
  `tgit.logwidthmarker` fits no named area, so its row is marked unavailable (after review).
- Spec 1.5 says that with `TGitCacheRecurseSubmodules` off the run "stays as today", and that
  only a moved commit marks a submodule modified. Before this item, a submodule with uncommitted
  changes also showed modified. The build follows the stated rule, which is upstream's: the
  option is off by default upstream too, and off keeps a submodule's own changes out of the
  parent. `submodule.<name>.ignore` still applies.

## Global constraints

- Unavailable rows: disabled, label ends with ` (not available in KoopaGit)`.
- Platform-only options are left out on the other platforms (Putty Key pattern).
- Project lookup order: Local, then `.tgitconfig` (bare: `HEAD:.tgitconfig`), then Effective.
- Action log: `logfile.txt` beside the settings file; block = empty line, then
  `YYYY-MM-DD - HH:MM:SS - <repo path>`, then lines; cap `MaxLinesInLogfile` (default 4000),
  0 = off; lock `logfile.txt.lock`, 2 s wait; `User canceled` last line on abort.
- Sync offset: `(n % 5) * 30` px up when `n > 0` and `SyncDialogRandomPos`; +150 px when the
  top would leave the screen.
- `TagOptNoTagsWarning`: 6 = Yes, 7 = No.
- Exact copy for the notices, buttons and window title as the spec quotes them.
- Every change ends with `cargo fmt --check`, clippy `-D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/src/gitconfig.rs`: `ProjectConfig`, `ConfigMap::iter`, the new
  Effective order of `GitConfig::get`.
- `crates/koopagit-core/src/bugtraq.rs`: `bugtraq()` on `project_config()`; `BugTraq::find_ids`.
- `crates/koopagit-core/src/repo.rs`: `Repo::project_config()`.
- `crates/koopagit-core/src/actionlog.rs` (new): log path and `append`.
- `crates/koopagit-core/src/git_cli.rs`: one list of child variables, `Git::environment()`.
- `crates/koopagit-core/src/status.rs`: the submodule flag of the overlay status run.
- `crates/koopagit-shell/src/overlay.rs`: `OverlaySettings::recurse_submodules`.
- `crates/koopagit-explorer/src/com.rs`, `Cargo.toml`: elevated-process overlay switch.
- `crates/koopagit-proc/src/main.rs`, `cli.rs`: the Extra PATH step, `/seq` for sync.
- `crates/koopagit-dialogs/src/commit.rs`: `tgit.*` through `project_config()`.
- `crates/koopagit-dialogs/src/progress.rs`: write the action log when a job ends.
- `crates/koopagit-dialogs/src/sync.rs`: the random start offset.
- `crates/koopagit-dialogs/src/settings/pages.rs`: `unavailable`, `restorable`, new buttons,
  the Advanced table.
- `crates/koopagit-dialogs/src/settings/mod.rs`: page behaviour (Remote, Advanced, Saved Data,
  buttons, Test window glue).
- `crates/koopagit-dialogs/src/settings/credentials.rs` (new, Windows): `git:*` credentials.
- `crates/koopagit-ui/ui/settings.slint`, `msgbox.slint`, `bugtraqtest.slint` (new): rows,
  notice check box, the Regex Tester window.
- `crates/koopagit-dialogs/tests/settings_readers.rs` (new): the reader test.
- `docs/divergences.md`: the Settings rows of Part 4.

## Tasks

### Task 1: project properties lookup

Deliverable: `ProjectConfig` with Local, Project, Effective maps; `Repo::project_config()`;
`bugtraq()`, the Commit dialog's `tgit.logminsize` / `tgit.warnnosignedoffby`,
`GitConfig::get(Effective, .., true)` and the Settings `config_value` all use that order.
Spec 1.1. Files: gitconfig.rs, repo.rs, bugtraq.rs, commit.rs, settings/mod.rs.
Interfaces: `ProjectConfig::get(&str) -> Option<String>`, `ProjectConfig::non_empty(&str) ->
Option<String>`, `Repo::project_config() -> ProjectConfig`, `ConfigMap::iter()`.

### Task 2: the action log

Deliverable: `actionlog::path()` and `actionlog::append(repo, lines, max_lines)`; the progress
dialog appends each job's output when it ends; Saved Data Show / Clear enabled only while the
file exists; the docs row "Saved Data: action log". Spec 1.2, 2.1, 3.7 (action log), Part 4.
Files: actionlog.rs, lib.rs, progress.rs, settings/mod.rs, docs/divergences.md.

### Task 3: Extra PATH and Show Environment Variables

Deliverable: the launcher appends `MSysGitExtra` folders to `PATH`; `Git::environment()`
shares one list with `Git::command`; General gets "Show Environment Variables". Spec 1.3, 3.2.
Files: git_cli.rs, koopagit-proc main.rs, pages.rs, settings/mod.rs.
Interfaces: `extend_path(current: Option<&OsStr>, extra: &str) -> Option<OsString>` in the
launcher; `Git::environment() -> Vec<(OsString, OsString)>`.

### Task 4: Bug-ID matching and the Regex Tester

Deliverable: `BugTraq::find_ids`; `bugtraq.logregex` as a two-line field with inherit; the
Test button and the "Bugtraq Regex Tester - KoopaGit" window; docs row. Spec 1.4, 3.6, Part 4.
Files: bugtraq.rs, pages.rs, settings/mod.rs, settings.slint, bugtraqtest.slint, ui lib,
docs/divergences.md.

### Task 5: overlays for submodules and elevated processes

Deliverable: `OverlaySettings::recurse_submodules` reaches the status run; Windows hides
overlays in an elevated process when `ShowOverlaysOnlyNonElevated` is on; that row is left out
on macOS and Linux; docs Icon Overlays row. Spec 1.5, 2.3, Part 4.
Files: status.rs, overlay.rs, koopagit-explorer com.rs and Cargo.toml, pages.rs,
docs/divergences.md.

### Task 6: Sync start position

Deliverable: `/seq:<n>` accepted for `sync`; the pure offset function and its use after the
stored position is applied. Spec 2.2. Files: cli.rs, sync.rs.
Interfaces: `random_pos_offset(seq, y, enabled, screen_top) -> y`.

### Task 7: unavailable rows, Restore Default, Edit systemwide gitconfig, Saved Data rows

Deliverable: `Opt::unavailable` and `Opt::restorable`; the spec 3.1 options marked; Colors 1 / 3
Restore Default resets the marked rows; Git page "Edit systemwide gitconfig"; Log messages
(Show log dialog) stays disabled; Authentication data on Windows counts and deletes `git:*`
credentials, unavailable elsewhere; docs rows. Spec 3.1, 3.4, 3.5, 3.7, Part 4.
Files: pages.rs, settings/mod.rs, settings/credentials.rs, koopagit-dialogs Cargo.toml,
docs/divergences.md.

### Task 8: the Remote page

Deliverable: changed-field writes, collision warning, empty-list hint, notice bar check box
and the stored `TagOptNoTagsWarning`; docs "Small UI differences". Spec 3.3, Part 4.
Files: pages.rs, settings/mod.rs, msgbox.slint, settings.slint, docs/divergences.md.
Interfaces: `remote_name_collides(local: &ConfigMap, name: &str) -> bool`.

### Task 9: the Advanced page

Deliverable: upstream's 52 entries with defaults, typed validation, unavailable entries,
writes on Apply. Spec 3.8, Part 4 (Advanced row). Files: pages.rs, settings/mod.rs,
settings.slint, docs/divergences.md. Interfaces: `pages::ADVANCED` table of
`(name, AdvType, default, read)`.

### Task 10: the reader test and the "not used" docs row

Deliverable: `tests/settings_readers.rs` as spec 3.9, its two tables, and the divergences row
"Options KoopaGit does not use". Spec 3.9, Part 4. Files: the test, settings module exports,
docs/divergences.md.

## Spec coverage

1.1 Task 1. 1.2 Task 2. 1.3 Task 3. 1.4 Task 4. 1.5 Task 5. 2.1 Task 2. 2.2 Task 6. 2.3 Task 5.
3.1 Task 7. 3.2 Task 3. 3.3 Task 8. 3.4 Task 7. 3.5 Task 7. 3.6 Task 4. 3.7 Tasks 2 and 7.
3.8 Task 9. 3.9 Task 10. Part 4 spread over the tasks that change each behaviour. To-dos: none.
