//! `/command:commit` — `CCommitDlg` and `CAppUtils::Commit`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::commit::{self, AuthorDate, CommitOptions, CommitRow};
use koopagit_core::launcher::CloseOnEnd;
use koopagit_core::settings::{keys, workdir_key};
use koopagit_core::staging::{self, Direction, Staging};
use koopagit_core::status::{Action, StatusEntry, StatusOptions};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::filelist::{self, CheckLink, Item};
use crate::filelist_actions::{FileListEnv, FileListHost, FileListMenu, LateRefresh, restore_all};
use crate::filelist_columns::ColumnConfig;
use crate::filelist_menu::PopMask;
use crate::progress::{EndRules, PostAction, ProgressJob};
use crate::worker::{Emit, LatestWorker};
use crate::{CommitDialog, Context, DialogResult, FileListBridge, msgbox, spawn_launcher};

/// The split-button entries (`CommitLastAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitAction {
    Commit,
    ReCommit,
    CommitPush,
}

impl CommitAction {
    fn from_index(i: i32) -> Self {
        match i {
            1 => CommitAction::ReCommit,
            2 => CommitAction::CommitPush,
            _ => CommitAction::Commit,
        }
    }
}

/// What the dialog decided to do.
struct Decision {
    action: CommitAction,
    job: ProgressJob,
    message: String,
    amend: bool,
    message_file: std::path::PathBuf,
}

/// Values that survive a ReCommit / failed commit round trip.
#[derive(Default, Clone)]
struct Carry {
    message: Option<String>,
    /// "Restore after commit" backups (`m_restorepaths`).
    backups: HashMap<String, PathBuf>,
}

/// `IDS_COMMITDLG_NOTHINGTOCOMMIT`: shown in an empty list.
const EMPTY_LIST_TEXT: &str = "No files were changed or added since\nthe last commit.";

/// `IDS_COMMIT_MERGE_HINT`.
const MERGE_HINT_TEXT: &str = "The commit you are composing is a special commit. It is a merge commit and, thus contains your changes and the changes of the merged branch(es).\nDo not uncheck any files unless you really know what you are doing. Conflicts have to be resolved manually. See the help for more information.";

/// `IDS_REALLYCANCEL` and `IDS_HINTLASTMESSAGES`.
const CANCEL_TEXT: &str = "Are you sure you want to cancel?\n\nHint: Recently used commit messages are available using the context menu of the text field.";

/// `IDS_COMMITDLG_SUBMODULEDIRTY`; `%s` is the submodule's path.
const SUBMODULE_DIRTY_TEXT: &str = "The submodule \"%s\" is dirty.\nMerely committing the superproject cannot track or save such changes to the submodule.\nDo you want to commit the submodule now, or ignore its changes?";

/// `IDS_CONFLICT_HINT_IN_COMMIT_MESSAGE`.
const CONFLICT_HINT_TEXT: &str = "It looks as if there is a conflict hint (a line like \"# Conflicts:\") in your commit message.\nGit adds this hint for command-line users; it is not needed in the message.\nDo you want to ignore this warning and keep the lines, or abort and edit the message?\nThe lines can be removed automatically with the setting \"Strip lines starting with \"#\" in commit messages\".";

/// `IDS_PROC_COMMIT_RESTOREFILES`.
const RESTORE_TEXT: &str = "You marked some files as \"Restore after commit\".\nDo you want to restore them now? You might lose all changes to this file after marking it.";

/// `IDS_TIPSTAGINGMODE`, shown when staging support turns on.
const STAGING_HINT_TEXT: &str = "While in this mode, the checkbox for each file reflects its staging status:\n- Checked means all the changes for the file are staged\n- Unchecked means all the changes for the file are unstaged\n- A gray square means that only some changes for the file are staged\n\nClicking the checkboxes immediately stages or unstages the whole file.\n\nYou can also click \"Partial Staging\" or \"Partial Unstaging\". A window shows up where you can select hunks or lines in the currently selected file and stage or unstage them.\n\nPlease note that, for performance reasons, the file's group (Modified Files, Not Versioned Files...) and status (Added, Modified, Unknown...) are not updated when clicking its checkbox. If you want to see the updated group and status, you can trigger a full refresh by pressing F5.";

/// Whether the dialog starts in staging mode.
const STAGING_KEY: &str = "tgit.commitstagingsupport";

/// The pane's placeholder in a staging mode with no file to show.
const SELECT_FILE_TEXT: &str = "Select a file in the list.";

/// A staging command whose selection holds no change line.
const INVALID_SELECTION_TEXT: &str =
    "Invalid selection.\n\nSelect at least one added or removed line.";

/// Pending answer to a question shown in the notice bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    Conflicts,
    SignOff,
    Template,
    /// A tag of the same name as the new branch (`IDS_B_SAMETAGNAMEEXISTS`).
    SameTag,
    /// `IDS_COMMITDLG_NOISSUEWARNING`.
    NoIssue,
    /// `IDS_CONFLICT_HINT_IN_COMMIT_MESSAGE`.
    ConflictHint,
    /// `IDS_COMMITDLG_SUBMODULEDIRTY`; the path is `State::asked_submodule`.
    Submodule,
    /// `IDS_PROC_COMMIT_DETACHEDWARNING`.
    Detached,
    /// `IDS_COMMIT_MERGE_HINT`, shown when the dialog opens during a merge.
    MergeHint,
    /// `IDS_COMMITDLG_NOTHINGTOCOMMITUNVERSIONED`: show the unversioned files?
    ShowUnversioned,
    Cancel,
    /// The cancel-time "Restore after commit" question.
    Restore,
}

struct State {
    items: Vec<Item>,
    numstat: HashMap<String, (u32, u32)>,
    amend_message: String,
    no_amend_message: String,
    template: String,
    /// HEAD's message, what "Amend" loads.
    head_message: String,
    pending: Pending,
    /// Validation steps already confirmed by the user for this OK click.
    confirmed: Vec<Pending>,
    /// Dirty submodules the user chose to ignore for this OK click.
    ignored_submodules: Vec<String>,
    /// The submodule the open dirty-submodule question is about.
    asked_submodule: String,
    decision: Option<Decision>,
    /// HEAD has a parent, as the last list load found out. Until the first
    /// load ends, it has none.
    has_parent: bool,
    /// F5 or another reload was asked while a staging batch ran.
    reload_waiting: bool,
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    // Fails before the dialog opens on a path outside the tree; the helpers
    // below then read the same list with `selected`.
    ctx.rel_paths()?;
    if !check_user_data(ctx) {
        return Ok(1);
    }
    let inv = &ctx.invocation;
    if inv.has("logmsg") && inv.has("logmsgfile") {
        msgbox::error(
            "KoopaGit",
            "Both /logmsg and /logmsgfile were specified!\nOnly one of those can be specified.",
        );
        return Ok(1);
    }
    let mut carry = Carry {
        message: match (inv.get("logmsg"), inv.get_path("logmsgfile")) {
            (Some(m), _) => Some(m.to_owned()),
            (_, Some(f)) => std::fs::read_to_string(f).ok(),
            _ => None,
        },
        backups: HashMap::new(),
    };
    loop {
        let Some(decision) = show(ctx, &mut carry)? else {
            return Ok(1);
        };
        let ok = crate::progress::run(decision.job)?;
        let _ = std::fs::remove_file(&decision.message_file);
        restore_after_commit(ctx.repo.workdir(), &mut carry.backups, ok);
        if !ok {
            // A failed commit keeps the dialog open with the message.
            carry.message = Some(decision.message);
            continue;
        }
        crate::hookrun::post_commit(ctx.repo.workdir(), decision.amend);
        let max = ctx.settings.dword(keys::MAX_HISTORY_ITEMS, 25) as usize;
        ctx.settings.push_history(
            &history_key(ctx.repo.workdir()),
            "logmsgs",
            decision.message.trim(),
            max,
        );
        let _ = ctx.settings.save();
        match decision.action {
            CommitAction::Commit => return Ok(0),
            CommitAction::ReCommit => carry.message = None,
            CommitAction::CommitPush => {
                push_after_commit(ctx, decision.amend)?;
                return Ok(0);
            }
        }
    }
}

/// The settings key of the commit-message history of `workdir` (the list the
/// Commit dialog's message menu offers; Merge adds to it too).
pub fn history_key(workdir: &Path) -> String {
    format!(r"History\commit{}", workdir_key(workdir))
}

/// `RestoreFiles(progress.m_GitStatus == 0, false)`: after a successful commit
/// the marked files are restored without asking; after a failed one the user
/// chooses between restoring and keeping the current state.
fn restore_after_commit(workdir: &Path, backups: &mut HashMap<String, PathBuf>, committed: bool) {
    if backups.is_empty() {
        return;
    }
    if !committed
        // CommitDlg.cpp:3050: "Keep current state" is the default.
        && msgbox::ask_default(
            "KoopaGit",
            RESTORE_TEXT,
            &["&Restore old state", "&Keep current state"],
            1,
        ) != Some(0)
    {
        return;
    }
    restore_all(workdir, backups);
    backups.clear();
}

/// `CheckUserData`: the author and committer name and email must be set.
/// Yes opens Settings at the Git config page and checks again when it closes.
fn check_user_data(ctx: &Context) -> bool {
    while ctx.repo.missing_identity() {
        if msgbox::ask(
            "KoopaGit",
            "User name and email must be set before commit.\nDo you want to set these now?",
            &["Yes", "No"],
        ) != Some(0)
        {
            return false;
        }
        let _ = crate::settings::run(
            Some(&ctx.repo),
            ctx.settings.clone(),
            &ctx.launch("settings").with("page", "gitconfig"),
        );
    }
    true
}

/// The comment character git uses in commit messages: the first character of
/// `core.commentchar`, `#` when it is unset, empty or `auto`.
fn comment_char(value: &str) -> char {
    let v = value.trim();
    if v == "auto" {
        '#'
    } else {
        v.chars().next().unwrap_or('#')
    }
}

/// The caret's 1-based line and column (in characters) for a byte offset. An
/// offset past the end, or inside a character, moves back to the nearest valid
/// one.
fn caret_line_col(text: &str, byte_offset: usize) -> (usize, usize) {
    let mut at = byte_offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

/// `tgit.logwidthmarker`: N characters wide when it is a number above 0, else
/// none. Capped, so a typo cannot build a huge string.
fn width_marker_text(value: &str) -> String {
    let n = value.trim().parse::<usize>().unwrap_or(0).min(1000);
    "0".repeat(n)
}

/// What `OnCancel` calls a changed message: not empty, and different from the
/// template, or from HEAD's message while amending.
fn message_changed(message: &str, template: &str, amend: bool, head_message: &str) -> bool {
    let m = message.trim();
    !m.is_empty() && m != if amend { head_message } else { template }.trim()
}

/// The messages to push to the history when the dialog closes through Cancel,
/// in push order (the last one ends at the front): the saved non-amend message
/// while amending, then the current message. Both only when they hold
/// something the user wrote.
fn cancel_history(
    message: &str,
    template: &str,
    amend: bool,
    head_message: &str,
    no_amend_message: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let saved = no_amend_message.trim();
    if amend && !saved.is_empty() && saved != template.trim() {
        out.push(saved.to_owned());
    }
    if message_changed(message, template, amend, head_message) {
        out.push(message.trim().to_owned());
    }
    out
}

/// How the progress window closes (`CommitDlg.cpp:902`): a plain Commit follows
/// `/closeonend`, else `AutoCloseGitProgress`; ReCommit and Commit & Push close
/// when there are no errors.
fn commit_close_on_end(
    action: CommitAction,
    cli: Option<CloseOnEnd>,
    auto_close: u32,
) -> CloseOnEnd {
    match action {
        CommitAction::Commit => CloseOnEnd::choose(cli, auto_close),
        CommitAction::ReCommit | CommitAction::CommitPush => CloseOnEnd::IfNoErrors,
    }
}

/// Whether the conflict-hint question can apply: not when commented lines are
/// stripped, nor when `core.cleanup` keeps `#` lines in the message.
fn checks_conflict_hint(strip_comments: bool, cleanup: &str) -> bool {
    !strip_comments && !matches!(cleanup.trim(), "verbatim" | "whitespace" | "scissors")
}

/// Commit & Push: push directly when an upstream is configured and not amending,
/// otherwise open the Push dialog.
fn push_after_commit(ctx: &Context, amend: bool) -> DialogResult {
    let branch = ctx.repo.current_branch()?.unwrap_or_default();
    let git = ctx.repo.git();
    let remote = git
        .run(["config", "--get", &format!("branch.{branch}.remote")])
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let merge = git
        .run(["config", "--get", &format!("branch.{branch}.merge")])
        .map(|s| s.trim().trim_start_matches("refs/heads/").to_owned())
        .unwrap_or_default();
    if amend || remote.is_empty() || merge.is_empty() {
        spawn_launcher(&ctx.launch("push"));
        return Ok(());
    }
    let cmd = koopagit_core::commands::push(&koopagit_core::commands::PushOptions {
        remote,
        local: branch,
        remote_branch: merge,
        ..Default::default()
    });
    crate::progress::run(ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: ctx.window_title("Push"),
        git: ctx.repo.git(),
        commands: cmd,
        post_actions: vec![],
        close_on_end: CloseOnEnd::IfNoErrors,
    })?;
    Ok(())
}

fn whole_project_forced(ctx: &Context) -> bool {
    selected(ctx).is_empty()
}

/// The selection as pathspecs; [`run`] has already refused one that cannot be
/// mapped into the tree.
fn selected(ctx: &Context) -> Vec<String> {
    ctx.rel_paths().unwrap_or_default()
}

fn whole_project_key(ctx: &Context) -> String {
    format!(
        r"TortoiseProc\ShowWholeProject\{}",
        workdir_key(ctx.repo.workdir())
    )
}

/// Sets `checked` on every row of `rows` that is in range (Space on a
/// selection, or one checkbox click).
pub(crate) fn set_checked(items: &mut [Item], rows: &[usize], checked: bool) {
    for &row in rows {
        if let Some(item) = items.get_mut(row) {
            item.checked = checked;
        }
    }
}

/// Whether the pane opens with the dialog (`tgit.commitshowpatch`).
const SHOW_PATCH_KEY: &str = "tgit.commitshowpatch";

/// One file-list load, made of plain values read on the UI thread.
#[derive(Debug, Clone, Default)]
struct LoadRequest {
    /// Repository-relative paths; empty for the whole project.
    filters: Vec<String>,
    show_unversioned: bool,
    /// The list and the diffs are against `HEAD~1` (see [`amend_base`]).
    amend_base: bool,
    has_head: bool,
    /// `SelectFilesForCommit`.
    select_files: bool,
    /// `AutoSelectMissingFiles`.
    skip_missing: bool,
    /// `DoNotAutoselectSubmodules`: directory rows are not pre-checked.
    skip_submodules: bool,
    /// Find out whether unversioned files exist when the list comes back empty
    /// (the first load's "No files were changed" notice).
    check_unversioned: bool,
    /// The dialog's first load: the default check marks are kept as loaded.
    first: bool,
    /// Last Modified or Size is shown.
    time_size: bool,
    /// LFS Lock Owner is shown.
    lfs: bool,
    /// Staging support: the marks come from the index.
    staging: bool,
    /// The marks follow the load's rules, not the ones the rows have now
    /// (the staging check box was toggled).
    reset_marks: bool,
}

/// What a load gives back to the UI thread.
#[derive(Debug, Default)]
struct Loaded {
    items: Vec<Item>,
    numstat: HashMap<String, (u32, u32)>,
    has_unversioned: bool,
    first: bool,
    /// A failed `git lfs locks`.
    lfs_error: Option<String>,
    /// HEAD has a parent commit.
    has_parent: bool,
    /// The request's `amend_base`.
    amend_base: bool,
    /// The rows keep the marks they have now (not a first load, not staging
    /// mode, not a reset).
    keep_marks: bool,
}

/// The base the list, the diffs and the index preparation compare with
/// while amending: `HEAD~1` when `amend_base`, else `HEAD`, or the empty tree
/// in a repository without a commit.
pub(crate) fn diff_base(has_head: bool, amend_base: bool) -> &'static str {
    if amend_base {
        "HEAD~1"
    } else if has_head {
        "HEAD"
    } else {
        EMPTY_TREE
    }
}

/// What the OK rule gets as `amend_diff_last`: a message-only amend is allowed
/// when the dialog is amending and shows the diff to the last commit.
pub(crate) fn amend_allows_empty(amend: bool, amend_diff_last: bool) -> bool {
    amend && amend_diff_last
}

/// The empty tree's object id.
pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Whether the dialog compares with `HEAD~1`: while amending, unless "Show
/// diff to last commit" is on.
pub(crate) fn amend_base(amend: bool, amend_diff_last: bool) -> bool {
    amend && !amend_diff_last
}

/// `CCommitDlg::FillPatchView`'s `git diff`, without its `--` and paths: the
/// working tree against `base`, so staged and unstaged changes both show.
pub(crate) fn commit_patch_args(base: &str) -> Vec<String> {
    ["diff", "--no-color", "-M", base]
        .map(str::to_owned)
        .to_vec()
}

/// The paths of the patch: the `selected` rows of `items`, or the checked
/// rows when none is selected. Unversioned rows are left out; a rename adds
/// its old path.
pub(crate) fn commit_patch_paths(items: &[Item], selected: &[usize]) -> Vec<String> {
    let rows: Vec<&Item> = if selected.is_empty() {
        items.iter().filter(|i| i.checked).collect()
    } else {
        selected.iter().filter_map(|&r| items.get(r)).collect()
    };
    let mut paths = Vec::new();
    for item in rows {
        let e = &item.entry;
        if matches!(e.action(), Action::Unversioned | Action::Ignored) {
            continue;
        }
        paths.push(e.path.clone());
        if let Some(old) = &e.old_path {
            paths.push(old.clone());
        }
    }
    paths
}

/// Loads the file list (`StatusThread`): changes under the selected paths plus
/// every staged change, optionally unversioned files; in amend mode also the
/// files of the last commit. Runs on the dialog's worker thread.
fn load_items(repo: &Repo, req: &LoadRequest) -> Loaded {
    let filters = &req.filters;
    let entries = repo
        .status(
            StatusOptions {
                unversioned: req.show_unversioned,
                ignored: false,
            },
            &[],
        )
        .unwrap_or_default();
    let in_filter = |p: &str| {
        filters.is_empty()
            || filters
                .iter()
                .any(|f| p == f || p.starts_with(&format!("{f}/")))
    };
    let mut entries: Vec<StatusEntry> = entries
        .into_iter()
        .filter(|e| in_filter(&e.path) || e.staged.is_some())
        .collect();
    if req.amend_base
        && let Ok(out) = repo.git().run([
            "diff-tree",
            "--no-commit-id",
            "--name-status",
            "-r",
            "-z",
            "HEAD",
        ])
    {
        let mut seen: HashSet<String> = entries.iter().map(|e| e.path.clone()).collect();
        let mut it = out.split('\0');
        while let (Some(st), Some(path)) = (it.next(), it.next()) {
            if path.is_empty() || !seen.insert(path.to_owned()) {
                continue;
            }
            let action = match st.chars().next() {
                Some('A') => Action::Added,
                Some('D') => Action::Deleted,
                _ => Action::Modified,
            };
            entries.push(StatusEntry {
                path: path.to_owned(),
                old_path: None,
                staged: Some(action),
                unstaged: None,
            });
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
    }
    let mut items: Vec<Item> = entries
        .into_iter()
        .map(|entry| {
            let action = entry.action();
            let is_dir = repo.workdir().join(&entry.path).is_dir();
            let checked = req.select_files
                && action != Action::Unversioned
                && !(req.skip_missing && action == Action::Missing)
                && !(req.skip_submodules && is_dir);
            Item {
                meta: Default::default(),
                entry,
                checked,
                is_dir,
                parent_no: 0,
                staging: None,
            }
        })
        .collect();
    if req.staging {
        set_staging(repo, &mut items, diff_base(req.has_head, req.amend_base));
    }
    let lfs_error = filelist::read_meta(repo, &mut items, req.time_size, req.lfs);
    let numstat = if req.has_head {
        // A git failure leaves the line-count columns empty.
        repo.numstat(diff_base(true, req.amend_base))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };
    let has_unversioned = req.check_unversioned
        && items.is_empty()
        && !repo
            .status(StatusOptions::with_unversioned(), filters)
            .unwrap_or_default()
            .is_empty();
    let has_parent = req.has_head
        && repo
            .git()
            .run(["rev-parse", "--verify", "--quiet", "HEAD~1"])
            .is_ok();
    Loaded {
        items,
        numstat,
        has_unversioned,
        first: req.first,
        lfs_error,
        has_parent,
        amend_base: req.amend_base,
        keep_marks: !(req.first || req.staging || req.reset_marks),
    }
}

/// Staging mode: each row's state and mark from the index against `base`.
/// A failed git call leaves every row not staged.
fn set_staging(repo: &Repo, items: &mut [Item], base: &str) {
    let sets = repo.staged_paths(base, &[]).ok();
    for item in items {
        let state = sets.as_ref().map_or(Staging::NotStaged, |(s, u)| {
            staging::staging_state(
                &item.entry.path,
                item.entry.action() == Action::Unmerged,
                s,
                u,
            )
        });
        item.staging = Some(state);
        item.checked = state != Staging::NotStaged;
    }
}

/// The rows a "Check:" link stages (`stage`) or unstages in staging mode:
/// the matching rows that are not already in that state.
fn link_targets(items: &[Item], link: CheckLink, shift: bool) -> (Vec<usize>, bool) {
    let stage = link != CheckLink::None && !shift;
    let rows = items
        .iter()
        .enumerate()
        .filter(|(_, i)| link.matches(i))
        .filter(|(_, i)| {
            let state = i.staging.unwrap_or(Staging::NotStaged);
            if stage {
                state != Staging::Staged
            } else {
                state != Staging::NotStaged
            }
        })
        .map(|(n, _)| n)
        .collect();
    (rows, stage)
}

/// The pane's request in a staging mode: the first selected row's staging
/// diff, or `None` with no row or an unversioned or ignored one.
pub(crate) fn staging_patch_req(
    items: &[Item],
    selected: &[usize],
    dir: Direction,
    base: &str,
) -> Option<crate::patchpane::PatchReq> {
    let item = items.get(*selected.iter().min()?)?;
    let e = &item.entry;
    if matches!(e.action(), Action::Unversioned | Action::Ignored) {
        return None;
    }
    let mut paths = vec![e.path.clone()];
    paths.extend(e.old_path.clone());
    Some(crate::patchpane::PatchReq {
        args: staging::staging_diff_args(dir, base),
        paths,
        cut_note: crate::patchpane::STAGING_CUT_NOTE,
        stageable: staging_allowed(item, dir),
    })
}

/// Whether the pane's staging commands apply to `item` in direction `dir`
/// (`EnableStaging`): not to an added, deleted, missing, conflicted,
/// unversioned or ignored row or a submodule, and unstaging not to a renamed
/// or copied row (its patch holds the rename).
pub(crate) fn staging_allowed(item: &Item, dir: Direction) -> bool {
    if item.is_dir {
        return false;
    }
    match item.entry.action() {
        Action::Added
        | Action::Deleted
        | Action::Missing
        | Action::Unmerged
        | Action::Unversioned
        | Action::Ignored => false,
        Action::Renamed | Action::Copied => dir == Direction::Stage,
        _ => true,
    }
}

/// Each row whose path is in `paths` gets its staging state and mark from
/// `sets` (staged, unstaged); with no sets, not staged.
fn restage(
    items: &mut [Item],
    paths: &HashSet<&str>,
    sets: Option<&(HashSet<String>, HashSet<String>)>,
) {
    for item in items.iter_mut() {
        if !paths.contains(item.entry.path.as_str()) {
            continue;
        }
        let state = sets.map_or(Staging::NotStaged, |(s, u)| {
            staging::staging_state(
                &item.entry.path,
                item.entry.action() == Action::Unmerged,
                s,
                u,
            )
        });
        item.staging = Some(state);
        item.checked = state != Staging::NotStaged;
    }
}

/// The rows a check box click on row `clicked` acts on in staging mode:
/// every selected row when the clicked row is selected, else that row.
fn click_targets(clicked: usize, selected: &[usize]) -> Vec<usize> {
    if selected.contains(&clicked) {
        let mut rows = selected.to_vec();
        rows.sort_unstable();
        rows
    } else {
        vec![clicked]
    }
}

/// The pane mode's direction: 1 stages, 2 unstages.
fn mode_direction(mode: i32) -> Option<Direction> {
    match mode {
        1 => Some(Direction::Stage),
        2 => Some(Direction::Unstage),
        _ => None,
    }
}

/// The notice for a failed stage or unstage (`GitStageEntry`,
/// `GitUnstageEntry`).
fn staging_error(stage: bool, error: &str) -> String {
    if stage {
        format!("Error staging file\n{error}")
    } else {
        format!("Error unstaging file:\n{error}")
    }
}

/// Whether the first load's "No files were changed" notice is shown:
/// `loaded` is (first load, unversioned files exist). The load can finish
/// after the user opened another question (Cancel, Restore); that one stays.
fn wants_unversioned_notice(
    loaded: &(bool, bool),
    list_empty: bool,
    merge_active: bool,
    show_unversioned: bool,
    pending: Pending,
) -> bool {
    let (first, has_unversioned) = *loaded;
    first
        && has_unversioned
        && list_empty
        && !merge_active
        && !show_unversioned
        && pending == Pending::None
}

/// Gives the freshly loaded items the check marks they have now, by path.
fn keep_checks(items: &mut [Item], current: &[Item]) {
    let old: HashMap<&str, bool> = current
        .iter()
        .map(|i| (i.entry.path.as_str(), i.checked))
        .collect();
    for item in items {
        if let Some(c) = old.get(item.entry.path.as_str()) {
            item.checked = *c;
        }
    }
}

/// What [`build`] makes: the dialog and the state its handlers share.
struct Built {
    dlg: CommitDialog,
    state: Rc<RefCell<State>>,
    list_menu: Rc<FileListMenu>,
    forced_whole: bool,
}

/// The dialog with its handlers, ready to show.
fn build(ctx: &Context, carry: &mut Carry) -> DialogResult<Built> {
    let dlg = CommitDialog::new()?;
    crate::window::apply_theme(&dlg);
    let repo = &ctx.repo;
    let forced_whole = whole_project_forced(ctx);
    // `/wholeproject` starts with the box checked; the box stays usable.
    let whole = forced_whole
        || ctx.invocation.has("wholeproject")
        || ctx.settings.bool(&whole_project_key(ctx), false);
    let show_unversioned = ctx.settings.bool("AddBeforeCommit", true);
    let has_head = repo.head_id()?.is_some();
    let merge_active = repo.merge_active();
    // `tgit.*` project properties: local config, then `.tgitconfig`, then the rest.
    let project = repo.project_config();

    dlg.set_dialog_title(
        crate::window_title(
            &if whole {
                repo.workdir().to_owned()
            } else {
                ctx.title_path()
            },
            "Commit",
        )
        .into(),
    );
    dlg.set_branch(
        repo.current_branch()?
            .unwrap_or_else(|| "(no branch)".to_owned())
            .into(),
    );
    dlg.set_merge_active(merge_active);
    dlg.set_whole_project(whole);
    dlg.set_whole_project_enabled(!forced_whole);
    dlg.set_show_unversioned(show_unversioned);
    dlg.set_no_autoselect_submodules(ctx.settings.bool(keys::DO_NOT_AUTOSELECT_SUBMODULES, false));
    dlg.set_amend_enabled(has_head && !repo.cherry_pick_active());
    dlg.set_empty_text(EMPTY_LIST_TEXT.into());
    {
        // The editor's font, in pixels from points, and its width marker.
        let (family, points) = crate::diffpane::font_setting(
            &ctx.settings,
            "LogFontName",
            "LogFontSize",
            "Cascadia Code",
            9.0,
        );
        dlg.set_message_font_family(family.into());
        dlg.set_message_font_size(points * 4.0 / 3.0);
        dlg.set_width_marker_text(
            width_marker_text(&git_config(repo, "tgit.logwidthmarker")).into(),
        );
        dlg.on_caret_moved({
            let weak = dlg.as_weak();
            move |offset| {
                if let Some(d) = weak.upgrade() {
                    let (line, col) = caret_line_col(
                        d.get_message().as_str(),
                        usize::try_from(offset).unwrap_or(0),
                    );
                    d.set_caret_text(format!("{line}/{col}").into());
                }
            }
        });
    }
    let (name, email) = repo.user_identity();
    dlg.set_author(format!("{name} <{email}>").into());
    dlg.set_date_text(crate::format::iso_datetime(crate::format::now(), 0).into());
    dlg.set_commit_action(ctx.settings.dword("CommitLastAction", 0).min(2) as i32);

    let template = repo.initial_commit_message();
    let initial = carry.message.clone().unwrap_or_else(|| template.clone());
    let initial = crate::hookrun::start_commit(repo.workdir(), &selected(ctx), initial);
    dlg.set_message(initial.clone().into());

    let state = Rc::new(RefCell::new(State {
        items: Vec::new(),
        numstat: HashMap::new(),
        amend_message: String::new(),
        no_amend_message: String::new(),
        template,
        head_message: repo.head_message().unwrap_or_default(),
        pending: Pending::None,
        confirmed: Vec::new(),
        ignored_submodules: Vec::new(),
        asked_submodule: String::new(),
        decision: None,
        has_parent: false,
        reload_waiting: false,
    }));

    let model = Rc::new(VecModel::<crate::FileRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));
    let columns = Rc::new(VecModel::<crate::FileColumn>::default());
    dlg.set_columns(ModelRc::from(columns.clone()));
    // Re-sorts the rows on a header click (bound once `sync` exists).
    let resort: LateRefresh = Rc::default();

    // File-list context menu and multi-selection (spec-menus §1, CommitDlg mask).
    let list_menu = {
        let items_state = state.clone();
        let weak = dlg.as_weak();
        FileListMenu::new(
            FileListEnv::working_tree(
                0,
                repo.workdir(),
                PopMask::COMMIT_DLG,
                &ctx.window_title("Commit"),
            ),
            FileListHost {
                items: Box::new(move || items_state.borrow().items.clone()),
                model: model.clone(),
                refresh: Box::new(move || {
                    if let Some(d) = weak.upgrade() {
                        d.invoke_refresh();
                    }
                }),
                columns: columns.clone(),
                resort: {
                    let resort = resort.clone();
                    Box::new(move || {
                        let f = resort.borrow().clone();
                        if let Some(f) = f {
                            f();
                        }
                    })
                },
            },
        )
    };
    list_menu.set_columns(ColumnConfig::COMMIT, repo.state().uses_lfs);
    dlg.set_chooser(list_menu.chooser_model());
    list_menu.set_backups(std::mem::take(&mut carry.backups));
    FileListMenu::install(
        &dlg.global::<FileListBridge>(),
        std::slice::from_ref(&list_menu),
    );
    wire_list_keys(&dlg, &list_menu);
    // The patch pane ("View Patch>>"): the selected rows' patch, or the
    // checked rows' when none is selected, loaded off the UI thread.
    let patch = Rc::new(crate::patchpane::PatchPaneCtl::new(
        &dlg,
        &ctx.settings,
        repo.git(),
        {
            let weak = dlg.as_weak();
            move || {
                if let Some(d) = weak.upgrade() {
                    d.invoke_toggle_patch();
                }
            }
        },
    ));
    // The pane's request now: `None` empties it.
    let make_patch_req: Rc<dyn Fn() -> Option<crate::patchpane::PatchReq>> = {
        let weak = dlg.as_weak();
        let state = state.clone();
        let list_menu = Rc::downgrade(&list_menu);
        Rc::new(move || {
            let d = weak.upgrade()?;
            let list_menu = list_menu.upgrade()?;
            if !d.get_patch_visible() {
                return None;
            }
            let base = diff_base(has_head, amend_base(d.get_amend(), d.get_amend_diff_last()));
            if let Some(dir) = mode_direction(d.get_patch_mode()) {
                let req =
                    staging_patch_req(&state.borrow().items, &list_menu.selected_rows(), dir, base);
                d.global::<crate::PatchPane>()
                    .set_placeholder(if req.is_none() { SELECT_FILE_TEXT } else { "" }.into());
                return req;
            }
            d.global::<crate::PatchPane>().set_placeholder("".into());
            let paths = commit_patch_paths(&state.borrow().items, &list_menu.selected_rows());
            if paths.is_empty() {
                return None;
            }
            Some(crate::patchpane::PatchReq {
                args: commit_patch_args(base),
                paths,
                cut_note: crate::patchpane::PATCH_CUT_NOTE,
                stageable: false,
            })
        })
    };
    let request_patch: Rc<dyn Fn()> = {
        let patch = patch.clone();
        let weak = dlg.as_weak();
        let make = make_patch_req.clone();
        Rc::new(move || {
            if weak.upgrade().is_none_or(|d| !d.get_patch_visible()) {
                return;
            }
            let make = make.clone();
            patch.request(move || make());
        })
    };
    {
        let request_patch = request_patch.clone();
        list_menu.set_on_selection(move || request_patch());
    }
    // Upstream remembers the pane's state in git config.
    let patch_stored = Rc::new(std::cell::Cell::new(git_config_bool(repo, SHOW_PATCH_KEY)));
    dlg.set_patch_visible(patch_stored.get());
    // Staging support starts from the git config; with the pane remembered
    // open, the pane opens as "Partial Staging".
    let staging_on = git_config_bool(repo, STAGING_KEY);
    dlg.set_staging_support(staging_on);
    if staging_on {
        dlg.set_patch_mode(1);
        patch.set_staging(1);
        show_staging_hint();
    }
    // Message editor context menu (worker C).
    {
        use crate::commit_message_menu::{CommitExtras, MessageMenu};
        let key = history_key(repo.workdir());
        let template = state.borrow().template.clone();
        let rows_state = state.clone();
        // The Bug-ID field is shown only when `bugtraq.message` is set.
        let bugtraq = repo.bugtraq();
        let bug_id = bugtraq.enabled().then(|| {
            let weak = dlg.as_weak();
            let set: Rc<dyn Fn(&str)> = Rc::new(move |ids: &str| {
                if let Some(d) = weak.upgrade() {
                    d.set_bug_id(ids.into());
                }
            });
            (bugtraq, set)
        });
        crate::commit_message_menu::wire(
            &dlg,
            MessageMenu {
                history: ctx.settings.history(&key, "logmsgs"),
                template,
                clear_template_first: false,
                commit: Some(CommitExtras {
                    workdir: repo.workdir().to_owned(),
                    checked_rows: Rc::new(move || {
                        rows_state
                            .borrow()
                            .items
                            .iter()
                            .filter(|i| i.checked)
                            .map(|i| {
                                (
                                    i.entry.action().name().to_owned(),
                                    filelist::path_text(&i.entry),
                                )
                            })
                            .collect()
                    }),
                    bug_id,
                }),
            },
        );
    }

    let sync = {
        let state = state.clone();
        let model = model.clone();
        let list_menu = list_menu.clone();
        let weak = dlg.as_weak();
        let min_size = log_min_size(&project);
        Rc::new(move |rebuild: bool| {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            // While the list loads nothing can be committed or checked by link.
            let loading = d.get_loading();
            if rebuild {
                let rows: Vec<crate::FileRow> = st
                    .items
                    .iter()
                    .map(|i| list_menu.row(i, &st.numstat))
                    .collect();
                model.set_vec(rows);
                list_menu.after_rebuild();
            }
            d.set_stats_text(filelist::stats_text(&st.items).into());
            let busy = d.get_staging_support() && d.get_staging_busy();
            let enabled: Vec<bool> = CheckLink::ALL
                .iter()
                .map(|l| !loading && !busy && st.items.iter().any(|i| l.matches(i)))
                .collect();
            d.set_link_enabled(ModelRc::new(VecModel::from(enabled)));
            let any_checked = st.items.iter().any(|i| i.checked);
            d.set_ok_enabled(
                !loading
                    && commit::can_commit(
                        d.get_message().as_str(),
                        min_size,
                        d.get_message_only(),
                        any_checked,
                        amend_allows_empty(d.get_amend(), d.get_amend_diff_last()),
                        merge_active,
                    ),
            );
        })
    };
    sync(true);
    {
        let state = state.clone();
        let sync = sync.clone();
        let menu = Rc::downgrade(&list_menu);
        *resort.borrow_mut() = Some(Rc::new(move || {
            let Some(menu) = menu.upgrade() else { return };
            {
                let st = &mut *state.borrow_mut();
                menu.sort(&mut st.items, &st.numstat);
            }
            sync(true);
        }));
    }

    // The list loads on one worker (`StatusThread`); the newest request wins.
    let worker = {
        let state = state.clone();
        let sync = sync.clone();
        let weak = dlg.as_weak();
        let request_patch = request_patch.clone();
        let workdir = repo.workdir().to_owned();
        let list_menu = list_menu.clone();
        Rc::new(LatestWorker::spawn(
            move || Repo::discover(&workdir).ok(),
            |repo: &mut Option<Repo>, req: LoadRequest, emit: &Emit<Loaded>| {
                emit.send(match repo {
                    Some(r) => load_items(r, &req),
                    None => Loaded {
                        first: req.first,
                        amend_base: req.amend_base,
                        keep_marks: !(req.first || req.staging || req.reset_marks),
                        ..Loaded::default()
                    },
                });
            },
            move |loaded: Loaded| {
                let Some(d) = weak.upgrade() else { return };
                let loaded_flags = (loaded.first, loaded.has_unversioned);
                let mut items = loaded.items;
                list_menu.sort(&mut items, &loaded.numstat);
                filelist::show_lfs_error(loaded.lfs_error);
                {
                    let mut st = state.borrow_mut();
                    if loaded.keep_marks {
                        // The marks as they are now: a click during the load is kept.
                        keep_checks(&mut items, &st.items);
                    }
                    st.items = items;
                    st.numstat = loaded.numstat;
                    // "Show diff to last commit" is forced on without a parent,
                    // and starts off when HEAD gains one.
                    if st.has_parent != loaded.has_parent {
                        d.set_amend_diff_last(!loaded.has_parent);
                    }
                    st.has_parent = loaded.has_parent;
                }
                d.set_amend_diff_last_enabled(loaded.has_parent);
                d.set_loading(false);
                sync(true);
                let base = amend_base(d.get_amend(), d.get_amend_diff_last());
                list_menu.set_amend(base);
                request_patch();
                if loaded.amend_base != base {
                    // The check box changed under the load: load again.
                    d.invoke_refresh();
                }
                let st = state.borrow();
                let ask = wants_unversioned_notice(
                    &loaded_flags,
                    st.items.is_empty(),
                    merge_active,
                    d.get_show_unversioned(),
                    st.pending,
                );
                drop(st);
                if ask {
                    notice(
                        &d,
                        &state,
                        Pending::ShowUnversioned,
                        "No files were changed or added since\nthe last commit.\nDo you want to see the unversioned files?",
                        &["Yes", "No"],
                        false,
                    );
                }
            },
        ))
    };
    let request = {
        let weak = dlg.as_weak();
        let sync = sync.clone();
        let list_menu = list_menu.clone();
        let rel_paths = selected(ctx);
        let select_files = ctx.settings.bool(keys::SELECT_FILES_FOR_COMMIT, true);
        let skip_missing = ctx.settings.bool(keys::AUTOSELECT_MISSING_FILES, false);
        Rc::new(move |first: bool, reset_marks: bool| {
            let Some(d) = weak.upgrade() else { return };
            let show_unversioned = d.get_show_unversioned();
            let req = LoadRequest {
                filters: if d.get_whole_project() {
                    vec![]
                } else {
                    rel_paths.clone()
                },
                show_unversioned,
                amend_base: amend_base(d.get_amend(), d.get_amend_diff_last()),
                has_head,
                select_files,
                skip_missing,
                skip_submodules: d.get_no_autoselect_submodules(),
                check_unversioned: first && !merge_active && !show_unversioned,
                first,
                time_size: list_menu.wants_time_size(),
                lfs: list_menu.wants_lfs(),
                staging: d.get_staging_support(),
                reset_marks,
            };
            d.set_loading(true);
            sync(false);
            worker.submit(req);
        })
    };
    request(true, false);
    if merge_active {
        notice(
            &dlg,
            &state,
            Pending::MergeHint,
            MERGE_HINT_TEXT,
            &["OK"],
            false,
        );
    }

    {
        let sync = sync.clone();
        dlg.on_options_changed(move || sync(false));
    }
    // Staging mode: stages or unstages whole rows on a background thread,
    // one batch at a time, then reads their state from git.
    let stage_rows = {
        let state = state.clone();
        let sync = sync.clone();
        let request_patch = request_patch.clone();
        let patch = patch.clone();
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        Rc::new(move |rows: &[usize], stage: bool| {
            let Some(d) = weak.upgrade() else { return };
            if d.get_staging_busy() || d.get_loading() {
                sync(true);
                return;
            }
            let (commit_rows, paths) = {
                let mut st = state.borrow_mut();
                let mut commit_rows = Vec::new();
                let mut paths = Vec::new();
                for &r in rows {
                    let Some(item) = st.items.get_mut(r) else {
                        continue;
                    };
                    item.checked = stage;
                    item.staging = Some(if stage {
                        Staging::Staged
                    } else {
                        Staging::NotStaged
                    });
                    commit_rows.push(CommitRow {
                        entry: item.entry.clone(),
                        checked: stage,
                        is_dir: item.is_dir,
                    });
                    paths.push(item.entry.path.clone());
                    paths.extend(item.entry.old_path.clone());
                }
                (commit_rows, paths)
            };
            sync(true);
            if commit_rows.is_empty() {
                return;
            }
            let base = diff_base(has_head, amend_base(d.get_amend(), d.get_amend_diff_last()));
            let commands = staging::stage_commands(&commit_rows, stage, base, has_head);
            d.set_staging_busy(true);
            patch.set_busy(true);
            sync(false);
            let workdir = workdir.clone();
            let base = base.to_owned();
            let (weak, state, sync, request_patch, patch) = (
                weak.clone(),
                state.clone(),
                sync.clone(),
                request_patch.clone(),
                patch.clone(),
            );
            crate::worker::background(
                move || {
                    let git = koopagit_core::git_cli::Git::new(&workdir);
                    let ran = git.run_all(commands).map_err(|e| e.to_string());
                    let sets = Repo::discover(&workdir)
                        .and_then(|r| r.staged_paths(&base, &paths))
                        .ok();
                    (ran, sets)
                },
                move |(ran, sets)| {
                    let Some(d) = weak.upgrade() else { return };
                    {
                        let wanted: HashSet<&str> =
                            commit_rows.iter().map(|r| r.entry.path.as_str()).collect();
                        restage(&mut state.borrow_mut().items, &wanted, sets.as_ref());
                    }
                    if let Err(e) = ran {
                        notice(
                            &d,
                            &state,
                            Pending::None,
                            &staging_error(stage, &e),
                            &[],
                            true,
                        );
                    }
                    d.set_staging_busy(false);
                    patch.set_busy(false);
                    sync(true);
                    request_patch();
                    if std::mem::take(&mut state.borrow_mut().reload_waiting) {
                        d.invoke_refresh();
                    }
                },
            );
        })
    };
    // The pane's "Stage/Unstage selected lines/hunks": the patch built from
    // the selection goes to `git apply --cached` on a background thread, then
    // the row's state is read from git and the pane shows the new patch.
    {
        let state = state.clone();
        let sync = sync.clone();
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        let pane = patch.clone();
        let make = make_patch_req.clone();
        patch.on_stage(move |hunks| {
            let Some(d) = weak.upgrade() else { return };
            if d.get_staging_busy() || d.get_loading() {
                return;
            }
            let Some(dir) = mode_direction(d.get_patch_mode()) else {
                return;
            };
            let Some((p, first, last)) = pane.patch_for_staging() else {
                return;
            };
            let built = if hunks {
                staging::hunks_patch(&p, first, last)
            } else {
                staging::lines_patch(&p, first, last, dir)
            };
            let Some(bytes) = built else {
                notice(&d, &state, Pending::None, INVALID_SELECTION_TEXT, &[], true);
                return;
            };
            let paths = pane.shown_paths();
            let base =
                diff_base(has_head, amend_base(d.get_amend(), d.get_amend_diff_last())).to_owned();
            d.set_staging_busy(true);
            pane.set_busy(true);
            sync(false);
            let workdir = workdir.clone();
            let (weak, state, sync, pane, make) = (
                weak.clone(),
                state.clone(),
                sync.clone(),
                pane.clone(),
                make.clone(),
            );
            crate::worker::background(
                move || {
                    let git = koopagit_core::git_cli::Git::new(&workdir);
                    let ran = match git.output_bytes_with_input(staging::apply_args(dir), &bytes) {
                        Ok(out) if out.status.success() => Ok(()),
                        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim_end().to_owned()),
                        Err(e) => Err(e.to_string()),
                    };
                    let sets = Repo::discover(&workdir)
                        .and_then(|r| r.staged_paths(&base, &paths))
                        .ok();
                    (ran, paths, sets)
                },
                move |(ran, paths, sets)| {
                    let Some(d) = weak.upgrade() else { return };
                    {
                        let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
                        restage(&mut state.borrow_mut().items, &wanted, sets.as_ref());
                    }
                    if let Err(e) = ran {
                        notice(&d, &state, Pending::None, &e, &[], true);
                    }
                    d.set_staging_busy(false);
                    pane.set_busy(false);
                    sync(true);
                    if d.get_patch_visible() {
                        pane.request_keeping_scroll(move || make());
                    }
                    if std::mem::take(&mut state.borrow_mut().reload_waiting) {
                        d.invoke_refresh();
                    }
                },
            );
        });
    }
    // A checkbox click and Space both end here: one sync per batch.
    let toggle_rows = {
        let state = state.clone();
        let sync = sync.clone();
        let request_patch = request_patch.clone();
        let weak = dlg.as_weak();
        let stage_rows = stage_rows.clone();
        Rc::new(move |rows: &[usize], checked: bool| {
            if weak.upgrade().is_some_and(|d| d.get_staging_support()) {
                stage_rows(rows, checked);
                return;
            }
            set_checked(&mut state.borrow_mut().items, rows, checked);
            sync(false);
            request_patch();
        })
    };
    {
        let toggle_rows = toggle_rows.clone();
        let weak = dlg.as_weak();
        let list_menu = Rc::downgrade(&list_menu);
        dlg.on_row_toggled(move |i, checked| {
            let Ok(i) = usize::try_from(i) else { return };
            // Staging mode: a click on a selected row's check box stages or
            // unstages every selected row, as upstream does.
            let staging = weak.upgrade().is_some_and(|d| d.get_staging_support());
            match list_menu.upgrade() {
                Some(menu) if staging => {
                    toggle_rows(&click_targets(i, &menu.selected_rows()), checked)
                }
                _ => toggle_rows(&[i], checked),
            }
        });
    }
    {
        let toggle_rows = toggle_rows.clone();
        list_menu.set_on_toggle(move |rows, checked| toggle_rows(rows, checked));
    }
    {
        let state = state.clone();
        let sync = sync.clone();
        let request_patch = request_patch.clone();
        let weak = dlg.as_weak();
        let stage_rows = stage_rows.clone();
        dlg.on_check_links(move |i, shift| {
            let Some(d) = weak.upgrade() else { return };
            if d.get_loading() {
                return;
            }
            if d.get_staging_support() {
                if let Some(&link) = CheckLink::ALL.get(i as usize) {
                    let (rows, stage) = link_targets(&state.borrow().items, link, shift);
                    stage_rows(&rows, stage);
                }
                return;
            }
            if let Some(link) = CheckLink::ALL.get(i as usize) {
                link.apply(&mut state.borrow_mut().items, shift);
            }
            sync(true);
            request_patch();
        });
    }
    // Opens the pane in `mode` (0 "View Patch", 1 stage, 2 unstage) or
    // closes it, and remembers it in `tgit.commitshowpatch`.
    let set_patch: Rc<dyn Fn(bool, i32)> = {
        let weak = dlg.as_weak();
        let git = repo.git();
        let request_patch = request_patch.clone();
        Rc::new(move |show: bool, mode: i32| {
            let Some(d) = weak.upgrade() else { return };
            d.set_patch_mode(mode);
            patch.set_staging(mode);
            d.set_patch_visible(show);
            if patch_stored.get() != show {
                patch_stored.set(show);
                // A failure is ignored: the pane still opens or closes.
                let git = git.clone();
                crate::worker::background(
                    move || {
                        let _ = git.run([
                            "config",
                            SHOW_PATCH_KEY,
                            if show { "true" } else { "false" },
                        ]);
                    },
                    |()| {},
                );
            }
            if show {
                request_patch();
            } else {
                patch.clear();
                d.invoke_focus_list();
            }
        })
    };
    {
        let weak = dlg.as_weak();
        let set_patch = set_patch.clone();
        dlg.on_toggle_patch(move || {
            let Some(d) = weak.upgrade() else { return };
            // Esc in the pane closes it in every mode.
            let mode = if d.get_staging_support() {
                d.get_patch_mode()
            } else {
                0
            };
            set_patch(!d.get_patch_visible(), mode);
        });
    }
    {
        let weak = dlg.as_weak();
        let set_patch = set_patch.clone();
        dlg.on_partial_staging(move |mode| {
            let Some(d) = weak.upgrade() else { return };
            let open_here = d.get_patch_visible() && d.get_patch_mode() == mode;
            set_patch(!open_here, mode);
        });
    }
    {
        let weak = dlg.as_weak();
        let git = repo.git();
        let set_patch = set_patch.clone();
        let state = state.clone();
        let request = request.clone();
        dlg.on_staging_toggled(move || {
            let Some(d) = weak.upgrade() else { return };
            let on = d.get_staging_support();
            if d.get_patch_visible() {
                set_patch(false, d.get_patch_mode());
            }
            d.set_patch_mode(if on { 1 } else { 0 });
            let git = git.clone();
            crate::worker::background(
                move || {
                    let _ = git.run(["config", STAGING_KEY, if on { "true" } else { "false" }]);
                },
                |()| {},
            );
            if on {
                show_staging_hint();
            }
            state.borrow_mut().reload_waiting = false;
            request(false, true);
        });
    }
    {
        let state = state.clone();
        let workdir = repo.workdir().to_owned();
        dlg.on_row_activated(move |i| {
            if let Some(item) = state.borrow().items.get(i as usize) {
                spawn_launcher(
                    &koopagit_core::launcher::Invocation::new("diff")
                        .with_paths([workdir.join(&item.entry.path)]),
                );
            }
        });
    }
    {
        // F5, the check boxes, the amend toggle and the reload after each
        // list action: all on the worker.
        let request = request.clone();
        let weak = dlg.as_weak();
        let state = state.clone();
        dlg.on_refresh(move || {
            // A staging batch is running: reload when it ends.
            if weak.upgrade().is_some_and(|d| d.get_staging_busy()) {
                state.borrow_mut().reload_waiting = true;
                return;
            }
            request(false, false);
        });
    }
    {
        let state = state.clone();
        let weak = dlg.as_weak();
        let list_menu = list_menu.clone();
        let head_msg = state.borrow().head_message.clone();
        let head_author = repo
            .git()
            .run(["log", "-1", "--format=%an <%ae>%n%at", "HEAD"])
            .unwrap_or_default();
        let author_default = format!("{name} <{email}>");
        dlg.on_amend_toggled(move || {
            let Some(d) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let mut lines = head_author.lines();
            if d.get_amend() {
                if st.amend_message.is_empty() {
                    st.amend_message = head_msg.clone();
                }
                st.no_amend_message = d.get_message().into();
                d.set_message(st.amend_message.clone().into());
                if let Some(a) = lines.next() {
                    d.set_author(a.into());
                }
                if let Some(t) = lines.next().and_then(|t| t.parse::<i64>().ok()) {
                    d.set_date_text(crate::format::iso_datetime(t, 0).into());
                }
            } else {
                st.amend_message = d.get_message().into();
                d.set_message(st.no_amend_message.clone().into());
                d.set_author(author_default.clone().into());
            }
            drop(st);
            list_menu.set_amend(amend_base(d.get_amend(), d.get_amend_diff_last()));
            d.invoke_refresh();
        });
    }
    {
        // "Show diff to last commit": the list and the diffs switch base.
        let weak = dlg.as_weak();
        let list_menu = list_menu.clone();
        dlg.on_amend_diff_toggled(move || {
            let Some(d) = weak.upgrade() else { return };
            list_menu.set_amend(amend_base(d.get_amend(), d.get_amend_diff_last()));
            d.invoke_refresh();
        });
    }
    {
        let weak = dlg.as_weak();
        let (n, e) = (name.clone(), email.clone());
        let sync = sync.clone();
        dlg.on_sign_off(move || {
            if let Some(d) = weak.upgrade() {
                d.set_message(commit::add_sign_off(d.get_message().as_str(), &n, &e).into());
                sync(false);
            }
        });
    }
    {
        let state = state.clone();
        let weak = dlg.as_weak();
        let list_menu = list_menu.clone();
        dlg.on_cancel(move || {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            if st.pending == Pending::Restore {
                // Escape answers the restore question with Cancel.
                drop(st);
                clear_notice(&d, &state);
                return;
            }
            let changed = message_changed(
                d.get_message().as_str(),
                &st.template,
                d.get_amend(),
                &st.head_message,
            );
            if (changed || !st.items.is_empty()) && st.pending != Pending::Cancel {
                drop(st);
                notice(
                    &d,
                    &state,
                    Pending::Cancel,
                    CANCEL_TEXT,
                    &["Yes", "No"],
                    false,
                );
                return;
            }
            drop(st);
            close_cancelled(&d, &state, &list_menu);
        });
    }
    {
        // The title-bar close button is Cancel (`OnCancel`).
        let weak = dlg.as_weak();
        dlg.window().on_close_requested(move || {
            if let Some(d) = weak.upgrade() {
                d.invoke_cancel();
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    let commit_ctx = CommitInputs {
        workdir: repo.workdir().to_owned(),
        title: ctx.window_title("Commit"),
        has_head,
        name: name.clone(),
        email: email.clone(),
        warn_no_signoff: warn_no_signed_off_by(&project),
        strip_comments: ctx.settings.bool(keys::STRIP_COMMENTED_LINES, false),
        merge_active,
        detached: has_head && repo.current_branch()?.is_none(),
        comment_char: comment_char(&git_config(repo, "core.commentchar")),
        cli_close_on_end: ctx.invocation.close_on_end(),
        auto_close: ctx.settings.dword(keys::AUTO_CLOSE_GIT_PROGRESS, 0),
        checks_conflict_hint: checks_conflict_hint(
            ctx.settings.bool(keys::STRIP_COMMENTED_LINES, false),
            &git_config(repo, "core.cleanup"),
        ),
        is_git_svn: repo.common_dir().join("svn").exists(),
        bugtraq: repo.bugtraq(),
    };
    // Bug-ID field, shown only when `bugtraq.message` is set.
    dlg.set_bug_id_visible(commit_ctx.bugtraq.enabled());
    dlg.set_bug_id_label(commit_ctx.bugtraq.label.as_str().into());
    if let Some(id) = ctx.invocation.get("bugid") {
        dlg.set_bug_id(id.into());
    }
    let commit_ctx = Rc::new(commit_ctx);
    {
        let state = state.clone();
        let weak = dlg.as_weak();
        let ci = commit_ctx.clone();
        dlg.on_commit(move || {
            if let Some(d) = weak.upgrade() {
                {
                    let mut st = state.borrow_mut();
                    st.confirmed.clear();
                    st.ignored_submodules.clear();
                }
                try_commit(&d, &state, &ci);
            }
        });
    }
    {
        let state = state.clone();
        let weak = dlg.as_weak();
        let ci = commit_ctx.clone();
        let list_menu = list_menu.clone();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            let pending = state.borrow().pending;
            clear_notice(&d, &state);
            match (pending, i) {
                (Pending::Cancel, 0) => close_cancelled(&d, &state, &list_menu),
                (Pending::Restore, 0) => {
                    restore_all(&ci.workdir, &list_menu.take_backups());
                    let _ = d.hide();
                }
                (Pending::Restore, 1) => {
                    let _ = d.hide();
                }
                (Pending::Conflicts, 1)
                | (Pending::Template, 0)
                | (Pending::SignOff, 1)
                | (Pending::SameTag, 0)
                | (Pending::NoIssue, 0)
                | (Pending::ConflictHint, 0)
                | (Pending::Detached, 1) => {
                    state.borrow_mut().confirmed.push(pending);
                    try_commit(&d, &state, &ci);
                }
                (Pending::SignOff, 0) => {
                    d.set_message(
                        commit::add_sign_off(d.get_message().as_str(), &ci.name, &ci.email).into(),
                    );
                    state.borrow_mut().confirmed.push(pending);
                    try_commit(&d, &state, &ci);
                }
                (Pending::ConflictHint, 1) => d.invoke_message_focus(),
                (Pending::ShowUnversioned, 0) => {
                    d.set_show_unversioned(true);
                    d.invoke_refresh();
                }
                (Pending::Submodule, 0) => {
                    // A separate Commit dialog for the submodule; this commit waits.
                    let path = state.borrow().asked_submodule.clone();
                    spawn_launcher(
                        &koopagit_core::launcher::Invocation::new("commit")
                            .with_paths([ci.workdir.join(path)]),
                    );
                }
                (Pending::Submodule, 1) => {
                    let mut st = state.borrow_mut();
                    let path = st.asked_submodule.clone();
                    st.ignored_submodules.push(path);
                    drop(st);
                    try_commit(&d, &state, &ci);
                }
                (Pending::Detached, 0) => {
                    d.set_new_branch(true);
                    d.invoke_options_changed();
                }
                (Pending::Conflicts, 0) => {
                    let first = state
                        .borrow()
                        .items
                        .iter()
                        .position(|i| i.entry.action() == Action::Unmerged);
                    if let Some(p) = first {
                        d.set_current_row(p as i32);
                    }
                }
                _ => {}
            }
        });
    }

    Ok(Built {
        dlg,
        state,
        list_menu,
        forced_whole,
    })
}

/// The dialog, ready to show, for tests that drive it without `run`.
#[doc(hidden)]
pub fn open_for_test(workdir: PathBuf) -> DialogResult<CommitDialog> {
    let ctx = Context {
        repo: Repo::discover(&workdir)?,
        settings: koopagit_core::settings::Settings::default(),
        invocation: koopagit_core::launcher::Invocation::new("commit"),
        paths: Vec::new(),
    };
    Ok(build(&ctx, &mut Carry::default())?.dlg)
}

fn show(ctx: &Context, carry: &mut Carry) -> DialogResult<Option<Decision>> {
    let Built {
        dlg,
        state,
        list_menu,
        forced_whole,
    } = build(ctx, carry)?;
    let repo = &ctx.repo;
    let extras = vec![crate::window::Extra::length(
        "PatchDlgWidth",
        {
            let weak = dlg.as_weak();
            move || weak.upgrade().map_or(480.0, |d| d.get_patch_width())
        },
        {
            let weak = dlg.as_weak();
            move |v| {
                if let Some(d) = weak.upgrade() {
                    d.set_patch_width(v);
                }
            }
        },
    )];
    crate::window::run_with(&dlg, crate::window::names::COMMIT, extras)?;

    let decision = state.borrow_mut().decision.take();
    carry.backups = list_menu.take_backups();
    let mut settings = ctx.settings.clone();
    if decision.is_none() {
        // Closed through Cancel: keep the messages the user typed, as they
        // were when the dialog closed (the restore question leaves the editor
        // usable).
        let max = settings.dword(keys::MAX_HISTORY_ITEMS, 25) as usize;
        let key = format!(r"History\commit{}", workdir_key(repo.workdir()));
        let st = state.borrow();
        let messages = cancel_history(
            dlg.get_message().as_str(),
            &st.template,
            dlg.get_amend(),
            &st.head_message,
            &st.no_amend_message,
        );
        for m in &messages {
            settings.push_history(&key, "logmsgs", m, max);
        }
    }
    if !forced_whole {
        settings.set_bool(&whole_project_key(ctx), dlg.get_whole_project());
    }
    settings.set_bool("AddBeforeCommit", dlg.get_show_unversioned());
    settings.set_bool(
        keys::DO_NOT_AUTOSELECT_SUBMODULES,
        dlg.get_no_autoselect_submodules(),
    );
    settings.set("CommitLastAction", dlg.get_commit_action());
    let _ = settings.save();
    Ok(decision)
}

/// Enter diffs every selected row, through the same callback as a
/// double-click. (Space is wired to the batch toggle in `show`.)
fn wire_list_keys(dlg: &CommitDialog, list_menu: &FileListMenu) {
    let weak = dlg.as_weak();
    list_menu.set_on_activate(move |row| {
        if let Some(d) = weak.upgrade() {
            d.invoke_row_activated(row as i32);
        }
    });
}

struct CommitInputs {
    workdir: std::path::PathBuf,
    title: String,
    has_head: bool,
    name: String,
    email: String,
    warn_no_signoff: bool,
    strip_comments: bool,
    merge_active: bool,
    /// HEAD has a commit but is on no branch.
    detached: bool,
    comment_char: char,
    /// `/closeonend` of the invocation.
    cli_close_on_end: Option<CloseOnEnd>,
    /// `AutoCloseGitProgress`.
    auto_close: u32,
    /// The conflict-hint question applies to this repository's settings.
    checks_conflict_hint: bool,
    is_git_svn: bool,
    bugtraq: koopagit_core::bugtraq::BugTraq,
}

/// `IDS_TIPSTAGINGMODE` with "Do not show again" (`HintStagingMode`).
fn show_staging_hint() {
    msgbox::ask_remembered(
        msgbox::Remembered {
            key: "HintStagingMode",
            text: STAGING_HINT_TEXT,
            buttons: &["OK"],
            values: &[1],
            default: 0,
        },
        |_| {},
    );
}

/// A boolean git config value; false when unset.
fn git_config_bool(repo: &Repo, key: &str) -> bool {
    repo.git()
        .run(["config", "--bool", "--get", key])
        .is_ok_and(|v| v.trim() == "true")
}

fn git_config(repo: &Repo, key: &str) -> String {
    repo.git()
        .run(["config", "--get", key])
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

fn notice(
    d: &CommitDialog,
    state: &Rc<RefCell<State>>,
    pending: Pending,
    text: &str,
    buttons: &[&str],
    error: bool,
) {
    state.borrow_mut().pending = pending;
    d.set_notice_text(text.into());
    let labels: Vec<SharedString> = buttons.iter().map(|b| (*b).into()).collect();
    d.set_notice_buttons(ModelRc::new(VecModel::from(labels)));
    d.set_notice_error(error);
}

/// `OnCancel` after the cancel question: `RestoreFiles()` asks about files
/// marked "Restore after commit" (Restore / Keep / Cancel), then the dialog
/// closes.
fn close_cancelled(d: &CommitDialog, state: &Rc<RefCell<State>>, list_menu: &FileListMenu) {
    if list_menu.backups().is_empty() {
        let _ = d.hide();
        return;
    }
    notice(
        d,
        state,
        Pending::Restore,
        RESTORE_TEXT,
        &["Restore old state", "Keep current state", "Cancel"],
        false,
    );
}

fn clear_notice(d: &CommitDialog, state: &Rc<RefCell<State>>) {
    notice(d, state, Pending::None, "", &[], false);
}

/// `CCommitDlg::OnOK`: validation in upstream order, then build the job.
fn try_commit(d: &CommitDialog, state: &Rc<RefCell<State>>, ci: &CommitInputs) {
    // A keyboard shortcut must not commit a half-loaded list.
    if d.get_loading() {
        return;
    }
    let confirmed = state.borrow().confirmed.clone();
    let items = state.borrow().items.clone();
    let message_only = d.get_message_only();

    if !confirmed.contains(&Pending::Conflicts)
        && items.iter().any(|i| i.entry.action() == Action::Unmerged)
    {
        notice(
            d,
            state,
            Pending::Conflicts,
            "One or more files are in a conflicted state.",
            &["OK", "Ignore"],
            true,
        );
        return;
    }
    let new_branch = d
        .get_new_branch()
        .then(|| d.get_new_branch_name().to_string());
    if let Some(b) = &new_branch {
        let git = koopagit_core::git_cli::Git::new(&ci.workdir);
        if b.trim().is_empty()
            || !git
                .output(["check-ref-format", "--branch", b])
                .is_ok_and(|o| o.success())
        {
            notice(
                d,
                state,
                Pending::None,
                "Branch/Tag name must not be empty or is invalid.",
                &[],
                true,
            );
            return;
        }
        if git
            .output([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{b}"),
            ])
            .is_ok_and(|o| o.success())
        {
            notice(
                d,
                state,
                Pending::None,
                "A branch with this name already exists. Delete the existing branch or use a different name.",
                &[],
                true,
            );
            return;
        }
        if !confirmed.contains(&Pending::SameTag)
            && git
                .output(["show-ref", "--verify", "--quiet", &format!("refs/tags/{b}")])
                .is_ok_and(|o| o.success())
        {
            notice(
                d,
                state,
                Pending::SameTag,
                "A tag with the same name as your entered branch name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it.",
                &["Continue", "Abort"],
                false,
            );
            return;
        }
    }
    // Bug-ID field (`bugtraq.message`).
    let bug_id = d.get_bug_id().to_string();
    if !ci.bugtraq.valid_id(&bug_id) {
        notice(
            d,
            state,
            Pending::None,
            "Only numbers (optionally separated by commas)\nare allowed!",
            &[],
            true,
        );
        return;
    }
    let mut message = d.get_message().to_string();
    if ci.strip_comments {
        message = commit::strip_comments(&message);
    }
    if message.trim().is_empty() {
        notice(
            d,
            state,
            Pending::None,
            "You must enter a log message for the commit",
            &[],
            true,
        );
        return;
    }
    if ci.bugtraq.warn_if_no_issue
        && !confirmed.contains(&Pending::NoIssue)
        && !ci.bugtraq.has_issue(&bug_id, &message)
    {
        notice(
            d,
            state,
            Pending::NoIssue,
            "You haven't entered an issue number!\nAre you sure you want to commit without an issue number?",
            &["Yes", "No"],
            false,
        );
        return;
    }
    let template = state.borrow().template.clone();
    if !confirmed.contains(&Pending::Template)
        && !template.trim().is_empty()
        && message.trim() == template.trim()
    {
        notice(
            d,
            state,
            Pending::Template,
            "You did not edit the message template.\nProceed without individual commit message?",
            &["Proceed", "No"],
            false,
        );
        return;
    }
    if ci.warn_no_signoff
        && !confirmed.contains(&Pending::SignOff)
        && !commit::has_sign_off(&message, &ci.name, &ci.email)
    {
        notice(
            d,
            state,
            Pending::SignOff,
            "You haven't entered your Signed-Off-By line!",
            &["Add it", "Commit w/o", "Abort"],
            false,
        );
        return;
    }
    if ci.checks_conflict_hint
        && !confirmed.contains(&Pending::ConflictHint)
        && commit::has_conflict_hints(&message, ci.comment_char)
    {
        notice(
            d,
            state,
            Pending::ConflictHint,
            CONFLICT_HINT_TEXT,
            &["Ignore", "Abort"],
            false,
        );
        return;
    }

    let amend = d.get_amend();
    let rows: Vec<CommitRow> = items
        .iter()
        .map(|i| CommitRow {
            entry: i.entry.clone(),
            checked: i.checked && !message_only,
            is_dir: i.is_dir,
        })
        .collect();
    let staging = d.get_staging_support();
    if !(message_only || rows.iter().any(|r| r.checked) || staging || amend || ci.merge_active) {
        notice(d, state, Pending::None, "Nothing to commit", &[], true);
        return;
    }
    if !message_only {
        let ignored = state.borrow().ignored_submodules.clone();
        let repo = Repo::discover(&ci.workdir).ok();
        let dirty = rows.iter().filter(|r| r.checked && r.is_dir).find(|r| {
            !ignored.contains(&r.entry.path)
                && repo.as_ref().is_some_and(|repo| {
                    repo.submodule_dirty(&r.entry.path, r.entry.action() == Action::Unversioned)
                })
        });
        if let Some(row) = dirty {
            state.borrow_mut().asked_submodule = row.entry.path.clone();
            notice(
                d,
                state,
                Pending::Submodule,
                &SUBMODULE_DIRTY_TEXT.replace("%s", &row.entry.path),
                &["Commit", "Ignore", "Cancel"],
                false,
            );
            return;
        }
    }
    if d.get_set_date()
        && !(amend && d.get_date_reset())
        && !commit::valid_author_date(d.get_date_text().as_str())
    {
        notice(d, state, Pending::None, "Invalid time", &[], true);
        return;
    }
    if ci.detached && !d.get_new_branch() && !confirmed.contains(&Pending::Detached) {
        notice(
            d,
            state,
            Pending::Detached,
            "Current HEAD is detached, you are working on (no branch).\nDo you want to create a branch now?",
            &["Yes", "No", "Cancel"],
            false,
        );
        return;
    }
    // The pre-commit hook runs last, so that no answer above runs it twice.
    let mut message = ci.bugtraq.apply(&message, &bug_id);
    let checked: Vec<String> = rows
        .iter()
        .filter(|r| r.checked)
        .map(|r| r.entry.path.clone())
        .collect();
    match crate::hookrun::pre_commit(&ci.workdir, &checked, &message) {
        Ok(Some(m)) => message = m,
        Ok(None) => {}
        Err(e) => {
            notice(d, state, Pending::None, &e, &[], true);
            return;
        }
    }
    // Staging support commits the index as it is.
    let plan = if staging {
        commit::IndexPlan::default()
    } else {
        commit::plan_index(
            &rows,
            ci.has_head,
            amend_base(amend, d.get_amend_diff_last()),
        )
    };
    let file = match crate::temp_message_file(&message) {
        Ok(f) => f,
        Err(e) => {
            notice(
                d,
                state,
                Pending::None,
                &format!("Could not write message file: {e}"),
                &[],
                true,
            );
            return;
        }
    };
    let opts = CommitOptions {
        amend,
        author: d.get_set_author().then(|| d.get_author().to_string()),
        date: d.get_set_date().then(|| {
            if amend && d.get_date_reset() {
                AuthorDate::Now
            } else {
                AuthorDate::At(d.get_date_text().to_string())
            }
        }),
        message_only,
    };
    let mut commands = Vec::new();
    if let Some(b) = &new_branch {
        commands.push(vec!["branch".to_owned(), "--".to_owned(), b.clone()]);
        commands.push(vec![
            "checkout".to_owned(),
            "--end-of-options".to_owned(),
            b.clone(),
            "--".to_owned(),
        ]);
    }
    commands.extend(plan.before);
    commands.push(commit::commit_args(&opts, &file.to_string_lossy()));
    commands.extend(plan.after);

    let action = CommitAction::from_index(d.get_commit_action());
    let launch =
        |c: &str| koopagit_core::launcher::Invocation::new(c).with_paths([ci.workdir.clone()]);
    let mut post = Vec::new();
    if ci.is_git_svn {
        post.push(PostAction::on_success(
            "SVN DCommit...",
            launch("svndcommit"),
        ));
    }
    post.push(PostAction::on_success("Push...", launch("push")));
    post.push(PostAction::on_success("Pull...", launch("pull")));
    post.push(PostAction::on_success("ReCommit", launch("commit")));
    post.push(PostAction::on_success("Create Tag...", launch("tag")));
    let close_on_end = commit_close_on_end(action, ci.cli_close_on_end, ci.auto_close);
    state.borrow_mut().decision = Some(Decision {
        action,
        job: ProgressJob {
            end: EndRules::default(),
            prepare: None,
            title: ci.title.clone(),
            git: koopagit_core::git_cli::Git::new(&ci.workdir),
            commands,
            post_actions: if action == CommitAction::Commit {
                post
            } else {
                vec![]
            },
            close_on_end,
        },
        message,
        amend,
        message_file: file,
    });
    let _ = d.hide();
}

/// `tgit.logminsize`: the minimum message length, 0 when unset or not a number.
fn log_min_size(project: &koopagit_core::gitconfig::ProjectConfig) -> usize {
    project
        .get("tgit.logminsize")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// `tgit.warnnosignedoffby`: true only for a git true value.
fn warn_no_signed_off_by(project: &koopagit_core::gitconfig::ProjectConfig) -> bool {
    project
        .get("tgit.warnnosignedoffby")
        .and_then(|v| koopagit_core::gitconfig::parse_bool(&v))
        == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tgit_keys_in_the_project_file_are_honoured() {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        let repo = koopagit_core::Repo::discover(dir.path()).unwrap();
        assert_eq!(log_min_size(&repo.project_config()), 0);
        assert!(!warn_no_signed_off_by(&repo.project_config()));
        std::fs::write(
            dir.path().join(".tgitconfig"),
            "[tgit]\n\tlogminsize = 12\n\twarnnosignedoffby = yes\n",
        )
        .unwrap();
        assert_eq!(log_min_size(&repo.project_config()), 12);
        assert!(warn_no_signed_off_by(&repo.project_config()));
        git.run(["config", "tgit.logminsize", "x"]).unwrap();
        assert_eq!(log_min_size(&repo.project_config()), 0, "local wins");
    }

    fn item(path: &str) -> Item {
        Item {
            meta: Default::default(),
            entry: StatusEntry {
                path: path.into(),
                old_path: None,
                staged: None,
                unstaged: Some(Action::Modified),
            },
            checked: false,
            is_dir: false,
            parent_no: 0,
            staging: None,
        }
    }

    #[test]
    fn set_checked_batch_matches_one_row_at_a_time() {
        let base: Vec<Item> = ["a", "b", "c", "d"].iter().map(|p| item(p)).collect();
        let rows = [2, 0, 9, 3];
        let mut batch = base.clone();
        set_checked(&mut batch, &rows, true);
        let mut single = base.clone();
        for r in rows {
            set_checked(&mut single, &[r], true);
        }
        let flags = |v: &[Item]| v.iter().map(|i| i.checked).collect::<Vec<_>>();
        assert_eq!(flags(&batch), flags(&single));
        assert_eq!(flags(&batch), [true, false, true, true]);
        set_checked(&mut batch, &[0, 3], false);
        assert_eq!(flags(&batch), [false, false, true, false]);
    }

    #[test]
    fn amend_load_adds_head_files_once_and_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        let commit = |msg: &str| {
            git.run([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                msg,
            ])
            .unwrap();
        };
        // `diff-tree HEAD` lists the last commit's files against its parent.
        commit("root");
        for f in ["b.txt", "a.txt", "c.txt"] {
            std::fs::write(dir.path().join(f), "one\n").unwrap();
        }
        git.run(["add", "--", "."]).unwrap();
        commit("first");
        // a.txt is also changed in the working tree; z.txt is new and staged.
        std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.path().join("z.txt"), "new\n").unwrap();
        git.run(["add", "--", "z.txt"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let req = LoadRequest {
            amend_base: true,
            has_head: true,
            select_files: true,
            ..LoadRequest::default()
        };
        let loaded = load_items(&repo, &req);
        let paths: Vec<&str> = loaded.items.iter().map(|i| i.entry.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "b.txt", "c.txt", "z.txt"]);
        assert!(loaded.items.iter().all(|i| i.checked));
        assert!(loaded.has_parent);
        assert!(loaded.amend_base);
        // Amending with "Show diff to last commit" lists only the status.
        let plain = load_items(
            &repo,
            &LoadRequest {
                amend_base: false,
                ..req
            },
        );
        let paths: Vec<&str> = plain.items.iter().map(|i| i.entry.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "z.txt"]);
        assert!(!plain.has_unversioned);
    }

    fn entry(path: &str, old: Option<&str>, action: Action) -> Item {
        let (staged, unstaged) = match action {
            Action::Renamed | Action::Added => (Some(action), None),
            Action::Unversioned => (None, Some(action)),
            _ => (None, Some(action)),
        };
        Item {
            entry: StatusEntry {
                path: path.into(),
                old_path: old.map(Into::into),
                staged,
                unstaged,
            },
            checked: false,
            is_dir: false,
            meta: Default::default(),
            parent_no: 0,
            staging: None,
        }
    }

    #[test]
    fn staging_load_marks_rows_from_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
            git.run(["config", k, v]).unwrap();
        }
        let write = |f: &str, t: &str| std::fs::write(dir.path().join(f), t).unwrap();
        for f in ["a.txt", "b.txt", "c.txt", "m.txt"] {
            write(f, "one\n");
        }
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "base"]).unwrap();
        git.run(["checkout", "-qb", "other"]).unwrap();
        write("m.txt", "theirs\n");
        git.run(["commit", "-qam", "theirs"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        write("m.txt", "ours\n");
        git.run(["commit", "-qam", "ours"]).unwrap();
        assert!(!git.output(["merge", "other"]).unwrap().success());
        write("a.txt", "two\n");
        git.run(["add", "--", "a.txt"]).unwrap();
        write("b.txt", "two\n");
        git.run(["add", "--", "b.txt"]).unwrap();
        write("b.txt", "three\n");
        write("c.txt", "two\n");
        write("u.txt", "new\n");
        let repo = Repo::discover(dir.path()).unwrap();
        let req = LoadRequest {
            has_head: true,
            show_unversioned: true,
            select_files: true,
            staging: true,
            ..LoadRequest::default()
        };
        let loaded = load_items(&repo, &req);
        let rows: Vec<(&str, Option<Staging>, bool)> = loaded
            .items
            .iter()
            .map(|i| (i.entry.path.as_str(), i.staging, i.checked))
            .collect();
        assert_eq!(
            rows,
            [
                ("a.txt", Some(Staging::Staged), true),
                ("b.txt", Some(Staging::Partial), true),
                ("c.txt", Some(Staging::NotStaged), false),
                ("m.txt", Some(Staging::NotStaged), false),
                ("u.txt", Some(Staging::NotStaged), false),
            ]
        );
        assert!(!loaded.keep_marks);
        // Without staging support the pre-check rules apply, as today.
        let plain = load_items(
            &repo,
            &LoadRequest {
                staging: false,
                ..req
            },
        );
        assert!(plain.items.iter().all(|i| i.staging.is_none()));
        assert!(
            plain
                .items
                .iter()
                .find(|i| i.entry.path == "c.txt")
                .unwrap()
                .checked
        );
        assert!(plain.keep_marks);
    }

    #[test]
    fn link_targets_skip_rows_already_in_that_state() {
        let mut items = vec![
            entry("s", None, Action::Modified),
            entry("p", None, Action::Modified),
            entry("n", None, Action::Modified),
            entry("u", None, Action::Unversioned),
        ];
        for (i, st) in [
            Staging::Staged,
            Staging::Partial,
            Staging::NotStaged,
            Staging::NotStaged,
        ]
        .into_iter()
        .enumerate()
        {
            items[i].staging = Some(st);
        }
        assert_eq!(
            link_targets(&items, CheckLink::All, false),
            (vec![1, 2, 3], true)
        );
        assert_eq!(
            link_targets(&items, CheckLink::All, true),
            (vec![0, 1], false)
        );
        assert_eq!(
            link_targets(&items, CheckLink::None, false),
            (vec![0, 1], false)
        );
        assert_eq!(
            link_targets(&items, CheckLink::Versioned, false),
            (vec![1, 2], true)
        );
    }

    #[test]
    fn staging_patch_req_takes_the_first_selected_row() {
        let items = vec![
            entry("a.rs", None, Action::Modified),
            entry("new.rs", Some("old.rs"), Action::Renamed),
            entry("u.txt", None, Action::Unversioned),
        ];
        let req = staging_patch_req(&items, &[1, 0], Direction::Stage, "HEAD").unwrap();
        assert_eq!(req.paths, ["a.rs"]);
        assert_eq!(
            req.args,
            staging::staging_diff_args(Direction::Stage, "HEAD")
        );
        let req = staging_patch_req(&items, &[1], Direction::Unstage, "HEAD~1").unwrap();
        assert_eq!(req.paths, ["new.rs", "old.rs"]);
        assert!(
            req.args
                .ends_with(&["--cached".to_owned(), "HEAD~1".to_owned()])
        );
        assert!(staging_patch_req(&items, &[2], Direction::Stage, "HEAD").is_none());
        assert!(staging_patch_req(&items, &[], Direction::Stage, "HEAD").is_none());
        // The staging cut note, and the enable rule of the row.
        let req = staging_patch_req(&items, &[0], Direction::Stage, "HEAD").unwrap();
        assert_eq!(req.cut_note, crate::patchpane::STAGING_CUT_NOTE);
        assert!(req.stageable);
        let req = staging_patch_req(&items, &[1], Direction::Unstage, "HEAD").unwrap();
        assert!(!req.stageable);
    }

    #[test]
    fn a_click_on_a_selected_row_acts_on_the_selection() {
        assert_eq!(click_targets(2, &[4, 2, 0]), [0, 2, 4]);
        assert_eq!(click_targets(3, &[4, 2, 0]), [3]);
        assert_eq!(click_targets(1, &[]), [1]);
    }

    #[test]
    fn staging_commands_apply_to_changed_files_only() {
        use Direction::{Stage, Unstage};
        let rule = |action: Action, old: Option<&str>| {
            let item = entry("f", old, action);
            (
                staging_allowed(&item, Stage),
                staging_allowed(&item, Unstage),
            )
        };
        assert_eq!(rule(Action::Modified, None), (true, true));
        // A rename's working tree changes can be staged; its staged patch
        // holds the rename and is not unstaged in parts.
        assert_eq!(rule(Action::Renamed, Some("e")), (true, false));
        assert_eq!(rule(Action::Copied, Some("e")), (true, false));
        for action in [
            Action::Added,
            Action::Deleted,
            Action::Missing,
            Action::Unmerged,
            Action::Unversioned,
            Action::Ignored,
        ] {
            assert_eq!(rule(action, None), (false, false), "{action:?}");
        }
        // A submodule.
        let mut sub = entry("sub", None, Action::Modified);
        sub.is_dir = true;
        assert!(!staging_allowed(&sub, Stage));
        assert!(!staging_allowed(&sub, Unstage));
    }

    #[test]
    fn commit_patch_paths_follow_selection_then_checks() {
        let mut items = vec![
            entry("a.rs", None, Action::Modified),
            entry("new.rs", Some("old.rs"), Action::Renamed),
            entry("u.txt", None, Action::Unversioned),
            entry("d.rs", None, Action::Modified),
        ];
        items[0].checked = true;
        items[2].checked = true;
        // Selected rows win over checked rows.
        assert_eq!(commit_patch_paths(&items, &[3]), ["d.rs"]);
        // Checked rows when none is selected; unversioned rows are left out.
        assert_eq!(commit_patch_paths(&items, &[]), ["a.rs"]);
        // A rename adds its old path.
        assert_eq!(commit_patch_paths(&items, &[1, 2, 9]), ["new.rs", "old.rs"]);
        // Nothing left: no patch.
        assert!(commit_patch_paths(&items, &[2]).is_empty());
        assert_eq!(
            commit_patch_args("HEAD~1").join(" "),
            "diff --no-color -M HEAD~1"
        );
    }

    #[test]
    fn diff_base_picks_the_parent_head_or_the_empty_tree() {
        assert_eq!(diff_base(true, true), "HEAD~1");
        assert_eq!(diff_base(true, false), "HEAD");
        assert_eq!(diff_base(false, false), EMPTY_TREE);
        assert!(amend_allows_empty(true, true));
        assert!(!amend_allows_empty(true, false));
        assert!(!amend_allows_empty(false, true));
        assert!(amend_base(true, false));
        assert!(!amend_base(true, true));
        assert!(!amend_base(false, false));
    }

    #[test]
    fn a_root_commit_has_no_parent() {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "a.txt"]).unwrap();
        git.run([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            "root",
        ])
        .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let req = LoadRequest {
            has_head: true,
            ..LoadRequest::default()
        };
        assert!(!load_items(&repo, &req).has_parent);
        let none = load_items(
            &repo,
            &LoadRequest {
                has_head: false,
                ..req
            },
        );
        assert!(!none.has_parent);
    }

    #[test]
    fn submodule_rows_are_not_prechecked_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let commit = |g: &koopagit_core::git_cli::Git| {
            g.run([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "m",
            ])
            .unwrap();
        };
        let sub = koopagit_core::git_cli::Git::new(other.path());
        sub.run(["init", "-q"]).unwrap();
        std::fs::write(other.path().join("f.txt"), "one\n").unwrap();
        sub.run(["add", "f.txt"]).unwrap();
        commit(&sub);
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "a.txt"]).unwrap();
        commit(&git);
        git.run([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &other.path().to_string_lossy(),
            "sub",
        ])
        .unwrap();
        commit(&git);
        // The submodule moves to a new commit; a.txt changes too.
        std::fs::write(dir.path().join("sub").join("f.txt"), "two\n").unwrap();
        let inner = koopagit_core::git_cli::Git::new(dir.path().join("sub"));
        inner.run(["add", "f.txt"]).unwrap();
        commit(&inner);
        std::fs::write(dir.path().join("a.txt"), "b\n").unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let req = LoadRequest {
            has_head: true,
            select_files: true,
            ..LoadRequest::default()
        };
        let checks = |req: &LoadRequest| -> Vec<(String, bool, bool)> {
            load_items(&repo, req)
                .items
                .iter()
                .map(|i| (i.entry.path.clone(), i.is_dir, i.checked))
                .collect()
        };
        assert_eq!(
            checks(&req),
            [("a.txt".into(), false, true), ("sub".into(), true, true)]
        );
        assert_eq!(
            checks(&LoadRequest {
                skip_submodules: true,
                ..req
            }),
            [("a.txt".into(), false, true), ("sub".into(), true, false)]
        );
    }

    #[test]
    fn reload_keeps_current_check_marks() {
        let mut fresh: Vec<Item> = ["a", "b", "c"].iter().map(|p| item(p)).collect();
        let mut now: Vec<Item> = ["a", "b"].iter().map(|p| item(p)).collect();
        now[1].checked = true;
        fresh[0].checked = true;
        keep_checks(&mut fresh, &now);
        let flags: Vec<bool> = fresh.iter().map(|i| i.checked).collect();
        assert_eq!(flags, [false, true, false]);
    }

    #[test]
    fn caret_position_counts_from_one_in_characters() {
        assert_eq!(caret_line_col("", 0), (1, 1));
        assert_eq!(caret_line_col("abc", 0), (1, 1));
        assert_eq!(caret_line_col("abc", 2), (1, 3));
        assert_eq!(caret_line_col("ab\ncd", 3), (2, 1));
        assert_eq!(caret_line_col("ab\ncd", 5), (2, 3));
        assert_eq!(caret_line_col("ab\n", 3), (2, 1));
        // "é" is two bytes but one character.
        assert_eq!(caret_line_col("éa", 2), (1, 2));
        assert_eq!(caret_line_col("a\néb", 4), (2, 2));
        // Inside a character: back to its start. Past the end: the end.
        assert_eq!(caret_line_col("éa", 1), (1, 1));
        assert_eq!(caret_line_col("ab\ncd", 99), (2, 3));
    }

    #[test]
    fn width_marker_is_a_positive_number() {
        assert_eq!(width_marker_text("5"), "00000");
        assert_eq!(width_marker_text(" 3 "), "000");
        for none in ["", "0", "-4", "abc", "7x", "1.5"] {
            assert_eq!(width_marker_text(none), "", "{none}");
        }
        assert_eq!(width_marker_text("99999").len(), 1000);
    }

    #[test]
    fn close_on_end_per_action() {
        use CommitAction::*;
        assert_eq!(commit_close_on_end(Commit, None, 0), CloseOnEnd::Manual);
        assert_eq!(
            commit_close_on_end(Commit, None, 1),
            CloseOnEnd::IfNoOptions
        );
        assert_eq!(commit_close_on_end(Commit, None, 2), CloseOnEnd::IfNoErrors);
        assert_eq!(commit_close_on_end(Commit, None, 3), CloseOnEnd::Manual);
        // /closeonend wins over the setting.
        assert_eq!(
            commit_close_on_end(Commit, Some(CloseOnEnd::IfNoOptions), 2),
            CloseOnEnd::IfNoOptions
        );
        assert_eq!(
            commit_close_on_end(Commit, Some(CloseOnEnd::Manual), 2),
            CloseOnEnd::Manual
        );
        for a in [ReCommit, CommitPush] {
            for cli in [None, Some(CloseOnEnd::Manual)] {
                assert_eq!(commit_close_on_end(a, cli, 0), CloseOnEnd::IfNoErrors);
            }
        }
    }

    #[test]
    fn cancel_history_keeps_what_the_user_wrote() {
        // Unchanged: nothing to keep.
        assert!(cancel_history("tmpl\n", "tmpl", false, "head", "").is_empty());
        assert!(cancel_history("  ", "tmpl", false, "head", "").is_empty());
        // Changed.
        assert_eq!(
            cancel_history("my text\n", "tmpl", false, "head", ""),
            ["my text"]
        );
        // Amending: HEAD's own message is not a change; the saved non-amend one is kept.
        assert_eq!(
            cancel_history("head", "tmpl", true, "head", "draft"),
            ["draft"]
        );
        assert_eq!(
            cancel_history("edited head", "tmpl", true, "head", "draft"),
            ["draft", "edited head"]
        );
        // A saved message equal to the template, or empty, is not kept.
        assert!(cancel_history("head", "tmpl", true, "head", "tmpl").is_empty());
        assert!(cancel_history("head", "tmpl", true, "head", " ").is_empty());
        // Not amending: the saved message is stale and ignored.
        assert!(cancel_history("tmpl", "tmpl", false, "head", "draft").is_empty());
    }

    #[test]
    fn comment_char_and_conflict_hint_gate() {
        assert_eq!(comment_char(""), '#');
        assert_eq!(comment_char("auto"), '#');
        assert_eq!(comment_char(";"), ';');
        assert_eq!(comment_char("; x"), ';');
        assert!(checks_conflict_hint(false, ""));
        assert!(checks_conflict_hint(false, "strip"));
        assert!(!checks_conflict_hint(true, ""));
        for c in ["verbatim", "whitespace", "scissors"] {
            assert!(!checks_conflict_hint(false, c), "{c}");
        }
    }

    #[test]
    fn unversioned_notice_keeps_an_open_question() {
        let ok = |pending| wants_unversioned_notice(&(true, true), true, false, false, pending);
        assert!(ok(Pending::None));
        assert!(!ok(Pending::Cancel));
        assert!(!ok(Pending::Restore));
        assert!(!wants_unversioned_notice(
            &(false, true),
            true,
            false,
            false,
            Pending::None
        ));
        assert!(!wants_unversioned_notice(
            &(true, true),
            true,
            false,
            true,
            Pending::None
        ));
    }
}
