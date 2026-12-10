# Launcher: /urlhandler, git-not-found and config-error checks at startup, /path with a space on Unix, DialogTitles, About dialog

Issue: #99

## Goal

`koopagit-proc` starts up the way TortoiseGitProc does (`docs/spec/spec-dialogs.md` §1.1 and §1.2). The nine points of the issue were checked again at commit 93cd7bc. #40 (OsString arguments, one `/path:` per path outside Windows) and #26 (the temp purge) did not touch any of them, so all nine are in scope:

| Point | State at 93cd7bc |
|---|---|
| 1. `/urlhandler:` | Not read. `clone.rs` reads `/hasurlhandler` only. |
| 2. Git not found or too old | No check. Each command fails later with git's own error. |
| 3. Config that does not parse | No check. |
| 4. `/path <value>` on Unix | `Invocation::parse` takes the next argument as a value only when it does not start with `/` or `-`, so `/path /home/me/repo` gives an empty `/path` and a key `home/me/repo`. |
| 5. `""` in a quoted value | `unquote` strips the outer quotes only, and only in the `/key:value` form. |
| 6. `DialogTitles` | Not read. `window_title` always shows the full path. |
| 7. About | A plain message box (`main.rs`, `("about", _)`). |
| 8. Command names | `parse` lower-cases the `/command:` value. The reserved names fall back to About without a message. |
| 9. `Debug` | Not read. |

The clap subcommand grammar (`koopagit <command> ...`, a documented addition) keeps working as today. With no arguments at all it still prints usage.

Out of scope: registering the URL schemes with the operating system (the README says how), the Windows 11 context menu, and an Advanced settings page that lists `Debug` and `DialogTitles` with their defaults. People set both keys in `settings.ini`, as they set other keys that no page shows.

## Upstream behaviour this spec follows

Read from TortoiseGit master: `src/TortoiseProc/TortoiseProc.cpp` (`InitInstance`), `src/TortoiseProc/Commands/Command.cpp` and `Command.h`, `src/Utils/CmdLineParser.cpp`, `src/TortoiseProc/AboutDlg.cpp` and `src/Resources/TortoiseProcENG.rc`.

The startup order upstream:

1. `Debug` = 1 shows the raw command line (`AfxMessageBox(m_lpCmdLine, MB_OK | MB_ICONINFORMATION)`).
2. `/urlhandler:<url>` replaces the whole command line with `/command:clone /url:<url> /hasurlhandler`. Every other argument is dropped. The prefixes, in this order:
   - `tgit://clone/` is cut off;
   - `github-windows://openRepo/` and `x-github-client://openRepo/` are cut off, and then the text from the first `?` on, when that `?` is not the first character;
   - `smartgit://cloneRepo/` is cut off;
   - a URL that starts with `git://` is kept whole.
   - Any other value shows `IDS_ERR_INVALIDPATH` and stops. There is no URL decoding.
3. The command is found by an exact, case-sensitive compare against the lower-case names of `Command.cpp`. A missing or unknown name runs About with no message. `crash`, `dropcopy`, `pastecopy`, `pastemove`, `rebuildiconcache` and `unignore` (in `#if 0`) and `stashlist` (no `case`) show `Command not implemented` (caption `TortoiseGit`, error icon) and then run About.
4. A command that does not need git and takes no path runs now, before any check.
5. When `CheckMsysGitDir` fails, a message box with `IDS_PROC_NOMSYSGIT`, error icon, and the buttons `&Set Git path` / `&Open Git for Windows WebSite` / `A&bort`. Set Git path runs `/command:firststart /page:2` (the wizard's git page). The website button opens Git for Windows' site. Abort stops. In all three cases the process ends after that; there is no second check. Then `CheckGitVersion` runs.
6. After the repository checks, every git config file is read. On a parse error, a message box with the parser's error text, error icon, and the buttons `&Edit .git/config` / `Edit &global .gitconfig` / `A&bort`. Each edit button opens that file in the alternative editor (`LaunchAlternativeEditor`). The process then ends.

Upstream's minimum git version and the text of its "too old" message could not be read (`ConfigureGitExe.cpp` was not found). The string table holds `IDS_GITVER_REQUIRED` `%1!s! requires Git >= %2!s!` and `IDS_ERR_GITNOVALIDOUTPUT` `Could not get read version information from git.exe.\nGot: "%s"`. This spec uses those two strings (Decision 4).

## Texts

`\n` is a line break. Every message box caption is `KoopaGit`.

| Where | Text | Buttons |
|---|---|---|
| Debug | The arguments, see Part 2 step 1 | `OK` (information icon) |
| Unknown URL handler | `The URL '<url>' cannot be cloned.\nKoopaGit opens tgit://clone/, github-windows://openRepo/, x-github-client://openRepo/, smartgit://cloneRepo/ and git:// links.` | `OK` (error icon) |
| Not implemented | `Command not implemented` | `OK` (error icon) |
| Git not found, Windows | `No git.exe found.\n\nKoopaGit requires a git.exe for its operations (e.g., such as provided by the Git for Windows package).` | `&Set Git path` / `&Open Git for Windows WebSite` / `A&bort` |
| Git not found, Linux and macOS | `No git found.\n\nKoopaGit requires git for its operations (e.g., such as provided by your system's package manager).` | `&Set Git path` / `&Open Git WebSite` / `A&bort` |
| Git output not readable | `Could not get read version information from git.\nGot: "<stdout and stderr, trimmed>"` | as "Git not found" on the same platform |
| Git too old | `KoopaGit requires Git >= 2.34\n\nFound: <first line of git --version> (<git path>)` | as "Git not found" on the same platform |
| Config does not parse | git's error text (stderr, trimmed) | `&Edit .git/config` / `Edit &global .gitconfig` / `A&bort`; the first button only when a repository was found (Decision 5) |

The website buttons open `https://gitforwindows.org/` on Windows and `https://git-scm.com/downloads` elsewhere.

## Part 1: core (`crates/koopagit-core`)

### `launcher.rs`: the parser

1. **Command names.** `parse` keeps the `/command:` value exactly as given. It does not lower-case it. A missing or empty `/command` still gives `about`. `Invocation::new` is unchanged. Update the doc comment of `Invocation::command`, and the `/command:Log` tests, which now expect `Log`.
2. **Quoted values.** A new `unquote(value: &[u8]) -> Cow<[u8]>` replaces today's `unquote`. It applies to the value of both forms, `/key:value` and `/key value`:
   - A value that does not start with `"` is returned unchanged, with any `"` inside it.
   - A value that starts with `"` is read from the next byte. `""` gives one `"`. The first `"` that is not followed by another `"` ends the value, and the bytes after it are dropped. Without such a `"`, the value runs to the end.
3. **Escaping on output.** `to_args` writes a value that starts with `"` as upstream's `EscapeValue` does: a `"`, the value with every `"` doubled, and a closing `"`. Other values are written as today. So `parse(to_args())` gives back every invocation, including one whose value starts with a quote.
4. **`/key value` with a value that starts with `/`.** After a bare key (no `:`), the next argument is the key's value under these rules, checked in order:
   - It starts with `-`: it is not the value. The key has an empty value, as today.
   - It does not start with `/`: it is the value, as today.
   - It starts with `/`, the platform is Linux or macOS, and the key is one of `PATH_KEYS`: it is the value, unless it has the shape `/<name>:<anything>` where `<name>` is one or more ASCII letters or digits. That shape is the next key.
   - Otherwise it is not the value.

   So on Linux and macOS `/path /home/me/repo` and `/path /tmp` give a path, and `/path /command:log` gives an empty `/path` and a command. Windows is unchanged.

### `startup.rs` (new module): pure startup rules

Every function here takes what was found and returns a decision. None of them runs a process or reads a file.

1. **`url_handler(url: &str) -> Option<String>`**: the clone URL for a `/urlhandler:` value, by upstream's rules above (case-sensitive prefixes, no decoding). An empty result after cutting a prefix is `None`. `None` for any other value.
2. **`Invocation::from_url_handler(url) -> Option<Invocation>`** in `launcher.rs`, built from `url_handler`: `Invocation::new("clone").with("url", url).with_switch("hasurlhandler")`, or `None` when `url_handler` gives `None`.
3. **Git probe.** `pub enum GitProbe { NotFound, Unreadable(String), Version { major: u32, minor: u32, line: String } }` and `pub const MIN_GIT: (u32, u32) = (2, 34);`. `git_problem(probe: &GitProbe, exe: &Path, windows: bool) -> Option<GitProblem>` returns `None` for a version at or above `MIN_GIT`. Otherwise it returns a `GitProblem { text: String, website: &'static str, website_label: &'static str }` with the texts of the table, chosen by `windows`. The `Version` probe is parsed by `git_cli`'s existing `parse_version`.
4. **Config problem.** `config_problem(success: bool, stderr: &str) -> Option<String>`: `Some(stderr trimmed)` when `success` is false and `stderr` contains `bad config`. Any other failure gives `None`: the command goes on, and git reports that failure itself when the command runs it. This keeps a repository that git refuses for another reason (for example `safe.directory`) out of this dialog.
5. **Debug text.** `debug_text(args: &[OsString]) -> String`: the arguments (program name excluded, as `m_lpCmdLine`), lossily converted, joined with one space. An argument that is empty or holds a space, a tab or a `"` is written as `EscapeValue` writes it.
6. **Dialog titles.** `title_path(path: &Path, root: Option<&Path>, dialog_titles: u32) -> String`:
   - `dialog_titles` is not 1, or `root` is `None`, or `path` is not under `root`: `path` as today.
   - Otherwise the path relative to the parent of `root`: root `/home/me/proj` and path `/home/me/proj/src/a.rs` give `proj/src/a.rs` (with the platform's separator), and the root itself gives `proj`. A root without a parent shows `path` unchanged.
7. **Settings keys** in `settings::keys`: `DEBUG = "Debug"` and `DIALOG_TITLES = "DialogTitles"`, both DWORDs with default 0.

### `git_cli.rs`: probing git

`pub fn probe(exe: &Path) -> GitProbe` runs `<exe> --version` with stdin closed, the same way `Git` starts git (no console window on Windows). A spawn error of kind `NotFound` (or `PermissionDenied`) is `NotFound`. A non-zero exit, or output that `parse_version` cannot read, is `Unreadable(stdout and stderr)`. The result is cached per executable, next to `version_of`'s cache. `pub fn resolve_exe() -> PathBuf` returns `KOOPAGIT_GIT` when set, else the first `git` (`git.exe` on Windows) found on `PATH`, else `git`. The About dialog and the "too old" message show this path.

## Part 2: the launcher (`crates/koopagit-proc/src/main.rs`)

`main` runs these steps in this order. Each step that shows a message box and stops ends with exit status 1.

1. **Debug.** Load the settings first. When `Debug` is 1, show `debug_text(args)` in an information message box, then go on.
2. **Parse** as today: the upstream grammar with `Invocation::parse`, else the clap grammar.
3. **URL handler.** When the invocation has `urlhandler`, replace it with `Invocation::from_url_handler(<its value>)`. `None` shows the "Unknown URL handler" text, with the value in place of `<url>`, and stops.
4. **Command lookup.** A new pure function `lookup(command: &str) -> Lookup`, with `enum Lookup { Run(&'static str, Needs), NotImplemented, About }`:
   - an exact, case-sensitive match in `COMMANDS` is `Run`;
   - an exact match in a new `RESERVED` list is `NotImplemented`. The list: `crash`, `dropcopy`, `pastecopy`, `pastemove`, `rebuildiconcache`, `unignore`, `stashlist`, and KoopaGit's own unbuilt names `autotexttest` and `registerwin11contextmenu`. Remove `autotexttest` from `COMMANDS`;
   - anything else is `About`.

   `NotImplemented` shows `Command not implemented`, then runs the About dialog, and the process ends with exit status 1. The `(other, _)` branch of `dispatch` becomes unreachable for these names. It stays as a guard for a name in `COMMANDS` without a dialog, and shows the same text.
5. **Commands without git.** A new `NO_GIT` list: `about`, `help`, `rtfm`, `pgpfp`, `updatecheck` and `firststart`. These skip steps 6 and 7 (upstream step 4). `firststart` must be in it, since "Set Git path" opens it.
6. **Git check.** Set `KOOPAGIT_GIT` from the `MSysGit` setting as today, before the probe. Then `git_problem(&probe(&resolve_exe()), ...)`. When it gives a problem, ask the message box with its text and buttons (`msgbox::ask`, error caption `KoopaGit`), then stop:
   - Set Git path runs the First Start wizard in this process at the git page (`dispatch("firststart", ...)` with an invocation that holds `/page:2`), and the exit status is the wizard's.
   - The website button opens the URL with `help::browser_command`.
   - Abort, Escape or closing the box does nothing more.
7. **Config check.** Run `git config --list -z` (`Git::output`) in the first folder of: the found repository's work tree; the first probe path's folder (the path itself when it is a folder, else its parent); the current directory. When `config_problem` gives a text, ask the message box with the config buttons, then stop:
   - `&Edit .git/config` opens `config` in the git directory that `gix::discover::upwards` finds from that folder, found without opening the repository. It is left out when no git directory is found.
   - `Edit &global .gitconfig` opens `GitConfig::new(None).file_of(ConfigScope::Global)`.
   - Both open with `editor::open` (the alternative editor, else the platform's text editor), as the Settings dialog's buttons do.
8. **Repository requirement** as today ("No working directory found." / "No valid git repository found."). It runs after step 7 (Decision 5).
9. **Window titles.** Before dispatch, set the title mode once for the process: `koopagit_dialogs::set_title_mode(dialog_titles, root)`, where `root` is the found repository's work tree. `window_title(path, dialog)` uses `title_path(path, root, mode)` and then compacts and formats as today. When nothing was set (tests, other binaries), the mode is 0 and titles are unchanged.
10. **About.** `("about", _)` runs `koopagit_dialogs::about::run()`.

`firststart` reads `/page:<n>` (0 to 4, clamped) and opens on that page. Without `/page` it opens on page 0, as today.

## Part 3: the About dialog

New module `crates/koopagit-dialogs/src/about.rs` and a new component `AboutDialog` in `crates/koopagit-ui/ui/extras.slint`, laid out like upstream's `IDD_ABOUT`, top to bottom:

- Window title `About KoopaGit`. Fixed size, not resizable.
- The KoopaGit icon (`ui/images/koopagit.png`) at the left of the version group.
- Group box `Version Information` with a read-only, multi-line, selectable text (upstream `IDC_VERSIONABOUT`). Three lines:
  - `KoopaGit <CARGO_PKG_VERSION>`;
  - `(<folder that holds koopagit-proc>)`;
  - `<first line of git --version> (<git path>)`, or `git not found (<error>)` when the probe gives `NotFound` or `Unreadable`.
- `Significant contributions by: (see Git repository for a complete list)`, then the line `The KoopaGit contributors`. The workspace names no authors.
- `KoopaGit is free software under the GNU General Public License, version 3 or later.` (the workspace's `GPL-3.0-or-later`).
- `Based on TortoiseGit (https://tortoisegit.org/), which is based on TortoiseSVN (https://tortoisesvn.net/).`
- A link `Visit our website`, which opens the workspace's repository URL (`env!("CARGO_PKG_REPOSITORY")`) with `help::browser_command`.
- Buttons: `Check For Updates...` starts `/command:updatecheck /visible` with `spawn_launcher`, and `OK` (default, also Escape) closes the dialog. There is no Help button, as upstream's template has none. F1 opens the manual at topic `HIDD_ABOUT` (`help::open`).

The texts are built by a pure function `about_text(version, exe_dir, git: &GitProbe, git_path) -> String` with a unit test.

## Part 4: README and divergences

**README**, a new section `### Open clone links (tgit://)` under "Using KoopaGit". It says that KoopaGit opens the Clone dialog for `koopagit-proc /urlhandler <url>` and that the installers do not register the link types. Then, per platform:

- **Windows**: a `.reg` example that registers `tgit` under `HKEY_CURRENT_USER\Software\Classes\tgit`: default value `URL:tgit Protocol`, an empty `URL Protocol` value, and `shell\open\command` = `"<install folder>\koopagit-proc.exe" /urlhandler "%1"`. The same for `smartgit`, `github-windows` and `x-github-client` when wanted.
- **Linux**: a desktop file `~/.local/share/applications/koopagit-url.desktop` with `Exec=koopagit-proc /urlhandler %u`, `NoDisplay=true` and `MimeType=x-scheme-handler/tgit;`, then `xdg-mime default koopagit-url.desktop x-scheme-handler/tgit`. `%u` is its own argument because the desktop entry spec does not expand a field code inside a word.
- **macOS**: not available yet. A link reaches an app only through the app's `Info.plist` (`CFBundleURLTypes`) and an Apple Event handler in `KoopaGit.app`, which this item does not build.

**`docs/divergences.md`**, new rows in "Shell integration" next to "Subcommand syntax":

- "`/key value` with a `/` value": on Linux and macOS a path key takes a next argument that starts with `/` as its value, unless it looks like `/<name>:`. Reason: absolute paths start with `/` there.
- "Unknown URL handler": KoopaGit names the link types it opens. Upstream shows `IDS_ERR_INVALIDPATH`, the `/path`-and-`/pathfile` text, which does not describe the problem.
- "Git not found": on Linux and macOS the text names the system's package manager and the website button opens `https://git-scm.com/downloads`. The minimum is git 2.34, below which the text says `KoopaGit requires Git >= 2.34`. Reason: Git for Windows is Windows-only, and 2.34 is the oldest git that KoopaGit supports (Ubuntu 22.04, see "Separators on old git"). Upstream's minimum could not be read.
- "Config check": KoopaGit asks `git config --list` and reacts only to `bad config` errors, and checks before the repository requirement. `Edit .git/config` is left out when there is no repository. Reason: git is the parser that later fails on that file. A broken `.git/config` gets this dialog and not "No working directory found.", whichever way repository discovery reacts to it.
- "Debug": the box shows the arguments joined with spaces. Reason: Linux and macOS have no raw command-line string.
- "About dialog": no animated logo, no donation link, the website link opens the repository, a licence line, and the TortoiseGit / TortoiseSVN credit line. Reason: KoopaGit has no website or donation page of its own.
- `registerwin11contextmenu` and `autotexttest` show `Command not implemented` (extend the "Windows 11 menu" row).

Also update `docs/spec/spec-dialogs.md` §1.2 step 3 to list the `?` cut on `github-windows://openRepo/` and `x-github-client://openRepo/` only, and step 4 to name `stashlist` among the reserved names.

## Tests

- `launcher.rs`, table tests for `parse`:
  - `/command:Log` keeps `Log`; `/command:log` gives `log`; no `/command` gives `about`.
  - Quotes: `/logmsg:"a ""b"" c"` gives `a "b" c`; `/logmsg "x"` gives `x`; `/logmsg:"open` gives `open`; `/logmsg:"a"tail` gives `a`; `/logmsg:x"y` gives `x"y`.
  - `to_args` then `parse` gives back a value `"quoted"` and a value `a"b`.
  - Unix only: `/path /home/me/repo` gives one path; `/path /tmp /command:log` gives path `/tmp` and command `log`; `/path /command:log` gives an empty path; `/logmsg /x` gives an empty `/logmsg` and a key `x`; `/path -x` gives an empty path.
  - Windows only: `/path C:\r` gives `C:\r`; `/path /x` gives an empty path.
- `startup.rs`: `url_handler` for each prefix, a `?` query on each GitHub prefix, a `?` at the first character after the prefix, `git://` kept whole, an empty URL after a prefix, an unknown scheme and a prefix in another case. `git_problem` for `NotFound`, `Unreadable`, 2.33, 2.34 and 3.0 on both platforms. `config_problem` for success, a `bad config line` failure and another failure. `debug_text` with a space, a quote and an empty argument. `title_path` for mode 0, mode 1 under the root, the root itself, a path outside the root and no root.
- `git_cli.rs`: `probe` on a missing executable gives `NotFound`; on a script that prints `hello` gives `Unreadable`. Use a temporary script, Unix only, as existing tests do with `with_exe`.
- `koopagit-proc`: `lookup` for an exact name, a name in another case (`About`), each reserved name (`NotImplemented`), and an unknown name (`About`). Every name in `NO_GIT` is in `COMMANDS`.
- `about.rs`: `about_text` with a version probe and with `NotFound`.

## How the build checks it

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass.

## To-dos

None.

## Decisions

### Decision 1: How does `/path <value>` take a value that starts with `/` on Linux and macOS?

- **Path keys take it, unless it looks like `/<name>:`.** Only the keys in `PATH_KEYS`, which are never bare switches, take such a value. `/tmp` and `/home/me` are values; `/command:log` is the next key.
- **A list of every key the launcher knows.** A next argument is a key only when it names a known key. The list would cover every key any dialog reads, and it would drift as dialogs change.
- **Take the next argument always.** A bare switch such as `/amend` would then swallow the next key.

**Recommended:** path keys take it, unless it looks like `/<name>:`.
**Chosen:** path keys take it, unless it looks like `/<name>:`.
**Why:** a bare path key with no value is already an error (`invalid /path`), so reading the next `/...` argument as its value never breaks a command line that worked. A path of the shape `/a:b` must be written `/path:/a:b`.

### Decision 2: Where do the startup rules live?

- **Pure functions in a new `koopagit_core::startup` module**, called by `main.rs`, which does the process and file work and shows the dialogs.
- **Inside `koopagit-proc`.** Fewer files, but the rules sit next to the GUI calls, and `window_title` in `koopagit-dialogs` needs `title_path` too.

**Recommended:** a new `koopagit_core::startup` module.
**Chosen:** a new `koopagit_core::startup` module.
**Why:** the issue asks for pure functions over what was found, and the core crate is where the launcher grammar already lives without GUI dependencies.

### Decision 3: Which names show "Command not implemented"?

- **Upstream's seven reserved names, plus KoopaGit's two unbuilt ones** (`autotexttest`, `registerwin11contextmenu`). All show `Command not implemented` and then About.
- **Only upstream's seven.** `registerwin11contextmenu` would open About with no word, and `autotexttest` would keep today's longer message.

**Recommended:** upstream's seven plus KoopaGit's two.
**Chosen:** upstream's seven plus KoopaGit's two.
**Why:** a name that upstream runs but KoopaGit cannot should say so the same way a compiled-out name does. One message for all of them keeps the lookup a single table.

### Decision 4: What is the minimum git version, and what does "too old" do?

- **2.34, and the same three buttons as "not found".** The text uses `IDS_GITVER_REQUIRED`. Abort stops the command.
- **2.34, and only a warning.** The command goes on after OK.
- **No minimum.** Only "not found" is checked.

**Recommended:** 2.34, with the same three buttons as "not found".
**Chosen:** 2.34, with the same three buttons as "not found".
**Why:** KoopaGit already adapts its command lines down to git 2.34 (Ubuntu 22.04) and to nothing older. The remedy for an old git is the same as for a missing one: point KoopaGit at another git, or install one.

### Decision 5: When does the config check run, and how does it find a broken file?

- **`git config --list -z` after the git check and before the repository requirement**, reacting only to `bad config` errors.
- **Parse each config file with `gix`.** gix's parser is not git's, so it may accept or refuse files that git treats differently. It also has to find the system, global, XDG, local and included files itself.
- **After the repository requirement, as upstream orders it.** A broken `.git/config` may then show "No working directory found." instead.

**Recommended:** `git config --list -z` before the repository requirement.
**Chosen:** `git config --list -z` before the repository requirement.
**Why:** git is the program that will fail on the file when the command runs, so its error is the one to show. Running before the repository requirement shows the real cause for a broken local config.

### Decision 6: How does `DialogTitles` reach the 66 places that build a title?

- **A process-wide title mode, set once by the launcher**, read by `window_title`.
- **A new parameter on `window_title`.** It changes every one of the 66 calls.
- **`window_title` reads the settings file each time.** Each title costs a file read, and tests would read the user's settings.

**Recommended:** a process-wide title mode set once by the launcher.
**Chosen:** a process-wide title mode set once by the launcher.
**Why:** upstream also reads a global (`g_Git.m_CurrentDir`) in `SetWindowTitle`. One setter keeps the calls unchanged, and an unset mode keeps today's titles in tests and other binaries.
