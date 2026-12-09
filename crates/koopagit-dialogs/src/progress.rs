//! `CProgressDlg`: run git commands, stream output, offer post-command buttons.

use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};

use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::output::{OutputBuffer, output_limit, spawn_reader};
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
}

impl PostAction {
    pub fn on_success(label: &str, invocation: Invocation) -> Self {
        PostAction {
            label: label.to_owned(),
            when: When::Success,
            invocation,
            git: Vec::new(),
        }
    }

    pub fn on_failure(label: &str, invocation: Invocation) -> Self {
        PostAction {
            label: label.to_owned(),
            when: When::Failure,
            invocation,
            git: Vec::new(),
        }
    }

    /// A button that runs git commands in-process instead of launching a command.
    pub fn git(label: &str, when: When, commands: Vec<Vec<String>>) -> Self {
        PostAction {
            label: label.to_owned(),
            when,
            invocation: Invocation::new("about"),
            git: commands,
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
}

struct Shared {
    out: OutputBuffer,
    child: Option<Child>,
    aborted: bool,
}

/// Shows the progress dialog and runs the job. Returns whether every command succeeded.
pub fn run(job: ProgressJob) -> Result<bool, slint::PlatformError> {
    let (dlg, success) = start_inner(job, None)?;
    crate::window::run(&dlg, crate::window::names::PROGRESS)?;
    let ok = *success.lock().unwrap();
    Ok(ok)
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
    let (dlg, _) = start_inner(job, Some(Box::new(on_done)))?;
    crate::window::show(&dlg, crate::window::names::PROGRESS)?;
    Ok(dlg)
}

fn start_inner(
    job: ProgressJob,
    on_done: Option<Box<dyn FnOnce(bool)>>,
) -> Result<(ProgressDialog, Arc<Mutex<bool>>), slint::PlatformError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dlg = ProgressDialog::new()?;
    crate::window::apply_theme(&dlg);
    dlg.set_dialog_title(job.title.clone().into());
    let shared = Arc::new(Mutex::new(Shared {
        out: OutputBuffer::new(output_limit(&Settings::load_default())),
        child: None,
        aborted: false,
    }));
    let success = Arc::new(Mutex::new(false));
    if let Some(cb) = on_done {
        ON_DONE.with(|m| m.borrow_mut().insert(id, cb));
    }

    // Readers only change the buffer; the window shows it at most every 100 ms.
    {
        let weak = dlg.as_weak();
        let shared = shared.clone();
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, REFRESH, move || {
            let text = shared.lock().unwrap().out.take_changed();
            if let (Some(text), Some(d)) = (text, weak.upgrade()) {
                d.set_output(text.into());
            }
        });
        TIMERS.with(|m| m.borrow_mut().insert(id, timer));
    }

    {
        let shared = shared.clone();
        dlg.on_abort(move || {
            let mut s = shared.lock().unwrap();
            s.aborted = true;
            if let Some(c) = s.child.as_mut() {
                let _ = c.kill();
            }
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
    let thread_shared = shared.clone();
    let thread_success = success.clone();
    std::thread::spawn(move || {
        let ok = run_commands(&job, &thread_shared);
        *thread_success.lock().unwrap() = ok;
        let aborted = thread_shared.lock().unwrap().aborted;
        let text = thread_shared.lock().unwrap().out.text();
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
        let _ = weak.upgrade_in_event_loop(move |d| {
            // Dropping the timer stops it; the full text below is the last state.
            TIMERS.with(|m| m.borrow_mut().remove(&id));
            if let Some(cb) = ON_DONE.with(|m| m.borrow_mut().remove(&id)) {
                cb(ok);
            }
            d.set_output(text.into());
            d.set_running(false);
            d.set_failed(!ok);
            d.set_status_text(
                if aborted {
                    "Aborted"
                } else if ok {
                    "Success"
                } else {
                    "Failed"
                }
                .into(),
            );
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
                    if a.git.is_empty() {
                        spawn_launcher(&a.invocation);
                    } else {
                        let follow_up = ProgressJob {
                            title: a.label.replace('&', ""),
                            git: post_git.clone(),
                            commands: a.git.clone(),
                            post_actions: Vec::new(),
                            close_on_end: CloseOnEnd::Manual,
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

    Ok((dlg, success))
}

fn run_commands(job: &ProgressJob, shared: &Arc<Mutex<Shared>>) -> bool {
    for args in &job.commands {
        if shared.lock().unwrap().aborted {
            return false;
        }
        shared
            .lock()
            .unwrap()
            .out
            .push_line(&job.git.command_line(args));
        let started = std::time::Instant::now();
        let mut cmd = job.git.command(args);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                shared.lock().unwrap().out.push_line(&format!("error: {e}"));
                return false;
            }
        };
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|r| {
            let shared = shared.clone();
            spawn_reader(r, move |text| shared.lock().unwrap().out.push_str(text))
        })
        .collect();
        shared.lock().unwrap().child = Some(child);
        for r in readers {
            let _ = r.join();
        }
        let status = shared.lock().unwrap().child.take().map(|mut c| c.wait());
        let code = match status {
            Some(Ok(s)) => s.code(),
            _ => None,
        };
        let ok = code == Some(0);
        // "Show git.exe execution timings and timestamp" (ShowGitexeTimings, default on).
        shared.lock().unwrap().out.push_line(&format!(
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

    #[test]
    fn post_command_access_keys() {
        assert_eq!(post_caption("Push..."), "Pus&h...");
        assert_eq!(post_caption("Retry"), "&Retry");
        assert_eq!(post_caption("&Commit..."), "&Commit...");
        assert_eq!(post_caption("Pulled Diff"), "Pulled Diff");
    }
}
