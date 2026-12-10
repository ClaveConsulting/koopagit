# KoopaGitMerge command line, Phase 1 — task plan

**Goal**: `koopagit-merge` reads TortoiseGitMerge's whole command line through one pure parser,
opens the three-way view without `/merged`, honours `/readonly`, `/blame`, `/saverequired` and
`/saverequiredonconflicts`, returns upstream's exit code, and creates patches with
`/createunifieddiff` and "Create patch file".

**Spec**: `docs/superpowers/specs/2026-12-10-koopagitmerge-command-line-three-way-wit-design.md`.
This build is Phase 1 ("Phase 1: …" sections, the Phase 1 rows of "Tests", and the
`docs/spec` / `docs/divergences.md` rows that describe Phase 1). Phase 2 (patch review window)
and Phase 3 (Open dialog) are later builds; until they land, `ReviewPatch` with a patch behaves
as `ShowPatch`, and `ReviewPatch` without one and `Open` show today's usage box, as the spec says.

## Drift

- The spec's line numbers are from 6a879ae and still hold at the branch base.
- `outfile` is already in `PATH_KEYS`; only `patchpath`, `origfile` and `modifiedfile` are added.
- `git merge-file` cannot return a negative code on Unix: `exit(-1)` arrives as 255. Codes 0 to
  127 count as success (the conflict count, capped at 127), anything else or no code is the error.
- The conflict editor today counts as modified as soon as one block has a choice. For
  `ConflictSource::Files`, "the rendered result differs from mine" is read as: some block has a
  choice and not all are resolved, or every block is resolved and the rendered bytes differ from
  the target's bytes. So a clean merge that changes mine is modified at once, and a conflicting
  merge opened and closed untouched asks nothing.
- "One rule decides whether the target can be edited": the three-way view applies the switch
  and the on-disk read-only flag of its save target (`/merged`, else mine), and not the
  temp-folder rule. Its target is a working-tree file, and today's conflict editor saves into a
  repository that lives in the temp folder; the temp rule would take that away. A target that is
  not writable gives the "it was opened read-only" note.
- `git diff --no-index` exits 1 both for a difference and for a file it cannot read. An exit 1
  with an empty patch and an error message counts as a failure, so the spec's "a missing
  original returns git's error" holds.
- `pick::save_file` gains a `filters` parameter (the spec's "optional filter"); the existing
  callers pass `&[]`.

## Global constraints

- Message box and window captions say "KoopaGitMerge".
- `/?` and `/help` show `HELP_TEXT` (`IDS_COMMANDLINEHELP`), exit 0.
- An empty value counts as absent. `/patchfile:` is an alias of `/diff:`. `/line:` below 1 is
  absent. `/blame` sets `read_only`. Unknown keys are ignored.
- A bare argument mixed with switches is an error (message box), as `Invocation::parse` today.
- Three-way read-only note: "KoopaGitMerge cannot save this file: it was opened read-only."
- Patch errors: "Failed to create patch.\n<error>". Save dialog title "Save as...", filter
  "Patchfiles" (`diff`, `patch`), then "All Files". `--unified=<n>` only when `ContextLines`
  (`TortoiseGitMerge\ContextLines`, default `u32::MAX`) is not `u32::MAX`.
- Exit codes: the conflict editor 1 with an unresolved block at close, else 0; every other view,
  `/?` and a successful `/createunifieddiff` 0; a message-box error or a failed
  `/createunifieddiff` 1.
- `koopagit_core::diff::unified` stays unused by this item.

## File list

- `crates/koopagit-core/src/mergeargs.rs` (new): `MergeArgs`, `UnifiedDiffArgs`, `MergeMode`,
  `parse`, `MergeArgs::mode`, with the table tests.
- `crates/koopagit-core/src/lib.rs`: declares `mergeargs`.
- `crates/koopagit-core/src/launcher.rs`: `PATH_KEYS` gains three keys.
- `crates/koopagit-core/src/diff.rs`: `reflect_headers`.
- `crates/koopagit-merge/src/main.rs`: parses with `mergeargs::parse`, calls `merge_app`.
- `crates/koopagit-dialogs/src/diffcmd.rs`: `merge_app(&MergeArgs)` dispatch, `HELP_TEXT`,
  patch decoding, `create_patch`, the `/createunifieddiff` path.
- `crates/koopagit-dialogs/src/viewers.rs`: `run_diff` options (target, read-only, save
  required, create patch), `target_writable`, `ConflictArgs` / `ConflictSource`, the merge-file
  source, the conflict editor's modified/save/exit rules.
- `crates/koopagit-dialogs/src/pick.rs`: `save_file` filters, and its callers.
- `crates/koopagit-ui/ui/diffpane.slint`: `can-create-patch`, `create-patch`, the menu entry.
- `crates/koopagit-ui/ui/viewers.slint`: `DiffViewer.notice-error`.
- `docs/spec/spec-merge.md` (new): the KoopaGitMerge command line.
- `docs/divergences.md`: the Phase 1 rows.

## Tasks

### Task 1: the command-line parser

Deliverable: `koopagit-merge` parses every upstream switch with a pure function and dispatches on
its mode; `/?` shows the help, and a `/diff:` patch that is not UTF-8 is shown.
Spec: Goal 4, 7 and 8 (help part); "Phase 1: the parser"; "Phase 1: `merge_app`"; Tests
`mergeargs` and `ShowPatch`; `docs/spec/spec-merge.md`; the "KoopaGitMerge command line"
divergence row.
Files: `mergeargs.rs`, `lib.rs`, `launcher.rs`, `koopagit-merge/src/main.rs`, `diffcmd.rs`,
`docs/spec/spec-merge.md`, `docs/divergences.md`.
Produces: `mergeargs::parse(&[OsString], impl Fn(&Path) -> bool) -> Result<MergeArgs>`,
`MergeArgs::mode() -> MergeMode`, `diffcmd::merge_app(&MergeArgs) -> DialogResult<i32>`,
`diffcmd::decode_patch(&[u8]) -> String`. In this task `ThreeWay` without `merged` still shows
the two-way view of base and mine (today's behaviour), and `CreateUnifiedDiff` falls through as
if absent, so nothing regresses before tasks 3 and 4.

### Task 2: read-only, save required and exit codes

Deliverable: `/readonly`, `/blame`, a read-only mine file and the temp-folder rule decide
writability in both views; `/saverequired` and `/saverequiredonconflicts` make closing ask; the
conflict editor returns upstream's exit code; two-way with `/merged` saves into merged.
Spec: Goal 2 and 3; "Phase 1: read-only"; "Phase 1: save required and exit codes"; Tests
`target_writable`, save required, exit code; the "KoopaGitMerge `/readonly`" divergence row.
Files: `viewers.rs`, `diffcmd.rs`, `docs/divergences.md`, `docs/spec/spec-merge.md`.
Produces: `viewers::target_writable(&Path, bool, &Path) -> bool`; `viewers::DiffArgs` (paths,
titles, line, save target, read-only, save required) taken by `run_diff`; `ConflictArgs` gains
`read_only`, `save_required`, `save_required_on_conflicts`; pure `save_required_after_load`,
`conflict_flags` and `conflict_exit_code`.

### Task 3: three-way without /merged

Deliverable: `/base /mine /theirs` without `/merged` opens the conflict editor on a
`git merge-file -p --diff3` of the three files and saves into mine.
Spec: Goal 1; "Phase 1: three-way without `/merged`"; Decision 1; Tests three-way without
`/merged`; the "Three-way view without `/merged`" divergence row.
Files: `viewers.rs`, `diffcmd.rs`, `docs/divergences.md`.
Produces: `viewers::ConflictSource { Markers(PathBuf), Files { base, mine, theirs } }` in
`ConflictArgs.source`; `viewers::merge_files(base, mine, theirs, labels) -> Result<Vec<u8>, String>`.

### Task 4: /createunifieddiff and "Create patch file"

Deliverable: `/createunifieddiff /origfile: /modifiedfile: [/outfile:]` writes a git patch with no
window, and the two-way window's "More" menu offers "Create patch file".
Spec: Goal 5; "Phase 1: `/createunifieddiff` and "Create patch file""; Decision 4 and 8; Tests
`reflect_headers` and `create_patch`.
Files: `diff.rs`, `diffcmd.rs`, `viewers.rs`, `pick.rs` and its callers, `diffpane.slint`,
`viewers.slint`, `docs/spec/spec-merge.md`.
Produces: `koopagit_core::diff::reflect_headers(&[u8], &str, &str) -> Vec<u8>`,
`diffcmd::create_patch(orig, modified, out, context, reflected) -> Result<(), String>`,
`DiffPane.can-create-patch` and `DiffPane.create-patch()`.

## Spec coverage

- Goal 1 → Task 3. Goal 2, 3 → Task 2. Goal 4 → Task 1 (parsing) and Task 2 (`/blame`,
  `/readonly`). Goal 5 → Task 4. Goal 6 → Phase 2 (parsed in Task 1). Goal 7 → Task 1.
  Goal 8 → Task 1 (`/?`, `/help`); the Open dialog is Phase 3.
- "What is wrong today": every bullet maps to Tasks 1 to 4, except the `/patchpath:` review
  (Phase 2) and the Open dialog (Phase 3).
- `docs/divergences.md`: the `/diff:` row rewrite belongs to Phase 2 (it describes the review
  window); the Open dialog row to Phase 3.
