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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Success,
    Failure,
    Always,
    /// On failure when the git output contains this text (e.g. `! [rejected]`).
    FailureWith(&'static str),
    /// On failure when the git output does not contain this text.
    FailureWithout(&'static str),
}

impl When {
    /// Whether a button of this kind shows after a run that ended `ok` with `output`.
    pub fn matches(self, ok: bool, output: &str) -> bool {
        match self {
            When::Always => true,
            When::Success => ok,
            When::Failure => !ok,
            When::FailureWith(needle) => !ok && output.contains(needle),
            When::FailureWithout(needle) => !ok && !output.contains(needle),
        }
    }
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
/// set, runs that action in this process.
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
            label: label.to_owned(),
            when,
            invocation: Invocation::new("about"),
            git: commands,
            prepare: None,
            more: Vec::new(),
            local: None,
        }
    }

    /// A button that opens a progress window whose commands `prepare` builds there.
    pub fn prepared(label: &str, when: When, prepare: Prepare) -> Self {
        PostAction {
            label: label.to_owned(),
            when,
            invocation: Invocation::new("about"),
            git: Vec::new(),
            prepare: Some(prepare),
            more: Vec::new(),
            local: None,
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
        _ => base,
    };
    format!("{caption}{dots}")
}

/// What to run in the progress dialog.
#[derive(Debug, Clone)]
pub struct ProgressJob {
    pub title: String,
    pub git: Git,
    /// Command lines (arguments after `git`), run in order; stops at the first failure.
    pub commands: Vec<Vec<String>>,
    pub post_actions: Vec<PostAction>,
    pub close_on_end: CloseOnEnd,
    /// Runs first, on the job's thread, and adds its commands before `commands`.
    pub prepare: Option<Prepare>,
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
    let ended = run_inner(job, None)?;
    Ok((ended.ok, ended.output))
}

/// [`run`], also calling `on_done(success, output)` in the window's event loop
/// when git has exited, before the post-command buttons show (upstream's
/// `m_PostExecCallback`). The window stays open beside what it starts.
pub fn run_then(
    job: ProgressJob,
    on_done: impl FnOnce(bool, String) + 'static,
) -> Result<Ended, slint::PlatformError> {
    run_inner(job, Some(Box::new(on_done)))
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

type DoneCallback = Box<dyn FnOnce(bool, String)>;
type DoneCallbacks = std::collections::HashMap<u64, DoneCallback>;

thread_local! {
    static ON_DONE: std::cell::RefCell<DoneCallbacks> = std::cell::RefCell::new(DoneCallbacks::new());
    /// The "a post button was clicked" flag of each window, until its buttons show.
    static POST_CLICKED: std::cell::RefCell<std::collections::HashMap<u64, Rc<Cell<bool>>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// The 100 ms output refresh timer of each running window, by window id.
    static TIMERS: std::cell::RefCell<std::collections::HashMap<u64, slint::Timer>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// How often a window shows new output.
const REFRESH: std::time::Duration = std::time::Duration::from_millis(100);

/// Shows the progress dialog without blocking, for use from inside another
/// dialog's event loop. `on_done` runs on the UI thread when the job has finished.
pub fn start(
    job: ProgressJob,
    on_done: impl FnOnce(bool) + 'static,
) -> Result<ProgressDialog, slint::PlatformError> {
    let started = start_inner(job, Some(Box::new(move |ok, _| on_done(ok))))?;
    crate::window::show(&started.dlg, crate::window::names::PROGRESS)?;
    Ok(started.dlg)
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
    let output = Arc::new(Mutex::new(OutputBuffer::new(output_limit(
        &Settings::load_default(),
    ))));
    let runner = Runner::new();
    let success = Arc::new(Mutex::new(false));
    if let Some(cb) = on_done {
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

    let weak = dlg.as_weak();
    let post_git = job.git.clone();
    let thread_output = output.clone();
    let thread_success = success.clone();
    let thread_runner = runner.clone();
    let thread = std::thread::spawn(move || {
        let (ok, failure) = run_commands(&job, &thread_output, &thread_runner);
        let ok = ok && !thread_runner.is_aborted();
        *thread_success.lock().unwrap() = ok;
        let text = thread_output.lock().unwrap().text();
        let actions = offered(&job.post_actions, ok, &text);
        let close = job.close_on_end.closes(ok, !actions.is_empty());
        // The callback is queued apart from the window update, so it runs even when the
        // progress window was closed and dropped before the job ended. When the event loop
        // has already ended, the process is ending and the map goes with it.
        {
            let (runner, success) = (thread_runner.clone(), thread_success.clone());
            let text = text.clone();
            let _ = slint::invoke_from_event_loop(move || {
                // Read again here: an abort requested after git exited, but before
                // this end is shown, runs on this thread too and must not be lost.
                let ok = ok && !runner.is_aborted();
                if !ok {
                    *success.lock().unwrap() = false;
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
            let w = d.as_weak();
            let clicked = POST_CLICKED.with(|m| m.borrow_mut().remove(&id));
            d.on_post_action(move |i| {
                if let Some(a) = actions.get(i as usize) {
                    if let Some(c) = &clicked {
                        c.set(true);
                    }
                    run_post_action(a, &post_git);
                    if let Some(d) = w.upgrade() {
                        let _ = d.hide();
                    }
                }
            });
            if close {
                let _ = d.hide();
            }
        });
        // The closure above does not run when the window is already gone; the timer must still stop.
        let _ = slint::invoke_from_event_loop(move || {
            TIMERS.with(|m| m.borrow_mut().remove(&id));
            POST_CLICKED.with(|m| m.borrow_mut().remove(&id));
        });
    });

    POST_CLICKED.with(|m| m.borrow_mut().insert(id, post_clicked.clone()));
    Ok(Started {
        dlg,
        success,
        runner,
        thread,
        output,
        post_clicked,
    })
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
/// command and any further ones, or opens a git command window for its
/// `git` or `prepare` commands.
pub(crate) fn run_post_action(a: &PostAction, git: &Git) {
    if let Some(local) = &a.local {
        run_local(local, git.workdir());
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
    };
    if let Err(e) = start(follow_up, |_| {}) {
        eprintln!("koopagit: {e}");
    }
}

/// The buttons offered at the end of a job: those whose `When` matches the
/// result. `FailureWith` and `FailureWithout` look in `output`.
pub(crate) fn offered(actions: &[PostAction], ok: bool, output: &str) -> Vec<PostAction> {
    actions
        .iter()
        .filter(|a| a.when.matches(ok, output))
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
                return fail();
            }
        };
        let out = output.clone();
        let code = match runner.run(cmd, move |text| out.lock().unwrap().push_str(text)) {
            RunResult::Exited(code) => code,
            RunResult::NotStarted => return fail(),
            RunResult::SpawnFailed(e) => {
                output.lock().unwrap().push_line(&format!("error: {e}"));
                return fail();
            }
        };
        let ok = code == Some(0);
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
    (true, String::new())
}

/// `git did not exit cleanly (exit code N)`; `?` when git has no exit code.
pub(crate) fn exit_text(code: Option<i32>) -> String {
    format!(
        "git did not exit cleanly (exit code {})",
        code.map_or_else(|| "?".to_owned(), |c| c.to_string())
    )
}

#[cfg(test)]
mod tests {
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
    }
}
