# Launcher startup: /urlhandler, git and config checks, /path on Unix, DialogTitles, About

**Goal:** `koopagit-proc` starts up as TortoiseGitProc does (spec-dialogs §1.1 and §1.2): URL handler, exact command lookup, git and config checks, `Debug`, `DialogTitles` and a real About dialog.

**Spec:** `docs/superpowers/specs/2026-12-10-launcher-urlhandler-git-not-found-and-co-design.md`

## Drift

- The spec says `probe` starts git "the same way `Git` starts git (no console window on Windows)". `Git::command` sets no creation flags today, so `probe` matches it: stdin closed, no extra flags.
- The spec asks for the git directory "that `gix::discover::upwards` finds". `koopagit-proc` has no `gix` dependency, so a small `Repo::git_dir_upwards(dir) -> Option<PathBuf>` in `repo.rs` wraps it, next to the existing work-tree helper that already calls `gix::discover::upwards`.
- `cli.rs` has a test that lets `autotexttest` sit in `COMMANDS` without a subcommand. With `autotexttest` moved to `RESERVED`, that exception goes.
- `extras::firststart` takes no invocation today. It gains a start-page parameter.

## Global constraints

- Every message box caption is `KoopaGit`. Texts are verbatim from the spec's "Texts" table.
- `MIN_GIT = (2, 34)`. Website URLs: `https://gitforwindows.org/` on Windows, `https://git-scm.com/downloads` elsewhere.
- Settings keys `Debug` and `DialogTitles`, DWORD, default 0.
- Each startup step that shows a message box and stops ends with exit status 1.
- The clap subcommand grammar keeps working; no arguments still prints usage.
- `startup.rs` functions run no process and read no file.
- Every divergence goes in `docs/divergences.md`.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` pass.

## File list

- `crates/koopagit-core/src/launcher.rs`: parser (command case, `unquote`, escaping in `to_args`, `/key /value` on Unix), `Invocation::from_url_handler`.
- `crates/koopagit-core/src/startup.rs` (new): `url_handler`, `GitProbe`, `MIN_GIT`, `git_problem`, `GitProblem`, `config_problem`, `debug_text`, `title_path`.
- `crates/koopagit-core/src/lib.rs`: declares `startup`.
- `crates/koopagit-core/src/settings.rs`: keys `DEBUG`, `DIALOG_TITLES`.
- `crates/koopagit-core/src/git_cli.rs`: `probe`, `resolve_exe`, `parse_version` visible to `startup`.
- `crates/koopagit-core/src/repo.rs`: `Repo::git_dir_upwards`.
- `crates/koopagit-dialogs/src/lib.rs`: process-wide title mode, `set_title_mode`, `window_title` through `title_path`.
- `crates/koopagit-dialogs/src/about.rs` (new): `about_text`, `run`.
- `crates/koopagit-ui/ui/extras.slint`, `crates/koopagit-ui/ui/dialogs.slint`: `AboutDialog` component and its export.
- `crates/koopagit-dialogs/src/extras.rs`: `firststart` opens on a given page.
- `crates/koopagit-proc/src/main.rs`: startup steps, `lookup`, `Lookup`, `RESERVED`, `NO_GIT`.
- `crates/koopagit-proc/src/cli.rs`: test exception for `autotexttest` removed.
- `README.md`, `docs/divergences.md`, `docs/spec/spec-dialogs.md`: Part 4.

## Tasks

### Task 1: the command-line parser

Deliverable: `Invocation::parse` keeps the command's case, reads `""` in quoted values in both forms, lets a path key take a `/…` value on Linux and macOS, and `to_args` escapes a value that starts with `"`.
Spec: Part 1 `launcher.rs` items 1 to 4; Tests, `launcher.rs`; Part 4 divergence row "`/key value` with a `/` value".
Files: `launcher.rs`, `docs/divergences.md`.
Interfaces: `unquote(&[u8]) -> Cow<[u8]>` (private); `Invocation::command` holds the value as given.

### Task 2: the pure startup rules and the git probe

Deliverable: the new `startup` module, the two settings keys, `Invocation::from_url_handler`, `git_cli::probe` and `resolve_exe`, and `Repo::git_dir_upwards`, all with unit tests.
Spec: Part 1 `startup.rs` items 1 to 7; `git_cli.rs`; Tests for `startup.rs` and `git_cli.rs`.
Files: `startup.rs`, `lib.rs`, `settings.rs`, `launcher.rs`, `git_cli.rs`, `repo.rs`.
Interfaces: `url_handler(&str) -> Option<String>`; `Invocation::from_url_handler(&str) -> Option<Invocation>`; `enum GitProbe { NotFound, Unreadable(String), Version { major, minor, line } }`; `MIN_GIT: (u32, u32)`; `git_problem(&GitProbe, &Path, windows: bool) -> Option<GitProblem>` with fields `text`, `website`, `website_label`; `config_problem(bool, &str) -> Option<String>`; `debug_text(&[OsString]) -> String`; `title_path(&Path, Option<&Path>, u32) -> String`; `git_cli::probe(&Path) -> GitProbe`; `git_cli::resolve_exe() -> PathBuf`; `Repo::git_dir_upwards(&Path) -> Option<PathBuf>`.

### Task 3: the About dialog

Deliverable: `/command:about`, an unknown command and a missing command open the `AboutDialog` with version, launcher folder, git version and path, credits and licence, a website link, Check For Updates and OK.
Spec: Part 2 step 10; Part 3; Tests, `about.rs`; Part 4 divergence row "About dialog".
Files: `about.rs`, `lib.rs` (dialogs), `extras.slint`, `dialogs.slint`, `main.rs`, `docs/divergences.md`.
Interfaces: `about_text(version: &str, exe_dir: &Path, git: &GitProbe, git_path: &Path) -> String`; `about::run() -> DialogResult<i32>`.

### Task 4: window titles (DialogTitles)

Deliverable: the launcher sets the title mode from `DialogTitles` and the found work tree once; with mode 1 window titles show the path from the repository folder's name.
Spec: Part 2 step 9; Part 1 `startup.rs` item 6.
Files: `crates/koopagit-dialogs/src/lib.rs`, `main.rs`.
Interfaces: `koopagit_dialogs::set_title_mode(mode: u32, root: Option<PathBuf>)`.

### Task 5: the launcher's startup sequence

Deliverable: `main` runs Debug, parse, URL handler, exact lookup with "Command not implemented", the no-git list, the git check, the config check, then the repository requirement; `firststart` honours `/page`; README and divergences document it.
Spec: Part 2 steps 1 to 8 and the `firststart` paragraph; Tests, `koopagit-proc`; Part 4 (README, the remaining divergence rows, spec-dialogs §1.2).
Files: `main.rs`, `cli.rs`, `extras.rs`, `README.md`, `docs/divergences.md`, `docs/spec/spec-dialogs.md`.
Interfaces: `lookup(&str) -> Lookup`, `enum Lookup { Run(&'static str, Needs), NotImplemented, About }`, `RESERVED`, `NO_GIT`; `extras::firststart(repo, settings, page: i32)`.

## Spec coverage

- Goal table points 1, 4, 5, 8: tasks 1, 2 and 5. Points 2, 3, 9: tasks 2 and 5. Point 6: tasks 2 and 4. Point 7: task 3.
- Upstream behaviour and Texts: tasks 2 (texts) and 5 (order).
- Part 1: tasks 1 and 2. Part 2: tasks 3, 4 and 5. Part 3: task 3. Part 4: tasks 1, 3 and 5. Tests: each task carries its own.
- To-dos: none.
