//! `/command:sync` — `CSyncDlg` ("Git Synchronization").
//!
//! Implemented: Local/Remote branch, Remote URL, Force, the Pull split button
//! (Pull, Fetch, Fetch & Rebase, Fetch all refs, Remote Update, Clean up stale
//! remote branches), the Push split button (Push, Push tags), the git output
//! log and the In/Out commit lists. Not implemented: Push notes, Compare tags,
//! Ref List, Submodule/Stash split buttons, Apply/Email Patch (see
//! docs/divergences.md).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use koopagit_core::Repo;
use koopagit_core::afterfetch::{Checks, PullRebase, Step};
use koopagit_core::extras::{ChangedFile, DiffOptions};
use koopagit_core::launcher::Invocation;
use koopagit_core::log::{LogEntry, LogOptions};
use koopagit_core::remote::{SyncOptions, SyncPull, sync_pull, sync_push};
use koopagit_core::settings::Settings;
use koopagit_core::state::RepoState;
use koopagit_core::status::StatusEntry;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::filelist::Item;
use crate::filelist_actions::{FileListEnv, FileListHost, FileListMenu, LateRefresh};
use crate::filelist_columns::ColumnConfig;
use crate::filelist_menu::PopMask;
use crate::gitrun::{RunResult, Runner};
use crate::log_menu::{self, LogMask};
use crate::logactions::LogActions;
use crate::menus::MenuCache;
use crate::output::{OutputBuffer, output_limit};
use crate::refbrowse::{PICK_HEAD, PICK_REMOTE};
use crate::remote_util::{merged, remote_branches_of, save, strings, wd_key};
use crate::selection::{Mods, Selection};
use crate::worker::{Emit, LatestWorker};
use crate::{Context, DialogResult, FileListBridge, SyncCommit, SyncDialog, spawn_launcher};

type Answer = Box<dyn Fn(i32)>;
/// `done`, `refresh`, and the dialog state whose `job` the end clears.
type OnDone = (Box<dyn Fn(bool)>, Rc<dyn Fn()>, Rc<RefCell<State>>);

type AfterWork = Box<dyn FnOnce(Box<dyn std::any::Any + Send>)>;

thread_local! {
    /// Completion handler of the running command (one at a time; the buttons
    /// are disabled while `running`).
    static ON_DONE: RefCell<Option<OnDone>> = const { RefCell::new(None) };
    /// What runs on the UI thread after a [`on_worker`] job, by job id.
    static AFTER_WORK: RefCell<std::collections::HashMap<u64, AfterWork>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Runs `work` on a worker thread, then `then` with its result on the UI thread.
fn on_worker<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let then: AfterWork = Box::new(move |v| {
        if let Ok(v) = v.downcast::<T>() {
            then(*v);
        }
    });
    AFTER_WORK.with(|m| m.borrow_mut().insert(id, then));
    std::thread::spawn(move || {
        let v = work();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(f) = AFTER_WORK.with(|m| m.borrow_mut().remove(&id)) {
                f(Box::new(v));
            }
        });
    });
}

/// The In Commits tab.
const IN_COMMITS_TAB: i32 = 1;

struct State {
    settings: Settings,
    output: Arc<Mutex<OutputBuffer>>,
    /// Shows new output in the Log tab every 100 ms for the window's lifetime.
    _output_timer: slint::Timer,
    pending: Option<Answer>,
    /// The running Pull/Fetch/Push: its runner and thread, until its end
    /// has been handled on the UI thread.
    job: Option<(Runner, JoinHandle<()>)>,
    /// The `ConfirmKillProcess` question is open.
    asking: Rc<Cell<bool>>,
}

/// Escape or the title-bar close while git runs (`CSyncDlg::OnCancel`): stop
/// git; the window closes once it is reaped.
fn request_abort(weak: &slint::Weak<SyncDialog>, state: &Rc<RefCell<State>>) {
    let Some(d) = weak.upgrade() else { return };
    if !d.get_running() {
        let _ = d.hide();
        return;
    }
    let asking = state.borrow().asking.clone();
    if d.get_aborting() || asking.get() {
        return;
    }
    let (weak, state) = (weak.clone(), state.clone());
    crate::progress::confirm_abort(asking, move || {
        let Some(d) = weak.upgrade() else { return };
        let runner = state.borrow().job.as_ref().map(|(r, _)| r.clone());
        match runner {
            Some(runner) if d.get_running() => {
                d.set_aborting(true);
                runner.abort();
            }
            // Git finished while the question was open.
            _ => {
                let _ = d.hide();
            }
        }
    });
}

/// The wait after a keystroke in the Remote Branch box (`IDT_INPUT`).
const INPUT_DELAY: std::time::Duration = std::time::Duration::from_millis(1000);

/// Push menu-button entries (IDS_PROC_SYNC_PUSH, IDS_PROC_SYNC_PUSH_TAGS).
const PUSH_ENTRIES: [&str; 2] = ["Pus&h", "Push ta&gs"];

/// Pull menu-button captions with their `&` access keys (SyncDlg.cpp:1174-1192).
fn pull_caption(kind: SyncPull) -> &'static str {
    match kind {
        SyncPull::Pull => "&Pull",
        SyncPull::Fetch => "Fetc&h",
        SyncPull::FetchRebase => "Fetch && Re&base",
        SyncPull::FetchAllRefs => "Fetch all refs",
        SyncPull::RemoteUpdate => "Remote Update",
        SyncPull::CleanupStale => "Clean up stale remote branches",
    }
}

/// Display labels and lower-case access letters ("" for none).
fn split_captions(captions: &[&str]) -> (Vec<String>, Vec<String>) {
    captions
        .iter()
        .map(|c| {
            let (label, key) = crate::msgbox::split_mnemonic(c);
            (label, key.map(String::from).unwrap_or_default())
        })
        .unzip()
}

fn to_rows(commits: &[LogEntry], sel: &Selection) -> ModelRc<SyncCommit> {
    let rows: Vec<SyncCommit> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| SyncCommit {
            id: c.id.chars().take(8).collect::<String>().into(),
            subject: c.subject.clone().into(),
            author: c.author.name.clone().into(),
            date: crate::format::short_datetime(c.author.time, c.author.offset).into(),
            selected: sel.contains(i),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// One of the In/Out Commits lists (a `CGitLogList` with the default mask).
#[derive(Default)]
struct CommitListState {
    entries: Vec<LogEntry>,
    sel: Selection,
    cache: MenuCache,
}

/// Commits in `exclude..include`, with parents and ref labels for the menu.
fn commits_in(repo: &Repo, exclude: &str, include: &str) -> Vec<LogEntry> {
    repo.log(&LogOptions {
        range: Some(format!("{exclude}..{include}")),
        ..Default::default()
    })
    .unwrap_or_default()
}

/// One In/Out ChangeList tab: its rows and file-list menu.
struct ChangeList {
    items: Rc<RefCell<Vec<Item>>>,
    /// The line counts of `items` (for the header sort).
    stats: Rc<RefCell<HashMap<String, (u32, u32)>>>,
    model: Rc<VecModel<crate::FileRow>>,
    columns: Rc<VecModel<crate::FileColumn>>,
    menu: Rc<FileListMenu>,
    /// `m_Rev1` / `m_Rev2` of the list.
    revs: RefCell<Option<(String, String)>>,
}

impl ChangeList {
    fn new(
        list_id: i32,
        workdir: &std::path::Path,
        refresh: LateRefresh,
        config: ColumnConfig,
    ) -> Self {
        let items: Rc<RefCell<Vec<Item>>> = Rc::default();
        let stats: Rc<RefCell<HashMap<String, (u32, u32)>>> = Rc::default();
        let model = Rc::new(VecModel::<crate::FileRow>::default());
        let columns = Rc::new(VecModel::<crate::FileColumn>::default());
        let resort: LateRefresh = Rc::default();
        let mut env = FileListEnv::working_tree(
            list_id,
            workdir,
            PopMask::SYNC_CHANGELIST,
            &crate::window_title(workdir, "Git Synchronization"),
        );
        // `Init(..., bHasWC = false)` (SyncDlg.cpp:1053-1055, 1102-1104).
        env.has_wc = false;
        let menu = {
            let items = items.clone();
            FileListMenu::new(
                env,
                FileListHost {
                    items: Box::new(move || items.borrow().clone()),
                    model: model.clone(),
                    refresh: Box::new(move || {
                        let f = refresh.borrow().clone();
                        if let Some(f) = f {
                            f();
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
        menu.set_columns(config, false);
        {
            let (items, stats, model) = (items.clone(), stats.clone(), model.clone());
            let weak = Rc::downgrade(&menu);
            *resort.borrow_mut() = Some(Rc::new(move || {
                let Some(menu) = weak.upgrade() else { return };
                let stats = stats.borrow();
                menu.sort(&mut items.borrow_mut(), &stats);
                model.set_vec(
                    items
                        .borrow()
                        .iter()
                        .map(|i| menu.row(i, &stats))
                        .collect::<Vec<_>>(),
                );
            }));
        }
        ChangeList {
            items,
            stats,
            model,
            columns,
            menu,
            revs: RefCell::new(None),
        }
    }

    /// Shows the rows of [`changed_between`]'s result; the menu's "Compare
    /// revisions" uses the same pair.
    fn show(&self, items: Vec<ChangedFile>, revs: Option<(String, String)>) {
        let stats: HashMap<String, (u32, u32)> = items
            .iter()
            .filter(|f| f.has_stat)
            .map(|f| {
                (
                    f.path.clone(),
                    (f.added.unwrap_or(0), f.removed.unwrap_or(0)),
                )
            })
            .collect();
        let mut list: Vec<Item> = items
            .into_iter()
            .map(|f| Item {
                meta: Default::default(),
                entry: StatusEntry {
                    path: f.path,
                    old_path: f.old_path,
                    staged: Some(f.action),
                    unstaged: None,
                },
                checked: false,
                is_dir: f.is_submodule,
                parent_no: 0,
                staging: None,
            })
            .collect();
        self.menu.sort(&mut list, &stats);
        self.model.set_vec(
            list.iter()
                .map(|i| self.menu.row(i, &stats))
                .collect::<Vec<_>>(),
        );
        *self.items.borrow_mut() = list;
        *self.stats.borrow_mut() = stats;
        *self.revs.borrow_mut() = revs.clone();
        self.menu.set_revisions(revs);
        self.menu.after_rebuild();
    }
}

/// `AddDiffFileList(list, rev1, rev2)`: the files changed from `rev2` to
/// `rev1`, with the pair they were compared at.
fn changed_between(
    repo: &Repo,
    rev1: Option<&str>,
    rev2: Option<&str>,
) -> (Vec<ChangedFile>, Option<(String, String)>) {
    match (rev1, rev2) {
        (Some(r1), Some(r2)) => {
            // An error (including a failed index refresh) leaves the list empty.
            let files = repo
                .changed_files(r2, r1, &DiffOptions::default(), false)
                .unwrap_or_default();
            (files, Some((r1.to_owned(), r2.to_owned())))
        }
        _ => (Vec::new(), None),
    }
}

/// What a refresh reads from the window, on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RefreshRequest {
    local_branch: String,
    url: String,
    remote_branch: String,
}

/// Everything a refresh shows, computed on the worker.
struct RefreshResult {
    out_summary: String,
    incoming: Vec<LogEntry>,
    outgoing: Vec<LogEntry>,
    in_files: (Vec<ChangedFile>, Option<(String, String)>),
    out_files: (Vec<ChangedFile>, Option<(String, String)>),
    remote_branches: Vec<String>,
    repo_state: (RepoState, Option<String>),
}

/// The refresh without the window: the In/Out commits and files against
/// the remote branch's tracking ref, and the URL's remote branches. `None`
/// when a newer request is waiting or the repository cannot be opened.
fn compute_refresh(
    workdir: &Path,
    req: &RefreshRequest,
    is_stale: impl Fn() -> bool,
) -> Option<RefreshResult> {
    let repo = Repo::discover(workdir).ok()?;
    let is_named_remote = repo.remotes().contains(&req.url);
    let tracking_ref_exists =
        is_named_remote && repo.has_remote_tracking_ref(&req.url, &req.remote_branch);
    let remote_ref = format!("remotes/{}/{}", req.url, req.remote_branch);
    let ok = !req.remote_branch.is_empty() && tracking_ref_exists;
    let both = ok && !req.local_branch.is_empty();
    if is_stale() {
        return None;
    }
    let incoming = if both {
        commits_in(&repo, &req.local_branch, &remote_ref)
    } else {
        Vec::new()
    };
    if is_stale() {
        return None;
    }
    let outgoing = if both {
        commits_in(&repo, &remote_ref, &req.local_branch)
    } else {
        Vec::new()
    };
    let out_summary = if ok {
        format!(
            "{} commits ahead \"{}/{}\"",
            outgoing.len(),
            req.url,
            req.remote_branch
        )
    } else {
        String::new()
    };
    if is_stale() {
        return None;
    }
    // In: remote vs. the merge base; Out: local vs. the remote (fast
    // forward) or the merge base (SyncDlg.cpp:537, 1436-1442).
    let base = if both {
        merge_base(&repo, &req.local_branch, &remote_ref)
    } else {
        None
    };
    let (in_revs, out_revs) = if both {
        (
            (Some(remote_ref.as_str()), base.as_deref()),
            (Some(req.local_branch.as_str()), base.as_deref()),
        )
    } else {
        ((None, None), (None, None))
    };
    if is_stale() {
        return None;
    }
    let in_files = changed_between(&repo, in_revs.0, in_revs.1);
    if is_stale() {
        return None;
    }
    let out_files = changed_between(&repo, out_revs.0, out_revs.1);
    if is_stale() {
        return None;
    }
    let remote_branches = remote_branches_of(&repo, &req.url);
    let repo_state = (repo.state(), repo.head_id().ok().flatten());
    if is_stale() {
        return None;
    }
    Some(RefreshResult {
        out_summary,
        incoming,
        outgoing,
        in_files,
        out_files,
        remote_branches,
        repo_state,
    })
}

fn merge_base(repo: &Repo, a: &str, b: &str) -> Option<String> {
    repo.git()
        .run(["merge-base", a, b])
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// The Sync window's top after `SyncDialogRandomPos` (`SyncDlg.cpp`): with
/// `seq > 0`, up by `(seq % 5) * 30` logical px; when that leaves the
/// screen's top, 150 px are added back.
pub fn random_pos_y(seq: u32, y: i32, enabled: bool) -> i32 {
    if !enabled || seq == 0 {
        return y;
    }
    let y = y - (seq % 5) as i32 * 30;
    if y < 0 { y + 150 } else { y }
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let repo = &ctx.repo;
    let dlg = SyncDialog::new()?;
    dlg.set_dialog_title(crate::window_title(repo.workdir(), "Git Synchronization").into());

    let locals = repo.local_branches()?;
    let current = repo.current_branch()?;
    dlg.set_local_branches(strings(&locals));
    dlg.set_local_index(
        current
            .as_ref()
            .and_then(|c| locals.iter().position(|l| l == c))
            .unwrap_or(0) as i32,
    );
    let remotes = repo.remotes();
    let urls = merged(
        ctx.settings
            .history(&wd_key(r"History\SyncURL", repo), "url"),
        remotes.iter().cloned(),
    );
    dlg.set_url_items(strings(&urls));
    let tracked = current.as_deref().and_then(|b| repo.tracking_branch(b));
    let url = tracked
        .as_ref()
        .map(|t| t.0.clone())
        .or_else(|| urls.first().cloned())
        .unwrap_or_default();
    dlg.set_url(url.clone().into());
    let rb = tracked
        .map(|t| t.1)
        .or_else(|| current.clone())
        .unwrap_or_default();
    dlg.set_remote_branch(rb.into());

    let labels: Vec<&str> = SyncPull::ALL.iter().map(|p| pull_caption(*p)).collect();
    let (pull, pull_keys) = split_captions(&labels);
    dlg.set_pull_entries(strings(&pull));
    dlg.set_pull_keys(strings(&pull_keys));
    let (push, push_keys) = split_captions(&PUSH_ENTRIES);
    dlg.set_push_entries(strings(&push));
    dlg.set_push_keys(strings(&push_keys));
    let sync_key = wd_key(r"TortoiseProc\Sync", repo);
    dlg.set_pull_choice(
        (ctx.settings.dword(&format!(r"{sync_key}\Pull"), 0) as usize).min(labels.len() - 1) as i32,
    );
    dlg.set_push_choice((ctx.settings.dword(&format!(r"{sync_key}\Push"), 0) as i32).min(1));

    let output = Arc::new(Mutex::new(OutputBuffer::new(output_limit(&ctx.settings))));
    let output_timer = slint::Timer::default();
    {
        let weak = dlg.as_weak();
        let output = output.clone();
        output_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                let text = output.lock().unwrap().take_changed();
                if let (Some(text), Some(d)) = (text, weak.upgrade()) {
                    d.set_output(text.into());
                }
            },
        );
    }
    let state = Rc::new(RefCell::new(State {
        settings: ctx.settings.clone(),
        output,
        _output_timer: output_timer,
        pending: None,
        job: None,
        asking: Rc::new(Cell::new(false)),
    }));
    let workdir = repo.workdir().to_owned();
    let lists: Rc<[RefCell<CommitListState>; 2]> = Rc::new(Default::default());
    let repo_state = Rc::new(RefCell::new((repo.state(), repo.head_id().ok().flatten())));

    // In/Out ChangeList tabs with the file-list menu (SyncDlg mask).
    let changes_refresh: LateRefresh = Rc::default();
    let changes = Rc::new([
        ChangeList::new(1, &workdir, changes_refresh.clone(), ColumnConfig::IN_SYNC),
        ChangeList::new(2, &workdir, changes_refresh.clone(), ColumnConfig::OUT_SYNC),
    ]);
    dlg.set_in_files(ModelRc::from(changes[0].model.clone()));
    dlg.set_out_files(ModelRc::from(changes[1].model.clone()));
    dlg.set_in_columns(ModelRc::from(changes[0].columns.clone()));
    dlg.set_out_columns(ModelRc::from(changes[1].columns.clone()));
    dlg.set_in_chooser(changes[0].menu.chooser_model());
    dlg.set_out_chooser(changes[1].menu.chooser_model());
    FileListMenu::install(
        &dlg.global::<FileListBridge>(),
        &[changes[0].menu.clone(), changes[1].menu.clone()],
    );
    {
        let changes = changes.clone();
        let workdir = workdir.clone();
        dlg.on_file_activated(move |which, row| {
            let which = which.clamp(0, 1) as usize;
            let item = changes[which].items.borrow().get(row as usize).cloned();
            let revs = changes[which].revs.borrow().clone();
            if let (Some(item), Some((r1, r2))) = (item, revs) {
                spawn_launcher(
                    &Invocation::new("diff")
                        .with_paths([workdir.join(&item.entry.path)])
                        .with("startrev", r2)
                        .with("endrev", r1),
                );
            }
        });
    }

    // Refreshes run on a worker; a newer request drops an older result.
    let worker = {
        let weak = dlg.as_weak();
        let lists = lists.clone();
        let repo_state = repo_state.clone();
        let changes = changes.clone();
        let first = Cell::new(true);
        let workdir = workdir.clone();
        LatestWorker::spawn(
            move || workdir,
            |workdir: &mut PathBuf, req: RefreshRequest, emit: &Emit<RefreshResult>| {
                if let Some(r) = compute_refresh(workdir, &req, || emit.is_stale()) {
                    emit.send(r);
                }
            },
            move |r: RefreshResult| {
                let Some(d) = weak.upgrade() else { return };
                d.set_out_summary(r.out_summary.into());
                *repo_state.borrow_mut() = r.repo_state;
                // Like upstream, open on the outgoing commits when there are any.
                if first.replace(false) && !r.outgoing.is_empty() {
                    d.set_current_tab(3);
                }
                for (list, commits) in lists.iter().zip([r.incoming, r.outgoing]) {
                    let mut l = list.borrow_mut();
                    l.entries = commits;
                    l.sel = Selection::default();
                    l.cache.invalidate();
                }
                d.set_in_commits(to_rows(&lists[0].borrow().entries, &Selection::default()));
                d.set_out_commits(to_rows(&lists[1].borrow().entries, &Selection::default()));
                changes[0].show(r.in_files.0, r.in_files.1);
                changes[1].show(r.out_files.0, r.out_files.1);
                d.set_remote_branch_items(strings(&r.remote_branches));
            },
        )
    };
    let refresh: Rc<dyn Fn()> = {
        let weak = dlg.as_weak();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let local_branch = d
                .get_local_branches()
                .row_data(d.get_local_index().max(0) as usize)
                .map(|s| s.to_string())
                .unwrap_or_default();
            worker.submit(RefreshRequest {
                local_branch,
                url: d.get_url().trim().to_owned(),
                remote_branch: d.get_remote_branch().trim().to_owned(),
            });
        })
    };
    *changes_refresh.borrow_mut() = Some(refresh.clone());
    refresh();
    {
        let refresh = refresh.clone();
        dlg.on_refs_changed(move || refresh());
    }
    {
        // `CBranchCombox::OnBnClickedButtonLocalBranch`: pick a local branch.
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        dlg.on_pick_local(move || {
            let Some(d) = weak.upgrade() else { return };
            let current = d
                .get_local_branches()
                .row_data(d.get_local_index().max(0) as usize)
                .map(|s| s.to_string())
                .unwrap_or_default();
            let inv = Invocation::new("refbrowse")
                .with_paths([workdir.clone()])
                .with("rev", current)
                .with("pickkind", PICK_HEAD.to_string());
            let weak = weak.clone();
            let workdir = workdir.clone();
            crate::pick::launcher_picker(inv, move |picked| {
                let Some(d) = weak.upgrade() else { return };
                if d.get_running() {
                    return;
                }
                // The list is re-read so that its order matches what `options` reads.
                let mut locals = Repo::discover(&workdir)
                    .and_then(|r| r.local_branches())
                    .unwrap_or_default();
                let index =
                    crate::pick::select_or_add(&mut locals, &crate::pick::combo_text(&picked));
                d.set_local_branches(strings(&locals));
                d.set_local_index(index as i32);
                d.invoke_refs_changed();
            });
        });
    }
    {
        // `CBranchCombox::OnBnClickedButtonRemoteBranch`: pick a remote-tracking
        // branch for Remote URL and Remote Branch.
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        dlg.on_pick_remote_branch(move || {
            let Some(d) = weak.upgrade() else { return };
            let inv = Invocation::new("refbrowse")
                .with_paths([workdir.clone()])
                .with(
                    "rev",
                    format!(
                        "refs/remotes/{}/{}",
                        d.get_url().trim(),
                        d.get_remote_branch().trim()
                    ),
                )
                .with("pickkind", PICK_REMOTE.to_string());
            let weak = weak.clone();
            crate::pick::launcher_picker(inv, move |picked| {
                let Some(d) = weak.upgrade() else { return };
                if d.get_running() {
                    return;
                }
                let Some((remote, branch)) = crate::pick::split_remote_ref(&picked) else {
                    return;
                };
                d.set_url(remote.into());
                d.set_remote_branch(branch.into());
                d.invoke_refs_changed();
            });
        });
    }
    {
        // Typing in the Remote Branch box refreshes 1000 ms after the last
        // keystroke (`IDT_INPUT` in `CSyncDlg::OnCbnEditchangeComboboxex`).
        let refresh = refresh.clone();
        let timer = Rc::new(slint::Timer::default());
        dlg.on_remote_branch_edited(move || {
            let refresh = refresh.clone();
            timer.start(slint::TimerMode::SingleShot, INPUT_DELAY, move || refresh());
        });
    }
    for (cb, command) in [("manage", "settings"), ("log", "log"), ("commit", "commit")] {
        let workdir = workdir.clone();
        let f = move || {
            let mut inv = Invocation::new(command).with_paths([workdir.clone()]);
            if cb == "manage" {
                inv = inv.with("page", "gitremote");
            }
            spawn_launcher(&inv);
        };
        match cb {
            "manage" => dlg.on_manage(f),
            "log" => dlg.on_show_log(f),
            _ => dlg.on_commit(f),
        }
    }
    // In/Out Commits: selection and the log-list context menu.
    let show_list = {
        let weak = dlg.as_weak();
        let lists = lists.clone();
        Rc::new(move |which: usize| {
            let Some(d) = weak.upgrade() else { return };
            let l = lists[which].borrow();
            let rows = to_rows(&l.entries, &l.sel);
            if which == 0 {
                d.set_in_commits(rows);
            } else {
                d.set_out_commits(rows);
            }
        })
    };
    {
        let lists = lists.clone();
        let show_list = show_list.clone();
        dlg.on_commit_pressed(move |which, row, toggle, range| {
            let which = which.clamp(0, 1) as usize;
            {
                let mut l = lists[which].borrow_mut();
                l.sel.click(row as usize, Mods { toggle, range });
                l.cache.invalidate();
            }
            show_list(which);
        });
    }
    {
        let lists = lists.clone();
        let show_list = show_list.clone();
        let repo_state = repo_state.clone();
        dlg.on_commit_menu(move |which, row| {
            let which = which.clamp(0, 1) as usize;
            let changed = {
                let mut l = lists[which].borrow_mut();
                if l.sel.contains(row as usize) {
                    false
                } else {
                    l.sel.right_click(row as usize);
                    l.cache.invalidate();
                    true
                }
            };
            if changed {
                let show = show_list.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || show(which));
            }
            let l = lists[which].borrow();
            let rs = repo_state.borrow();
            l.cache.get(row, || {
                let rows: Vec<&LogEntry> = l.entries.iter().collect();
                log_menu::build(&crate::log::menu_input_for(
                    &rows,
                    &l.sel,
                    rs.1.as_deref(),
                    &rs.0,
                    LogMask::sync(),
                ))
            })
        });
    }
    {
        let lists = lists.clone();
        let actions = Rc::new(LogActions {
            workdir: workdir.clone(),
            file: None,
            log_path: workdir.clone(),
            date: None,
            reload: {
                let refresh = refresh.clone();
                Rc::new(move || refresh())
            },
            // `LogMask::sync()` hides "Search log messages...", so this never runs.
            find: Rc::new(|| {}),
            show_text: Rc::new(|text: String| {
                crate::logactions::confirm("Copy", &text, &["OK"], |_| {});
            }),
            reflog: false,
            copy_generation: Rc::default(),
        });
        dlg.on_commit_action(move |which, _row, id| {
            let Some((action, k)) = log_menu::decode(id) else {
                return;
            };
            let which = which.clamp(0, 1) as usize;
            let sel: Vec<LogEntry> = {
                let l = lists[which].borrow();
                l.sel
                    .rows()
                    .filter_map(|r| l.entries.get(r).cloned())
                    .collect()
            };
            actions.run(action, k, &sel);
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
        let (weak, state) = (dlg.as_weak(), state.clone());
        dlg.on_abort(move || request_abort(&weak, &state));
    }
    {
        let (weak, state) = (dlg.as_weak(), state.clone());
        dlg.window()
            .on_close_requested(move || match weak.upgrade() {
                Some(d) if d.get_running() => {
                    request_abort(&weak, &state);
                    slint::CloseRequestResponse::KeepWindowShown
                }
                _ => slint::CloseRequestResponse::HideWindow,
            });
    }
    {
        let state = state.clone();
        let weak = dlg.as_weak();
        dlg.on_notice_clicked(move |i| {
            let answer = state.borrow_mut().pending.take();
            if let Some(d) = weak.upgrade() {
                d.set_notice_text("".into());
                d.set_notice_buttons(strings::<&str>(&[]));
            }
            if let Some(f) = answer {
                f(i);
            }
        });
    }
    {
        let ctl = Controller {
            weak: dlg.as_weak(),
            state: state.clone(),
            workdir: workdir.clone(),
            refresh: refresh.clone(),
        };
        let ctl = Rc::new(ctl);
        let c = ctl.clone();
        dlg.on_pull(move || {
            c.clear_log();
            c.pull(false)
        });
        let c = ctl.clone();
        dlg.on_push(move || {
            c.clear_log();
            c.push(false)
        });
    }

    // `/seq:<n>` with `SyncDialogRandomPos`: once the stored position is
    // applied, the window moves up so several Sync windows do not cover each other.
    let seq: u32 = ctx
        .invocation
        .get("seq")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let random_pos = ctx.settings.bool("SyncDialogRandomPos", false);
    let _offset_timer = (seq > 0 && random_pos).then(|| {
        let weak = dlg.as_weak();
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::ZERO,
            move || {
                if let Some(d) = weak.upgrade() {
                    let w = d.window();
                    let scale = w.scale_factor();
                    let pos = w.position();
                    let y = (pos.y as f32 / scale).round() as i32;
                    let new_y = random_pos_y(seq, y, true);
                    w.set_position(slint::PhysicalPosition::new(
                        pos.x,
                        (new_y as f32 * scale).round() as i32,
                    ));
                }
            },
        );
        t
    });
    let shown = crate::window::run(&dlg, crate::window::names::SYNC);
    // The event loop can end for reasons outside this dialog: never leave git running.
    let job = state.borrow_mut().job.take();
    if let Some((runner, thread)) = job {
        runner.abort();
        let _ = thread.join();
    }
    ON_DONE.with(|slot| slot.borrow_mut().take());
    shown?;

    let mut st = state.borrow_mut();
    st.settings
        .set(&format!(r"{sync_key}\Pull"), dlg.get_pull_choice());
    st.settings
        .set(&format!(r"{sync_key}\Push"), dlg.get_push_choice());
    st.settings.push_history(
        &wd_key(r"History\SyncURL", repo),
        "url",
        dlg.get_url().trim(),
        25,
    );
    save(&mut st.settings);
    Ok(0)
}

fn options(d: &SyncDialog, repo: &Repo) -> SyncOptions {
    let locals = repo.local_branches().unwrap_or_default();
    let url = d.get_url().trim().to_owned();
    let remote_branch = d.get_remote_branch().trim().to_owned();
    let is_named_remote = repo.remotes().contains(&url);
    SyncOptions {
        local_branch: locals
            .get(d.get_local_index().max(0) as usize)
            .cloned()
            .unwrap_or_default(),
        tracking_ref_exists: is_named_remote && repo.has_remote_tracking_ref(&url, &remote_branch),
        url,
        remote_branch,
        force: d.get_force(),
        verbose: true,
        is_named_remote,
    }
}

struct Controller {
    weak: slint::Weak<SyncDialog>,
    state: Rc<RefCell<State>>,
    workdir: std::path::PathBuf,
    refresh: Rc<dyn Fn()>,
}

impl Controller {
    /// CSyncDlg empties the log when Pull/Fetch or Push is pressed.
    fn clear_log(&self) {
        self.state.borrow().output.lock().unwrap().clear();
    }

    fn ask(self: &Rc<Self>, text: &str, buttons: &[&str], answer: Answer) {
        let Some(d) = self.weak.upgrade() else { return };
        self.state.borrow_mut().pending = Some(answer);
        d.set_notice_text(text.into());
        d.set_notice_buttons(strings(buttons));
        d.set_notice_error(false);
    }

    fn error(&self, text: &str) {
        if let Some(d) = self.weak.upgrade() {
            d.set_notice_text(text.into());
            d.set_notice_buttons(strings::<&str>(&[]));
            d.set_notice_error(true);
        }
    }

    /// Offers to configure tracking (`AskSetTrackedBranch`, default on).
    /// Returns `true` when the action should wait for the user's answer.
    fn maybe_ask_tracking(
        self: &Rc<Self>,
        repo: &Repo,
        o: &SyncOptions,
        resume: Rc<dyn Fn()>,
    ) -> bool {
        let ask = self
            .state
            .borrow()
            .settings
            .bool("AskSetTrackedBranch", true);
        if !ask
            || !o.is_named_remote
            || o.remote_branch.is_empty()
            || o.local_branch.is_empty()
            || repo.tracking_branch(&o.local_branch).is_some()
        {
            return false;
        }
        let text = format!(
            "For the current branch \"{}\" no tracked branch is configured.\nDo you want to set the selected branch \"{}/{}\" as tracked branch?\nThis will automatically select it for push and pull in the future.",
            o.local_branch, o.url, o.remote_branch
        );
        let (workdir, o) = (self.workdir.clone(), o.clone());
        self.ask(
            &text,
            &["Yes", "No"],
            Box::new(move |i| {
                if i == 0
                    && let Ok(repo) = Repo::discover(&workdir)
                {
                    let _ =
                        repo.config_set_local(&format!("branch.{}.remote", o.local_branch), &o.url);
                    let _ = repo.config_set_local(
                        &format!("branch.{}.merge", o.local_branch),
                        &format!("refs/heads/{}", o.remote_branch),
                    );
                }
                resume();
            }),
        );
        true
    }

    fn pull(self: &Rc<Self>, tracking_answered: bool) {
        let Some(d) = self.weak.upgrade() else { return };
        let Ok(repo) = Repo::discover(&self.workdir) else {
            return;
        };
        let mut o = options(&d, &repo);
        let mut kind = SyncPull::ALL[d.get_pull_choice().clamp(0, 5) as usize];
        let mut pull_cfg = PullRebase::Off;
        if o.url.is_empty() {
            self.error("Remote URL must not be empty.");
            return;
        }
        if kind == SyncPull::Pull {
            let current = repo.current_branch().ok().flatten().unwrap_or_default();
            if o.local_branch != current {
                let me = self.clone();
                let branch = o.local_branch.clone();
                self.ask(
                    "Pull requires the selected local branch to be the current branch.\nDo you want to switch to the selected branch?",
                    &[&format!("Switch to \"{branch}\""), "Abort"],
                    Box::new(move |i| {
                        if i == 0 {
                            let args = vec![
                                "checkout".to_owned(),
                                "--end-of-options".to_owned(),
                                branch.clone(),
                                "--".to_owned(),
                            ];
                            let me2 = me.clone();
                            me.run_git(vec![args], Box::new(move |ok| if ok { me2.pull(false) }));
                        }
                    }),
                );
                return;
            }
            if !tracking_answered {
                let me = self.clone();
                if self.maybe_ask_tracking(&repo, &o, Rc::new(move || me.pull(true))) {
                    return;
                }
            }
            pull_cfg = crate::pullfetch::configured_pull_rebase(
                &repo,
                (!current.is_empty()).then_some(current.as_str()),
            );
            if pull_cfg != PullRebase::Off {
                if o.remote_branch.is_empty() {
                    self.error("You asked to pull, but did not specify a remote branch.");
                    return;
                }
                kind = SyncPull::FetchRebase;
            } else if o.is_named_remote
                && repo
                    .tracking_branch(&o.local_branch)
                    .is_some_and(|(r, b)| r == o.url && b == o.remote_branch)
            {
                o.remote_branch.clear();
            }
        }
        let args = sync_pull(kind, &o);
        let upstream = if o.is_named_remote && !o.remote_branch.is_empty() {
            format!("remotes/{}/{}", o.url, o.remote_branch)
        } else {
            "FETCH_HEAD".to_owned()
        };
        // `m_oldRemoteHash`: read when the fetch writes the tracking ref.
        let old_hash = (kind == SyncPull::FetchRebase
            && o.is_named_remote
            && !o.remote_branch.is_empty()
            && o.tracking_ref_exists)
            .then(|| repo.resolve_commit(&upstream))
            .flatten();
        let configured = pull_cfg != PullRebase::Off;
        let after = crate::afterfetch::AfterFetch {
            workdir: self.workdir.clone(),
            upstream: Some(upstream),
            old_hash,
            checks: if configured {
                Checks::None
            } else {
                Checks::Sync
            },
            autostart: configured,
            preserve_merges: pull_cfg == PullRebase::Merges,
        };
        let me = self.clone();
        self.run_git(
            vec![args],
            Box::new(move |ok| {
                if ok && kind == SyncPull::FetchRebase {
                    let me = me.clone();
                    crate::afterfetch::run(after.clone(), move |step| me.after_fetch_end(step));
                }
            }),
        );
    }

    /// `FetchComplete` after the questions: No to "unchanged" shows the In
    /// Commits; a merge refreshes once its git has ended.
    fn after_fetch_end(&self, step: Step) {
        match step {
            Step::ShowIncoming => {
                if let Some(d) = self.weak.upgrade() {
                    d.set_current_tab(IN_COMMITS_TAB);
                }
            }
            Step::Merge => (self.refresh)(),
            _ => {}
        }
    }

    fn push(self: &Rc<Self>, tracking_answered: bool) {
        let Some(d) = self.weak.upgrade() else { return };
        let Ok(repo) = Repo::discover(&self.workdir) else {
            return;
        };
        let o = options(&d, &repo);
        if o.url.is_empty() {
            self.error("Remote URL must not be empty.");
            return;
        }
        let tags = d.get_push_choice() == 1;
        if !tags && !tracking_answered {
            let me = self.clone();
            if self.maybe_ask_tracking(&repo, &o, Rc::new(move || me.push(true))) {
                return;
            }
        }
        self.push_with_hooks(sync_push(&o, tags));
    }

    /// The pre-push hook on a worker, then the push; Abort (the default) or
    /// a closed box stops when the hook failed.
    fn push_with_hooks(self: &Rc<Self>, args: Vec<String>) {
        let Some(d) = self.weak.upgrade() else { return };
        d.set_running(true);
        d.set_aborting(false);
        let me = self.clone();
        let workdir = self.workdir.clone();
        on_worker(
            move || crate::hookrun::pre_push(&workdir),
            move |result| {
                let Some(d) = me.weak.upgrade() else { return };
                match result {
                    Ok(()) => me.push_now(args),
                    Err(e) => {
                        d.set_running(false);
                        let me = me.clone();
                        crate::msgbox::ask_async_default(
                            "KoopaGit",
                            &crate::hookrun::pre_push_failed_text(&e),
                            &["Abort", "Proceed anyway"],
                            0,
                            move |answer| {
                                if answer == Some(1) {
                                    me.push_now(args);
                                }
                            },
                        );
                    }
                }
            },
        );
    }

    /// The push, then the post-push hook on a worker, with or without success.
    fn push_now(self: &Rc<Self>, args: Vec<String>) {
        let workdir = self.workdir.clone();
        self.run_git(
            vec![args],
            Box::new(move |_| {
                let workdir = workdir.clone();
                on_worker(
                    move || crate::hookrun::post_push_result(&workdir),
                    |result| {
                        if let Err(e) = result {
                            crate::msgbox::ask_async("KoopaGit", &e, &["OK"], |_| {});
                        }
                    },
                );
            }),
        );
    }

    /// Runs git commands, streaming into the Log tab; `done` runs on the UI
    /// thread, unless the run was aborted: then the dialog closes.
    fn run_git(self: &Rc<Self>, commands: Vec<Vec<String>>, done: Box<dyn Fn(bool)>) {
        let Some(d) = self.weak.upgrade() else { return };
        d.set_running(true);
        d.set_aborting(false);
        d.set_current_tab(0);
        let output = self.state.borrow().output.clone();
        let weak = self.weak.clone();
        let workdir = self.workdir.clone();
        let refresh = self.refresh.clone();
        // `done`/`refresh` are not Send: park them on the UI thread until the command exits.
        ON_DONE.with(|slot| *slot.borrow_mut() = Some((done, refresh, self.state.clone())));
        let runner = Runner::new();
        let thread_runner = runner.clone();
        let thread = std::thread::spawn(move || {
            let git = koopagit_core::git_cli::Git::new(&workdir);
            let mut ok = true;
            for args in &commands {
                if thread_runner.is_aborted() {
                    ok = false;
                    break;
                }
                output.lock().unwrap().push_line(&git.command_line(args));
                let cmd = match git.command(args) {
                    Ok(cmd) => cmd,
                    Err(e) => {
                        output.lock().unwrap().push_line(&format!("error: {e}"));
                        ok = false;
                        break;
                    }
                };
                let out = output.clone();
                let code =
                    match thread_runner.run(cmd, move |text| out.lock().unwrap().push_str(text)) {
                        RunResult::Exited(code) => code,
                        RunResult::NotStarted => {
                            ok = false;
                            break;
                        }
                        RunResult::SpawnFailed(e) => {
                            output.lock().unwrap().push_line(&format!("error: {e}"));
                            ok = false;
                            break;
                        }
                    };
                let line = if code == Some(0) {
                    "Success".to_owned()
                } else {
                    format!(
                        "git did not exit cleanly (exit code {})",
                        code.map_or_else(|| "?".to_owned(), |c| c.to_string())
                    )
                };
                output.lock().unwrap().push_line(&line);
                if code != Some(0) {
                    ok = false;
                    break;
                }
            }
            let text = output.lock().unwrap().text();
            let _ = weak.upgrade_in_event_loop(move |d| {
                // Read here, on the thread that requests aborts, so an abort
                // requested after git exited still drops the follow-up.
                let aborted = thread_runner.is_aborted();
                d.set_output(text.into());
                d.set_running(false);
                let parked = ON_DONE.with(|slot| slot.borrow_mut().take());
                if let Some((_, _, state)) = &parked {
                    state.borrow_mut().job = None;
                }
                if aborted {
                    // Upstream closes the dialog once git is stopped; no
                    // follow-up question or command starts.
                    let _ = d.hide();
                    return;
                }
                if let Some((done, refresh, _)) = parked {
                    refresh();
                    done(ok);
                }
            });
        });
        self.state.borrow_mut().job = Some((runner, thread));
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn random_start_position() {
        assert_eq!(random_pos_y(3, 200, false), 200);
        assert_eq!(random_pos_y(0, 200, true), 200);
        assert_eq!(random_pos_y(3, 200, true), 110);
        assert_eq!(random_pos_y(7, 200, true), 140);
        assert_eq!(random_pos_y(5, 200, true), 200);
        assert_eq!(random_pos_y(4, 50, true), 80);
    }

    use super::*;
    use koopagit_core::git_cli::Git;

    #[test]
    fn changelist_lists_files_since_merge_base() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "base"]).unwrap();
        git.run(["branch", "remote-side"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\nb\n").unwrap();
        std::fs::write(dir.path().join("n.txt"), "n\n").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "local"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();

        let refresh: LateRefresh = Rc::default();
        let list = ChangeList::new(2, repo.workdir(), refresh, ColumnConfig::OUT_SYNC);
        let base = merge_base(&repo, "main", "remote-side").unwrap();
        let (files, revs) = changed_between(&repo, Some("main"), Some(&base));
        list.show(files, revs);
        let paths: Vec<String> = list
            .items
            .borrow()
            .iter()
            .map(|i| i.entry.path.clone())
            .collect();
        assert_eq!(paths, ["a.txt", "n.txt"]);
        assert_eq!(list.model.row_count(), 2);
        assert_eq!(
            list.revs.borrow().clone(),
            Some(("main".to_owned(), base.clone()))
        );
        let (files, revs) = changed_between(&repo, None, None);
        list.show(files, revs);
        assert_eq!(list.model.row_count(), 0);
        assert!(list.revs.borrow().is_none());
    }

    #[test]
    fn compute_refresh_off_the_ui_thread() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "base"]).unwrap();
        git.run(["remote", "add", "origin", "/nowhere"]).unwrap();
        git.run(["update-ref", "refs/remotes/origin/main", "HEAD"])
            .unwrap();
        std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "ahead"]).unwrap();

        let req = RefreshRequest {
            local_branch: "main".into(),
            url: "origin".into(),
            remote_branch: "main".into(),
        };
        let r = compute_refresh(dir.path(), &req, || false).unwrap();
        assert!(r.incoming.is_empty());
        assert_eq!(r.outgoing.len(), 1);
        assert_eq!(r.outgoing[0].subject, "ahead");
        assert_eq!(r.out_summary, "1 commits ahead \"origin/main\"");
        let paths: Vec<&str> = r.out_files.0.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["b.txt"]);
        assert!(r.in_files.0.is_empty());
        assert_eq!(r.remote_branches, ["main"]);
        assert!(r.repo_state.1.is_some());
        assert!(compute_refresh(dir.path(), &req, || true).is_none());
    }
}
