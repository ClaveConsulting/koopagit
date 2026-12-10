//! `CGitProgressDlg` (`IDD_SVNPROGRESS`): runs Add, Revert or Resolve and
//! shows one `Action | Path` row per path (TortoiseProc/GitProgressDlg.cpp,
//! GitProgressList.cpp, ProgressCommands/*ProgressCommand.cpp).

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use koopagit_core::fileops::ReportedStep;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::gitrun::{RunResult, Runner};
use crate::menus::ActionId;
use crate::menus::progresslist::{ProgressListAction, ProgressRow, menu};
use crate::progress::{
    PostAction, confirm_abort, exit_text, offered, post_models, run_post_action,
};
use crate::rowsel::ListSel;
use crate::{ListProgressDialog, ListProgressRow, spawn_launcher};

/// The word a done path's row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Added,
    Reverted,
    Resolved,
}

impl RowAction {
    pub fn word(self) -> &'static str {
        match self {
            RowAction::Added => "Added",
            RowAction::Reverted => "Reverted",
            RowAction::Resolved => "Resolved",
        }
    }
}

/// What to run in the list window.
#[derive(Debug, Clone)]
pub struct ListJob {
    /// "Add", "Revert" or "Resolve": the command row and the title.
    pub name: &'static str,
    /// The path the window title shows.
    pub title_path: PathBuf,
    pub git: Git,
    /// A `Command | <name>` row first (Add, Revert).
    pub command_row: bool,
    pub action: RowAction,
    /// `Skipped` rows, reported first.
    pub skipped: Vec<String>,
    pub steps: Vec<ReportedStep>,
    /// The info text after success.
    pub info_on_success: &'static str,
    pub post_actions: Vec<PostAction>,
    pub close_on_end: CloseOnEnd,
}

/// A row's colour (`ListProgressRow.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain = 0,
    Command = 1,
    Added = 2,
    Error = 3,
    Success = 4,
    Failure = 5,
}

#[derive(Debug, Clone)]
struct Row {
    action: String,
    path: String,
    kind: Kind,
}

/// What the job thread shares with the window.
#[derive(Debug, Default)]
struct Shared {
    rows: Vec<Row>,
    /// Path rows added so far, for the bar.
    done: usize,
    changed: bool,
}

impl Shared {
    fn push(&mut self, action: &str, path: &str, kind: Kind) {
        self.rows.push(Row {
            action: action.to_owned(),
            path: path.to_owned(),
            kind,
        });
        self.changed = true;
    }

    fn push_path(&mut self, action: &str, path: &str, kind: Kind) {
        self.push(action, path, kind);
        self.done += 1;
    }
}

/// Ctrl+C / Ctrl+Insert: each `(action, path)` as `<action>: <path>\r\n`.
pub fn copy_rows(rows: &[(String, String)]) -> String {
    rows.iter()
        .map(|(action, path)| format!("{action}: {path}\r\n"))
        .collect()
}

/// "Copy to clipboard": the paths joined by `\r\n`, with no line end last.
pub fn copy_paths(paths: &[String]) -> String {
    paths.join("\r\n").trim_end().to_owned()
}

/// A job whose window is set up and whose thread runs.
struct Started {
    dlg: ListProgressDialog,
    success: Arc<Mutex<bool>>,
    runner: Runner,
    thread: JoinHandle<()>,
}

/// Shows the list window and runs the job. Returns whether every step
/// succeeded, and never before git has exited and been reaped.
pub fn run(job: ListJob) -> Result<bool, slint::PlatformError> {
    let Started {
        dlg,
        success,
        runner,
        thread,
    } = start_inner(job, None)?;
    let shown = crate::window::run(&dlg, crate::window::names::LIST_PROGRESS);
    // The event loop can end for reasons outside this dialog.
    if !thread.is_finished() {
        runner.abort();
    }
    let _ = thread.join();
    shown?;
    let ok = *success.lock().unwrap();
    Ok(ok)
}

/// Shows the list window without blocking. `on_done` runs on the UI thread
/// when the job has ended.
pub fn start(
    job: ListJob,
    on_done: impl FnOnce(bool) + 'static,
) -> Result<ListProgressDialog, slint::PlatformError> {
    let started = start_inner(job, Some(Box::new(on_done)))?;
    crate::window::show(&started.dlg, crate::window::names::LIST_PROGRESS)?;
    Ok(started.dlg)
}

type DoneCallbacks = HashMap<u64, Box<dyn FnOnce(bool)>>;

thread_local! {
    static ON_DONE: std::cell::RefCell<DoneCallbacks> = std::cell::RefCell::new(DoneCallbacks::new());
    /// The 100 ms refresh timer of each running window, by window id.
    static TIMERS: std::cell::RefCell<HashMap<u64, slint::Timer>> =
        std::cell::RefCell::new(HashMap::new());
}

/// How often a window shows new rows.
const REFRESH: std::time::Duration = std::time::Duration::from_millis(100);

/// Cancel, Escape and the title-bar close while git runs: ask
/// (`ConfirmKillProcess`), then stop git. With `close`, the window hides once
/// the job has ended; otherwise it stays and shows `User cancelled`.
fn request_abort(
    weak: &slint::Weak<ListProgressDialog>,
    runner: &Runner,
    asking: &Rc<Cell<bool>>,
    close: bool,
) {
    let Some(d) = weak.upgrade() else { return };
    if !d.get_running() {
        if close {
            let _ = d.hide();
        }
        return;
    }
    if asking.get() {
        return;
    }
    if d.get_aborting() {
        // A second request only adds the wish to close.
        if close {
            d.set_close_pending(true);
        }
        return;
    }
    let (weak, runner) = (weak.clone(), runner.clone());
    confirm_abort(asking.clone(), move || {
        let Some(d) = weak.upgrade() else { return };
        if d.get_running() {
            d.set_close_pending(d.get_close_pending() || close);
            d.set_aborting(true);
            runner.abort();
        } else if close {
            let _ = d.hide();
        }
    });
}

fn to_model_rows(rows: &[Row], sel: &ListSel) -> Vec<ListProgressRow> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| ListProgressRow {
            action: r.action.clone().into(),
            path: r.path.clone().into(),
            kind: r.kind as i32,
            selected: sel.is_selected(i),
        })
        .collect()
}

fn start_inner(
    job: ListJob,
    on_done: Option<Box<dyn FnOnce(bool)>>,
) -> Result<Started, slint::PlatformError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dlg = ListProgressDialog::new()?;
    crate::window::apply_theme(&dlg);
    dlg.set_dialog_title(crate::window_title(&job.title_path, job.name).into());
    let shared = Arc::new(Mutex::new(Shared::default()));
    let runner = Runner::new();
    let success = Arc::new(Mutex::new(false));
    if let Some(cb) = on_done {
        ON_DONE.with(|m| m.borrow_mut().insert(id, cb));
    }
    let total = job.skipped.len() + job.steps.iter().map(|s| s.done.len()).sum::<usize>();
    let workdir = job.git.workdir().to_owned();

    let sel = Rc::new(ListSel::default());
    let model = Rc::new(VecModel::<ListProgressRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));
    // Repaints the selection flags in place.
    let paint: Rc<dyn Fn()> = {
        let (model, sel) = (model.clone(), sel.clone());
        Rc::new(move || {
            for i in 0..model.row_count() {
                if let Some(mut r) = model.row_data(i) {
                    let s = sel.is_selected(i);
                    if r.selected != s {
                        r.selected = s;
                        model.set_row_data(i, r);
                    }
                }
            }
        })
    };

    // The job thread only changes `shared`; the window shows it at most every 100 ms.
    {
        let weak = dlg.as_weak();
        let (shared, model, sel) = (shared.clone(), model.clone(), sel.clone());
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, REFRESH, move || {
            let mut sh = shared.lock().unwrap();
            if !std::mem::take(&mut sh.changed) {
                return;
            }
            model.set_vec(to_model_rows(&sh.rows, &sel));
            if let (Some(d), true) = (weak.upgrade(), total > 0) {
                d.set_percent((sh.done * 100 / total) as i32);
            }
        });
        TIMERS.with(|m| m.borrow_mut().insert(id, timer));
    }

    let asking = Rc::new(Cell::new(false));
    {
        let (weak, runner, asking) = (dlg.as_weak(), runner.clone(), asking.clone());
        dlg.on_cancel_job(move || request_abort(&weak, &runner, &asking, false));
    }
    {
        let (weak, runner) = (dlg.as_weak(), runner.clone());
        dlg.window()
            .on_close_requested(move || match weak.upgrade() {
                Some(d) if d.get_running() => {
                    request_abort(&weak, &runner, &asking, true);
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
    {
        let (sel, paint) = (sel.clone(), paint.clone());
        dlg.on_row_clicked(move |row, toggle, range| {
            sel.click(row as usize, toggle, range);
            paint();
        });
    }
    {
        let (sel, paint) = (sel.clone(), paint.clone());
        dlg.on_row_right(move |row| {
            sel.right(row as usize);
            paint();
        });
    }
    {
        let (sel, paint, model) = (sel.clone(), paint.clone(), model.clone());
        dlg.on_key_step(move |delta, extend| {
            sel.key(delta, extend, model.row_count());
            paint();
        });
    }
    {
        let (sel, model) = (sel.clone(), model.clone());
        dlg.on_copy_selection(move || {
            let rows: Vec<(String, String)> = sel
                .sel
                .borrow()
                .to_vec()
                .into_iter()
                .filter_map(|i| model.row_data(i))
                .map(|r| (r.action.to_string(), r.path.to_string()))
                .collect();
            if !rows.is_empty() {
                crate::clipboard::copy(&copy_rows(&rows));
            }
        });
    }
    {
        let (sel, model, weak, workdir) =
            (sel.clone(), model.clone(), dlg.as_weak(), workdir.clone());
        dlg.on_menu_for(move |row| {
            let running = weak.upgrade().is_none_or(|d| d.get_running());
            let (sel2, model, workdir) = (sel.clone(), model.clone(), workdir.clone());
            sel.cache.get(row, move || {
                let rows: Vec<ProgressRow> = sel2
                    .effective(row as usize)
                    .into_iter()
                    .filter_map(|i| model.row_data(i))
                    .map(|r| ProgressRow {
                        file_action: is_file_action(&r.action),
                        is_dir: workdir.join(r.path.as_str()).is_dir(),
                    })
                    .collect();
                menu(running, &rows)
            })
        });
    }
    {
        let (sel, model, workdir) = (sel.clone(), model.clone(), workdir.clone());
        dlg.on_menu_action(move |row, id| {
            let Some(action) = ProgressListAction::from_id(id) else {
                return;
            };
            let paths: Vec<String> = sel
                .effective(row as usize)
                .into_iter()
                .filter_map(|i| model.row_data(i))
                .map(|r| r.path.to_string())
                .collect();
            let first = paths.first().map(|p| workdir.join(p));
            match (action, first) {
                (ProgressListAction::ShowLog, Some(p)) => {
                    spawn_launcher(&Invocation::new("log").with_paths([p]))
                }
                (ProgressListAction::Open, Some(p)) => {
                    let _ = crate::osopen::open(&p);
                }
                (ProgressListAction::OpenWith, Some(p)) => crate::osopen::open_with(&p),
                (ProgressListAction::Explore, Some(p)) => {
                    let _ = crate::osopen::explore_to(&p);
                }
                (ProgressListAction::Copy, _) => {
                    crate::clipboard::copy(&copy_paths(&paths));
                }
                _ => {}
            }
        });
    }

    let weak = dlg.as_weak();
    let thread_shared = shared.clone();
    let thread_success = success.clone();
    let thread_runner = runner.clone();
    let thread = std::thread::spawn(move || {
        let started = Instant::now();
        let ok = run_steps(&job, &thread_shared, &thread_runner);
        let elapsed = started.elapsed().as_millis();
        let errors: String = {
            let mut sh = thread_shared.lock().unwrap();
            sh.push(
                "Finished!",
                &format!(
                    "{} ({elapsed} ms @ {})",
                    if ok { "Success" } else { "Fail" },
                    crate::format::now_hms()
                ),
                if ok { Kind::Success } else { Kind::Failure },
            );
            sh.rows
                .iter()
                .filter(|r| r.kind == Kind::Error)
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        *thread_success.lock().unwrap() = ok;
        let actions = offered(&job.post_actions, ok, &errors);
        let close = job.close_on_end.closes(ok, !actions.is_empty());
        // The callback is queued apart from the window update, so it runs even
        // when the window was closed and dropped before the job ended.
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(cb) = ON_DONE.with(|m| m.borrow_mut().remove(&id)) {
                cb(ok);
            }
        });
        let rows = thread_shared.lock().unwrap().rows.clone();
        let title_path = job.title_path.clone();
        let (name, info, git) = (job.name, job.info_on_success, job.git.clone());
        let _ = weak.upgrade_in_event_loop(move |d| {
            // Dropping the timer stops it; the rows below are the last state.
            TIMERS.with(|m| m.borrow_mut().remove(&id));
            // The same model the menu and copy handlers read.
            let rows_model = d.get_rows();
            if let Some(model) = rows_model
                .as_any()
                .downcast_ref::<VecModel<ListProgressRow>>()
            {
                let last: Vec<ListProgressRow> = rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| ListProgressRow {
                        action: r.action.clone().into(),
                        path: r.path.clone().into(),
                        kind: r.kind as i32,
                        selected: model.row_data(i).is_some_and(|r| r.selected),
                    })
                    .collect();
                model.set_vec(last);
            }
            d.set_running(false);
            // A cancel greyed out the button; as OK it must be clickable again.
            d.set_aborting(false);
            d.set_percent(100);
            let end = if ok { "Finished!" } else { "Failed!" };
            d.set_dialog_title(crate::window_title(&title_path, &format!("{name} {end}")).into());
            d.set_info_text(if ok { info } else { "The operation failed." }.into());
            let (labels, keys) = post_models(&actions);
            d.set_post_actions(labels);
            d.set_post_keys(keys);
            let w = d.as_weak();
            d.on_post_action(move |i| {
                if let Some(a) = actions.get(i as usize) {
                    run_post_action(a, &git);
                    if let Some(d) = w.upgrade() {
                        let _ = d.hide();
                    }
                }
            });
            if close || d.get_close_pending() {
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
    })
}

/// Whether a row's action makes it a file row for the menu.
fn is_file_action(action: &str) -> bool {
    [RowAction::Added, RowAction::Reverted, RowAction::Resolved]
        .iter()
        .any(|a| a.word() == action)
}

/// Adds the command and skipped rows, then runs each step and adds its rows.
/// Returns whether every step succeeded and nobody cancelled.
fn run_steps(job: &ListJob, shared: &Arc<Mutex<Shared>>, runner: &Runner) -> bool {
    {
        let mut sh = shared.lock().unwrap();
        if job.command_row {
            sh.push("Command", job.name, Kind::Command);
        }
        for p in &job.skipped {
            sh.push_path("Skipped", p, Kind::Plain);
        }
    }
    let error = |text: &str| shared.lock().unwrap().push("Error", text, Kind::Error);
    let cancelled = || error("User cancelled");
    let (word, kind) = match job.action {
        RowAction::Added => (job.action.word(), Kind::Added),
        other => (other.word(), Kind::Plain),
    };
    for step in &job.steps {
        if runner.is_aborted() {
            cancelled();
            return false;
        }
        let cmd = match job.git.command(&step.args) {
            Ok(cmd) => cmd,
            Err(e) => {
                error(&e.to_string());
                return false;
            }
        };
        let out = Arc::new(Mutex::new(String::new()));
        let sink = out.clone();
        let result = runner.run(cmd, move |text| sink.lock().unwrap().push_str(text));
        if runner.is_aborted() {
            cancelled();
            return false;
        }
        match result {
            RunResult::Exited(Some(0)) => {
                let mut sh = shared.lock().unwrap();
                for p in &step.done {
                    sh.push_path(word, p, kind);
                }
            }
            RunResult::Exited(code) => {
                let text = out.lock().unwrap().clone();
                let lines: Vec<&str> = text
                    .lines()
                    .map(str::trim_end)
                    .filter(|l| !l.is_empty())
                    .collect();
                if lines.is_empty() {
                    error(&exit_text(code));
                } else {
                    for l in lines {
                        error(l);
                    }
                }
                return false;
            }
            RunResult::NotStarted => {
                cancelled();
                return false;
            }
            RunResult::SpawnFailed(e) => {
                error(&e.to_string());
                return false;
            }
        }
    }
    if runner.is_aborted() {
        cancelled();
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_formats() {
        let rows = [
            ("Added".to_owned(), "a.txt".to_owned()),
            ("Skipped".to_owned(), "b".to_owned()),
        ];
        assert_eq!(copy_rows(&rows), "Added: a.txt\r\nSkipped: b\r\n");
        assert_eq!(copy_rows(&[]), "");
        assert_eq!(
            copy_paths(&["a.txt".to_owned(), "dir/b".to_owned()]),
            "a.txt\r\ndir/b"
        );
        assert_eq!(copy_paths(&["a.txt".to_owned()]), "a.txt");
    }
}
