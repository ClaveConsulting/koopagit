//! `/command:rebase [/upstream:<ref>] [/force] [/afterfetch] [/autostart]
//! [/preservemerges]` and the cherry-pick mode
//! `/command:rebase /cherrypick /revs:<sha>,<sha>,...` (oldest first) —
//! `CRebaseDlg`.
//!
//! The replay itself is [`koopagit_core::rebase::Sequencer`] (TortoiseGit's
//! cherry-pick engine). The list shows the newest commit at the top; the bottom
//! row is the oldest commit, which "Squash (with commit below)" can't target.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use koopagit_core::Repo;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::log::{LogEntry, Signature};
use koopagit_core::rebase::{
    self as engine, Plan, Progress, RebaseAction, Sequencer, Step, StepState, Stop,
};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::log_menu::{self, LogAction, LogMask};
use crate::logactions::LogActions;
use crate::menus::rebase::cycle_action;
use crate::refs::{check_user_data, string_model};
use crate::rowsel::ListSel;
use crate::worker::{Emit, LatestWorker};
use crate::{Context, DialogResult, RebaseDialog, RebaseRow, spawn_launcher};

const ADD_CHERRY_PICKED_FROM: &str = r"TortoiseProc\CherrypickAddCherryPickedFrom";

fn action_code(a: RebaseAction) -> i32 {
    match a {
        RebaseAction::Pick => 0,
        RebaseAction::Squash => 1,
        RebaseAction::Edit => 2,
        RebaseAction::Skip => 3,
    }
}

fn action_from(i: i32) -> RebaseAction {
    match i {
        1 => RebaseAction::Squash,
        2 => RebaseAction::Edit,
        3 => RebaseAction::Skip,
        _ => RebaseAction::Pick,
    }
}

/// Whether `row` (display order) may be squashed: not the bottom row, and
/// outside cherry-pick mode only commits with exactly one parent.
fn can_squash(steps: &[Step], row: usize, cherry_pick: bool) -> bool {
    row + 1 < steps.len() && (cherry_pick || steps[row].parents.len() == 1)
}

/// Sets `action` on the given rows, skipping started rows and rows that can't
/// be squashed (`SetSelectedRebaseAction`).
pub fn set_rows(steps: &mut [Step], rows: &[usize], action: RebaseAction, cherry_pick: bool) {
    for &r in rows {
        if r >= steps.len() || steps[r].state != StepState::Pending {
            continue;
        }
        if action == RebaseAction::Squash && !can_squash(steps, r, cherry_pick) {
            continue;
        }
        steps[r].action = action;
    }
}

/// The split button: 0 Pick ALL, 1 Squash ALL, 2 Edit ALL, 3 Skip unselected,
/// 4 Squash unselected, 5 Edit unselected.
pub fn set_all(steps: &mut [Step], code: i32, selected: &[usize], cherry_pick: bool) {
    let (action, only_unselected) = match code {
        0 => (RebaseAction::Pick, false),
        1 => (RebaseAction::Squash, false),
        2 => (RebaseAction::Edit, false),
        3 => (RebaseAction::Skip, true),
        4 => (RebaseAction::Squash, true),
        _ => (RebaseAction::Edit, true),
    };
    let rows: Vec<usize> = (0..steps.len())
        .filter(|r| !only_unselected || !selected.contains(r))
        .collect();
    set_rows(steps, &rows, action, cherry_pick);
}

/// The plan step (oldest first) of display row `row` (newest first) in a list of `n`.
pub fn plan_index(row: usize, n: usize) -> usize {
    n - 1 - row
}

/// Copies the actions of the pending display rows into the held sequencer's
/// plan, so the next Continue or Skip replays them with the new actions.
fn apply_to_plan(display: &[Step], plan: &mut [Step]) {
    let n = display.len();
    if plan.len() != n {
        return;
    }
    for (row, step) in display.iter().enumerate() {
        let p = &mut plan[plan_index(row, n)];
        if p.id == step.id && p.state == StepState::Pending {
            p.action = step.action;
        }
    }
}

/// A log entry made from a step, for a commit the dialog could not read.
fn step_entry(s: &Step) -> LogEntry {
    let sig = Signature {
        name: s.author.clone(),
        email: String::new(),
        time: 0,
        offset: 0,
    };
    LogEntry {
        id: s.id.clone(),
        parents: s.parents.clone(),
        author: sig.clone(),
        committer: sig,
        subject: s.subject.clone(),
        message: s.subject.clone(),
        refs: Vec::new(),
    }
}

/// The log entries of `steps`, keyed by id (one read for the whole list).
fn read_entries(repo: &Repo, steps: &[Step]) -> HashMap<String, LogEntry> {
    let ids: Vec<String> = steps.iter().map(|s| s.id.clone()).collect();
    repo.log_entries(&ids)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.id.clone(), e))
        .collect()
}

/// The text "Search log messages..." matches in a Rebase row.
fn find_text(s: &Step) -> String {
    format!("{} {} {}", s.id, s.subject, s.author)
}

/// Moves the selected rows by one (or to the top/bottom with `to_end`),
/// keeping them as a block. Returns the new positions of the moved rows.
pub fn move_rows(
    steps: &mut Vec<Step>,
    selected: &[usize],
    delta: i32,
    to_end: bool,
) -> Vec<usize> {
    let mut sel: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|&r| r < steps.len())
        .collect();
    sel.sort_unstable();
    if sel.is_empty() {
        return sel;
    }
    let picked: Vec<Step> = sel.iter().map(|&r| steps[r].clone()).collect();
    let mut rest: Vec<Step> = steps
        .iter()
        .enumerate()
        .filter(|(i, _)| !sel.contains(i))
        .map(|(_, s)| s.clone())
        .collect();
    let first = sel[0];
    let insert_at = if to_end {
        if delta < 0 { 0 } else { rest.len() }
    } else if delta < 0 {
        first.saturating_sub(1)
    } else {
        (first + 1).min(rest.len())
    };
    let n = picked.len();
    rest.splice(insert_at..insert_at, picked);
    *steps = rest;
    (insert_at..insert_at + n).collect()
}

/// `CheckRebaseCondition` for the chosen branch/upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Condition {
    FastForward,
    UpToDate,
    Normal,
}

fn condition(repo: &Repo, branch: &str, upstream: &str, force: bool) -> Condition {
    // A git failure counts as "not an ancestor", so the dialog offers a normal rebase.
    // The merge base equals the upstream (this includes identical refs).
    if !force && repo.is_ancestor(upstream, branch).unwrap_or(false) {
        return Condition::UpToDate;
    }
    if repo.is_ancestor(branch, upstream).unwrap_or(false) {
        return Condition::FastForward;
    }
    Condition::Normal
}

/// What the commit list and its condition depend on (not the Onto text).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ListKey {
    branch: String,
    upstream: String,
    preserve_merges: bool,
    force: bool,
}

/// The commit list computed for a [`ListKey`].
#[derive(Debug, Clone)]
struct Listed {
    key: ListKey,
    /// Display order: newest first.
    steps: Vec<Step>,
    /// The steps' log entries, for the menu.
    entries: HashMap<String, LogEntry>,
    condition: Condition,
}

/// Computes the list for `key` (`git log` and two ancestor checks).
fn list_for(repo: Option<&Repo>, key: ListKey) -> Listed {
    let Some(repo) = repo else {
        return Listed {
            key,
            steps: Vec::new(),
            entries: HashMap::new(),
            condition: Condition::Normal,
        };
    };
    let mut steps = engine::rebase_steps(repo, &key.upstream, &key.branch, key.preserve_merges)
        .unwrap_or_default();
    steps.reverse();
    let condition = condition(repo, &key.branch, &key.upstream, key.force);
    let entries = read_entries(repo, &steps);
    Listed {
        key,
        steps,
        entries,
        condition,
    }
}

/// The status line and whether Start is enabled, from the last list and the Onto field.
fn choose_status(listed: &Listed, onto: bool) -> (String, bool) {
    let ListKey {
        branch, upstream, ..
    } = &listed.key;
    let n = listed.steps.len();
    match listed.condition {
        Condition::FastForward if !onto => (
            format!("Fast-forward: \"{branch}\" will be moved to \"{upstream}\"."),
            true,
        ),
        Condition::UpToDate if !onto => ("Current branch is up to date.".to_owned(), false),
        _ => (
            format!("{n} commit(s) will be rebased onto \"{upstream}\"."),
            n > 0,
        ),
    }
}

/// `listed` when it belongs to `now`; `None` for a list computed for an older choice.
fn current_list(now: &ListKey, listed: Listed) -> Option<Listed> {
    (listed.key == *now).then_some(listed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Choose,
    /// A worker thread owns the sequencer (or runs the Start job).
    Running,
    Stopped,
    Finished,
    /// The sequence was aborted, or the start was cancelled: only closing is left.
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stashed {
    No,
    /// `rebase.autostash`: pop silently at the end.
    Auto,
    /// The user agreed to stash: ask before popping.
    Asked,
}

/// What `start` does about local changes before the hook and the rebase.
enum StashGate {
    /// Go on, holding this stash state.
    Go(Stashed),
    /// Ask the user whether to stash.
    Ask,
    /// `rebase.autostash` is set and `git stash` failed: do not start.
    Failed(String),
}

/// What closing the dialog does about a held stash (`CheckRestoreStash`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseStash {
    Close,
    PopThenClose,
    AskThenClose,
}

/// Shown with every notice that stops the start while a stash is held.
const STASH_HELD: &str =
    "Your local changes are stashed. They are restored when you close this dialog.";

fn close_stash(stashed: Stashed) -> CloseStash {
    match stashed {
        Stashed::Auto => CloseStash::PopThenClose,
        Stashed::Asked => CloseStash::AskThenClose,
        Stashed::No => CloseStash::Close,
    }
}

/// Runs `git <args>` in `workdir`; Err holds git's output, or the error that kept git from starting.
fn git_text(workdir: &Path, args: &[&str]) -> Result<(), String> {
    match Git::new(workdir).output(args.iter().copied()) {
        Err(e) => Err(e.to_string()),
        Ok(o) if o.success() => Ok(()),
        Ok(o) => {
            let text = format!("{}\n{}", o.stdout.trim(), o.stderr.trim());
            let text = text.trim();
            Err(if text.is_empty() {
                format!("git {} failed", args.join(" "))
            } else {
                text.to_owned()
            })
        }
    }
}

/// `git stash` in `workdir`; Err holds git's output, or the error that kept git from starting.
fn stash(workdir: &Path) -> Result<(), String> {
    git_text(workdir, &["stash"])
}

/// `git stash pop` in `workdir`; Err holds git's output, or the error that kept git from starting.
fn stash_pop(workdir: &Path) -> Result<(), String> {
    git_text(workdir, &["stash", "pop"])
}

/// `CheckRebaseCondition`: a dirty working tree is stashed first, without
/// asking when `rebase.autostash` is set (rebase mode only).
fn stash_gate(repo: &Repo, cherry_pick: bool, stashed: Stashed) -> StashGate {
    if stashed != Stashed::No {
        return StashGate::Go(stashed);
    }
    let git = repo.git();
    let dirty = git
        .run(["status", "--porcelain", "--untracked-files=no"])
        .map(|o| !o.trim().is_empty())
        .unwrap_or(false);
    if !dirty {
        return StashGate::Go(Stashed::No);
    }
    let autostash = !cherry_pick
        && git
            .run(["config", "--bool", "--get", "rebase.autostash"])
            .is_ok_and(|v| v.trim() == "true");
    if !autostash {
        return StashGate::Ask;
    }
    match stash(repo.workdir()) {
        Ok(()) => StashGate::Go(Stashed::Auto),
        Err(text) => StashGate::Failed(text),
    }
}

/// A command the worker thread runs on the sequencer.
enum Job {
    Run,
    /// Continue, with the Edit step's message when the message box is editable.
    Continue(Option<String>),
    Skip,
    Abort,
}

/// How a [`Job`] ended.
#[derive(Debug)]
enum Driven {
    /// Every step was replayed and `finish` moved the branch.
    Finished,
    /// Every step was replayed; `finish` failed with this text.
    FinishFailed(String),
    Stopped(Stop),
    /// The run failed with this text.
    Failed(String),
    /// The sequence was aborted: an Abort job, or the abort flag.
    Aborted,
    /// Aborting failed; `head` is HEAD's short hash.
    AbortFailed {
        error: String,
        head: String,
    },
}

/// Runs `job` on `seq`; `report` is called before every step. Runs `finish` after a
/// finished run, and `abort` when `abort` is set when the run returns.
fn drive(
    workdir: &Path,
    seq: &mut Sequencer,
    job: Job,
    abort: &AtomicBool,
    report: &mut dyn FnMut(&Sequencer),
) -> Driven {
    let repo = match Repo::discover(workdir) {
        Ok(repo) => repo,
        Err(e) if matches!(job, Job::Abort) => {
            return Driven::AbortFailed {
                error: e.to_string(),
                head: String::new(),
            };
        }
        Err(e) => return Driven::Failed(e.to_string()),
    };
    let mut between = |s: &Sequencer| {
        report(s);
        !abort.load(Ordering::SeqCst)
    };
    let run = match job {
        Job::Abort => return abort_sequence(&repo, seq),
        Job::Run => seq.run(&repo, &mut between),
        Job::Continue(message) => seq.continue_with(&repo, message.as_deref(), &mut between),
        Job::Skip => seq.skip_current(&repo, &mut between),
    };
    if abort.load(Ordering::SeqCst) {
        return abort_sequence(&repo, seq);
    }
    match run {
        Err(e) => Driven::Failed(e.to_string()),
        Ok(Progress::Finished) => match seq.finish(&repo) {
            Ok(_) => Driven::Finished,
            Err(e) => Driven::FinishFailed(e.to_string()),
        },
        Ok(Progress::Stopped(stop)) => Driven::Stopped(stop),
        // `between` only stops when the flag is set; abort as asked.
        Ok(Progress::Interrupted) => abort_sequence(&repo, seq),
    }
}

/// Whether a job's result must be followed by an Abort job: the user said Yes
/// after the worker last looked at the flag, and the sequence is still open.
fn abort_late(driven: &Driven, asked: bool) -> bool {
    asked
        && matches!(
            driven,
            Driven::Stopped(_) | Driven::Failed(_) | Driven::FinishFailed(_)
        )
}

/// The invocation of the dialog "Restart Rebase" opens: TortoiseGit empties
/// `/upstream:` after the first pass; `/force` stays as given.
fn restart_invocation(inv: &Invocation) -> Invocation {
    inv.clone().without("upstream")
}

/// IDS_CHERRYPICKFAILEDSKIP.
const FAILED_SKIP: &str = "Cherry-pick failed (please see log in the cherry pick/rebase dialog for details)! Skip this commit?";
/// IDS_CHERRYPICK_EMPTY.
const EMPTY_PICK: &str = "The current commit will be empty (e.g., due to conflict resolution). Skip the commit or keep the message only commit?";
const SAME_FOR_THE_REST: &str = "Do the same for the rest";
const CHOOSE_PARENT_STATUS: &str = "Choose a parent with Continue, or Skip or Abort.";

/// What the dialog does after a step failed without conflicts (`DoRebase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailedReply {
    /// "Cherry-pick failed ...! Skip this commit?": Skip / Retry / Cancel + check box.
    AskSkip,
    /// "The current commit will be empty ...": Commit / Skip / Cancel.
    AskEmpty,
    /// "Do the same for the rest" was chosen with Skip earlier: skip without asking.
    AutoSkip,
    /// A failed Squash or Edit step: the status line and buttons.
    Show,
}

fn failed_reply(output: &str, action: RebaseAction, auto_skip: bool) -> FailedReply {
    if output.contains("commit --allow-empty") {
        FailedReply::AskEmpty
    } else if action == RebaseAction::Pick {
        if auto_skip {
            FailedReply::AutoSkip
        } else {
            FailedReply::AskSkip
        }
    } else {
        FailedReply::Show
    }
}

/// Adds "Skipped <short hash> (do the same for the rest)." to the sequencer's
/// log, which the output tab is rebuilt from on every update. Returns the line.
fn note_auto_skip(seq: &mut Sequencer, id: &str) -> String {
    let line = format!(
        "Skipped {} (do the same for the rest).",
        &id[..id.len().min(8)]
    );
    seq.log.push(line.clone());
    line
}

/// IDS_CHERRYPICK_MERGECOMMIT for the merge commit `id`.
fn parent_question(id: &str, subject: &str) -> String {
    format!("\"{id}\" - \"{subject}\"\nis a merge commit.\nWhich parent do you want to pick?")
}

/// A parent button's title: the subject cut to 20 characters, then the short hash.
fn parent_title(subject: Option<&str>, id: &str) -> String {
    let short = &id[..id.len().min(8)];
    match subject {
        Some(subject) if subject.chars().count() > 20 => {
            let cut: String = subject.chars().take(20).collect();
            format!("{cut}... ({short})")
        }
        Some(subject) => format!("{subject} ({short})"),
        None => format!("({short})"),
    }
}

fn abort_sequence(repo: &Repo, seq: &mut Sequencer) -> Driven {
    match seq.abort(repo) {
        Ok(()) => Driven::Aborted,
        Err(e) => Driven::AbortFailed {
            error: e.to_string(),
            head: repo
                .git()
                .run(["rev-parse", "--short", "HEAD"])
                .map(|h| h.trim().to_owned())
                .unwrap_or_default(),
        },
    }
}

/// What the Start job needs, read on the UI thread before it starts.
struct StartInput {
    workdir: PathBuf,
    cherry_pick: bool,
    stashed: Stashed,
    /// The user clicked "Stash" in the notice: `git stash` first.
    stash_first: bool,
    hook_overridden: bool,
    /// Rebase mode: (branch, upstream).
    refs: Option<(String, String)>,
    /// "Onto" is checked and holds a commit.
    onto: bool,
    force: bool,
    plan: Plan,
}

/// How the Start job ended.
enum Started {
    AskStash,
    /// `git stash` failed (autostash, or "Stash" in the notice).
    StashFailed(String),
    /// The pre-rebase hook failed: the notice text.
    HookFailed(String),
    FastForwarded,
    FastForwardFailed(String),
    StartFailed(String),
    /// The abort flag was set before the branch was touched.
    Cancelled,
    Sequence(Box<Sequencer>, Driven),
}

struct StartDone {
    stashed: Stashed,
    started: Started,
}

/// The Start button's work (`CheckRebaseCondition`, then the fast-forward or
/// the replay): the stash gate, the pre-rebase hook, then the fast-forward or
/// `Sequencer::start` and [`drive`]. The abort flag is checked after the stash
/// gate, after the hook and before the branch is touched.
fn start_job(
    input: StartInput,
    abort: &AtomicBool,
    report: &mut dyn FnMut(&Sequencer),
) -> StartDone {
    let mut stashed = input.stashed;
    let cancelled = || abort.load(Ordering::SeqCst);
    let started = 'job: {
        let repo = match Repo::discover(&input.workdir) {
            Ok(repo) => repo,
            Err(e) => break 'job Started::StartFailed(e.to_string()),
        };
        if input.stash_first {
            match stash(&input.workdir) {
                Ok(()) => stashed = Stashed::Asked,
                Err(text) => break 'job Started::StashFailed(text),
            }
        } else {
            match stash_gate(&repo, input.cherry_pick, stashed) {
                StashGate::Go(s) => stashed = s,
                StashGate::Ask => break 'job Started::AskStash,
                StashGate::Failed(text) => break 'job Started::StashFailed(text),
            }
        }
        if cancelled() {
            break 'job Started::Cancelled;
        }
        if let Some((branch, upstream)) = &input.refs {
            if !input.hook_overridden
                && let Err(e) = crate::hookrun::pre_rebase(repo.workdir(), upstream, branch)
            {
                break 'job Started::HookFailed(format!("Hook script failed\n{e}"));
            }
            if cancelled() {
                break 'job Started::Cancelled;
            }
            if !input.onto
                && condition(&repo, branch, upstream, input.force) == Condition::FastForward
            {
                if cancelled() {
                    break 'job Started::Cancelled;
                }
                // Fast-forward: move the branch to the upstream.
                let git = repo.git();
                let r = git
                    .run([
                        "checkout",
                        "--no-track",
                        "-f",
                        "-B",
                        branch,
                        "--end-of-options",
                        upstream,
                        "--",
                    ])
                    .and_then(|_| git.run(["reset", "--hard", "--end-of-options", upstream, "--"]));
                break 'job match r {
                    Ok(_) => Started::FastForwarded,
                    Err(e) => Started::FastForwardFailed(e.to_string()),
                };
            }
        }
        if cancelled() {
            break 'job Started::Cancelled;
        }
        match Sequencer::start(&repo, input.plan) {
            Ok(mut seq) => {
                let driven = drive(&input.workdir, &mut seq, Job::Run, abort, report);
                Started::Sequence(Box::new(seq), driven)
            }
            Err(e) => Started::StartFailed(e.to_string()),
        }
    };
    // A question that comes after the user asked to abort closes instead.
    // Errors are still shown.
    let started = match started {
        Started::AskStash | Started::HookFailed(_) if cancelled() => Started::Cancelled,
        other => other,
    };
    StartDone { stashed, started }
}

/// What Abort, Escape and the title-bar close button do (`OnCancel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseStep {
    /// Choose, Finished or Aborted stage: restore the stash (`close_stash`), then hide.
    Close,
    /// Stopped stage: ask "Are you sure you want to abort the rebase process?" (Yes / No).
    ConfirmAbort,
    /// Running stage: the same question; Yes sets the abort flag.
    ConfirmStop,
    /// An abort is already under way: do nothing.
    Wait,
    /// The last abort failed and the user was told: hide without touching the repository.
    CloseAnyway,
}

fn close_step(stage: Stage, aborting: bool, abort_failed: bool) -> CloseStep {
    if aborting {
        return CloseStep::Wait;
    }
    if abort_failed {
        return CloseStep::CloseAnyway;
    }
    match stage {
        Stage::Choose | Stage::Finished | Stage::Aborted => CloseStep::Close,
        Stage::Stopped => CloseStep::ConfirmAbort,
        Stage::Running => CloseStep::ConfirmStop,
    }
}

/// `IDS_PROC_REBASE_ABORT`, also in cherry-pick mode.
const CONFIRM_ABORT: &str = "Are you sure you want to abort the rebase process?";

/// The notice after a failed abort: what is left behind.
fn abort_failed_text(error: &str, branch: Option<&str>, head: &str, stash_held: bool) -> String {
    let state = match branch {
        Some(b) => format!(
            "The repository is still in the middle of the rebase. {b} has not been restored, \
             and HEAD is at {head}."
        ),
        None => {
            format!("The repository is still in the middle of the cherry-pick. HEAD is at {head}.")
        }
    };
    let mut text = format!("Aborting failed: {error}\n{state}");
    if stash_held {
        text.push_str(
            "\nYour local changes are stashed. Close anyway keeps them in the stash list.",
        );
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    StashBeforeStart,
    /// The pre-rebase hook failed: Abort / Proceed anyway.
    HookFailed,
    PopAfter,
    /// Closing the dialog with a stash the user agreed to: Yes / No.
    PopOnClose,
    Finished,
    Conflict,
    /// "Are you sure you want to abort the rebase process?": Yes / No.
    ConfirmAbort,
    /// Aborting failed: Retry / Close anyway.
    AbortFailed,
    /// "... is a merge commit. Which parent do you want to pick?" for step `index`:
    /// Parent 1 / Parent 2 / Cancel.
    ChooseParent(usize),
    /// "Cherry-pick failed ...! Skip this commit?": Skip / Retry / Cancel.
    FailedSkip,
    /// "The current commit will be empty ...": Commit / Skip / Cancel.
    FailedEmpty,
}

struct State {
    workdir: PathBuf,
    cherry_pick: bool,
    branches: Vec<String>,
    upstreams: Vec<String>,
    /// Display order: newest first. In rebase mode, the steps of `listed`
    /// with the user's actions and order.
    steps: Vec<Step>,
    /// The last commit list that matched the controls (rebase mode); `None`
    /// while a newer one is loading.
    listed: Option<Listed>,
    /// Log entries of the steps, for the menu.
    entries: HashMap<String, LogEntry>,
    seq: Option<Sequencer>,
    stage: Stage,
    stashed: Stashed,
    pending: Pending,
    /// The user chose "Proceed anyway" after the pre-rebase hook failed.
    hook_overridden: bool,
    /// Counts the worker jobs; results of another job are dropped.
    job: u64,
    /// Set to stop the running job between two steps.
    abort_flag: Arc<AtomicBool>,
    /// An abort is under way: the flag is set, or an Abort job runs.
    aborting: bool,
    /// "Do the same for the rest" was checked with Skip: later failed picks are skipped.
    auto_skip_failed: bool,
    /// "Restart Rebase" was clicked: `run` opens a new dialog.
    restart: bool,
    settings: Settings,
    /// `/afterfetch`: opened by `RebaseAfterFetch`, with its post buttons.
    after_fetch: Option<Invocation>,
    /// `/autostart`: Start is pressed once when the first list has loaded.
    autostart: bool,
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    if !check_user_data(ctx) {
        return Ok(1);
    }
    loop {
        let (code, restart) = run_once(ctx)?;
        if !restart {
            return Ok(code);
        }
        ctx.invocation = restart_invocation(&ctx.invocation);
    }
}

/// One Rebase dialog. Returns the exit code, and whether "Restart Rebase" was clicked.
fn run_once(ctx: &mut Context) -> DialogResult<(i32, bool)> {
    let repo = &ctx.repo;
    let inv = ctx.invocation.clone();
    let cherry_pick = inv.has("cherrypick");
    let current = repo.current_branch()?.unwrap_or_default();
    let branches = repo.local_branches()?;
    let mut upstreams = branches.clone();
    upstreams.extend(
        repo.remote_branches()?
            .into_iter()
            .map(|b| format!("remotes/{b}")),
    );
    if repo.git_dir().join("FETCH_HEAD").exists() {
        upstreams.push("FETCH_HEAD".to_owned());
    }
    upstreams.extend(repo.tags()?);
    if let Some(u) = inv.get("upstream").filter(|u| !u.is_empty())
        && !upstreams.iter().any(|x| x == u)
    {
        upstreams.push(u.to_owned());
    }

    let dlg = RebaseDialog::new()?;
    dlg.set_dialog_title(
        ctx.window_title(if cherry_pick { "Cherry Pick" } else { "Rebase" })
            .into(),
    );
    dlg.set_cherry_pick(cherry_pick);
    dlg.set_branches(string_model(&branches));
    dlg.set_upstreams(string_model(&upstreams));
    dlg.set_force(inv.has("force"));
    dlg.set_preserve_merges(!cherry_pick && inv.has("preservemerges"));
    dlg.set_add_cherry_picked_from(ctx.settings.bool(ADD_CHERRY_PICKED_FROM, false));
    dlg.set_continue_text(if cherry_pick { "Start" } else { "Start Rebase" }.into());
    dlg.set_branch_index(
        branches
            .iter()
            .position(|b| *b == current)
            .map_or(-1, |i| i as i32),
    );
    let default_upstream = inv.get("upstream").map(str::to_owned).or_else(|| {
        let git = repo.git();
        let get = |k: String| {
            git.run(["config", "--get", &k])
                .ok()
                .map(|v| v.trim().to_owned())
        };
        let remote = get(format!("branch.{current}.remote"))?;
        let merge = get(format!("branch.{current}.merge"))?;
        Some(format!(
            "remotes/{remote}/{}",
            merge.trim_start_matches("refs/heads/")
        ))
    });
    dlg.set_upstream_index(
        default_upstream
            .and_then(|u| upstreams.iter().position(|x| *x == u))
            .map_or(-1, |i| i as i32),
    );

    let mut initial_steps = Vec::new();
    let mut entries = HashMap::new();
    if cherry_pick {
        let revs: Vec<String> = inv
            .get("revs")
            .unwrap_or_default()
            .split(',')
            .filter(|r| !r.trim().is_empty())
            .map(|r| r.trim().to_owned())
            .collect();
        initial_steps = engine::cherry_pick_steps(repo, &revs)?;
        initial_steps.reverse();
        entries = read_entries(repo, &initial_steps);
    }

    let state = Rc::new(RefCell::new(State {
        workdir: repo.workdir().to_owned(),
        cherry_pick,
        branches,
        upstreams,
        steps: initial_steps,
        listed: None,
        entries,
        seq: None,
        stage: Stage::Choose,
        stashed: Stashed::No,
        pending: Pending::None,
        hook_overridden: false,
        auto_skip_failed: false,
        restart: false,
        job: 0,
        abort_flag: Arc::new(AtomicBool::new(false)),
        aborting: false,
        settings: ctx.settings.clone(),
        after_fetch: (!cherry_pick && inv.has("afterfetch"))
            .then(|| again_invocation(&inv, repo.workdir())),
        autostart: !cherry_pick && inv.has("autostart"),
    }));
    let sel = Rc::new(ListSel::default());
    let model = Rc::new(VecModel::<RebaseRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));

    let ui = Rc::new(Ui {
        state: state.clone(),
        sel: sel.clone(),
        model: model.clone(),
        weak: dlg.as_weak(),
        list_worker: std::cell::OnceCell::new(),
        log_actions: std::cell::OnceCell::new(),
    });
    let _ = ui.log_actions.set(log_actions(&ui));
    if !cherry_pick {
        let weak_ui = Rc::downgrade(&ui);
        let workdir = repo.workdir().to_owned();
        let worker = LatestWorker::spawn(
            move || Repo::discover(&workdir).ok(),
            |repo: &mut Option<Repo>, key: ListKey, emit: &Emit<Listed>| {
                emit.send(list_for(repo.as_ref(), key));
            },
            move |listed: Listed| {
                if let Some(ui) = weak_ui.upgrade() {
                    ui.apply_list(listed);
                }
            },
        );
        let _ = ui.list_worker.set(worker);
    }
    ui.refresh_list();
    {
        let ui = ui.clone();
        dlg.on_refs_changed(move || ui.refresh_list());
    }
    {
        // `OnBnClickedButtonBrowse`: Browse References in all kinds picks the
        // upstream; it is added to the list when missing.
        let ui = ui.clone();
        dlg.on_pick_upstream(move || ui.pick_upstream());
    }
    {
        let ui = ui.clone();
        dlg.on_upstream_picked(move |picked| ui.apply_upstream(&picked));
    }
    {
        let ui = ui.clone();
        dlg.on_onto_changed(move || ui.onto_changed());
    }
    {
        let ui = ui.clone();
        dlg.on_refresh(move || ui.refresh_list());
    }
    {
        let ui = ui.clone();
        dlg.on_options_changed(move || ui.save_options());
    }
    {
        let ui = ui.clone();
        dlg.on_swap(move || ui.swap());
    }
    {
        let ui = ui.clone();
        dlg.on_set_action(move |a| ui.set_action(a));
    }
    {
        let ui = ui.clone();
        dlg.on_set_all(move |code| {
            let selected = ui.sel.sel.borrow().to_vec();
            let cp = ui.state.borrow().cherry_pick;
            set_all(&mut ui.state.borrow_mut().steps, code, &selected, cp);
            ui.paint();
        });
    }
    {
        let ui = ui.clone();
        dlg.on_move_rows(move |delta, to_end| ui.move_rows(delta, to_end));
    }
    {
        let ui = ui.clone();
        dlg.on_row_clicked(move |row, toggle, range| {
            ui.sel.click(row as usize, toggle, range);
            ui.paint();
        });
    }
    {
        let ui = ui.clone();
        dlg.on_row_right(move |row| {
            ui.sel.right(row as usize);
            ui.paint();
        });
    }
    {
        let ui = ui.clone();
        dlg.on_key_step(move |delta, extend| {
            let n = ui.model.row_count();
            ui.sel.key(delta, extend, n);
            ui.paint();
        });
    }
    {
        let ui = ui.clone();
        dlg.on_menu_for(move |row| {
            let ui2 = ui.clone();
            ui.sel.cache.get(row, move || ui2.menu(row as usize))
        });
    }
    {
        let ui = ui.clone();
        dlg.on_menu_action(move |row, id| ui.menu_action(row as usize, id));
    }
    {
        let ui = ui.clone();
        dlg.on_go(move || ui.go());
    }
    {
        let ui = ui.clone();
        dlg.on_skip(move || ui.skip());
    }
    {
        let ui = ui.clone();
        dlg.on_abort(move || ui.abort());
    }
    {
        let ui = ui.clone();
        dlg.on_notice_clicked(move |i| ui.notice_clicked(i));
    }
    {
        // The title-bar close button is Cancel (`OnCancel`), like Escape.
        let ui = ui.clone();
        dlg.window().on_close_requested(move || {
            ui.abort();
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    UI.with(|u| *u.borrow_mut() = Rc::downgrade(&ui));
    crate::window::run(&dlg, crate::window::names::REBASE)?;
    UI.with(|u| *u.borrow_mut() = std::rc::Weak::new());
    let st = state.borrow();
    let finished = st.stage == Stage::Finished;
    Ok((if finished { 0 } else { 1 }, st.restart))
}

struct Ui {
    state: Rc<RefCell<State>>,
    sel: Rc<ListSel>,
    model: Rc<VecModel<RebaseRow>>,
    weak: slint::Weak<RebaseDialog>,
    /// Computes the commit list (rebase mode).
    list_worker: std::cell::OnceCell<LatestWorker<ListKey>>,
    /// Runs the shared log-list actions of the menu.
    log_actions: std::cell::OnceCell<LogActions>,
}

/// The dialog's `LogActions`: the work tree, the list reload in the Choose
/// stage, the notice bar for text, and the Find box.
fn log_actions(ui: &Rc<Ui>) -> LogActions {
    let workdir = ui.state.borrow().workdir.clone();
    let reload_ui = Rc::downgrade(ui);
    let text_ui = Rc::downgrade(ui);
    let find_ui = Rc::downgrade(ui);
    LogActions {
        workdir: workdir.clone(),
        file: None,
        log_path: workdir,
        date: None,
        reload: Rc::new(move || {
            if let Some(ui) = reload_ui.upgrade() {
                ui.refresh_list();
            }
        }),
        find: Rc::new(move || {
            if let Some(ui) = find_ui.upgrade() {
                ui.open_find();
            }
        }),
        show_text: Rc::new(move |text: String| {
            if let Some(ui) = text_ui.upgrade() {
                ui.notice(Pending::None, &text, &["OK"], false);
            }
        }),
        reflog: false,
        copy_generation: Rc::default(),
    }
}

impl Ui {
    fn dlg(&self) -> Option<RebaseDialog> {
        self.weak.upgrade()
    }

    fn launch(&self, command: &str) -> Invocation {
        Invocation::new(command).with_paths([self.state.borrow().workdir.clone()])
    }

    fn notice(&self, pending: Pending, text: &str, buttons: &[&str], error: bool) {
        self.state.borrow_mut().pending = pending;
        if let Some(d) = self.dlg() {
            d.set_notice_text(text.into());
            let labels: Vec<SharedString> = buttons.iter().map(|b| (*b).into()).collect();
            d.set_notice_buttons(ModelRc::new(VecModel::from(labels)));
            d.set_notice_error(error);
            d.set_notice_check_text(SharedString::new());
            d.set_notice_checked(false);
        }
    }

    /// The merge-parent question for step `index` (cherry-pick mode).
    fn ask_parent(&self, index: usize, parents: &[String]) {
        let (workdir, id, subject) = {
            let st = self.state.borrow();
            let step = st.seq.as_ref().and_then(|q| q.plan.steps.get(index));
            (
                st.workdir.clone(),
                step.map(|s| s.id.clone()).unwrap_or_default(),
                step.map(|s| s.subject.clone()).unwrap_or_default(),
            )
        };
        // Only parents 1 and 2 are offered, as in TortoiseGit.
        let parents: Vec<String> = parents.iter().take(2).cloned().collect();
        let read = Repo::discover(&workdir)
            .and_then(|r| r.log_entries(&parents))
            .unwrap_or_default();
        let titles: Vec<String> = parents
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let subject = read.iter().find(|e| &e.id == p).map(|e| e.subject.as_str());
                format!("Parent {}: {}", i + 1, parent_title(subject, p))
            })
            .collect();
        let mut buttons: Vec<&str> = titles.iter().map(String::as_str).collect();
        buttons.push("Cancel");
        if let Some(d) = self.dlg() {
            d.set_status_text(CHOOSE_PARENT_STATUS.into());
        }
        self.notice(
            Pending::ChooseParent(index),
            &parent_question(&id, &subject),
            &buttons,
            false,
        );
    }

    /// A step failed without conflicts: ask, skip at once, or only show it.
    fn failed_step(&self, index: usize, output: &str) {
        let (action, auto_skip, id) = {
            let st = self.state.borrow();
            let step = st.seq.as_ref().and_then(|q| q.plan.steps.get(index));
            (
                step.map(|s| s.action).unwrap_or(RebaseAction::Pick),
                st.auto_skip_failed,
                step.map(|s| s.id.clone()).unwrap_or_default(),
            )
        };
        match failed_reply(output, action, auto_skip) {
            FailedReply::AskEmpty => self.notice(
                Pending::FailedEmpty,
                EMPTY_PICK,
                &["Commit", "Skip", "Cancel"],
                false,
            ),
            FailedReply::AskSkip => {
                self.notice(
                    Pending::FailedSkip,
                    FAILED_SKIP,
                    &["Skip", "Retry", "Cancel"],
                    true,
                );
                if let Some(d) = self.dlg() {
                    d.set_notice_check_text(SAME_FOR_THE_REST.into());
                }
            }
            FailedReply::AutoSkip => {
                let line = self
                    .state
                    .borrow_mut()
                    .seq
                    .as_mut()
                    .map(|seq| note_auto_skip(seq, &id))
                    .unwrap_or_default();
                if let Some(d) = self.dlg() {
                    d.set_output_text(format!("{}\n{line}", d.get_output_text()).into());
                }
                self.run_job(Job::Skip);
            }
            FailedReply::Show => {}
        }
    }

    fn selection(&self) -> Option<(String, String)> {
        let d = self.dlg()?;
        let st = self.state.borrow();
        let b = st.branches.get(d.get_branch_index() as usize)?.clone();
        let u = st.upstreams.get(d.get_upstream_index() as usize)?.clone();
        Some((b, u))
    }

    /// Pushes the steps (and the selection) into the list model.
    fn paint(&self) {
        let st = self.state.borrow();
        let rows: Vec<RebaseRow> = st
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| RebaseRow {
                action: action_code(s.action),
                hash: s.id[..s.id.len().min(8)].into(),
                subject: s.subject.as_str().into(),
                author: s.author.as_str().into(),
                state: match s.state {
                    StepState::Pending => 0,
                    StepState::Current => 1,
                    StepState::Done => 2,
                },
                selected: self.sel.is_selected(i),
            })
            .collect();
        drop(st);
        self.model.set_vec(rows);
        self.sel.cache.invalidate();
    }

    /// The `...` button next to Upstream.
    fn pick_upstream(&self) {
        let Some(d) = self.dlg() else { return };
        let (workdir, current) = {
            let st = self.state.borrow();
            let current = st
                .upstreams
                .get(d.get_upstream_index().max(0) as usize)
                .filter(|_| d.get_upstream_index() >= 0)
                .cloned()
                .unwrap_or_else(|| "HEAD".to_owned());
            (st.workdir.clone(), current)
        };
        let inv = Invocation::new("refbrowse")
            .with_paths([workdir])
            .with("rev", current);
        let weak = self.weak.clone();
        crate::pick::launcher_picker(inv, move |picked| {
            if let Some(d) = weak.upgrade() {
                d.invoke_upstream_picked(picked.into());
            }
        });
    }

    /// A pick from Browse References arrived: select it in the Upstream list
    /// while the dialog is still choosing commits.
    fn apply_upstream(&self, picked: &str) {
        let Some(d) = self.dlg() else { return };
        if !d.get_editable() || d.get_cherry_pick() {
            return;
        }
        let index = {
            let mut st = self.state.borrow_mut();
            crate::pick::select_or_add(&mut st.upstreams, &crate::pick::combo_text(picked))
        };
        d.set_upstreams(string_model(&self.state.borrow().upstreams));
        d.set_upstream_index(index as i32);
        self.refresh_list();
    }

    /// The list key the controls show now (rebase mode).
    fn list_key(&self) -> Option<ListKey> {
        let d = self.dlg()?;
        let (branch, upstream) = self.selection()?;
        Some(ListKey {
            branch,
            upstream,
            preserve_merges: d.get_preserve_merges(),
            force: d.get_force(),
        })
    }

    /// Asks the worker for the commit list of the chosen branch/upstream
    /// (rebase mode). Until it arrives, Start is disabled.
    fn refresh_list(&self) {
        let Some(d) = self.dlg() else { return };
        if self.state.borrow().stage != Stage::Choose {
            return;
        }
        if self.state.borrow().cherry_pick {
            let n = self.state.borrow().steps.len();
            d.set_status_text(format!("{n} commit(s) will be cherry-picked.").into());
            d.set_continue_enabled(n > 0);
            self.paint();
            return;
        }
        self.state.borrow_mut().listed = None;
        d.set_continue_enabled(false);
        let Some(key) = self.list_key() else {
            if let Some(w) = self.list_worker.get() {
                w.cancel();
            }
            self.state.borrow_mut().steps.clear();
            self.paint();
            d.set_status_text("Select a branch and an upstream.".into());
            return;
        };
        d.set_status_text("Loading the commit list...".into());
        if let Some(w) = self.list_worker.get() {
            w.submit(key);
        }
    }

    /// A commit list from the worker: shown only when it belongs to the
    /// choice the controls show now.
    fn apply_list(&self, listed: Listed) {
        if self.state.borrow().stage != Stage::Choose {
            return;
        }
        let Some(now) = self.list_key() else { return };
        let Some(listed) = current_list(&now, listed) else {
            return;
        };
        let n = listed.steps.len();
        {
            let mut st = self.state.borrow_mut();
            st.steps = listed.steps.clone();
            st.entries = listed.entries.clone();
            st.listed = Some(listed);
        }
        self.sel.reset(n, false);
        self.paint();
        self.onto_changed();
        let autostart = std::mem::take(&mut self.state.borrow_mut().autostart);
        if autostart && self.dlg().is_some_and(|d| d.get_continue_enabled()) {
            self.start(false);
        }
    }

    /// The Onto check box or text changed: only the status line follows.
    fn onto_changed(&self) {
        let Some(d) = self.dlg() else { return };
        let st = self.state.borrow();
        if st.stage != Stage::Choose || st.cherry_pick {
            return;
        }
        let Some(listed) = st.listed.as_ref() else {
            return;
        };
        let onto = d.get_onto_enabled() && !d.get_onto_text().trim().is_empty();
        let (text, enabled) = choose_status(listed, onto);
        drop(st);
        d.set_status_text(text.into());
        d.set_continue_enabled(enabled);
    }

    fn save_options(&self) {
        let Some(d) = self.dlg() else { return };
        let mut st = self.state.borrow_mut();
        st.settings
            .set_bool(ADD_CHERRY_PICKED_FROM, d.get_add_cherry_picked_from());
        let _ = st.settings.save();
    }

    fn swap(&self) {
        let Some(d) = self.dlg() else { return };
        let Some((branch, upstream)) = self.selection() else {
            return;
        };
        let st = self.state.borrow();
        let (Some(b), Some(u)) = (
            st.branches.iter().position(|x| *x == upstream),
            st.upstreams.iter().position(|x| *x == branch),
        ) else {
            return;
        };
        drop(st);
        d.set_branch_index(b as i32);
        d.set_upstream_index(u as i32);
        self.refresh_list();
    }

    fn set_action(&self, code: i32) {
        if !matches!(self.state.borrow().stage, Stage::Choose | Stage::Stopped) {
            return;
        }
        let selected = self.sel.sel.borrow().to_vec();
        let cp = self.state.borrow().cherry_pick;
        let mut st = self.state.borrow_mut();
        if code == 4 {
            let n = st.steps.len();
            for &r in &selected {
                if r < n && st.steps[r].state == StepState::Pending {
                    let mut next = cycle_action(action_code(st.steps[r].action), r + 1 == n);
                    if next == 1 && !can_squash(&st.steps, r, cp) {
                        next = 0;
                    }
                    st.steps[r].action = action_from(next);
                }
            }
        } else {
            set_rows(&mut st.steps, &selected, action_from(code), cp);
        }
        // At a stop the held sequencer takes the change before Continue or Skip.
        let State { steps, seq, .. } = &mut *st;
        if let Some(seq) = seq.as_mut() {
            apply_to_plan(steps, &mut seq.plan.steps);
        }
        drop(st);
        self.paint();
    }

    fn move_rows(&self, delta: i32, to_end: bool) {
        let selected = self.sel.sel.borrow().to_vec();
        let moved = move_rows(&mut self.state.borrow_mut().steps, &selected, delta, to_end);
        let mut s = self.sel.sel.borrow_mut();
        *s = Default::default();
        for (k, r) in moved.iter().enumerate() {
            s.click(
                *r,
                crate::selection::Mods {
                    toggle: k > 0,
                    range: false,
                },
            );
        }
        drop(s);
        self.paint();
    }

    /// The selected rows' log entries, top to bottom.
    fn rows_as_entries(&self) -> Vec<LogEntry> {
        let st = self.state.borrow();
        st.steps
            .iter()
            .map(|s| {
                st.entries
                    .get(&s.id)
                    .cloned()
                    .unwrap_or_else(|| step_entry(s))
            })
            .collect()
    }

    /// The §2 log-list menu with the rebase mask (`CGitLogList` in `CRebaseDlg`).
    fn menu(&self, row: usize) -> Vec<crate::menus::Entry> {
        let rows = self.rows_as_entries();
        let refs: Vec<&LogEntry> = rows.iter().collect();
        let (stage, cherry_pick, started, workdir) = {
            let st = self.state.borrow();
            (
                st.stage,
                st.cherry_pick,
                st.steps
                    .get(row)
                    .is_some_and(|s| s.state != StepState::Pending),
                st.workdir.clone(),
            )
        };
        let repo = Repo::discover(&workdir).ok();
        let rs = repo.as_ref().map(|r| r.state()).unwrap_or_default();
        let editable = matches!(stage, Stage::Choose | Stage::Stopped);
        let mut inp = crate::log::menu_input_for(
            &refs,
            &self.sel.sel.borrow(),
            rs.head.as_deref(),
            &rs,
            LogMask::rebase(editable),
        );
        inp.cherry_pick_mode = cherry_pick;
        inp.rebase_row_started = started;
        // A parent that is not a row: read its subject for the "Parent N" labels.
        if let ([e], Some(repo)) = (inp.selected.as_mut_slice(), repo.as_ref())
            && e.parents() > 1
            && let Ok(parents) = repo.parent_summaries(&e.id)
        {
            e.parent_labels = parents
                .iter()
                .enumerate()
                .map(|(k, (p, subject))| log_menu::parent_label(k + 1, subject, p))
                .collect();
        }
        log_menu::build(&inp)
    }

    fn menu_action(&self, row: usize, id: i32) {
        let Some((action, k)) = log_menu::decode(id) else {
            return;
        };
        self.sel.right(row);
        match action {
            LogAction::RebasePick => self.set_action(0),
            LogAction::RebaseSquash => self.set_action(1),
            LogAction::RebaseEdit => self.set_action(2),
            LogAction::RebaseSkip => self.set_action(3),
            _ => {
                let rows = self.sel.effective(row);
                let all = self.rows_as_entries();
                let sel: Vec<LogEntry> = rows.iter().filter_map(|&r| all.get(r).cloned()).collect();
                if let Some(a) = self.log_actions.get() {
                    a.run(action, k, &sel);
                }
            }
        }
    }

    /// "Search log messages...": the Find box over hash, subject and author.
    fn open_find(&self) {
        let ui = UI.with(|u| u.borrow().clone());
        crate::findbox::open(move |text| {
            let Some(ui) = ui.upgrade() else { return false };
            let rows: Vec<String> = ui.state.borrow().steps.iter().map(find_text).collect();
            let focused = ui.sel.sel.borrow().current();
            let Some(r) = crate::findbox::find_next(&rows, focused, text) else {
                return false;
            };
            ui.sel.sel.borrow_mut().select_only(r);
            ui.sel.cache.invalidate();
            ui.paint();
            if let Some(d) = ui.dlg() {
                d.invoke_scroll_to_row(r as i32);
            }
            true
        });
    }

    fn go(&self) {
        let stage = self.state.borrow().stage;
        match stage {
            Stage::Choose => self.start(false),
            Stage::Stopped => {
                let msg = self
                    .dlg()
                    .filter(|d| d.get_message_editable())
                    .map(|d| d.get_message_text().to_string());
                self.run_job(Job::Continue(msg));
            }
            // Done closes like Close, so a stash still held is restored or asked about.
            Stage::Finished => self.abort(),
            Stage::Running | Stage::Aborted => {}
        }
    }

    fn skip(&self) {
        if self.state.borrow().stage == Stage::Stopped {
            self.run_job(Job::Skip);
        }
    }

    /// Enters the Running stage for a new worker job. Returns the job's id and
    /// its abort flag.
    fn begin_job(&self, aborting: bool) -> (u64, Arc<AtomicBool>) {
        let (id, flag) = {
            let mut st = self.state.borrow_mut();
            st.job += 1;
            st.stage = Stage::Running;
            st.aborting = aborting;
            st.abort_flag = Arc::new(AtomicBool::new(false));
            (st.job, st.abort_flag.clone())
        };
        // The notice of the last stop (or failed abort) no longer applies.
        self.notice(Pending::None, "", &[], false);
        if let Some(d) = self.dlg() {
            d.set_editable(false);
            d.set_actions_editable(false);
            d.set_message_editable(false);
            d.set_continue_enabled(false);
            d.set_skip_visible(false);
            d.set_abort_text("Abort".into());
            d.set_abort_enabled(!aborting);
        }
        (id, flag)
    }

    /// Hands the sequencer to a worker thread that runs `job` on it.
    fn run_job(&self, job: Job) {
        let Some(mut seq) = self.state.borrow_mut().seq.take() else {
            return;
        };
        let aborting = matches!(job, Job::Abort);
        let (id, flag) = self.begin_job(aborting);
        if aborting && let Some(d) = self.dlg() {
            d.set_status_text("Aborting...".into());
        }
        let workdir = self.state.borrow().workdir.clone();
        let weak = self.weak.clone();
        std::thread::spawn(move || {
            let mut report = reporter(weak.clone(), id);
            let driven = drive(&workdir, &mut seq, job, &flag, &mut report);
            post(
                &weak,
                Msg::Driven {
                    job: id,
                    seq: Box::new(seq),
                    driven,
                },
            );
        });
    }

    /// Start (`Stage::Choose`): runs the Start job on a worker thread.
    /// `stash_first` is the "Stash" answer to "Do you want to stash the changes?".
    fn start(&self, stash_first: bool) {
        let Some(d) = self.dlg() else { return };
        let (cherry_pick, stashed, hook_overridden, workdir) = {
            let st = self.state.borrow();
            (
                st.cherry_pick,
                st.stashed,
                st.hook_overridden,
                st.workdir.clone(),
            )
        };
        let refs = if cherry_pick {
            None
        } else {
            // The list shown must be the one for the controls' choice.
            let now = self.list_key();
            let st = self.state.borrow();
            match (st.listed.as_ref(), now) {
                (Some(l), Some(now)) if l.key == now => Some((now.branch, now.upstream)),
                _ => return,
            }
        };
        let onto_text = d.get_onto_text().trim().to_owned();
        let onto = d.get_onto_enabled() && !onto_text.is_empty();
        // Oldest first for the engine.
        let mut steps = self.state.borrow().steps.clone();
        steps.reverse();
        let (branch, onto_ref) = match &refs {
            Some((b, u)) => (Some(b.clone()), if onto { onto_text } else { u.clone() }),
            None => (None, String::new()),
        };
        let input = StartInput {
            workdir: workdir.clone(),
            cherry_pick,
            stashed,
            stash_first,
            hook_overridden,
            refs,
            onto,
            force: d.get_force(),
            plan: Plan {
                branch,
                onto: onto_ref,
                steps,
                cherry_pick,
                add_cherry_picked_from: cherry_pick && d.get_add_cherry_picked_from(),
                preserve_merges: !cherry_pick && d.get_preserve_merges(),
            },
        };
        let (id, flag) = self.begin_job(false);
        let weak = self.weak.clone();
        std::thread::spawn(move || {
            let mut report = reporter(weak.clone(), id);
            let done = start_job(input, &flag, &mut report);
            post(&weak, Msg::Started { job: id, done });
        });
    }

    /// A message from a worker thread, on the UI thread.
    fn receive(&self, msg: Msg) {
        let (stage, job) = {
            let st = self.state.borrow();
            (st.stage, st.job)
        };
        match msg {
            Msg::Snapshot {
                job: j,
                steps,
                next,
                log,
            } => {
                // A snapshot after the job's own result is dropped.
                if j == job && stage == Stage::Running {
                    self.snapshot(steps, next, log);
                }
            }
            Msg::Driven {
                job: j,
                seq,
                driven,
            } if j == job => self.job_done(*seq, driven),
            Msg::Started { job: j, done } if j == job => self.start_done(done),
            _ => {}
        }
    }

    /// Progress of the running job: `steps` oldest first, `next` about to run.
    fn snapshot(&self, mut steps: Vec<Step>, next: usize, log: String) {
        let Some(d) = self.dlg() else { return };
        if let Some(s) = steps.get_mut(next) {
            s.state = StepState::Current;
        }
        let total = steps.len();
        let done = steps.iter().filter(|s| s.state == StepState::Done).count();
        let label = steps
            .get(next)
            .map(|s| format!("{} {}", &s.id[..s.id.len().min(8)], s.subject))
            .unwrap_or_default();
        steps.reverse();
        let aborting = {
            let mut st = self.state.borrow_mut();
            st.steps = steps;
            st.aborting
        };
        self.paint();
        d.set_output_text(log.into());
        d.set_progress(done as f32 / total.max(1) as f32);
        if !aborting {
            d.set_status_text(format!("Applying {}/{total}: {label}", next + 1).into());
        }
    }

    /// Leaves the Running stage: no abort is under way, and a question about
    /// aborting that is still showing is replaced by what the job did.
    fn end_job(&self, stage: Stage) {
        let confirm_showing = {
            let mut st = self.state.borrow_mut();
            st.stage = stage;
            st.aborting = false;
            st.pending == Pending::ConfirmAbort
        };
        if confirm_showing {
            self.notice(Pending::None, "", &[], false);
        }
        if let Some(d) = self.dlg() {
            d.set_abort_enabled(true);
            d.set_continue_enabled(stage != Stage::Aborted);
            d.set_actions_editable(matches!(stage, Stage::Choose | Stage::Stopped));
        }
    }

    /// The Start job returned.
    fn start_done(&self, done: StartDone) {
        self.state.borrow_mut().stashed = done.stashed;
        let back_to_choose = || {
            self.end_job(Stage::Choose);
            if let Some(d) = self.dlg() {
                d.set_editable(true);
            }
        };
        match done.started {
            Started::AskStash => {
                back_to_choose();
                self.notice(
                    Pending::StashBeforeStart,
                    "The current working tree is not clean. Do you want to stash the changes?",
                    &["Stash", "Abort"],
                    false,
                );
            }
            Started::StashFailed(text) => {
                back_to_choose();
                self.notice(Pending::None, &text, &[], true);
            }
            Started::HookFailed(text) => {
                back_to_choose();
                // IDS_HOOKFAILED_TASK2..4; "Abort" is the default.
                self.notice(
                    Pending::HookFailed,
                    &self.with_stash_note(&text),
                    &["Abort", "Proceed anyway"],
                    true,
                );
            }
            Started::FastForwarded => {
                self.end_job(Stage::Finished);
                self.finished("Fast-forwarded.");
            }
            Started::FastForwardFailed(text) | Started::StartFailed(text) => {
                back_to_choose();
                self.notice(Pending::None, &self.with_stash_note(&text), &[], true);
            }
            Started::Cancelled => {
                self.end_job(Stage::Aborted);
                self.close();
            }
            Started::Sequence(seq, driven) => {
                if let Some(d) = self.dlg() {
                    d.set_continue_text("Continue".into());
                }
                self.job_done(*seq, driven);
            }
        }
    }

    /// A sequencer job returned: shows what happened, as the stops always did.
    fn job_done(&self, seq: Sequencer, driven: Driven) {
        let Some(d) = self.dlg() else { return };
        // Mirror the engine's step states into the list (newest first).
        let mut steps = seq.plan.steps.clone();
        steps.reverse();
        let done = steps.iter().filter(|s| s.state == StepState::Done).count();
        let total = steps.len().max(1);
        let branch = seq.plan.branch.clone();
        d.set_output_text(seq.log.join("\n").into());
        d.set_progress(done as f32 / total as f32);
        {
            let mut st = self.state.borrow_mut();
            st.steps = steps;
            st.seq = Some(seq);
        }
        self.paint();
        let asked = self.state.borrow().abort_flag.load(Ordering::SeqCst);
        if abort_late(&driven, asked) {
            self.end_job(Stage::Stopped);
            self.run_job(Job::Abort);
            return;
        }
        if matches!(driven, Driven::Aborted) {
            // Aborted: a second close must not reset the working tree again.
            self.state.borrow_mut().seq = None;
            self.end_job(Stage::Aborted);
            d.set_skip_visible(false);
            d.set_abort_text("Close".into());
            d.set_status_text("Aborted.".into());
            self.close();
            return;
        }
        self.end_job(Stage::Stopped);
        d.set_message_editable(false);
        d.set_skip_visible(false);
        match driven {
            Driven::Aborted => {}
            Driven::AbortFailed { error, head } => {
                // The abort may have got part of the way, so Continue and Skip
                // would replay a step: only Retry and Close anyway are left.
                d.set_tab(1);
                d.set_continue_enabled(false);
                d.set_status_text("Aborting failed.".into());
                let stash_held = self.state.borrow().stashed != Stashed::No;
                self.notice(
                    Pending::AbortFailed,
                    &abort_failed_text(&error, branch.as_deref(), &head, stash_held),
                    &["Retry", "Close anyway"],
                    true,
                );
            }
            Driven::Failed(e) => {
                d.set_tab(1);
                d.set_skip_visible(true);
                d.set_status_text(format!("Error: {e}").into());
            }
            Driven::FinishFailed(e) => d.set_status_text(format!("Error: {e}").into()),
            Driven::Finished => self.finished("Success"),
            Driven::Stopped(stop) => {
                d.set_skip_visible(true);
                let subject = |i: usize| {
                    let st = self.state.borrow();
                    let n = st.steps.len();
                    st.steps
                        .get(n.saturating_sub(i + 1))
                        .map(|s| format!("{} {}", &s.id[..s.id.len().min(8)], s.subject))
                        .unwrap_or_default()
                };
                match stop {
                    Stop::Edit { index, message } => {
                        d.set_tab(0);
                        d.set_message_text(message.into());
                        d.set_message_editable(true);
                        d.set_status_text(
                            format!(
                                "Edit {}: change the files or the message, then click Continue.",
                                subject(index)
                            )
                            .into(),
                        );
                    }
                    Stop::Conflict { index, output } => {
                        d.set_tab(1);
                        d.set_output_text(format!("{}\n{output}", d.get_output_text()).into());
                        d.set_status_text(
                            format!(
                                "Conflicts while applying {}. Resolve them, then click Continue.",
                                subject(index)
                            )
                            .into(),
                        );
                        self.notice(
                            Pending::Conflict,
                            "There are conflicts.",
                            &["Resolve...", "Check for modifications"],
                            true,
                        );
                    }
                    Stop::Failed { index, output } => {
                        d.set_tab(1);
                        d.set_output_text(format!("{}\n{output}", d.get_output_text()).into());
                        d.set_status_text(
                            format!(
                                "Applying {} failed. Skip it, Continue after fixing, or Abort.",
                                subject(index)
                            )
                            .into(),
                        );
                        self.failed_step(index, &output);
                    }
                    Stop::ChooseParent { index, parents } => self.ask_parent(index, &parents),
                }
            }
        }
    }

    /// `text`, with a line that says so when a stash is held.
    fn with_stash_note(&self, text: &str) -> String {
        if self.state.borrow().stashed == Stashed::No {
            text.to_owned()
        } else {
            format!("{text}\n{STASH_HELD}")
        }
    }

    fn finished(&self, text: &str) {
        let Some(d) = self.dlg() else { return };
        let stashed = {
            let mut st = self.state.borrow_mut();
            st.stage = Stage::Finished;
            st.stashed
        };
        d.set_editable(false);
        d.set_actions_editable(false);
        d.set_progress(1.0);
        d.set_continue_text("Done".into());
        d.set_continue_enabled(true);
        d.set_abort_text("Close".into());
        d.set_abort_enabled(true);
        d.set_skip_visible(false);
        d.set_status_text(text.into());
        match stashed {
            Stashed::Auto => {
                if self.stash_pop() {
                    self.finished_notice();
                }
            }
            Stashed::Asked => self.notice(
                Pending::PopAfter,
                "Do you want to stash pop now?",
                &["Yes", "No"],
                false,
            ),
            Stashed::No => self.finished_notice(),
        }
    }

    /// The finished notice with its post buttons, after any stash step; a
    /// failed stash pop shows its error instead.
    fn finished_notice(&self) {
        let Some(d) = self.dlg() else { return };
        let (after_fetch, cherry_pick) = {
            let st = self.state.borrow();
            (st.after_fetch.is_some(), st.cherry_pick)
        };
        self.notice(
            Pending::Finished,
            &d.get_status_text(),
            finished_buttons(after_fetch, cherry_pick),
            false,
        );
    }

    /// Pops the held stash. On failure the error is shown, and the stash stays
    /// in the stash list. Either way the dialog no longer holds it.
    fn stash_pop(&self) -> bool {
        let workdir = self.state.borrow().workdir.clone();
        let r = stash_pop(&workdir);
        self.state.borrow_mut().stashed = Stashed::No;
        match r {
            Ok(()) => true,
            Err(text) => {
                self.notice(
                    Pending::None,
                    &format!("{text}\nThe stash is kept in the stash list."),
                    &[],
                    true,
                );
                false
            }
        }
    }

    /// Abort, Close, Escape and the title-bar close button (`OnCancel`).
    fn abort(&self) {
        let (stage, aborting, abort_failed) = {
            let st = self.state.borrow();
            (st.stage, st.aborting, st.pending == Pending::AbortFailed)
        };
        match close_step(stage, aborting, abort_failed) {
            CloseStep::Close => self.close(),
            CloseStep::ConfirmAbort | CloseStep::ConfirmStop => {
                self.notice(Pending::ConfirmAbort, CONFIRM_ABORT, &["Yes", "No"], false)
            }
            CloseStep::Wait => {}
            CloseStep::CloseAnyway => self.hide(),
        }
    }

    /// Yes to "Are you sure you want to abort the rebase process?".
    fn confirm_abort(&self) {
        let stage = self.state.borrow().stage;
        match stage {
            Stage::Stopped => self.run_job(Job::Abort),
            Stage::Running => {
                let flag = {
                    let mut st = self.state.borrow_mut();
                    st.aborting = true;
                    st.abort_flag.clone()
                };
                flag.store(true, Ordering::SeqCst);
                if let Some(d) = self.dlg() {
                    d.set_status_text("Aborting after the current step...".into());
                    d.set_abort_enabled(false);
                }
            }
            _ => {}
        }
    }

    /// Restores a held stash (`CheckRestoreStash`), then hides the window.
    fn close(&self) {
        let stashed = self.state.borrow().stashed;
        match close_stash(stashed) {
            CloseStash::Close => self.hide(),
            CloseStash::PopThenClose => {
                // On a failure the window stays open to show the error.
                if self.stash_pop() {
                    self.hide();
                }
            }
            CloseStash::AskThenClose => self.notice(
                Pending::PopOnClose,
                "Do you want to stash pop now?",
                &["Yes", "No"],
                false,
            ),
        }
    }

    /// "Send Mail..." after a rebase after fetch: `git format-patch` of the
    /// rebased commits into the work tree, then Send Mail with the files.
    fn send_mail(&self) {
        let Some((branch, upstream)) = self.selection() else {
            return;
        };
        let workdir = self.state.borrow().workdir.clone();
        let git = Git::new(&workdir);
        let result = git
            .run(format_patch_args(&workdir, &upstream, &branch))
            .map_err(|e| e.to_string())
            .and_then(|out| {
                let mut files: Vec<PathBuf> =
                    koopagit_core::misccmds::format_patch_files(&out, &workdir)
                        .into_iter()
                        .filter(|p| p.is_file())
                        .collect();
                files.push(workdir.clone());
                let (pathfile, mut f) = koopagit_core::tempfiles::new_file("sendmail", ".txt")
                    .map_err(|e| e.to_string())?;
                std::io::Write::write_all(
                    &mut f,
                    &koopagit_core::launcher::encode_pathfile(&files),
                )
                .map_err(|e| e.to_string())?;
                Ok(pathfile)
            });
        match result {
            Ok(pathfile) => spawn_launcher(
                &Invocation::new("sendmail")
                    .with("pathfile", pathfile.as_os_str())
                    .with_switch("deletepathfile"),
            ),
            Err(e) => self.notice(Pending::None, &e, &[], true),
        }
    }

    fn hide(&self) {
        if let Some(d) = self.dlg() {
            let _ = d.hide();
        }
    }

    fn notice_clicked(&self, i: i32) {
        let pending = self.state.borrow().pending;
        let checked = self.dlg().is_some_and(|d| d.get_notice_checked());
        self.notice(Pending::None, "", &[], false);
        match (pending, i) {
            (Pending::StashBeforeStart, 0) => self.start(true),
            (Pending::HookFailed, 0) => {
                // The notice closes, so the status line says that a stash is held.
                if let Some(d) = self.dlg()
                    && self.state.borrow().stashed != Stashed::No
                {
                    d.set_status_text(STASH_HELD.into());
                }
            }
            (Pending::HookFailed, 1) => {
                self.state.borrow_mut().hook_overridden = true;
                self.start(false);
            }
            (Pending::PopAfter, 0) => {
                if self.stash_pop() {
                    self.finished_notice();
                }
            }
            (Pending::PopAfter, 1) => {
                self.state.borrow_mut().stashed = Stashed::No;
                self.finished_notice();
            }
            (Pending::PopOnClose, 0) => {
                if self.stash_pop() {
                    self.hide();
                }
            }
            (Pending::PopOnClose, 1) => {
                // No leaves the stash in the stash list.
                self.state.borrow_mut().stashed = Stashed::No;
                self.hide();
            }
            (Pending::Finished, 0) => spawn_launcher(&self.launch("log")),
            (Pending::Finished, 1) => spawn_launcher(&self.launch("push")),
            (Pending::Finished, 2) if self.state.borrow().after_fetch.is_some() => {
                self.send_mail()
            }
            (Pending::Finished, 2) => {
                self.state.borrow_mut().restart = true;
                self.hide();
            }
            (Pending::Finished, 3) => {
                let again = self.state.borrow().after_fetch.clone();
                if let Some(inv) = again {
                    spawn_launcher(&inv);
                    self.hide();
                }
            }
            (Pending::Conflict, 0) => spawn_launcher(&self.launch("resolve")),
            (Pending::Conflict, 1) => spawn_launcher(&self.launch("repostatus")),
            (Pending::ConfirmAbort, 0) => self.confirm_abort(),
            (Pending::AbortFailed, 0) => self.run_job(Job::Abort),
            // Close anyway: the stash stays in the stash list, the repository as it is.
            (Pending::AbortFailed, 1) => self.hide(),
            (Pending::ChooseParent(index), 0 | 1) => {
                if let Some(seq) = self.state.borrow_mut().seq.as_mut() {
                    seq.set_mainline(index, i as u32 + 1);
                }
                self.run_job(Job::Continue(None));
            }
            // Cancel: stay stopped at this step; Continue asks again.
            (Pending::ChooseParent(_), _) => {
                if let Some(d) = self.dlg() {
                    d.set_status_text(CHOOSE_PARENT_STATUS.into());
                }
            }
            (Pending::FailedSkip, 0) => {
                if checked {
                    self.state.borrow_mut().auto_skip_failed = true;
                }
                self.run_job(Job::Skip);
            }
            (Pending::FailedSkip, 1) => {
                self.state.borrow_mut().auto_skip_failed = false;
                self.run_job(Job::Continue(None));
            }
            (Pending::FailedEmpty, 0) => self.run_job(Job::Continue(None)),
            (Pending::FailedEmpty, 1) => self.run_job(Job::Skip),
            _ => {}
        }
    }
}

/// The finished notice's buttons: `RebaseAfterFetch`'s post buttons
/// (IDS_MENULOG, IDS_MENUPUSH, IDS_MENUDESSENDMAIL, IDS_MENUREBASE) after a
/// fetch; else "Show Log", "Push" and, outside cherry-pick mode, "Restart
/// Rebase" (`RebaseCommand`, IDS_PROC_RESTARTREBASE).
fn finished_buttons(after_fetch: bool, cherry_pick: bool) -> &'static [&'static str] {
    if after_fetch {
        &["Show log", "Push...", "Send Mail...", "Rebase..."]
    } else if cherry_pick {
        &["Show Log", "Push"]
    } else {
        &["Show Log", "Push", "Restart Rebase"]
    }
}

/// `git.exe format-patch -o <workdir> --end-of-options <upstream>..<branch>`.
fn format_patch_args(workdir: &Path, upstream: &str, branch: &str) -> Vec<String> {
    vec![
        "format-patch".into(),
        "-o".into(),
        workdir.to_string_lossy().into_owned(),
        "--end-of-options".into(),
        format!("{upstream}..{branch}"),
    ]
}

/// "Rebase..." after a rebase after fetch: the same dialog again, with the
/// same upstream and switches.
fn again_invocation(inv: &Invocation, workdir: &Path) -> Invocation {
    let mut again = Invocation::new("rebase").with_paths([workdir.to_owned()]);
    if let Some(u) = inv.get("upstream") {
        again = again.with("upstream", u);
    }
    for switch in ["afterfetch", "autostart", "preservemerges"] {
        if inv.has(switch) {
            again = again.with_switch(switch);
        }
    }
    again
}

/// What a worker thread sends to the UI thread.
enum Msg {
    /// Before each step: the step states (oldest first), the step about to
    /// run and the log so far.
    Snapshot {
        job: u64,
        steps: Vec<Step>,
        next: usize,
        log: String,
    },
    /// A sequencer job returned, with the sequencer.
    Driven {
        job: u64,
        seq: Box<Sequencer>,
        driven: Driven,
    },
    /// The Start job returned.
    Started { job: u64, done: StartDone },
}

thread_local! {
    /// The open dialog's `Ui`, for messages from worker threads.
    static UI: RefCell<std::rc::Weak<Ui>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// Delivers `msg` to the dialog on the UI thread.
fn post(weak: &slint::Weak<RebaseDialog>, msg: Msg) {
    let _ = weak.upgrade_in_event_loop(move |_| {
        if let Some(ui) = UI.with(|u| u.borrow().upgrade()) {
            ui.receive(msg);
        }
    });
}

/// The `report` of a worker job: sends a snapshot to the UI thread.
fn reporter(weak: slint::Weak<RebaseDialog>, job: u64) -> impl FnMut(&Sequencer) {
    move |seq: &Sequencer| {
        post(
            &weak,
            Msg::Snapshot {
                job,
                steps: seq.plan.steps.clone(),
                next: seq.next_index(),
                log: seq.log.join("\n"),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, parents: usize) -> Step {
        Step {
            id: id.into(),
            subject: id.into(),
            author: String::new(),
            parents: vec!["p".into(); parents],
            action: RebaseAction::Pick,
            state: StepState::Pending,
        }
    }

    fn actions(steps: &[Step]) -> Vec<i32> {
        steps.iter().map(|s| action_code(s.action)).collect()
    }

    #[test]
    fn set_all_rules() {
        let mut s = vec![step("c", 1), step("m", 2), step("a", 1)];
        set_all(&mut s, 1, &[], false);
        // Merge commit and the bottom row are not squashed.
        assert_eq!(actions(&s), [1, 0, 0]);
        set_all(&mut s, 3, &[0], false);
        assert_eq!(actions(&s), [1, 3, 3]);
        set_all(&mut s, 0, &[], false);
        set_all(&mut s, 1, &[], true);
        assert_eq!(actions(&s), [1, 1, 0]);
        s[0].state = StepState::Done;
        set_rows(&mut s, &[0, 1], RebaseAction::Edit, false);
        assert_eq!(actions(&s), [1, 2, 0]);
    }

    #[test]
    fn pending_row_changes_reach_the_sequencer() {
        // The plan is oldest first; the list shows the newest first.
        let mut plan = vec![step("a", 1), step("b", 1), step("c", 1)];
        plan[0].state = StepState::Done;
        plan[1].state = StepState::Current;
        let mut display: Vec<Step> = plan.iter().rev().cloned().collect();
        assert_eq!(plan_index(0, 3), 2);
        assert_eq!(plan_index(2, 3), 0);
        set_rows(&mut display, &[0, 1, 2], RebaseAction::Skip, false);
        apply_to_plan(&display, &mut plan);
        assert_eq!(plan[2].action, RebaseAction::Skip, "row 0 is plan step 2");
        assert_eq!(plan[1].action, RebaseAction::Pick, "the current step stays");
        assert_eq!(plan[0].action, RebaseAction::Pick, "a done step stays");
    }

    #[test]
    fn failed_reply_rules() {
        let empty = "The previous cherry-pick is now empty.\n    git commit --allow-empty\n";
        // The empty-commit question comes first, whatever the action and the flag.
        assert_eq!(
            failed_reply(empty, RebaseAction::Pick, true),
            FailedReply::AskEmpty
        );
        assert_eq!(
            failed_reply(empty, RebaseAction::Squash, false),
            FailedReply::AskEmpty
        );
        assert_eq!(
            failed_reply("error: x", RebaseAction::Pick, false),
            FailedReply::AskSkip
        );
        assert_eq!(
            failed_reply("error: x", RebaseAction::Pick, true),
            FailedReply::AutoSkip
        );
        assert_eq!(
            failed_reply("error: x", RebaseAction::Squash, true),
            FailedReply::Show
        );
        assert_eq!(
            failed_reply("error: x", RebaseAction::Edit, false),
            FailedReply::Show
        );
    }

    #[test]
    fn parent_question_texts() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            parent_question(id, "merge side"),
            format!(
                "\"{id}\" - \"merge side\"\nis a merge commit.\nWhich parent do you want to pick?"
            )
        );
        assert_eq!(parent_title(Some("short"), id), "short (01234567)");
        assert_eq!(
            parent_title(Some("exactly twenty chars"), id),
            "exactly twenty chars (01234567)"
        );
        assert_eq!(
            parent_title(Some("a subject longer than twenty"), id),
            "a subject longer tha... (01234567)"
        );
        assert_eq!(parent_title(None, id), "(01234567)");
    }

    #[test]
    fn finished_buttons_rules() {
        assert_eq!(
            finished_buttons(false, false),
            ["Show Log", "Push", "Restart Rebase"]
        );
        assert_eq!(finished_buttons(false, true), ["Show Log", "Push"]);
    }

    #[test]
    fn restart_drops_the_upstream_and_keeps_force() {
        let inv = Invocation::new("rebase")
            .with("upstream", "origin/main")
            .with_switch("force")
            .with_paths(["/r"]);
        let next = restart_invocation(&inv);
        assert_eq!(next.get("upstream"), None);
        assert!(next.has("force"));
        assert_eq!(next.command, "rebase");
        assert!(next.has("path"));
    }

    #[test]
    fn moving_blocks() {
        let mut s = vec![step("a", 1), step("b", 1), step("c", 1), step("d", 1)];
        let ids = |s: &[Step]| s.iter().map(|x| x.id.clone()).collect::<Vec<_>>().join("");
        assert_eq!(move_rows(&mut s, &[1, 2], -1, false), [0, 1]);
        assert_eq!(ids(&s), "bcad");
        assert_eq!(move_rows(&mut s, &[0, 1], 1, false), [1, 2]);
        assert_eq!(ids(&s), "abcd");
        assert_eq!(move_rows(&mut s, &[0], 1, true), [3]);
        assert_eq!(ids(&s), "bcda");
        assert_eq!(move_rows(&mut s, &[3], -1, true), [0]);
        assert_eq!(ids(&s), "abcd");
        assert_eq!(move_rows(&mut s, &[0], -1, false), [0]);
    }

    /// A repo with two commits on `main` and `f.txt` modified in the working tree.
    fn dirty_repo() -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        for c in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.name", "T"],
            vec!["config", "user.email", "t@e"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            git.run(c).unwrap();
        }
        for (text, msg) in [("1\n", "one"), ("2\n", "two")] {
            std::fs::write(dir.path().join("f.txt"), text).unwrap();
            git.run(["add", "f.txt"]).unwrap();
            git.run(["commit", "-qm", msg]).unwrap();
        }
        std::fs::write(dir.path().join("f.txt"), "changed\n").unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn autostash_failure_stops_the_start() {
        let (dir, repo) = dirty_repo();
        let git = repo.git();
        git.run(["config", "rebase.autostash", "true"]).unwrap();
        let head = repo.rev_parse("HEAD").unwrap();
        // A held index lock makes `git stash` fail.
        std::fs::write(repo.git_dir().join("index.lock"), "").unwrap();
        assert!(matches!(
            stash_gate(&repo, false, Stashed::No),
            StashGate::Failed(_)
        ));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
            "changed\n"
        );
        assert_eq!(repo.rev_parse("HEAD").unwrap(), head);
        std::fs::remove_file(repo.git_dir().join("index.lock")).unwrap();
        assert_eq!(git.run(["stash", "list"]).unwrap().trim(), "");
    }

    #[test]
    fn stash_gate_decides_before_the_hook() {
        let (_d, repo) = dirty_repo();
        // Not autostash: the user is asked, and nothing is stashed yet.
        assert!(matches!(
            stash_gate(&repo, false, Stashed::No),
            StashGate::Ask
        ));
        // A stash already held is kept, whatever the tree looks like.
        assert!(matches!(
            stash_gate(&repo, false, Stashed::Asked),
            StashGate::Go(Stashed::Asked)
        ));
        repo.git()
            .run(["config", "rebase.autostash", "true"])
            .unwrap();
        // Autostash does not apply to cherry-pick mode.
        assert!(matches!(
            stash_gate(&repo, true, Stashed::No),
            StashGate::Ask
        ));
        assert!(matches!(
            stash_gate(&repo, false, Stashed::No),
            StashGate::Go(Stashed::Auto)
        ));
        assert_eq!(
            repo.git().run(["stash", "list"]).unwrap().lines().count(),
            1
        );
        // The tree is clean now.
        assert!(matches!(
            stash_gate(&repo, false, Stashed::No),
            StashGate::Go(Stashed::No)
        ));
    }

    #[test]
    fn stash_pop_reports_a_git_that_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        assert!(stash_pop(&dir.path().join("does-not-exist")).is_err());
    }

    #[test]
    fn stash_pop_reports_a_conflict() {
        let (dir, repo) = dirty_repo();
        let git = repo.git();
        stash(dir.path()).unwrap();
        std::fs::write(dir.path().join("f.txt"), "other\n").unwrap();
        git.run(["commit", "-qam", "other"]).unwrap();
        assert!(stash_pop(dir.path()).is_err());
        assert_eq!(git.run(["stash", "list"]).unwrap().lines().count(), 1);
    }

    #[test]
    fn close_restores_the_stash() {
        assert_eq!(close_stash(Stashed::Auto), CloseStash::PopThenClose);
        assert_eq!(close_stash(Stashed::Asked), CloseStash::AskThenClose);
        assert_eq!(close_stash(Stashed::No), CloseStash::Close);
    }

    /// main: a-b (and "main t2" with `conflict`, so t2 conflicts);
    /// topic (from a): t1 t2 t3, each touching its own file. `topic` is checked out.
    fn topic_repo(conflict: bool) -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        for c in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.name", "T"],
            vec!["config", "user.email", "t@e"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            git.run(c).unwrap();
        }
        let commit = |file: &str, text: &str, msg: &str| {
            std::fs::write(dir.path().join(file), text).unwrap();
            git.run(["add", file]).unwrap();
            git.run(["commit", "-qm", msg]).unwrap();
        };
        commit("a.txt", "a\n", "a");
        git.run(["checkout", "-qb", "topic"]).unwrap();
        commit("t1.txt", "1\n", "t1");
        commit("t2.txt", "2\n", "t2");
        commit("t3.txt", "3\n", "t3");
        git.run(["checkout", "-q", "main"]).unwrap();
        commit("b.txt", "b\n", "b");
        if conflict {
            commit("t2.txt", "main\n", "main t2");
        }
        git.run(["checkout", "-q", "topic"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    /// Pick every commit of `main..topic` onto `main`.
    fn topic_plan(repo: &Repo) -> Plan {
        Plan {
            branch: Some("topic".into()),
            onto: "main".into(),
            steps: engine::rebase_steps(repo, "main", "topic", false).unwrap(),
            ..Default::default()
        }
    }

    fn subjects(repo: &Repo, range: &str) -> Vec<String> {
        repo.git()
            .run(["log", "--reverse", "--format=%s", range])
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn close_while_stopped_asks_then_restores_the_repository() {
        let (dir, repo) = topic_repo(true);
        let git = repo.git();
        git.run(["config", "rebase.autostash", "true"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        let tip = repo.rev_parse("topic").unwrap();

        let stashed = match stash_gate(&repo, false, Stashed::No) {
            StashGate::Go(s) => s,
            _ => panic!("the stash gate did not stash"),
        };
        assert_eq!(stashed, Stashed::Auto);
        let mut seq = Sequencer::start(&repo, topic_plan(&repo)).unwrap();
        let flag = AtomicBool::new(false);
        match drive(dir.path(), &mut seq, Job::Run, &flag, &mut |_| {}) {
            Driven::Stopped(Stop::Conflict { index: 1, .. }) => {}
            other => panic!("{other:?}"),
        }

        assert_eq!(
            close_step(Stage::Stopped, false, false),
            CloseStep::ConfirmAbort
        );
        match drive(dir.path(), &mut seq, Job::Abort, &flag, &mut |_| {}) {
            Driven::Aborted => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(close_stash(stashed), CloseStash::PopThenClose);
        stash_pop(dir.path()).unwrap();

        assert_eq!(repo.rev_parse("topic").unwrap(), tip);
        assert_eq!(repo.current_branch().unwrap().as_deref(), Some("topic"));
        assert!(!repo.git_dir().join(engine::ACTIVE_MARKER).exists());
        assert!(!repo.git_dir().join("CHERRY_PICK_HEAD").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "changed\n"
        );
        assert_eq!(git.run(["stash", "list"]).unwrap().trim(), "");
    }

    #[test]
    fn auto_skip_note_stays_in_the_log() {
        let (_dir, repo) = topic_repo(false);
        let mut seq = Sequencer::start(&repo, topic_plan(&repo)).unwrap();
        let id = "0123456789abcdef";
        let line = note_auto_skip(&mut seq, id);
        assert_eq!(line, "Skipped 01234567 (do the same for the rest).");
        assert_eq!(seq.log.last(), Some(&line));
        seq.abort(&repo).unwrap();
    }

    #[test]
    fn close_step_rules() {
        use CloseStep::*;
        assert_eq!(close_step(Stage::Choose, false, false), Close);
        assert_eq!(close_step(Stage::Finished, false, false), Close);
        assert_eq!(close_step(Stage::Aborted, false, false), Close);
        assert_eq!(close_step(Stage::Stopped, false, false), ConfirmAbort);
        assert_eq!(close_step(Stage::Running, false, false), ConfirmStop);
        assert_eq!(close_step(Stage::Running, true, false), Wait);
        assert_eq!(close_step(Stage::Stopped, false, true), CloseAnyway);
    }

    #[test]
    fn abort_flag_stops_a_run_and_aborts() {
        let (dir, repo) = topic_repo(false);
        let tip = repo.rev_parse("topic").unwrap();
        let mut seq = Sequencer::start(&repo, topic_plan(&repo)).unwrap();
        let flag = AtomicBool::new(false);
        let mut calls = 0;
        let driven = drive(dir.path(), &mut seq, Job::Run, &flag, &mut |_| {
            calls += 1;
            if calls == 2 {
                flag.store(true, Ordering::SeqCst);
            }
        });
        assert_eq!(calls, 2);
        match driven {
            Driven::Aborted => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(repo.rev_parse("topic").unwrap(), tip);
        assert_eq!(repo.current_branch().unwrap().as_deref(), Some("topic"));
        assert!(!engine::is_active(&repo));
    }

    #[test]
    fn report_is_called_per_step() {
        let (dir, repo) = topic_repo(false);
        let mut seq = Sequencer::start(&repo, topic_plan(&repo)).unwrap();
        let flag = AtomicBool::new(false);
        let mut calls = 0;
        let driven = drive(dir.path(), &mut seq, Job::Run, &flag, &mut |_| calls += 1);
        assert_eq!(calls, 3);
        match driven {
            Driven::Finished => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(subjects(&repo, "main..topic"), ["t1", "t2", "t3"]);
        assert_eq!(repo.current_branch().unwrap().as_deref(), Some("topic"));
    }

    #[test]
    fn start_cancelled_before_start_leaves_the_branch() {
        let (dir, repo) = topic_repo(false);
        repo.git()
            .run(["config", "rebase.autostash", "true"])
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        let tip = repo.rev_parse("topic").unwrap();
        let flag = AtomicBool::new(true);
        let input = StartInput {
            workdir: dir.path().to_owned(),
            cherry_pick: false,
            stashed: Stashed::No,
            stash_first: false,
            hook_overridden: false,
            refs: Some(("topic".into(), "main".into())),
            onto: false,
            force: false,
            plan: topic_plan(&repo),
        };
        let done = start_job(input, &flag, &mut |_| panic!("no step may run"));
        assert!(matches!(done.started, Started::Cancelled));
        // The stash is held, so closing restores it.
        assert_eq!(done.stashed, Stashed::Auto);
        assert_eq!(repo.rev_parse("HEAD").unwrap(), tip);
        assert_eq!(repo.current_branch().unwrap().as_deref(), Some("topic"));
        assert!(!engine::is_active(&repo));
    }

    fn list_key(upstream: &str) -> ListKey {
        ListKey {
            branch: "topic".into(),
            upstream: upstream.into(),
            preserve_merges: false,
            force: false,
        }
    }

    fn listed(key: ListKey, n: usize, condition: Condition) -> Listed {
        Listed {
            key,
            steps: (0..n).map(|i| step(&format!("c{i}"), 1)).collect(),
            entries: HashMap::new(),
            condition,
        }
    }

    #[test]
    fn stale_list_is_not_applied() {
        let now = list_key("main");
        assert!(current_list(&now, listed(list_key("old"), 2, Condition::Normal)).is_none());
        let mut other = list_key("main");
        other.force = true;
        assert!(current_list(&now, listed(other, 2, Condition::Normal)).is_none());
        assert!(current_list(&now, listed(list_key("main"), 2, Condition::Normal)).is_some());
    }

    #[test]
    fn onto_text_changes_only_the_status() {
        let ff = listed(list_key("main"), 2, Condition::FastForward);
        assert_eq!(
            choose_status(&ff, false),
            (
                "Fast-forward: \"topic\" will be moved to \"main\".".to_owned(),
                true
            )
        );
        assert_eq!(
            choose_status(&ff, true),
            (
                "2 commit(s) will be rebased onto \"main\".".to_owned(),
                true
            )
        );
        let empty = listed(list_key("main"), 0, Condition::FastForward);
        assert!(choose_status(&empty, false).1);
        assert!(!choose_status(&empty, true).1);
        let up_to_date = listed(list_key("main"), 0, Condition::UpToDate);
        assert_eq!(
            choose_status(&up_to_date, false),
            ("Current branch is up to date.".to_owned(), false)
        );
    }

    #[test]
    fn a_failed_start_is_shown_even_after_abort_was_asked() {
        let (dir, repo) = topic_repo(false);
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        // A held index lock makes `git stash` fail.
        std::fs::write(repo.git_dir().join("index.lock"), "").unwrap();
        let input = StartInput {
            workdir: dir.path().to_owned(),
            cherry_pick: false,
            stashed: Stashed::No,
            stash_first: true,
            hook_overridden: false,
            refs: Some(("topic".into(), "main".into())),
            onto: false,
            force: false,
            plan: topic_plan(&repo),
        };
        let done = start_job(input, &AtomicBool::new(true), &mut |_| {});
        assert!(matches!(done.started, Started::StashFailed(_)));
        assert_eq!(done.stashed, Stashed::No);
    }

    #[test]
    fn a_yes_after_the_last_check_still_aborts() {
        let stop = || {
            Driven::Stopped(Stop::Failed {
                index: 0,
                output: String::new(),
            })
        };
        assert!(abort_late(&stop(), true));
        assert!(!abort_late(&stop(), false));
        assert!(abort_late(&Driven::Failed("x".into()), true));
        assert!(abort_late(&Driven::FinishFailed("x".into()), true));
        // A finished rebase cannot be undone from the dialog.
        assert!(!abort_late(&Driven::Finished, true));
        assert!(!abort_late(&Driven::Aborted, true));
    }

    #[test]
    fn abort_failed_text_says_what_is_left() {
        assert_eq!(
            abort_failed_text("boom", Some("topic"), "abc1234", true),
            "Aborting failed: boom\n\
             The repository is still in the middle of the rebase. topic has not been \
             restored, and HEAD is at abc1234.\n\
             Your local changes are stashed. Close anyway keeps them in the stash list."
        );
        assert_eq!(
            abort_failed_text("boom", None, "abc1234", false),
            "Aborting failed: boom\n\
             The repository is still in the middle of the cherry-pick. HEAD is at abc1234."
        );
    }

    #[test]
    fn after_fetch_post_buttons() {
        assert_eq!(
            finished_buttons(true, false),
            ["Show log", "Push...", "Send Mail...", "Rebase..."]
        );
        assert_eq!(
            format_patch_args(Path::new("/w"), "remotes/origin/main", "topic"),
            [
                "format-patch",
                "-o",
                "/w",
                "--end-of-options",
                "remotes/origin/main..topic"
            ]
        );
        let inv = Invocation::new("rebase")
            .with_paths([PathBuf::from("/w")])
            .with("upstream", "FETCH_HEAD")
            .with_switch("afterfetch")
            .with_switch("autostart");
        let again = again_invocation(&inv, Path::new("/w"));
        assert_eq!(again.to_args(), inv.to_args());
        assert!(!again.has("preservemerges"));
    }

    #[test]
    fn rebase_condition() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        git.run(["commit", "-q", "--allow-empty", "-m", "a"])
            .unwrap();
        git.run(["branch", "old"]).unwrap();
        git.run(["commit", "-q", "--allow-empty", "-m", "b"])
            .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        assert_eq!(
            condition(&repo, "old", "main", false),
            Condition::FastForward
        );
        assert_eq!(condition(&repo, "main", "old", false), Condition::UpToDate);
        assert_eq!(condition(&repo, "main", "old", true), Condition::Normal);
    }
}
