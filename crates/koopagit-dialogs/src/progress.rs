//! `CProgressDlg`: run git commands, stream output, offer post-command buttons.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use koopagit_core::commands::ResetType;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::gitrun::{RunResult, Runner};
use crate::output::{OutputBuffer, output_limit};
use crate::{ProgressDialog, spawn_launcher};

/// `/closeonend:N` of this process's command line (`None` when absent).
static COMMAND_LINE: OnceLock<Option<CloseOnEnd>> = OnceLock::new();

/// Records `/closeonend:N` from the process's command line. The first call
/// wins; later calls are ignored.
pub fn set_command_line_close_on_end(v: Option<CloseOnEnd>) {
    let _ = COMMAND_LINE.set(v);
}

/// The auto-close mode a progress window uses unless its caller forces one:
/// `/closeonend:N`, else "Autoclose Git.exe dialog" (`AutoCloseGitProgress`).
/// The settings file is read each time, as upstream's constructor reads the
/// registry, so a change in Settings applies to the next window.
pub fn default_close_on_end() -> CloseOnEnd {
    CloseOnEnd::choose(
        COMMAND_LINE.get().copied().flatten(),
        Settings::load_default().dword(koopagit_core::settings::keys::AUTO_CLOSE_GIT_PROGRESS, 0),
    )
}

/// When a post-command button is offered.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Success,
    Failure,
    Always,
    /// On failure when the git output contains this text (e.g. `! [rejected]`).
    FailureWith(&'static str),
    /// On failure when the git output does not contain this text.
    FailureWithout(&'static str),
    /// On success when the check holds after git ended.
    SuccessIf(Check),
    /// On failure when the check holds after git ended.
    FailureIf(Check),
}

impl When {
    /// Whether a button of this kind shows after a run that ended `ok` with
    /// `output`. A [`Check`] that was not asked counts as not holding.
    pub fn matches(&self, ok: bool, output: &str) -> bool {
        shows(self, ok, output, &Facts::default())
    }
}

/// A question about the repository, asked on the job's thread after the commands
/// (upstream's `m_PostCmdCallback` reads the repository when git ends).
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// HEAD is on a branch (not detached, not unborn).
    OnBranch,
    /// The index has unmerged entries (`git diff --name-only --diff-filter=U` is not empty).
    Conflicts,
    /// The ref's id differs from `before` (`None`: the ref did not exist).
    RefChanged {
        name: String,
        before: Option<String>,
    },
    /// `<git dir>/BISECT_START` exists.
    Bisecting,
}

impl Check {
    /// Asks the repository `git` runs in.
    pub fn eval(&self, git: &Git) -> bool {
        let ok = |args: &[&str]| git.output(args).is_ok_and(|o| o.success());
        match self {
            Check::OnBranch => {
                ok(&["symbolic-ref", "-q", "HEAD"]) && ok(&["rev-parse", "--verify", "-q", "HEAD"])
            }
            Check::Conflicts => git
                .output(["diff", "--name-only", "--diff-filter=U"])
                .is_ok_and(|o| o.success() && !o.stdout.trim().is_empty()),
            Check::RefChanged { name, before } => ref_id(git, name) != *before,
            Check::Bisecting => git
                .output(["rev-parse", "--git-dir"])
                .ok()
                .filter(|o| o.success())
                .is_some_and(|o| {
                    git.workdir()
                        .join(o.stdout.trim())
                        .join("BISECT_START")
                        .exists()
                }),
        }
    }
}

/// The id `name` points to, `None` when the ref does not exist.
pub fn ref_id(git: &Git, name: &str) -> Option<String> {
    git.output(["rev-parse", "--verify", "-q", name])
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_owned())
        .filter(|id| !id.is_empty())
}

/// The answers to the [`Check`]s a job asked when git ended.
#[derive(Debug, Clone, Default)]
pub struct Facts(Vec<(Check, bool)>);

impl Facts {
    /// Facts with fixed answers (tests).
    pub fn of(answers: impl IntoIterator<Item = (Check, bool)>) -> Self {
        Facts(answers.into_iter().collect())
    }

    /// Whether `check` held; a check never asked counts as not holding.
    pub fn holds(&self, check: &Check) -> bool {
        self.0.iter().any(|(c, held)| c == check && *held)
    }

    /// Asks `check` unless it was asked already.
    fn ask(&mut self, check: &Check, git: &Git) -> bool {
        if let Some((_, held)) = self.0.iter().find(|(c, _)| c == check) {
            return *held;
        }
        let held = check.eval(git);
        self.0.push((check.clone(), held));
        held
    }

    /// Asks the check of `when` if the button could show with this result.
    fn ask_for(&mut self, when: &When, ok: bool, git: &Git) {
        match when {
            When::SuccessIf(c) if ok => {
                self.ask(c, git);
            }
            When::FailureIf(c) if !ok => {
                self.ask(c, git);
            }
            _ => {}
        }
    }
}

/// Whether a button (or end notice) with `when` shows after a job that ended
/// with `ok`, output `text` and the repository answers `facts`.
pub fn shows(when: &When, ok: bool, text: &str, facts: &Facts) -> bool {
    match when {
        When::Always => true,
        When::Success => ok,
        When::Failure => !ok,
        When::FailureWith(needle) => !ok && text.contains(needle),
        When::FailureWithout(needle) => !ok && !text.contains(needle),
        When::SuccessIf(c) => ok && facts.holds(c),
        When::FailureIf(c) => !ok && facts.holds(c),
    }
}

/// The job's result after [`EndRules::fail_if`]: a success whose check held
/// is a failure (`m_PostExecCallback`).
pub fn ends_ok(ok: bool, fail_if: bool) -> bool {
    ok && !fail_if
}

/// What happens when the job's commands have ended.
#[derive(Debug, Clone, Default)]
pub struct EndRules {
    /// Runs every command even after one fails, and ends with one result line
    /// instead of one per command (`LFSSetLockedProgressCommand`).
    pub keep_going: bool,
    /// Started on the UI thread when the job succeeds and was not aborted,
    /// before the window can close on its own.
    pub launch_on_success: Option<Invocation>,
    /// On success, when this check holds, the job ends as a failure and this line is added.
    pub fail_if: Option<(Check, &'static str)>,
    /// Shown in a message box when the job ends and the rule's `When` holds.
    pub notice: Option<EndNotice>,
}

/// An information box the window shows when the job ends
/// (`CMessageBox::ShowCheck` in a post-command callback).
#[derive(Debug, Clone)]
pub struct EndNotice {
    pub when: When,
    pub text: String,
    /// The settings key that hides the box once the user checked "Do not show again".
    pub hide_key: &'static str,
}

/// A post-command button that runs in the progress window's own process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAction {
    /// `CAppUtils::GitReset(rev, type)`: the Reset dialog on `rev`.
    Reset { rev: String, reset_type: ResetType },
    /// `CAppUtils::ExploreTo(path)`.
    ExploreTo(PathBuf),
}

/// A post-command button. Clicking it launches another `/command:`, or, when
/// `git` is non-empty, runs those git command lines in a new progress window
/// (e.g. Merge's "Remove branch": `git branch -D -- <b>`), or, when `local` is
/// set, runs that action in this process, or starts `job`, or runs this
/// window's job again (`rerun`).
#[derive(Debug, Clone)]
pub struct PostAction {
    pub label: String,
    pub when: When,
    pub invocation: Invocation,
    pub git: Vec<Vec<String>>,
    /// Builds the follow-up window's git commands on its worker thread when the
    /// button is clicked (e.g. "Add as Symlink" hashes its files then).
    pub prepare: Option<Prepare>,
    /// Further commands the button launches after `invocation` (Revert's
    /// "Handle submodules" opens one Submodule Diff per submodule).
    pub more: Vec<Invocation>,
    /// Runs in this process instead of launching `invocation`.
    pub local: Option<LocalAction>,
    /// A whole job, with its own buttons and end rules, started in a new window.
    pub job: Option<Box<ProgressJob>>,
    /// Starts this window's job again in a new window.
    pub rerun: bool,
}

/// Builds git command lines from a file list; an `Err` is shown as the output.
pub type PrepareFn = fn(&Git, &[String]) -> Result<Vec<Vec<String>>, String>;

/// A first step of a [`ProgressJob`] that makes its git commands on the job's
/// worker thread before they run.
#[derive(Debug, Clone)]
pub struct Prepare {
    pub build: PrepareFn,
    pub files: Vec<String>,
}

impl PostAction {
    /// A button that launches `invocation`.
    pub fn launch(label: &str, when: When, invocation: Invocation) -> Self {
        PostAction {
            label: label.to_owned(),
            when,
            invocation,
            git: Vec::new(),
            prepare: None,
            more: Vec::new(),
            local: None,
            job: None,
            rerun: false,
        }
    }

    pub fn on_success(label: &str, invocation: Invocation) -> Self {
        Self::launch(label, When::Success, invocation)
    }

    pub fn on_failure(label: &str, invocation: Invocation) -> Self {
        Self::launch(label, When::Failure, invocation)
    }

    /// A button that runs `action` in this process.
    pub fn local(label: &str, when: When, action: LocalAction) -> Self {
        PostAction {
            local: Some(action),
            ..Self::launch(label, when, Invocation::new("about"))
        }
    }

    /// A button that runs git commands in-process instead of launching a command.
    pub fn git(label: &str, when: When, commands: Vec<Vec<String>>) -> Self {
        PostAction {
            git: commands,
            ..Self::launch(label, when, Invocation::new("about"))
        }
    }

    /// A button that opens a progress window whose commands `prepare` builds there.
    pub fn prepared(label: &str, when: When, prepare: Prepare) -> Self {
        PostAction {
            prepare: Some(prepare),
            ..Self::launch(label, when, Invocation::new("about"))
        }
    }

    /// A button that starts `job` in a new progress window, with its own
    /// buttons and end rules (Switch's "Checkout with merge").
    pub fn job(label: &str, when: When, job: ProgressJob) -> Self {
        PostAction {
            job: Some(Box::new(job)),
            ..Self::launch(label, when, Invocation::new("about"))
        }
    }

    /// A button that runs this window's job again in a new window (Reset's "Retry").
    pub fn rerun(label: &str, when: When) -> Self {
        PostAction {
            rerun: true,
            ..Self::launch(label, when, Invocation::new("about"))
        }
    }
}

/// The caption a post-command button has upstream, with its `&` access key
/// (shell string table IDS_MENU*, IDS_MSGBOX_RETRY, ...; ProgressDlg builds
/// Alt+letter accelerators from them). Labels that already carry `&`, or have
/// no upstream twin, are kept.
fn post_caption(label: &str) -> String {
    if label.contains('&') {
        return label.to_owned();
    }
    let (base, dots) = match label.strip_suffix("...") {
        Some(b) => (b, "..."),
        None => (label, ""),
    };
    let caption = match base {
        "Commit" => "&Commit",
        "Fetch" => "F&etch",
        "Show log" => "Show &log",
        "Merge" => "&Merge",
        "Pull" => "&Pull",
        "Push" => "Pus&h",
        "Switch/Checkout" => "S&witch/Checkout",
        "Create Tag" => "Create &Tag",
        "Merge unrelated history" => "&Merge unrelated history",
        "Retry" => "&Retry",
        "ReCommit" => "&ReCommit",
        "Remove branch" => "Remove &branch",
        "Clean up" => "&Clean up",
        "Revert" => "Re&vert",
        "Resolve" => "Res&olve",
        "Checkout with merge" => "Checkout with &merge",
        "Stash Pop" => "Stash &Pop",
        "Stash Apply" => "Stash &Apply",
        "SVN DCommit" => "SVN &DCommit",
        _ => base,
    };
    format!("{caption}{dots}")
}

/// What to run in the progress dialog.
#[derive(Debug, Clone)]
pub struct ProgressJob {
    pub title: String,
    pub git: Git,
    /// Command lines (arguments after `git`), run in order; stops at the first failure
    /// unless `keep_going`.
    pub commands: Vec<Vec<String>>,
    pub post_actions: Vec<PostAction>,
    pub close_on_end: CloseOnEnd,
    /// Runs first, on the job's thread, and adds its commands before `commands`.
    pub prepare: Option<Prepare>,
    /// What happens when the commands have ended.
    pub end: EndRules,
}

impl ProgressJob {
    /// The prepared commands followed by `commands`.
    fn all_commands(&self) -> Result<Vec<Vec<String>>, String> {
        let mut all = match &self.prepare {
            Some(p) => (p.build)(&self.git, &p.files)?,
            None => Vec::new(),
        };
        all.extend(self.commands.iter().cloned());
        Ok(all)
    }
}

/// A job whose window is set up and whose thread runs.
struct Started {
    dlg: ProgressDialog,
    success: Arc<Mutex<bool>>,
    runner: Runner,
    thread: JoinHandle<()>,
    output: Arc<Mutex<OutputBuffer>>,
    /// A post-command button closed the window.
    post_clicked: Rc<Cell<bool>>,
}

/// How a blocking run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub ok: bool,
    /// The output window's text after git has exited.
    pub output: String,
    /// A post-command button closed the window.
    pub post_clicked: bool,
}

/// Shows the progress dialog and runs the job. Returns whether every command
/// succeeded, and never before git has exited and been reaped.
pub fn run(job: ProgressJob) -> Result<bool, slint::PlatformError> {
    Ok(run_with_output(job)?.0)
}

/// [`run`], also returning the output window's text after git has exited
/// (`CProgressDlg::m_LogText`).
pub fn run_with_output(job: ProgressJob) -> Result<(bool, String), slint::PlatformError> {
    let ended = run_ended(job)?;
    Ok((ended.ok, ended.output))
}

/// [`run`], also telling whether a post-command button closed the window.
pub fn run_ended(job: ProgressJob) -> Result<Ended, slint::PlatformError> {
    run_inner(job, None)
}

/// [`run`], also calling `on_done(success, output)` in the window's event loop
/// when git has exited, before the post-command buttons show (upstream's
/// `m_PostExecCallback`). The window stays open beside what it starts.
pub fn run_then(
    job: ProgressJob,
    on_done: impl FnOnce(bool, String) + 'static,
) -> Result<Ended, slint::PlatformError> {
    let once = std::cell::RefCell::new(Some(on_done));
    run_inner(
        job,
        Some(Rc::new(move |ok, output| {
            if let Some(f) = once.borrow_mut().take() {
                f(ok, output);
            }
        })),
    )
}

fn run_inner(
    job: ProgressJob,
    on_done: Option<DoneCallback>,
) -> Result<Ended, slint::PlatformError> {
    let Started {
        dlg,
        success,
        runner,
        thread,
        output,
        post_clicked,
    } = start_inner(job, on_done)?;
    let shown = crate::window::run(&dlg, crate::window::names::PROGRESS);
    // The event loop can end for reasons outside this dialog.
    if !thread.is_finished() {
        runner.abort();
    }
    let _ = thread.join();
    shown?;
    let ok = *success.lock().unwrap();
    let text = output.lock().unwrap().text();
    Ok(Ended {
        ok,
        output: text,
        post_clicked: post_clicked.get(),
    })
}

/// The question `CProgressDlg::OnCancel` and `CSyncDlg::OnCancel` ask before
/// stopping git when `ConfirmKillProcess` is on. `proceed` runs on "Yes", or
/// at once when the setting is off. `asking` is set while the question is open.
pub(crate) fn confirm_abort(asking: Rc<Cell<bool>>, proceed: impl FnOnce() + 'static) {
    if !Settings::load_default().bool("ConfirmKillProcess", false) {
        proceed();
        return;
    }
    asking.set(true);
    crate::msgbox::ask_async(
        "KoopaGit",
        "The process is still running.\nAre you sure to abort?",
        &["Yes", "No"],
        move |answer| {
            asking.set(false);
            if answer == Some(0) {
                proceed();
            }
        },
    );
}

/// Abort, Escape while running and the title-bar close while running
/// (`CProgressDlg::OnCancel`): stop git; the window closes once it is reaped.
fn request_abort(weak: &slint::Weak<ProgressDialog>, runner: &Runner, asking: &Rc<Cell<bool>>) {
    let Some(d) = weak.upgrade() else { return };
    if !d.get_running() {
        let _ = d.hide();
        return;
    }
    if d.get_aborting() || asking.get() {
        return;
    }
    let (weak, runner) = (weak.clone(), runner.clone());
    confirm_abort(asking.clone(), move || {
        let Some(d) = weak.upgrade() else { return };
        if d.get_running() {
            d.set_aborting(true);
            runner.abort();
        } else {
            // Git finished while the question was open (`m_bDone`).
            let _ = d.hide();
        }
    });
}

/// Called with the job's result and output when a window has finished, and
/// again after each rerun of it ("Retry").
type DoneCallback = Rc<dyn Fn(bool, String)>;
type DoneCallbacks = std::collections::HashMap<u64, DoneCallback>;

thread_local! {
    static ON_DONE: std::cell::RefCell<DoneCallbacks> = std::cell::RefCell::new(DoneCallbacks::new());
    /// The 100 ms output refresh timer of each running window, by window id.
    static TIMERS: std::cell::RefCell<std::collections::HashMap<u64, slint::Timer>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// How often a window shows new output.
const REFRESH: std::time::Duration = std::time::Duration::from_millis(100);

/// Shows the progress dialog without blocking, for use from inside another
/// dialog's event loop. `on_done` runs on the UI thread when the job has
/// finished, and again each time a "Retry" button runs it again.
pub fn start(
    job: ProgressJob,
    on_done: impl Fn(bool) + 'static,
) -> Result<ProgressDialog, slint::PlatformError> {
    start_shown(job, Some(Rc::new(move |ok, _| on_done(ok))))
}

fn start_shown(
    job: ProgressJob,
    on_done: Option<DoneCallback>,
) -> Result<ProgressDialog, slint::PlatformError> {
    let started = start_inner(job, on_done)?;
    crate::window::show(&started.dlg, crate::window::names::PROGRESS)?;
    Ok(started.dlg)
}

/// Starts a post-command button's job in a new window that stays open on its own.
fn start_follow_up(job: ProgressJob, on_done: Option<DoneCallback>) {
    match start_shown(job, on_done) {
        Ok(d) => crate::keep_alive(d),
        Err(e) => eprintln!("koopagit: {e}"),
    }
}

fn start_inner(
    job: ProgressJob,
    on_done: Option<DoneCallback>,
) -> Result<Started, slint::PlatformError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dlg = ProgressDialog::new()?;
    crate::window::apply_theme(&dlg);
    dlg.set_dialog_title(job.title.clone().into());
    let settings = Settings::load_default();
    let output = Arc::new(Mutex::new(OutputBuffer::new(output_limit(&settings))));
    let log_cap = koopagit_core::actionlog::max_lines(&settings);
    let runner = Runner::new();
    let success = Arc::new(Mutex::new(false));
    if let Some(cb) = on_done.clone() {
        ON_DONE.with(|m| m.borrow_mut().insert(id, cb));
    }

    // Readers only change the buffer; the window shows it at most every 100 ms.
    {
        let weak = dlg.as_weak();
        let output = output.clone();
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, REFRESH, move || {
            let (text, line) = {
                let mut out = output.lock().unwrap();
                (out.take_changed(), out.progress())
            };
            if let (Some(text), Some(d)) = (text, weak.upgrade()) {
                d.set_output(text.into());
                if let Some((label, percent)) = line {
                    d.set_current_line(label.into());
                    if let Some(p) = percent {
                        d.set_percent(p as i32);
                    }
                }
            }
        });
        TIMERS.with(|m| m.borrow_mut().insert(id, timer));
    }

    let asking = Rc::new(Cell::new(false));
    let post_clicked = Rc::new(Cell::new(false));
    {
        let (weak, runner, asking) = (dlg.as_weak(), runner.clone(), asking.clone());
        dlg.on_abort(move || request_abort(&weak, &runner, &asking));
    }
    {
        let (weak, runner) = (dlg.as_weak(), runner.clone());
        dlg.window()
            .on_close_requested(move || match weak.upgrade() {
                Some(d) if d.get_running() => {
                    request_abort(&weak, &runner, &asking);
                    slint::CloseRequestResponse::KeepWindowShown
                }
                _ => slint::CloseRequestResponse::HideWindow,
            });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_close_dialog(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }

    // The buttons the window shows; the job's thread fills it when git ended.
    let shown: Arc<Mutex<Vec<PostAction>>> = Arc::default();
    {
        let weak = dlg.as_weak();
        let post_git = job.git.clone();
        // The job as it was given, for "Retry" (`PostAction::rerun`).
        let again = job.clone();
        let shown = shown.clone();
        let post_clicked = post_clicked.clone();
        dlg.on_post_action(move |i| {
            let Some(a) = shown.lock().unwrap().get(i as usize).cloned() else {
                return;
            };
            post_clicked.set(true);
            if a.rerun {
                start_follow_up(again.clone(), on_done.clone());
            } else {
                run_post_action(&a, &post_git);
            }
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }

    let weak = dlg.as_weak();
    let thread_output = output.clone();
    let thread_success = success.clone();
    let thread_runner = runner.clone();
    let thread = std::thread::spawn(move || {
        let (ok, mut failure) = run_commands(&job, &thread_output, &thread_runner);
        let mut ok = ok && !thread_runner.is_aborted();
        let mut facts = Facts::default();
        if !thread_runner.is_aborted() {
            if let Some((check, line)) = &job.end.fail_if
                && ok
            {
                let held = facts.ask(check, &job.git);
                if held {
                    thread_output.lock().unwrap().push_line(line);
                    failure = (*line).to_owned();
                }
                ok = ends_ok(ok, held);
            }
            for when in job
                .post_actions
                .iter()
                .map(|a| &a.when)
                .chain(job.end.notice.iter().map(|n| &n.when))
            {
                facts.ask_for(when, ok, &job.git);
            }
        }
        *thread_success.lock().unwrap() = ok;
        let text = thread_output.lock().unwrap().text();
        // The action log gets the output window's lines (`CProgressDlg::WriteLog`).
        // A failed write is ignored, as upstream ignores it.
        let _ = koopagit_core::actionlog::append(
            job.git.workdir(),
            &log_lines(&text, thread_runner.is_aborted()),
            log_cap,
        );
        let actions = offered_with(&job.post_actions, ok, &text, &facts);
        let notice = job
            .end
            .notice
            .clone()
            .filter(|n| shows(&n.when, ok, &text, &facts));
        *shown.lock().unwrap() = actions.clone();
        let close = job.close_on_end.closes(ok, !actions.is_empty());
        // The callback is queued apart from the window update, so it runs even when the
        // progress window was closed and dropped before the job ended. When the event loop
        // has already ended, the process is ending and the map goes with it.
        {
            let (runner, success) = (thread_runner.clone(), thread_success.clone());
            let text = text.clone();
            let launch = job.end.launch_on_success.clone();
            let _ = slint::invoke_from_event_loop(move || {
                // Read again here: an abort requested after git exited, but before
                // this end is shown, runs on this thread too and must not be lost.
                let ok = ok && !runner.is_aborted();
                if !ok {
                    *success.lock().unwrap() = false;
                } else if let Some(inv) = &launch {
                    spawn_launcher(inv);
                }
                if let Some(cb) = ON_DONE.with(|m| m.borrow_mut().remove(&id)) {
                    cb(ok, text);
                }
            });
        }
        let _ = weak.upgrade_in_event_loop(move |d| {
            let aborted = thread_runner.is_aborted();
            let ok = ok && !aborted;
            // Dropping the timer stops it; the full text below is the last state.
            TIMERS.with(|m| m.borrow_mut().remove(&id));
            d.set_running(false);
            if aborted {
                // Upstream's Abort closes the dialog once git is stopped.
                let _ = d.hide();
                return;
            }
            d.set_output(text.into());
            d.set_failed(!ok);
            d.set_percent(100);
            d.set_current_line(if ok { "Success".to_owned() } else { failure }.into());
            let (labels, keys) = post_models(&actions);
            d.set_post_actions(labels);
            d.set_post_keys(keys);
            if let Some(n) = notice {
                show_notice(n);
            }
            if close {
                let _ = d.hide();
            }
        });
        // The closure above does not run when the window is already gone; the timer must still stop.
        let _ = slint::invoke_from_event_loop(move || {
            TIMERS.with(|m| m.borrow_mut().remove(&id));
        });
    });

    Ok(Started {
        dlg,
        success,
        runner,
        thread,
        output,
        post_clicked,
    })
}

/// The action log block of a job: the output window's lines, then
/// `User canceled` when the user aborted.
fn log_lines(text: &str, aborted: bool) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if aborted {
        lines.push("User canceled".to_owned());
    }
    lines
}

/// Shows an end notice unless its "Do not show again" setting is on; checking
/// the box and clicking OK turns the setting on.
fn show_notice(n: EndNotice) {
    if Settings::load_default().bool(n.hide_key, false) {
        return;
    }
    let key = n.hide_key;
    crate::msgbox::ask_async_with_check(
        "KoopaGit",
        &n.text,
        &["OK"],
        0,
        Some("Do not show again"),
        move |answer, checked| {
            if answer == Some(0) && checked {
                let mut s = Settings::load_default();
                s.set_bool(key, true);
                let _ = s.save();
            }
        },
    );
}

/// Runs a [`LocalAction`] post button in this process's event loop.
fn run_local(action: &LocalAction, workdir: &std::path::Path) {
    let result = match action {
        LocalAction::Reset { rev, reset_type } => {
            crate::reset::show_with_type(workdir.to_owned(), rev, *reset_type, |_| {})
                .map_err(|e| e.to_string())
        }
        LocalAction::ExploreTo(path) => crate::osopen::explore_to(path).map_err(|e| e.to_string()),
    };
    if let Err(e) = result {
        eprintln!("koopagit: {e}");
    }
}

/// A post-command button's click: runs its local action, launches its
/// command and any further ones, starts its job, or opens a git command
/// window for its `git` or `prepare` commands.
pub(crate) fn run_post_action(a: &PostAction, git: &Git) {
    if let Some(local) = &a.local {
        run_local(local, git.workdir());
        return;
    }
    if let Some(job) = &a.job {
        start_follow_up((**job).clone(), None);
        return;
    }
    if a.git.is_empty() && a.prepare.is_none() {
        spawn_launcher(&a.invocation);
        a.more.iter().for_each(spawn_launcher);
        return;
    }
    let follow_up = ProgressJob {
        title: a.label.replace('&', ""),
        git: git.clone(),
        commands: a.git.clone(),
        post_actions: Vec::new(),
        close_on_end: default_close_on_end(),
        prepare: a.prepare.clone(),
        end: EndRules::default(),
    };
    start_follow_up(follow_up, None);
}

/// The buttons offered at the end of a job: those whose `When` matches the
/// result. `FailureWith` and `FailureWithout` look in `output`.
pub(crate) fn offered(actions: &[PostAction], ok: bool, output: &str) -> Vec<PostAction> {
    offered_with(actions, ok, output, &Facts::default())
}

/// [`offered`], with the repository answers `facts` for the [`Check`]s.
fn offered_with(actions: &[PostAction], ok: bool, output: &str, facts: &Facts) -> Vec<PostAction> {
    actions
        .iter()
        .filter(|a| shows(&a.when, ok, output, facts))
        .cloned()
        .collect()
}

/// The post-command buttons' captions and access letters, for the window.
pub(crate) fn post_models(
    actions: &[PostAction],
) -> (ModelRc<SharedString>, ModelRc<SharedString>) {
    let (labels, keys): (Vec<SharedString>, Vec<SharedString>) = actions
        .iter()
        .map(|a| {
            let (label, key) = crate::msgbox::split_mnemonic(&post_caption(&a.label));
            (
                label.into(),
                key.map(String::from).unwrap_or_default().into(),
            )
        })
        .unzip();
    (
        ModelRc::new(VecModel::from(labels)),
        ModelRc::new(VecModel::from(keys)),
    )
}

/// What the label says when git never ran or never finished.
const FAILED: &str = "Failed";

/// Runs the job's commands. Returns whether all succeeded, and the label's
/// failure text: the failing command's exit, or `Failed` when git never ran.
fn run_commands(
    job: &ProgressJob,
    output: &Arc<Mutex<OutputBuffer>>,
    runner: &Runner,
) -> (bool, String) {
    let fail = || (false, FAILED.to_owned());
    let commands = match job.all_commands() {
        Ok(c) => c,
        Err(e) => {
            output.lock().unwrap().push_line(&e);
            return fail();
        }
    };
    let batch_started = std::time::Instant::now();
    let mut failed = 0usize;
    for args in &commands {
        if runner.is_aborted() {
            return fail();
        }
        output
            .lock()
            .unwrap()
            .push_line(&job.git.command_line(args));
        let started = std::time::Instant::now();
        let cmd = match job.git.command(args) {
            Ok(cmd) => cmd,
            Err(e) => {
                output.lock().unwrap().push_line(&format!("error: {e}"));
                if job.end.keep_going {
                    failed += 1;
                    continue;
                }
                return fail();
            }
        };
        let out = output.clone();
        let code = match runner.run(cmd, move |text| out.lock().unwrap().push_str(text)) {
            RunResult::Exited(code) => code,
            RunResult::NotStarted => return fail(),
            RunResult::SpawnFailed(e) => {
                output.lock().unwrap().push_line(&format!("error: {e}"));
                if job.end.keep_going {
                    failed += 1;
                    continue;
                }
                return fail();
            }
        };
        let ok = code == Some(0);
        if job.end.keep_going {
            failed += usize::from(!ok);
            continue;
        }
        let result = if ok {
            "Success".to_owned()
        } else {
            exit_text(code)
        };
        // "Show git.exe execution timings and timestamp" (ShowGitexeTimings, default on).
        output.lock().unwrap().push_line(&format!(
            "{result} ({} ms @ {})",
            started.elapsed().as_millis(),
            crate::format::now_hms(),
        ));
        if !ok {
            return (false, result);
        }
    }
    if job.end.keep_going {
        output
            .lock()
            .unwrap()
            .push_line(&batch_line(failed, commands.len(), batch_started));
        return if failed == 0 {
            (true, String::new())
        } else {
            fail()
        };
    }
    (true, String::new())
}

/// `git did not exit cleanly (exit code N)`; `?` when git has no exit code.
pub(crate) fn exit_text(code: Option<i32>) -> String {
    format!(
        "git did not exit cleanly (exit code {})",
        code.map_or_else(|| "?".to_owned(), |c| c.to_string())
    )
}

/// The one result line of a `keep_going` job.
fn batch_line(failed: usize, total: usize, started: std::time::Instant) -> String {
    let (ms, time) = (started.elapsed().as_millis(), crate::format::now_hms());
    if failed == 0 {
        format!("Success ({ms} ms @ {time})")
    } else {
        format!("Fail: {failed} of {total} commands did not exit cleanly ({ms} ms @ {time})")
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn action_log_lines_mark_a_cancel() {
        assert_eq!(log_lines("git fetch\nok\n", false), ["git fetch", "ok"]);
        assert_eq!(
            log_lines("git fetch\n", true),
            ["git fetch", "User canceled"]
        );
    }

    use super::*;

    fn two(_: &Git, files: &[String]) -> Result<Vec<Vec<String>>, String> {
        Ok(files
            .iter()
            .map(|f| vec!["add".to_owned(), f.clone()])
            .collect())
    }

    fn broken(_: &Git, _: &[String]) -> Result<Vec<Vec<String>>, String> {
        Err("fatal: no".to_owned())
    }

    #[test]
    fn prepare_step_comes_before_the_commands() {
        let mut job = ProgressJob {
            end: EndRules::default(),
            title: String::new(),
            git: Git::new("."),
            commands: vec![vec!["status".to_owned()]],
            post_actions: vec![],
            close_on_end: CloseOnEnd::Manual,
            prepare: Some(Prepare {
                build: two,
                files: vec!["a".into(), "b".into()],
            }),
        };
        assert_eq!(
            job.all_commands().unwrap(),
            [vec!["add", "a"], vec!["add", "b"], vec!["status"]]
        );
        job.prepare = Some(Prepare {
            build: broken,
            files: vec![],
        });
        assert_eq!(job.all_commands().unwrap_err(), "fatal: no");
        let post = PostAction::prepared(
            "Add as Symlink",
            When::Success,
            job.prepare.clone().unwrap(),
        );
        assert!(post.git.is_empty() && post.prepare.is_some());
    }

    fn keep_going_job(commands: &[&[&str]]) -> ProgressJob {
        ProgressJob {
            title: String::new(),
            git: Git::new("."),
            commands: commands
                .iter()
                .map(|c| c.iter().map(|a| (*a).to_owned()).collect())
                .collect(),
            post_actions: vec![],
            close_on_end: CloseOnEnd::Manual,
            end: EndRules {
                keep_going: true,
                ..EndRules::default()
            },
            prepare: None,
        }
    }

    fn run_text(job: &ProgressJob) -> (bool, String) {
        let output = Arc::new(Mutex::new(OutputBuffer::new(1 << 20)));
        let (ok, _) = run_commands(job, &output, &Runner::new());
        let text = output.lock().unwrap().text();
        (ok, text)
    }

    #[test]
    fn keep_going_runs_every_command_and_prints_one_result_line() {
        let job = keep_going_job(&[
            &["--version"],
            &["rev-parse", "--verify", "no-such-ref-xyz"],
            &["--version"],
        ]);
        let (ok, text) = run_text(&job);
        assert!(!ok);
        assert_eq!(text.matches("git --version").count(), 2, "{text}");
        assert!(text.contains("git rev-parse"), "{text}");
        let results: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("Fail: ") || l.starts_with("Success ("))
            .collect();
        assert_eq!(results.len(), 1, "{text}");
        assert!(results[0].starts_with("Fail: 1 of 3"), "{text}");
        assert!(!text.contains("git did not exit cleanly"), "{text}");

        let (ok, text) = run_text(&keep_going_job(&[&["--version"], &["--version"]]));
        assert!(ok);
        assert_eq!(text.matches("Success (").count(), 1, "{text}");
    }

    #[test]
    fn when_a_button_shows() {
        assert!(When::FailureWithout("CONFLICT").matches(false, "fatal: x"));
        assert!(!When::FailureWithout("CONFLICT").matches(false, "CONFLICT (content)"));
        assert!(!When::FailureWithout("CONFLICT").matches(true, ""));
        assert!(When::FailureWith("CONFLICT").matches(false, "CONFLICT (content)"));
        assert!(When::Always.matches(true, "") && When::Always.matches(false, ""));
        let reset = PostAction::local(
            "Reset",
            When::Success,
            LocalAction::Reset {
                rev: "remotes/origin/main".into(),
                reset_type: ResetType::Hard,
            },
        );
        assert!(reset.git.is_empty() && reset.prepare.is_none() && reset.local.is_some());
    }

    #[test]
    fn post_command_access_keys() {
        assert_eq!(post_caption("Push..."), "Pus&h...");
        assert_eq!(post_caption("Retry"), "&Retry");
        assert_eq!(post_caption("&Commit..."), "&Commit...");
        assert_eq!(post_caption("Pulled Diff"), "Pulled Diff");
        assert_eq!(post_caption("Checkout with merge"), "Checkout with &merge");
        assert_eq!(post_caption("Stash Pop"), "Stash &Pop");
        assert_eq!(post_caption("Stash Apply"), "Stash &Apply");
        assert_eq!(post_caption("SVN DCommit"), "SVN &DCommit");
        assert_eq!(post_caption("Bisect good"), "Bisect good");
    }

    fn stash_changed() -> Check {
        Check::RefChanged {
            name: "refs/stash".into(),
            before: None,
        }
    }

    #[test]
    fn which_buttons_show() {
        let none = Facts::default();
        for ok in [true, false] {
            assert!(shows(&When::Always, ok, "", &none));
            assert_eq!(shows(&When::Success, ok, "", &none), ok);
            assert_eq!(shows(&When::Failure, ok, "", &none), !ok);
        }
        let rejected = When::FailureWith("! [rejected]");
        assert!(shows(&rejected, false, "x ! [rejected] y", &none));
        assert!(!shows(&rejected, false, "x", &none));
        assert!(!shows(&rejected, true, "! [rejected]", &none));
        for check in [
            Check::OnBranch,
            Check::Conflicts,
            stash_changed(),
            Check::Bisecting,
        ] {
            let held = Facts::of([(check.clone(), true)]);
            let not_held = Facts::of([(check.clone(), false)]);
            let on_success = When::SuccessIf(check.clone());
            let on_failure = When::FailureIf(check.clone());
            assert!(shows(&on_success, true, "", &held));
            assert!(!shows(&on_success, true, "", &not_held));
            assert!(!shows(&on_success, true, "", &none));
            assert!(!shows(&on_success, false, "", &held));
            assert!(shows(&on_failure, false, "", &held));
            assert!(!shows(&on_failure, false, "", &not_held));
            assert!(!shows(&on_failure, true, "", &held));
        }
        // A fact about one ref says nothing about another.
        let other = Check::RefChanged {
            name: "refs/stash".into(),
            before: Some("abc".into()),
        };
        assert!(!shows(
            &When::SuccessIf(other),
            true,
            "",
            &Facts::of([(stash_changed(), true)])
        ));
    }

    #[test]
    fn a_success_whose_check_holds_fails() {
        assert!(ends_ok(true, false));
        assert!(!ends_ok(true, true));
        assert!(!ends_ok(false, false));
        assert!(!ends_ok(false, true));
        let rules = EndRules::default();
        assert!(rules.fail_if.is_none() && rules.notice.is_none());
    }

    #[test]
    fn new_kinds_of_buttons() {
        let job = ProgressJob {
            title: "t".into(),
            git: Git::new("."),
            commands: vec![vec!["status".to_owned()]],
            post_actions: vec![],
            close_on_end: CloseOnEnd::Manual,
            prepare: None,
            end: EndRules::default(),
        };
        let again = PostAction::rerun("Retry", When::Failure);
        assert!(again.rerun && again.job.is_none() && again.git.is_empty());
        let follow = PostAction::job("Checkout with merge", When::Failure, job);
        assert!(!follow.rerun && follow.local.is_none());
        assert_eq!(follow.job.unwrap().commands, [vec!["status"]]);
        let pull = PostAction::on_success("Pull", Invocation::new("pull"));
        assert!(!pull.rerun && pull.job.is_none());
    }

    /// A repository with one commit on `main`.
    fn repo() -> (tempfile::TempDir, Git) {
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
        std::fs::write(dir.path().join("f.txt"), "1\n").unwrap();
        git.run(["add", "f.txt"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        (dir, git)
    }

    #[test]
    fn checks_read_the_repository() {
        let (dir, git) = repo();
        assert!(Check::OnBranch.eval(&git));
        assert!(!Check::Conflicts.eval(&git));
        assert!(!Check::Bisecting.eval(&git));

        // Stashing with nothing to stash leaves `refs/stash` alone.
        let before = ref_id(&git, "refs/stash");
        assert_eq!(before, None);
        let changed = Check::RefChanged {
            name: "refs/stash".into(),
            before: before.clone(),
        };
        git.run(["stash", "push"]).unwrap();
        assert!(!changed.eval(&git));
        std::fs::write(dir.path().join("f.txt"), "2\n").unwrap();
        git.run(["stash", "push"]).unwrap();
        assert!(changed.eval(&git));
        let after = Check::RefChanged {
            name: "refs/stash".into(),
            before: ref_id(&git, "refs/stash"),
        };
        assert!(!after.eval(&git));

        git.run(["bisect", "start"]).unwrap();
        assert!(Check::Bisecting.eval(&git));
        git.run(["bisect", "reset"]).unwrap();

        git.run(["checkout", "-q", "--detach"]).unwrap();
        assert!(!Check::OnBranch.eval(&git));
        git.run(["checkout", "-q", "main"]).unwrap();

        // `topic` and `main` both change f.txt.
        git.run(["checkout", "-qb", "topic"]).unwrap();
        std::fs::write(dir.path().join("f.txt"), "topic\n").unwrap();
        git.run(["commit", "-qam", "topic"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("f.txt"), "main\n").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(!git.output(["merge", "topic"]).unwrap().success());
        assert!(Check::Conflicts.eval(&git));
    }

    #[test]
    fn an_unborn_branch_is_not_on_a_branch() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        assert!(!Check::OnBranch.eval(&git));
    }
}
