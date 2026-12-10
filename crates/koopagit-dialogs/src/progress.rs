//! `CProgressDlg`: run git commands, stream output, offer post-command buttons.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::gitrun::{RunResult, Runner};
use crate::output::{OutputBuffer, output_limit};
use crate::{ProgressDialog, spawn_launcher};

/// When a post-command button is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Success,
    Failure,
    Always,
    /// On failure when the git output contains this text (e.g. `! [rejected]`).
    FailureWith(&'static str),
}

/// A post-command button. Clicking it launches another `/command:`, or, when
/// `git` is non-empty, runs those git command lines in a new progress window
/// (e.g. Merge's "Remove branch": `git branch -D -- <b>`).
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
    pub fn on_success(label: &str, invocation: Invocation) -> Self {
        PostAction {
            label: label.to_owned(),
            when: When::Success,
            invocation,
            git: Vec::new(),
            prepare: None,
            more: Vec::new(),
        }
    }

    pub fn on_failure(label: &str, invocation: Invocation) -> Self {
        PostAction {
            label: label.to_owned(),
            when: When::Failure,
            invocation,
            git: Vec::new(),
            prepare: None,
            more: Vec::new(),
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
}

/// Shows the progress dialog and runs the job. Returns whether every command
/// succeeded, and never before git has exited and been reaped.
pub fn run(job: ProgressJob) -> Result<bool, slint::PlatformError> {
    Ok(run_with_output(job)?.0)
}

/// [`run`], also returning the output window's text after git has exited
/// (`CProgressDlg::m_LogText`).
pub fn run_with_output(job: ProgressJob) -> Result<(bool, String), slint::PlatformError> {
    let Started {
        dlg,
        success,
        runner,
        thread,
        output,
    } = start_inner(job, None)?;
    let shown = crate::window::run(&dlg, crate::window::names::PROGRESS);
    // The event loop can end for reasons outside this dialog.
    if !thread.is_finished() {
        runner.abort();
    }
    let _ = thread.join();
    shown?;
    let ok = *success.lock().unwrap();
    let text = output.lock().unwrap().text();
    Ok((ok, text))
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

type DoneCallbacks = std::collections::HashMap<u64, Box<dyn FnOnce(bool)>>;

thread_local! {
    static ON_DONE: std::cell::RefCell<DoneCallbacks> = std::cell::RefCell::new(DoneCallbacks::new());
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
    let started = start_inner(job, Some(Box::new(on_done)))?;
    crate::window::show(&started.dlg, crate::window::names::PROGRESS)?;
    Ok(started.dlg)
}

fn start_inner(
    job: ProgressJob,
    on_done: Option<Box<dyn FnOnce(bool)>>,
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
            let text = output.lock().unwrap().take_changed();
            if let (Some(text), Some(d)) = (text, weak.upgrade()) {
                d.set_output(text.into());
            }
        });
        TIMERS.with(|m| m.borrow_mut().insert(id, timer));
    }

    let asking = Rc::new(Cell::new(false));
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
        let ok = run_commands(&job, &thread_output, &thread_runner);
        let ok = ok && !thread_runner.is_aborted();
        *thread_success.lock().unwrap() = ok;
        let text = thread_output.lock().unwrap().text();
        let actions: Vec<PostAction> = job
            .post_actions
            .iter()
            .filter(|a| match a.when {
                When::Always => true,
                When::Success => ok,
                When::Failure => !ok,
                When::FailureWith(needle) => !ok && text.contains(needle),
            })
            .cloned()
            .collect();
        let close = ok
            && match job.close_on_end {
                CloseOnEnd::Manual => false,
                CloseOnEnd::IfNoOptions => actions.is_empty(),
                CloseOnEnd::IfNoErrors => true,
            };
        // The callback is queued apart from the window update, so it runs even when the
        // progress window was closed and dropped before the job ended. When the event loop
        // has already ended, the process is ending and the map goes with it.
        {
            let (runner, success) = (thread_runner.clone(), thread_success.clone());
            let _ = slint::invoke_from_event_loop(move || {
                // Read again here: an abort requested after git exited, but before
                // this end is shown, runs on this thread too and must not be lost.
                let ok = ok && !runner.is_aborted();
                if !ok {
                    *success.lock().unwrap() = false;
                }
                if let Some(cb) = ON_DONE.with(|m| m.borrow_mut().remove(&id)) {
                    cb(ok);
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
            d.set_status_text(if ok { "Success" } else { "Failed" }.into());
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
            d.set_post_actions(ModelRc::new(VecModel::from(labels)));
            d.set_post_keys(ModelRc::new(VecModel::from(keys)));
            let w = d.as_weak();
            d.on_post_action(move |i| {
                if let Some(a) = actions.get(i as usize) {
                    if a.git.is_empty() && a.prepare.is_none() {
                        spawn_launcher(&a.invocation);
                        a.more.iter().for_each(spawn_launcher);
                    } else {
                        let follow_up = ProgressJob {
                            title: a.label.replace('&', ""),
                            git: post_git.clone(),
                            commands: a.git.clone(),
                            post_actions: Vec::new(),
                            close_on_end: CloseOnEnd::Manual,
                            prepare: a.prepare.clone(),
                        };
                        if let Err(e) = start(follow_up, |_| {}) {
                            eprintln!("koopagit: {e}");
                        }
                    }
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
        });
    });

    Ok(Started {
        dlg,
        success,
        runner,
        thread,
        output,
    })
}

fn run_commands(job: &ProgressJob, output: &Arc<Mutex<OutputBuffer>>, runner: &Runner) -> bool {
    let commands = match job.all_commands() {
        Ok(c) => c,
        Err(e) => {
            output.lock().unwrap().push_line(&e);
            return false;
        }
    };
    for args in &commands {
        if runner.is_aborted() {
            return false;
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
                return false;
            }
        };
        let out = output.clone();
        let code = match runner.run(cmd, move |text| out.lock().unwrap().push_str(text)) {
            RunResult::Exited(code) => code,
            RunResult::NotStarted => return false,
            RunResult::SpawnFailed(e) => {
                output.lock().unwrap().push_line(&format!("error: {e}"));
                return false;
            }
        };
        let ok = code == Some(0);
        // "Show git.exe execution timings and timestamp" (ShowGitexeTimings, default on).
        output.lock().unwrap().push_line(&format!(
            "{} ({} ms @ {})",
            if ok {
                "Success".to_owned()
            } else {
                format!(
                    "git did not exit cleanly (exit code {})",
                    code.map_or_else(|| "?".to_owned(), |c| c.to_string())
                )
            },
            started.elapsed().as_millis(),
            crate::format::now_hms(),
        ));
        if !ok {
            return false;
        }
    }
    true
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
    fn post_command_access_keys() {
        assert_eq!(post_caption("Push..."), "Pus&h...");
        assert_eq!(post_caption("Retry"), "&Retry");
        assert_eq!(post_caption("&Commit..."), "&Commit...");
        assert_eq!(post_caption("Pulled Diff"), "Pulled Diff");
    }
}
