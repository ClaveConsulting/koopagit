# Small dialog gaps: task plan

**Goal:** Close seven small parity gaps in the dialogs (Export, Format Patch, Revision Graph, theme key, Clean up, Working Tree, Changed Files) and record the eighth as a divergence.

**Spec:** `docs/superpowers/specs/2026-12-10-small-dialog-gaps-export-file-type-filte-design.md`. Sections are cited as "Part n".

## Drift

None found yet. `Tooltip` is used in `diffpane.slint`, so the Slint version supports it. If `LineEdit` or `Button` takes no child element, the build wraps them (Part 1 says so).

## Global constraints

- Product name in text stays "KoopaGit". Identifiers stay lowercase `koopagit`.
- Tooltip texts, exact: "Location where the contents of the\nselected revision of the repository will be saved to." and "Switches the comparison left<->right".
- Export filters in order: "ZIP archive" zip, "TAR archive" tar, "TAR GZIP archive" tar.gz, "All Files" *.
- Revision Graph zoom step 1.25, range 0.2 to 4.0.
- Settings saved with `save_where` for one key only.
- `KOOPAGIT_THEME` set means Ctrl+Alt+D does not save.
- Every change ends with fmt, clippy `-D warnings` and tests passing.

## File list

- `crates/koopagit-dialogs/src/pick.rs`: `save_file` takes file-type filters.
- `crates/koopagit-dialogs/src/export.rs`: `EXPORT_FILTERS`, `unified_since_head`, saving `NoPrefix`, tests.
- `crates/koopagit-dialogs/src/diffcmd.rs`: `unified_diff_args`, `no_prefix` in `unified_text`, `/noprefix` in `showcompare`.
- `crates/koopagit-dialogs/src/filediff.rs`, `filelist_actions.rs`, `revgraph.rs`, `repobrowser.rs`: pass `&[]` filters.
- `crates/koopagit-ui/ui/export.slint`, `filediff.slint`: tooltips.
- `crates/koopagit-ui/ui/revgraph.slint`: zoom functions, keys, wheel.
- `crates/koopagit-ui/ui/keys.slint`, `theme.slint`, `window.slint`: Ctrl+Alt+D, `toggle-dark`, back to Classic.
- `crates/koopagit-dialogs/src/window.rs`: `toggled_style`, updatable theme style, wiring.
- `crates/koopagit-core/src/fileops.rs`: `clean_dirs`.
- `crates/koopagit-dialogs/src/fileops.rs`: Clean up for several paths.
- `crates/koopagit-dialogs/src/lib.rs`, `workingtree.rs`, `worktree.rs`: `spawn_launcher_then`.
- `crates/koopagit-dialogs/tests/keyboard_log.rs`, `keyboard_misc.rs`: key and wheel tests.
- `docs/divergences.md`, `docs/spec/spec-dialogs.md`: rows and the Clean up sentence.

## Tasks

### Task 1: Export file types and unified diff without prefixes
Deliverable: the Export save dialog has the four filters and a tooltip; Format Patch "Save unified diff since HEAD" saves and passes `/noprefix`. Spec: Parts 1 and 2. Files: pick.rs, its callers, export.rs, export.slint, diffcmd.rs, divergences.md. Produces: `save_file(title, start, name, filters)`, `unified_diff_args(revs, rel, no_prefix)`, `unified_since_head(workdir, no_prefix)`.

### Task 2: Revision Graph zoom keys and wheel
Deliverable: Ctrl-+ / Ctrl-- zoom, Ctrl+wheel zoom, Shift+wheel scrolls sideways. Spec: Part 3. Files: revgraph.slint, keyboard_log.rs, divergences.md. Produces: `zoom-in()` and `zoom-out()` in the Slint component.

### Task 3: Ctrl+Alt+D
Deliverable: the key toggles Dark and the last non-dark style, and saves the setting. Spec: Part 4. Files: keys.slint, theme.slint, window.slint, window.rs, keyboard_misc.rs, divergences.md. Produces: `toggled_style(current, last_non_dark)` and `Theme.toggle-dark()`.

### Task 4: Clean up with several paths
Deliverable: each selected path is cleaned. Spec: Part 5. Files: core fileops.rs, dialogs fileops.rs, spec-dialogs.md. Produces: `clean_dirs`.

### Task 5: Working Tree refresh, Changed Files tooltip, Merge divergence
Deliverable: Commit refreshes the list after the Commit dialog closes; the swap button has its tooltip; a divergence row for C&ut and &Paste. Spec: Parts 6, 7 and 8. Files: lib.rs, workingtree.rs, worktree.rs, filediff.slint, divergences.md. Produces: `spawn_launcher_then`.

## Spec walk

Parts 1 to 8 map to tasks 1 to 5 as listed. The "Left out" items (Changed Files "Please wait", saving Revision Graph options) have no task. The pull request says so.
