# Small dialog gaps: Export file-type filters, Revision Graph zoom keys and wheel, Ctrl+Alt+D, Clean up paths, Working Tree refresh after commit

Issue: #100

## Goal

A batch of small parity gaps from a parity audit at commit 62a9153, each checked again against
`main` at 93cd7bc and against TortoiseGit `master` (read on 2026-12-10):

1. **Export**: the "..." save dialog offers the filters "ZIP archive", "TAR archive", "TAR GZIP
   archive" and "All Files", and the "Zip File" field has upstream's tooltip.
2. **Format Patch**: "Save unified diff since HEAD" shows the diff without `a/` and `b/` prefixes
   when "No a/ and b/ prefixes" is checked, and saves that option, as upstream does.
3. **Revision Graph**: Ctrl+wheel zooms, Shift+wheel scrolls sideways, and Ctrl-+ / Ctrl-- zoom.
4. **Ctrl+Alt+D** switches every dialog between the Dark theme and the theme used before.
5. **Clean up** with several selected paths cleans each of them, not only the first.
6. **Working Tree**: "Commit" refreshes the list when the Commit dialog closes.
7. **Changed Files**: the swap button has the tooltip "Switches the comparison left<->right".
8. **KoopaGitMerge views**: no "C&ut" or "&Paste". A row in `docs/divergences.md` says why.

Each point that is logic has a test (see "Tests").

Already done, nothing to build:

- **Revision Graph "Show all tags"** defaults to on. Upstream reads `ShowRevGraphAllTags` with the
  default `true` (`RevisionGraphDlg.cpp`, `OnInitDialog`). KoopaGit's `RgOptions::default()` has
  `all_tags: true` (`crates/koopagit-core/src/revgraph.rs:41`), and `tests/revgraph_live.rs:106`
  checks it.

Left out:

- **Changed Files "Please wait while differences are obtained..."**. The file list loads on the
  UI thread today (`repo.changed_files` in the `reload` closure of `filediff.rs`). The window does
  not repaint during the load, so the text would never show. Showing it needs the list load moved
  onto a worker thread first. That is more than a few lines and touches the Changed Files reload
  tests, so it is left out, as the issue allows. The pull request says so.
- Saving the Revision Graph's View options (`ShowRevGraphAllTags` and the others). KoopaGit does
  not save them today. The issue asks only about the default.

Upstream references are to TortoiseGit `master`: `src/TortoiseProc/FormatPatchDlg.cpp`,
`src/TortoiseProc/Commands/ShowCompareCommand.cpp`, `src/TortoiseProc/Commands/CleanupCommand.cpp`,
`src/TortoiseProc/RevisionGraph/RevisionGraphDlg.cpp`, `src/Utils/Theme.cpp` and
`src/Utils/MiscUI/StandAloneDlg.h`.

## Part 1: Export file-type filters and tooltip

Upstream (`docs/spec/spec-dialogs-2.md` §2, RC:3954, RC:3930): the "..." button opens a save
dialog with the filters `ZIP archive (*.zip)`, `TAR archive (*.tar)`, `TAR GZIP archive
(*.tar.gz)` and `All Files (*.*)`, in that order. The edit has the tooltip "Location where the
contents of the\nselected revision of the repository will be saved to."

KoopaGit:

- `pick::save_file` (`crates/koopagit-dialogs/src/pick.rs`) gets a `filters: &[(&str, &[&str])]`
  parameter, the same shape as `open_file`, and adds each with `add_filter`. Every other caller
  (`filelist_actions.rs`, `revgraph.rs`, `repobrowser.rs`, `filediff.rs`) passes `&[]`, so their
  dialogs do not change.
- `export.rs` has a constant `EXPORT_FILTERS: &[(&str, &[&str])]` with
  `("ZIP archive", &["zip"])`, `("TAR archive", &["tar"])`, `("TAR GZIP archive", &["tar.gz"])`
  and `("All Files", &["*"])`, in that order. `on_browse` passes it to `save_file`. The proposed
  name stays `<version>.zip`.
- `export.slint`: the "Zip File" `LineEdit` (`file-edit`) gets a tooltip with the text
  "Location where the contents of the\nselected revision of the repository will be saved to.".
  It uses the `Tooltip` element as `PaneButton` in `diffpane.slint` does. When the `LineEdit`
  takes no child element, the build wraps the edit in an element that holds both.
- `extras::export_file_name` (adds `.zip` when the name has no extension) does not change.

## Part 2: Format Patch "Save unified diff since HEAD"

Upstream (`CFormatPatchDlg::OnBnClickedButtonUnifieddiff`): it saves the checkbox to
`TortoiseProc\FormatPatch\NoPrefix`, then calls `CAppUtils::StartShowUnifiedDiff` in-process with
`HEAD`, the working tree and `!!m_bNoPrefix` as the no-prefix argument. Upstream's
`/command:showcompare` reads no such switch. Upstream calls the viewer directly.

KoopaGit opens the viewer as another process, through `/command:showcompare /unified`. So:

- `diffcmd.rs`: `unified_text` gets a `no_prefix: bool` parameter. When it is true, the
  `git diff` arguments get `--no-prefix` after `--no-color`. The argument list comes from a new
  pure function `unified_diff_args(revs: &[&str], rel: Option<&str>, no_prefix: bool) ->
  Vec<String>`, which `unified_text` runs. Every existing caller passes `false`.
- `showcompare` passes `inv.has("noprefix")` to `unified_text`. Only the unified path reads it.
- `export.rs`, `on_unified_diff`: it first saves the checkbox to `NO_PREFIX_KEY` (load the
  settings, set the key, `save_where` that key only), as upstream does. Then it spawns the
  invocation from a new pure function `unified_since_head(workdir: PathBuf, no_prefix: bool) ->
  Invocation`: `showcompare /unified /path:<workdir> /revision1:HEAD`, plus the switch
  `/noprefix` when `no_prefix` is true.
- A new row in `docs/divergences.md`, section "Remaining commands": `showcompare` accepts
  `/noprefix`. Upstream has no such switch because Format Patch opens the unified diff
  in-process. KoopaGit opens it as another process, so the option travels on the command line.

## Part 3: Revision Graph zoom and wheel

Upstream (`docs/spec/spec-keyboard.md` §3.10): Ctrl+wheel zooms
(`RevisionGraphWnd.cpp:963-967`). Shift+wheel scrolls horizontally, and Shift with the horizontal
wheel scrolls vertically (`:970-990`). The View menu shows "Zoom &in\tCtrl-+" and
"Zoom &out\tCtrl--", but upstream never loads that accelerator table, so the keys do nothing
there. KoopaGit binds them because the issue asks for them (Decision 4).

KoopaGit, all in `crates/koopagit-ui/ui/revgraph.slint`:

- Two functions, `zoom-in()` (`zoom = min(4.0, zoom * 1.25)`) and `zoom-out()`
  (`zoom = max(0.2, zoom / 1.25)`). The View menu's "Zoom in" and "Zoom out" call them, so the
  menu, the keys and the wheel use one step and one range.
- Keys, next to the arrow keys inside `DialogKeys`: Ctrl with `+` or `=` zooms in, and Ctrl with
  `-` zooms out. `=` is there because `+` needs Shift on most keyboards. The numeric keypad's `+`
  and `-` send the same text and work too. Ctrl must be held and Alt must not. Shift may be held,
  since `+` needs it.
- Wheel: a `TouchArea` inside the scroll view's content, behind the nodes (first child, so the
  nodes stay on top for clicks and the context menu). Its `scroll-event`:
  - Ctrl held: `delta-y > 0` (wheel away from the user) calls `zoom-in()`, `delta-y < 0` calls
    `zoom-out()`. Accept.
  - Shift held, no Ctrl: a vertical wheel (`delta-x == 0`) scrolls sideways by `delta-y` through
    `scroll-by`. A horizontal wheel scrolls vertically by `delta-x`. Accept.
  - Otherwise reject, so the scroll view scrolls as today.
- The menu titles stay as they are. Slint's `MenuItem` has no shortcut text.
- A new row in `docs/divergences.md`, section "Keyboard": Revision Graph Ctrl-+ / Ctrl-- zoom.
  Upstream shows the keys in the menu, but its accelerator table is not loaded, so they do
  nothing. KoopaGit makes them work, as asked in #100.

## Part 4: Ctrl+Alt+D

Upstream: `CStandAloneDialogTmpl::PreTranslateMessage` calls
`CTheme::SetDarkTheme(!IsDarkTheme())` on Ctrl+Alt+D in every standalone dialog. `SetDarkTheme`
saves the setting and tells the open standalone dialogs to repaint.

KoopaGit has the Theme setting `KoopaGitTheme` (0 Classic, 1 Light, 2 Dark) instead of
upstream's dark checkbox. Ctrl+Alt+D maps onto it (Decision 3):

- **The rule.** From Dark, Ctrl+Alt+D goes to the last style that was not Dark. From Classic or
  Light, it goes to Dark. The last non-dark style starts as the saved setting when that is
  Classic or Light, and as Light when the saved setting is Dark. So a Classic user goes Classic,
  Dark, Classic. A pure function in `window.rs`, `toggled_style(current: i32, last_non_dark: i32)
  -> i32`, holds the rule.
- **The key.** `DialogKeys` (`crates/koopagit-ui/ui/keys.slint`), in `capture-key-pressed`: Ctrl
  and Alt held, no Meta and no Shift, and the key is `d` (compared as the access-key handling
  compares letters) calls `Theme.toggle-dark()` and accepts. It is before the Alt access-key
  check, so Ctrl+Alt+D never reaches a control with the `&D` access key. Every dialog with
  `DialogKeys` gets it. The viewers (KoopaGitMerge, KoopaGitBlame, KoopaGitUDiff) and message boxes
  have no `DialogKeys`, as upstream's viewers are not standalone dialogs.
- **The callback.** `theme.slint`: the `Theme` global gets `callback toggle-dark();`.
  `window::apply_theme` wires it for each window with a weak handle. The handler computes the new
  style, sets `Theme.style` on that window, and remembers the new process-wide style and the last
  non-dark style. `theme_style()` changes from a `OnceLock` to a value that can be updated, so
  windows opened later in the same process use the new style. The handler then saves
  `KoopaGitTheme` (load the settings, set the key, `save_where` that key only). When
  `KOOPAGIT_THEME` is set, the handler does not save: that variable is a debug aid and must not
  change the settings.
- **Back to Classic.** `KoopaWindow` (`window.slint`) sets `Palette.color-scheme =
  ColorScheme.unknown` when `Theme.style` becomes 0, so the window follows the system scheme
  again. If Slint does not return to the system scheme on `unknown`, the rule's way back from Dark
  is Light instead of Classic, and the divergence row says so.
- **Other open windows** keep their look until they are opened again. This matches the existing
  rule "A theme change applies to windows opened afterwards".
- `docs/divergences.md`, the "Theme" row in "Settings dialog": add that Ctrl+Alt+D switches
  between Dark and the last non-dark theme, saves the setting, and changes the window where it is
  pressed and windows opened afterwards.

## Part 5: Clean up with several paths

Upstream (`CleanupCommand.cpp`): a loop over the selected paths. For each, the pathspec is the
path when it is a folder and not the working tree root, else the path's folder. Each path runs
its own `git clean ... [-- <path>]`. An empty pathspec (the root) passes none. The issue asked
for the common root. Upstream does not use it, so KoopaGit follows the loop (Decision 1).

KoopaGit:

- `koopagit-core` `fileops.rs`: a pure function `clean_dirs(paths: &[PathBuf], is_dir: impl
  Fn(&Path) -> bool) -> Vec<PathBuf>`. Each folder stays, each file becomes its parent folder,
  later duplicates are dropped, and the order is kept.
- `koopagit-dialogs` `fileops.rs`, `cleanup`: `clean_dirs(&ctx.paths, Path::is_dir)`, each made
  repository-relative, an empty one (the root) becoming `None`. One `CleanOptions` per entry.
  - The progress path pushes one `fileops::clean` command per entry, in order. The submodule
    `foreach` command stays one command after them, as today.
  - `clean_to_trash` takes the list. It runs the dry run once per entry and joins the outputs.
    Then the submodule dry run runs once, as today. It drops duplicate paths before it moves them
    to the trash.
  - The "Clean to recycle bin" and "Clean permanently" buttons after a dry run pass all selected
    paths (`with_paths(ctx.paths.clone())`), not only the first.
- `docs/spec/spec-dialogs.md` §2.8: after "The pathspec is the selected directory, or the
  containing directory of a selected file", add "With several paths, each runs its own
  `git clean` (`CleanupCommand.cpp`, loop over `pathList`)."

## Part 6: Working Tree refreshes after Commit

Today `workingtree.rs` `on_commit` spawns `/command:commit` and refreshes at once, before the
user has committed anything.

KoopaGit:

- `lib.rs`: a new `pub fn spawn_launcher_then(invocation: &Invocation, done: impl FnOnce() + Send
  + 'static)`. It spawns the launcher as `spawn_launcher` does. A thread waits for the child to
  exit, then runs `done` on the UI thread with `slint::invoke_from_event_loop`. When the spawn
  fails, it reports on stderr as `spawn_launcher` does, and `done` does not run.
- `workingtree.rs` `on_commit`: `spawn_launcher_then(commit invocation, ...)` with a weak dialog
  handle that calls `invoke_refresh()` when the dialog still exists.
- `worktree.rs` "Add" has the same wait-then-refresh code. It changes to use
  `spawn_launcher_then`, with the same behaviour.

## Part 7: Changed Files swap tooltip

`filediff.slint`: the "⇅" button gets a tooltip "Switches the comparison left<->right", made as
in Part 1. Its accessible label becomes the same text.

## Part 8: KoopaGitMerge "C&ut" and "&Paste"

Upstream (`docs/spec/spec-menus.md` §8.6) shows "C&ut" and "&Paste" in a writable view's menu.
KoopaGit's diff views show a caret and a selection, but no text can be typed or pasted into them.
So the menus (`menus/viewers.rs`) do not change.

`docs/divergences.md`, the "TortoiseGitMerge menus" row in "Reflog, refs, rebase and viewer
menus": add that there is no "C&ut" or "&Paste", because the views take no typed or pasted text.
Copy is the only clipboard entry.

## Tests

- `koopagit-core` `fileops.rs`: `clean_dirs` with a folder, two files in the same folder, a file
  in another folder and a repeated folder. The result keeps order and has no duplicates.
- `koopagit-dialogs` `export.rs`: `EXPORT_FILTERS` names and extensions, in order.
  `unified_since_head` with `no_prefix` false has no `noprefix` switch, and with true has it, plus
  `unified` and `revision1:HEAD`.
- `koopagit-dialogs` `diffcmd.rs`: `unified_diff_args` with and without `no_prefix`.
- `koopagit-dialogs` `window.rs`: `toggled_style` for Classic, Light and Dark, and the way back
  from Dark to Classic and to Light.
- `tests/keyboard_log.rs`, `revision_graph_keys`: Ctrl+`=` raises `zoom` by the step, Ctrl+`-`
  lowers it, and the range stops at 4.0 and 0.2. Ctrl+wheel up and down change `zoom`, and
  Shift+wheel leaves `zoom` alone. The wheel events are `WindowEvent::PointerScrolled` sent while
  Control or Shift is held down (a key press without its release).
- `tests/keyboard_misc.rs`: on one dialog, a handler on `Theme`'s `toggle-dark` counts calls, and
  Ctrl+Alt+D calls it once. Alt+D alone does not call it.
- Part 6, 7 and the tooltips have no automated test: they are process wiring and copy.

## To-dos

None.

## Decisions

### Decision 1: Which path does Clean up use when several are selected?

- **Each selected path in turn, as upstream.** One `git clean` per path, each with its own
  pathspec.
- **The common root of the selected paths, as the issue says.** One `git clean` on the deepest
  folder holding them all. This can clean files the user did not select.

**Recommended:** each selected path in turn.
**Chosen:** each selected path in turn.
**Why:** upstream's `CleanupCommand.cpp` loops over the paths and never takes a common root. The
issue asked to confirm against upstream, and the common root can delete files outside the
selection.

### Decision 2: How does "No a/ and b/ prefixes" reach the unified diff viewer?

- **A `/noprefix` switch on `/command:showcompare`.** Format Patch keeps opening the viewer as
  another process. One divergence row.
- **Open the unified diff in the Format Patch process.** Matches upstream's in-process call. The
  viewer would block or share the Format Patch window's event loop.

**Recommended:** a `/noprefix` switch.
**Chosen:** a `/noprefix` switch.
**Why:** every other KoopaGit unified diff opens through `showcompare` as its own process, and a
switch is a few lines. The extra switch is recorded in `docs/divergences.md`.

### Decision 3: What does Ctrl+Alt+D do with three themes?

- **Dark and the last non-dark theme, saved.** Classic and Light users come back to their own
  theme. The setting is saved and windows opened later use it, as upstream saves its dark flag.
- **Dark and Light only, saved.** Simpler, but a Classic user who presses it twice ends on Light.
- **The window where it is pressed only, not saved.** Nothing lasts past the window.

**Recommended:** Dark and the last non-dark theme, saved.
**Chosen:** Dark and the last non-dark theme, saved.
**Why:** upstream's key is a toggle that lasts. Remembering the non-dark theme keeps a toggle
pressed twice where it started.

### Decision 4: Do Ctrl-+ and Ctrl-- zoom the Revision Graph?

- **Yes, and a divergence row.** Upstream shows the keys in its menu but never loads them.
- **No.** Matches upstream's behaviour exactly, keys that do nothing.

**Recommended:** yes, and a divergence row.
**Chosen:** yes, and a divergence row.
**Why:** the issue asks for them, and upstream's menu tells the user they exist.

### Decision 5: Does this item build Changed Files' "Please wait" state?

- **Leave it out.** It needs the file list loaded on a worker thread first.
- **Move the list load onto a worker and show the text.** Touches the reload path and its tests.

**Recommended:** leave it out.
**Chosen:** leave it out.
**Why:** the issue says to leave out a point that is more than a few lines. The text cannot show
while the list loads on the UI thread.

### Decision 6: Does KoopaGitMerge get "C&ut" and "&Paste"?

- **No, a divergence row.** The views take no typed or pasted text.
- **Add text editing to the writable view.** A text editor in the diff pane, far beyond this item.

**Recommended:** no, a divergence row.
**Chosen:** no, a divergence row.
**Why:** the issue names the divergence row for the case where text editing does not allow them.

### Decision 7: How does the Working Tree know the Commit dialog closed?

- **A shared `spawn_launcher_then` helper.** It waits for the child process, then refreshes on
  the UI thread. The Worktree List's "Add" uses it too.
- **Copy the wait code from `worktree.rs` into `workingtree.rs`.** Two copies of the same code.

**Recommended:** a shared helper.
**Chosen:** a shared helper.
**Why:** the same wait-then-refresh pattern already exists once, and a second user makes a helper
worth it.
