//! `CFileDiffDlg` ("Changed Files"): the files that differ between two
//! revisions (either may be the working tree). Opened by `showcompare` without
//! `/unified`, `prevdiff` on a folder and the log's "Compare revisions".

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::compare::{RevPair, Side};
use koopagit_core::diff;
use koopagit_core::diffload::{FileDiff, file_diff};
use koopagit_core::extras::{ChangedFile, DiffOptions, is_working_tree};
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use koopagit_core::status::Action;
use koopagit_core::trace::Trace;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::diffcmd::{rev_title, start_diff, wt_title};
use crate::diffpane::{DiffPaneModel, Highlight, HighlightJob};
use crate::filelist_actions::FileListHandler;
use crate::menus::filediff::{self as fdm, FileDiffAction, FileDiffMenuInput};
use crate::menus::{ActionId, MenuCache};
use crate::selection::{Mods, Selection};
use crate::worker::{Emit, LatestWorker};
use crate::{
    Context, DialogResult, DiffPane, FileDiffDialog, FileListBridge, FileRow, MenuBlock, msgbox,
    spawn_launcher,
};

/// Text shown for the working tree in the version boxes.
const WORKING_TREE: &str = "Working Tree";

/// Display name of a row: `new (from old)` for renames and copies.
pub fn row_name(f: &ChangedFile) -> String {
    match &f.old_path {
        Some(old) if matches!(f.action, Action::Renamed | Action::Copied) => {
            format!("{} (from {old})", f.path)
        }
        _ => f.path.clone(),
    }
}

/// `CLogDlgFileFilter` for plain text: case-insensitive substring of the path.
pub fn matches_filter(f: &ChangedFile, filter: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty()
        || f.path.to_lowercase().contains(&filter.to_lowercase())
        || f.old_path
            .as_ref()
            .is_some_and(|o| o.to_lowercase().contains(&filter.to_lowercase()))
}

fn to_row(f: &ChangedFile) -> FileRow {
    let kind = match f.action {
        Action::Added | Action::Copied => 1,
        Action::Deleted | Action::Missing => 2,
        Action::Modified => 3,
        Action::Unmerged => 4,
        Action::Renamed => 5,
        Action::Unversioned | Action::Ignored => 6,
    };
    let stat = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
    FileRow {
        path: row_name(f).into(),
        extension: crate::filelist::extension(&f.path).into(),
        status: f.action.name().into(),
        added: stat(f.added).into(),
        removed: stat(f.removed).into(),
        kind,
        ..Default::default()
    }
}

/// Normalises a launcher revision: all zeros or empty means the working tree.
fn norm(rev: &str) -> String {
    if is_working_tree(rev) {
        String::new()
    } else {
        rev.to_owned()
    }
}

fn shown(rev: &str) -> String {
    if rev.is_empty() {
        WORKING_TREE.to_owned()
    } else {
        rev.to_owned()
    }
}

fn parse_shown(text: &str) -> String {
    let t = text.trim();
    if t.eq_ignore_ascii_case(WORKING_TREE) {
        String::new()
    } else {
        t.to_owned()
    }
}

/// The revisions and files of a Changed Files list.
pub(crate) struct ChangedFilesState {
    pub(crate) rev1: String,
    pub(crate) rev2: String,
    pub(crate) files: Vec<ChangedFile>,
    /// Indices into `files` of the rows shown.
    pub(crate) filtered: Vec<usize>,
}

/// Shows the dialog for `rev1` (base) against `rev2`; `filter` is the
/// initial path filter (the path given on the command line).
pub fn run(
    repo_dir: PathBuf,
    settings: Settings,
    rev1: &str,
    rev2: &str,
    filter: &str,
) -> DialogResult<i32> {
    let dlg = build(repo_dir, settings, rev1, rev2, filter)?;
    let weak = dlg.as_weak();
    let extras = vec![crate::window::Extra::length(
        "ListWidth",
        {
            let weak = weak.clone();
            move || weak.upgrade().map_or(520.0, |d| d.get_list_width())
        },
        move |v| {
            if let Some(d) = weak.upgrade() {
                d.set_list_width(v);
            }
        },
    )];
    crate::window::run_with(&dlg, crate::window::names::FILE_DIFF, extras)?;
    Ok(0)
}

/// The dialog, ready to show, for tests that drive it without `run`.
#[doc(hidden)]
pub fn open_for_test(repo_dir: PathBuf, rev1: &str, rev2: &str) -> DialogResult<FileDiffDialog> {
    build(repo_dir, Settings::default(), rev1, rev2, "")
}

/// Shown in the diff pane when a side can't be read.
const READ_ERROR_TEXT: &str =
    "The file could not be read. Press Enter to open it in KoopaGitMerge.";

/// One file to show in the built-in diff.
struct FileReq {
    pair: RevPair,
    old_path: String,
    path: String,
    opts: diff::DiffOptions,
    trace: Trace,
}

/// What the worker reports for one file: its diff, then its colouring.
enum Loaded {
    Diff {
        diff: Box<FileDiff>,
        pair: RevPair,
        path: String,
        left_title: String,
        right_title: String,
        trace: Trace,
    },
    Highlight(Highlight, Trace),
}

/// Reads both sides and diffs them (on the worker thread).
fn load_file(repo: &Repo, req: FileReq) -> (Loaded, HighlightJob, Trace) {
    let read = |side: &Side, path: &str| repo.read_side(side, path).map_err(|_| ());
    let (old, new) = (
        read(&req.pair.base, &req.old_path),
        read(&req.pair.target, &req.path),
    );
    req.trace.stage("blobs read");
    let diff = match (old, new) {
        (Ok(old), Ok(new)) => file_diff(&old, &new, &req.opts),
        _ => FileDiff {
            placeholder: Some(READ_ERROR_TEXT),
            ..FileDiff::default()
        },
    };
    req.trace.stage("diff computed");
    let job = HighlightJob::of(&req.path, &diff);
    let (left_title, right_title) =
        crate::diffpane::side_labels(repo, &req.pair, &req.old_path, &req.path);
    let loaded = Loaded::Diff {
        diff: Box::new(diff),
        pair: req.pair,
        path: req.path,
        left_title,
        right_title,
        trace: req.trace.clone(),
    };
    (loaded, job, req.trace)
}

/// A launcher revision as a pane side (empty = the working tree).
fn side_of(rev: &str) -> Side {
    if rev.is_empty() {
        Side::WorkingTree
    } else {
        Side::Commit(rev.to_owned())
    }
}

/// The whitespace options of the Diff Options menu and the pane toolbar,
/// for the built-in diff.
fn pane_options(d: &FileDiffDialog) -> diff::DiffOptions {
    let menu = diff::DiffOptions {
        whitespace: if d.get_opt_all() {
            diff::Whitespace::IgnoreAll
        } else if d.get_opt_change() {
            diff::Whitespace::IgnoreChanges
        } else {
            diff::Whitespace::Compare
        },
        ignore_case: false,
        ignore_eol: true,
    };
    crate::diffpane::pane_options(d, menu)
}

fn build(
    repo_dir: PathBuf,
    settings: Settings,
    rev1: &str,
    rev2: &str,
    filter: &str,
) -> DialogResult<FileDiffDialog> {
    let repo = Repo::discover(&repo_dir)?;
    let dlg = FileDiffDialog::new()?;
    dlg.set_dialog_title(crate::window_title(repo.workdir(), "Changed Files").into());
    let mut refs = vec!["HEAD".to_owned(), WORKING_TREE.to_owned()];
    refs.extend(repo.local_branches().unwrap_or_default());
    refs.extend(
        repo.remote_branches()
            .unwrap_or_default()
            .into_iter()
            .map(|b| format!("remotes/{b}")),
    );
    refs.extend(repo.tags().unwrap_or_default());
    dlg.set_refs(crate::remote_util::strings(&refs));
    dlg.set_filter_text(filter.into());

    let state = Rc::new(RefCell::new(ChangedFilesState {
        rev1: norm(rev1),
        rev2: norm(rev2),
        files: Vec::new(),
        filtered: Vec::new(),
    }));
    dlg.set_rev1_text(shown(&state.borrow().rev1).into());
    dlg.set_rev2_text(shown(&state.borrow().rev2).into());
    let repo = Rc::new(repo);
    let rows_model = Rc::new(VecModel::<FileRow>::default());
    dlg.set_rows(ModelRc::from(rows_model.clone()));
    let menu = Rc::new(ChangedFilesMenu {
        state: state.clone(),
        rows: rows_model.clone(),
        sel: RefCell::new(Selection::default()),
        cache: MenuCache::default(),
        repo: repo.clone(),
        settings: settings.clone(),
        reload: RefCell::new(None),
        on_current: RefCell::new(None),
        last_current: std::cell::Cell::new(None),
    });
    menu.install(&dlg.global::<FileListBridge>());

    // The built-in diff follows the current row, loaded off the UI thread.
    let pane = DiffPaneModel::attach(&dlg);
    crate::diffpane::setup_builtin(&dlg, &settings);
    let worker = {
        let workdir = repo.workdir().to_owned();
        let pane = pane.clone();
        Rc::new(LatestWorker::spawn(
            move || Repo::discover(&workdir).ok(),
            |repo: &mut Option<Repo>, req: FileReq, emit: &Emit<Loaded>| {
                if let Some(repo) = repo {
                    // The uncoloured diff shows first; colouring follows.
                    let (loaded, job, trace) = load_file(repo, req);
                    emit.send(loaded);
                    if let Some(hl) = job.run(|| emit.is_stale()) {
                        emit.send(Loaded::Highlight(hl, trace));
                    }
                }
            },
            move |l: Loaded| match l {
                Loaded::Diff {
                    diff,
                    pair,
                    path,
                    left_title,
                    right_title,
                    trace,
                } => {
                    pane.show_file(&pair, &path, Rc::from(diff), &left_title, &right_title);
                    trace.stage("model set");
                }
                Loaded::Highlight(hl, trace) => {
                    pane.set_highlight(&hl);
                    trace.stage("highlighted");
                }
            },
        ))
    };
    let show_file: Rc<dyn Fn(Option<usize>)> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let pane = pane.clone();
        let worker = worker.clone();
        Rc::new(move |current| {
            let Some(d) = weak.upgrade() else { return };
            let file = current.and_then(|r| {
                let st = state.borrow();
                let f = st.filtered.get(r).map(|&i| st.files[i].clone())?;
                Some((f, side_of(&st.rev1), side_of(&st.rev2)))
            });
            let Some((f, base, target)) = file else {
                worker.cancel();
                pane.clear();
                return;
            };
            let trace = Trace::start("compare select");
            trace.stage("selection");
            let old_path = match f.action {
                Action::Renamed | Action::Copied => {
                    f.old_path.clone().unwrap_or_else(|| f.path.clone())
                }
                _ => f.path.clone(),
            };
            worker.submit(FileReq {
                pair: RevPair {
                    base,
                    target,
                    note: None,
                },
                old_path,
                path: f.path,
                opts: pane_options(&d),
                trace,
            });
        })
    };
    {
        let show_file = show_file.clone();
        menu.set_on_current(move |current| show_file(current));
    }
    {
        // The pane toolbar's whitespace/case choices: diff the file again.
        let menu = menu.clone();
        dlg.global::<DiffPane>()
            .on_options_changed(move || show_file(menu.last_current.get()));
    }
    {
        let pane = pane.clone();
        dlg.global::<FileListBridge>()
            .on_change_step(move |_, step| {
                if step < 0 {
                    pane.previous_change();
                } else {
                    pane.next_change();
                }
                true
            });
    }

    let apply_filter = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let rows_model = rows_model.clone();
        // Weak: `menu.reload` holds `reload`, which holds this closure.
        let menu = Rc::downgrade(&menu);
        Rc::new(move || {
            let (Some(d), Some(menu)) = (weak.upgrade(), menu.upgrade()) else {
                return;
            };
            let kept = menu.current_path();
            let mut st = state.borrow_mut();
            let filter = d.get_filter_text().to_string();
            st.filtered = (0..st.files.len())
                .filter(|&i| matches_filter(&st.files[i], &filter))
                .collect();
            let rows: Vec<FileRow> = st.filtered.iter().map(|&i| to_row(&st.files[i])).collect();
            d.set_list_text(if st.files.is_empty() && d.get_list_text().is_empty() {
                "No differences found!".into()
            } else {
                d.get_list_text()
            });
            rows_model.set_vec(rows);
            d.set_current_row(-1);
            // The current file stays current when it is still listed, else
            // the first one is (nothing when nothing was current).
            let reselect = kept.map(|path| {
                st.filtered
                    .iter()
                    .position(|&i| st.files[i].path == path)
                    .unwrap_or(0)
            });
            let any = !st.filtered.is_empty();
            drop(st);
            menu.reset_selection();
            if let Some(row) = reselect.filter(|_| any) {
                menu.select_row(row);
                d.set_current_row(row as i32);
            }
        })
    };

    let reload = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let repo = repo.clone();
        let apply_filter = apply_filter.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let r1 = parse_shown(&d.get_rev1_text());
            let r2 = parse_shown(&d.get_rev2_text());
            for rev in [&r1, &r2] {
                if !rev.is_empty() && repo.resolve_commit(rev).is_none() {
                    // IDS_PROC_REFINVALID
                    d.set_list_text(format!("\"{rev}\" is invalid.").into());
                    // Empty the shared model rather than replacing it, so
                    // the next reload still reaches the dialog.
                    state.borrow_mut().files.clear();
                    apply_filter();
                    return;
                }
            }
            let info = |rev: &str| match repo.rev_summary(rev) {
                Some((short, subject, _)) => format!("{short}: {subject}"),
                None => WORKING_TREE.to_owned(),
            };
            d.set_rev1_info(info(&r1).into());
            d.set_rev2_info(info(&r2).into());
            // "Newer commit time" captions.
            let t1 = repo.rev_summary(&r1).map(|x| x.2);
            let t2 = repo.rev_summary(&r2).map(|x| x.2);
            d.set_rev1_group("Version 1 (Base)".into());
            d.set_rev2_group("Version 2".into());
            if let (Some(a), Some(b)) = (t1, t2) {
                if a > b {
                    d.set_rev1_group("Version 1 (Base, Newer commit time)".into());
                } else if a < b {
                    d.set_rev2_group("Version 2 (Newer commit time)".into());
                }
            }
            d.set_log_enabled(!r1.is_empty() && !r2.is_empty());
            d.set_swap_enabled(!r2.is_empty());
            let opts = DiffOptions {
                ignore_space_at_eol: d.get_opt_eol(),
                ignore_space_change: d.get_opt_change(),
                ignore_all_space: d.get_opt_all(),
                ignore_blank_lines: d.get_opt_blank(),
            };
            d.set_list_text(SharedString::new());
            match repo.changed_files(&r1, &r2, &opts, d.get_opt_ancestor()) {
                Ok(files) => {
                    let mut st = state.borrow_mut();
                    st.files = files;
                    st.rev1 = r1;
                    st.rev2 = r2;
                }
                Err(e) => {
                    state.borrow_mut().files.clear();
                    d.set_list_text(e.to_string().into());
                }
            }
            apply_filter();
            if d.get_patch_visible() {
                d.set_patch_text(patch_text(&repo, &state.borrow(), None).into());
            }
        })
    };
    *menu.reload.borrow_mut() = Some(reload.clone());
    reload();
    // Open on the first file so its diff shows straight away.
    if rows_model.row_count() > 0 {
        menu.select_row(0);
        dlg.set_current_row(0);
    }

    {
        let reload = reload.clone();
        dlg.on_rev_entered(move || reload());
    }
    {
        let reload = reload.clone();
        dlg.on_options_changed(move || reload());
    }
    {
        // `ClickRevButton` (FileDiffDlg.cpp:1033): Reference Browser, Log or
        // RefLog picks the version, then the differences are re-read.
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        dlg.on_rev_button(move |which| {
            let Some(d) = weak.upgrade() else { return };
            let (choice, current) = if which == 1 {
                (d.get_rev1_choice(), d.get_rev1_text())
            } else {
                (d.get_rev2_choice(), d.get_rev2_text())
            };
            let base = |command: &str| Invocation::new(command).with_paths([workdir.clone()]);
            let inv = match choice {
                0 => base("refbrowse"),
                1 => {
                    let rev = parse_shown(&current);
                    if is_working_tree(&rev) {
                        base("log")
                    } else {
                        base("log").with("range", rev.clone()).with("rev", rev)
                    }
                }
                _ => base("reflog"),
            };
            let weak = weak.clone();
            crate::pick::launcher_picker(inv, move |picked| {
                if let Some(d) = weak.upgrade() {
                    if which == 1 {
                        d.set_rev1_text(picked.into());
                    } else {
                        d.set_rev2_text(picked.into());
                    }
                    d.invoke_rev_entered();
                }
            });
        });
    }
    {
        let reload = reload.clone();
        let weak = dlg.as_weak();
        dlg.on_swap(move || {
            if let Some(d) = weak.upgrade() {
                let (a, b) = (d.get_rev1_text(), d.get_rev2_text());
                d.set_rev1_text(b);
                d.set_rev2_text(a);
                reload();
            }
        });
    }
    {
        let apply_filter = apply_filter.clone();
        dlg.on_filter_edited(move || apply_filter());
    }
    {
        let state = state.clone();
        let workdir = repo.workdir().to_owned();
        dlg.on_show_log(move || {
            let st = state.borrow();
            spawn_launcher(
                &Invocation::new("log")
                    .with_paths([workdir.clone()])
                    .with("range", format!("{}..{}", st.rev1, st.rev2)),
            );
        });
    }
    {
        let state = state.clone();
        let repo = repo.clone();
        dlg.on_row_activated(move |i| {
            let st = state.borrow();
            let Some(&idx) = st.filtered.get(i as usize) else {
                return;
            };
            let f = st.files[idx].clone();
            if let Err(e) = do_diff(&repo, &settings, &st.rev1, &st.rev2, &f) {
                msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
            }
        });
    }
    {
        let state = state.clone();
        let repo = repo.clone();
        let weak = dlg.as_weak();
        dlg.on_toggle_patch(move || {
            let Some(d) = weak.upgrade() else { return };
            let show = !d.get_patch_visible();
            d.set_patch_visible(show);
            if show {
                d.set_patch_text(patch_text(&repo, &state.borrow(), None).into());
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

    Ok(dlg)
}

/// The unified diff shown in the patch pane.
fn patch_text(repo: &Repo, st: &ChangedFilesState, only: Option<&str>) -> String {
    let mut args = vec!["diff".to_owned(), "--no-color".to_owned(), "-M".to_owned()];
    match (st.rev1.is_empty(), st.rev2.is_empty()) {
        (false, false) => args.extend([st.rev1.clone(), st.rev2.clone()]),
        (false, true) => args.push(st.rev1.clone()),
        (true, false) => args.extend(["-R".to_owned(), st.rev2.clone()]),
        (true, true) => {}
    }
    args.push("--".to_owned());
    if let Some(p) = only {
        args.push(p.to_owned());
    }
    repo.git().run(args).unwrap_or_else(|e| e.to_string())
}

/// `CFileDiffDlg::DoDiff`: two-way diff of one row.
pub(crate) fn do_diff(
    repo: &Repo,
    settings: &Settings,
    rev1: &str,
    rev2: &str,
    f: &ChangedFile,
) -> DialogResult {
    let side = |rev: &str, path: &str| -> DialogResult<(PathBuf, String)> {
        if rev.is_empty() {
            Ok((repo.workdir().join(path), wt_title(path)))
        } else {
            Ok((repo.extract_blob(rev, path)?, rev_title(repo, path, rev)))
        }
    };
    // Added files compare against nothing at rev1; deleted ones against nothing
    // at rev2 (extract_blob yields an empty file for a missing path).
    let old_path = match f.action {
        Action::Renamed | Action::Copied => f.old_path.clone().unwrap_or_else(|| f.path.clone()),
        _ => f.path.clone(),
    };
    let (left, left_title) = side(rev1, &old_path)?;
    let (right, right_title) = side(rev2, &f.path)?;
    start_diff(
        settings,
        &left,
        &right,
        &left_title,
        &right_title,
        false,
        None,
    );
    Ok(())
}

/// Entry from the launcher: `/command:showcompare` (without `/unified`) on a
/// folder or the repository root.
pub fn from_context(ctx: &Context, rev1: &str, rev2: &str) -> DialogResult<i32> {
    let filter = ctx
        .paths
        .first()
        .and_then(|p| ctx.repo.relative_path(p))
        .unwrap_or_default();
    run(
        ctx.repo.workdir().to_owned(),
        ctx.settings.clone(),
        rev1,
        rev2,
        &filter,
    )
}

impl FileListHandler for ChangedFilesMenu {
    fn pressed(&self, row: usize, toggle: bool, range: bool) {
        ChangedFilesMenu::pressed(self, row, toggle, range);
    }
    fn right_pressed(&self, row: usize, _shift: bool) {
        ChangedFilesMenu::right_pressed(self, row);
    }
    fn menu(&self, row: i32) -> ModelRc<MenuBlock> {
        ChangedFilesMenu::menu(self, row)
    }
    fn chosen(&self, id: i32) {
        if let Some(a) = FileDiffAction::from_id(id) {
            self.run(a);
        }
    }
    fn key(&self, code: i32, shift: bool) -> i32 {
        ChangedFilesMenu::key(self, code, shift)
    }
    fn activate(&self) -> bool {
        self.activate_current();
        true
    }
    // Ctrl+C / Ctrl+Insert: `CopySelectionToClipboard()` (paths), with or without Shift.
    fn copy(&self, _with_status: bool) {
        if !self.sel.borrow().is_empty() {
            self.run(FileDiffAction::CopyPaths);
        }
    }
}

/// Selection and context menu of the Changed Files list (spec-menus §1.7).
pub(crate) struct ChangedFilesMenu {
    state: Rc<RefCell<ChangedFilesState>>,
    rows: Rc<VecModel<FileRow>>,
    sel: RefCell<Selection>,
    cache: MenuCache,
    repo: Rc<Repo>,
    settings: Settings,
    reload: RefCell<Option<Rc<dyn Fn()>>>,
    /// Called when the current row changes (the built-in diff follows it).
    on_current: RefCell<Option<crate::filelist_actions::CurrentHook>>,
    last_current: std::cell::Cell<Option<usize>>,
}

impl ChangedFilesMenu {
    /// A menu over `rows` (shared with the list) and `state`.
    pub(crate) fn new(
        state: Rc<RefCell<ChangedFilesState>>,
        rows: Rc<VecModel<FileRow>>,
        repo: Rc<Repo>,
        settings: Settings,
    ) -> Rc<Self> {
        Rc::new(ChangedFilesMenu {
            state,
            rows,
            sel: RefCell::new(Selection::default()),
            cache: MenuCache::default(),
            repo,
            settings,
            reload: RefCell::new(None),
            on_current: RefCell::new(None),
            last_current: std::cell::Cell::new(None),
        })
    }

    /// Takes over the selection of a list that shares the rows.
    pub(crate) fn set_selection(&self, sel: Selection) {
        self.last_current.set(sel.current());
        *self.sel.borrow_mut() = sel;
        self.cache.invalidate();
    }

    pub(crate) fn set_reload(&self, f: Rc<dyn Fn()>) {
        *self.reload.borrow_mut() = Some(f);
    }

    pub(crate) fn set_on_current(&self, f: impl Fn(Option<usize>) + 'static) {
        *self.on_current.borrow_mut() = Some(Rc::new(f));
    }

    fn notify_current(&self) {
        let current = self.sel.borrow().current();
        if self.last_current.replace(current) != current {
            let hook = self.on_current.borrow().clone();
            if let Some(f) = hook {
                f(current);
            }
        }
    }

    /// Path of the current row's file.
    fn current_path(&self) -> Option<String> {
        let row = self.sel.borrow().current()?;
        let st = self.state.borrow();
        // `filtered` may still index files a failed reload just cleared.
        let &i = st.filtered.get(row)?;
        st.files.get(i).map(|f| f.path.clone())
    }

    fn select_row(&self, row: usize) {
        self.sel.borrow_mut().select_only(row);
        self.apply_selection();
    }

    fn pressed(&self, row: usize, toggle: bool, range: bool) {
        self.sel.borrow_mut().click(row, Mods { toggle, range });
        self.apply_selection();
    }

    fn right_pressed(&self, row: usize) {
        self.sel.borrow_mut().right_click(row);
        self.apply_selection();
    }

    /// FileListBridge key codes; returns the new current row.
    fn key(&self, code: i32, shift: bool) -> i32 {
        let len = self.rows.row_count();
        let current = {
            let mut sel = self.sel.borrow_mut();
            match code {
                0 => sel.step(-1, len, shift),
                1 => sel.step(1, len, shift),
                2 => sel.select_all(len),
                3 => sel.step(-(len as isize), len, shift),
                4 => sel.step(len as isize, len, shift),
                _ => {}
            }
            sel.current()
        };
        self.apply_selection();
        current.map_or(-1, |c| c as i32)
    }

    fn install(self: &Rc<Self>, bridge: &FileListBridge<'_>) {
        let me = Rc::downgrade(self);
        crate::filelist_actions::install_routed(
            bridge,
            Rc::new(move |_| me.upgrade().map(|m| m as Rc<dyn FileListHandler>)),
        );
    }

    /// Enter in the list: diff the selection-mark file, as on double-click.
    fn activate_current(&self) {
        let current = self.sel.borrow().current();
        let file = current.and_then(|r| {
            let st = self.state.borrow();
            st.filtered.get(r).map(|&i| st.files[i].clone())
        });
        if let Some(f) = file {
            let (rev1, rev2) = {
                let st = self.state.borrow();
                (st.rev1.clone(), st.rev2.clone())
            };
            if let Err(e) = do_diff(&self.repo, &self.settings, &rev1, &rev2, &f) {
                msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
            }
        }
    }

    /// Called after the rows were rebuilt (reload or filter).
    fn reset_selection(&self) {
        *self.sel.borrow_mut() = Selection::default();
        self.cache.invalidate();
        self.notify_current();
    }

    /// Updates the `selected` flags in place, so a row that owns an open
    /// native menu is never destroyed.
    fn apply_selection(&self) {
        {
            let sel = self.sel.borrow();
            for i in 0..self.rows.row_count() {
                if let Some(mut row) = self.rows.row_data(i) {
                    let want = sel.contains(i);
                    if row.selected != want {
                        row.selected = want;
                        self.rows.set_row_data(i, row);
                    }
                }
            }
        }
        self.cache.invalidate();
        self.notify_current();
    }

    fn selected(&self) -> Vec<ChangedFile> {
        let st = self.state.borrow();
        self.sel
            .borrow()
            .rows()
            .filter_map(|r| st.filtered.get(r).map(|&i| st.files[i].clone()))
            .collect()
    }

    fn menu(&self, row: i32) -> ModelRc<MenuBlock> {
        let Ok(r) = usize::try_from(row) else {
            return ModelRc::default();
        };
        if !self.sel.borrow().contains(r) {
            self.sel.borrow_mut().right_click(r);
            self.apply_selection();
        }
        self.cache.get(row, || {
            let files = self.selected();
            let st = self.state.borrow();
            let first = files.first();
            fdm::build(&FileDiffMenuInput {
                selected: files.len(),
                bare: false,
                rev1: st.rev1.clone(),
                rev2: st.rev2.clone(),
                first_is_dir: first.is_some_and(|f| f.is_submodule),
                first_deleted: first.is_some_and(|f| f.action == Action::Deleted),
            })
        })
    }

    fn full(&self, rel: &str) -> PathBuf {
        self.repo.workdir().join(rel)
    }

    fn after_change(&self) {
        let reload = self.reload.borrow().clone();
        if let Some(r) = reload {
            r();
        }
    }

    fn run(&self, action: FileDiffAction) {
        use FileDiffAction as A;
        let files = self.selected();
        let Some(first) = files.first().cloned() else {
            return;
        };
        let (rev1, rev2) = {
            let st = self.state.borrow();
            (st.rev1.clone(), st.rev2.clone())
        };
        let report = |r: DialogResult| {
            if let Err(e) = r {
                msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
            }
        };
        match action {
            A::Compare => {
                for f in &files {
                    report(do_diff(&self.repo, &self.settings, &rev1, &rev2, f));
                }
            }
            A::GnuDiff => {
                for f in &files {
                    spawn_launcher(&unified_invocation(&self.full(&f.path), &rev1, &rev2));
                }
            }
            A::Revert1 | A::Revert2 => {
                let rev = if action == A::Revert1 { &rev1 } else { &rev2 };
                let git = self.repo.git();
                let mut errors = Vec::new();
                for f in &files {
                    // Revert to rev1 restores the file under its old name.
                    let path = match (&f.old_path, action) {
                        (Some(old), A::Revert1) => old.clone(),
                        _ => f.path.clone(),
                    };
                    let exists = git
                        .output(["cat-file", "-e", &format!("{rev}:{path}")])
                        .is_ok_and(|o| o.success());
                    let args: Vec<String> = if exists {
                        revert_args(rev, &path)
                    } else {
                        ["rm", "--cached", "--ignore-unmatch", "--", &path]
                            .map(str::to_owned)
                            .to_vec()
                    };
                    if let Err(e) = git.run(&args) {
                        errors.push(e.to_string());
                    }
                }
                if !errors.is_empty() {
                    msgbox::ask_async("KoopaGit", &errors.join("\n"), &["OK"], |_| {});
                }
                self.after_change();
            }
            A::Log => {
                let mut inv = Invocation::new("log").with_paths([self.full(&first.path)]);
                if first.is_submodule {
                    inv = inv.with_switch("submodule");
                }
                if !rev2.is_empty() {
                    inv = inv.with("endrev", rev2.clone()).with("rev", rev2.clone());
                }
                spawn_launcher(&inv);
            }
            A::Blame => {
                let (path, rev) = blame_target(&first, &rev1, &rev2);
                let mut inv = Invocation::new("blame").with_paths([self.full(&path)]);
                if !rev.is_empty() {
                    inv = inv.with("endrev", rev);
                }
                spawn_launcher(&inv);
            }
            A::Export => {
                let Some(dir) =
                    crate::pick::folder("Export selection to", Some(self.repo.workdir()))
                else {
                    return;
                };
                for f in files.iter().filter(|f| !f.is_submodule) {
                    report(self.export_one(f, &rev2, &dir));
                }
            }
            A::LogSubmodule => {
                spawn_launcher(&Invocation::new("log").with_paths([self.full(&first.path)]));
            }
            A::SaveAs => {
                let Some(out) =
                    crate::pick::save_file("Save list of selected files", None, "changes.txt")
                else {
                    return;
                };
                let text = saved_list(&rev1, &rev2, &files);
                report(std::fs::write(out, text).map_err(Into::into));
            }
            A::CopyPaths | A::CopyAll => {
                let rows: Vec<FileRow> = self
                    .sel
                    .borrow()
                    .rows()
                    .filter_map(|r| self.rows.row_data(r))
                    .collect();
                let text = clipboard_text(&rows, action == A::CopyAll);
                if !crate::clipboard::copy(&text) {
                    msgbox::ask_async("Copy to clipboard", &text, &["OK"], |_| {});
                }
            }
        }
    }

    /// Writes one file as of `rev` (working tree when empty) below `dir`.
    fn export_one(&self, f: &ChangedFile, rev: &str, dir: &Path) -> DialogResult {
        let target = dir.join(&f.path);
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        if rev.is_empty() {
            std::fs::copy(self.full(&f.path), &target)?;
        } else {
            let out = self
                .repo
                .git()
                .command(["show", &format!("{rev}:{}", f.path)])
                .output()?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
            }
            std::fs::write(&target, out.stdout)?;
        }
        Ok(())
    }
}

/// `git checkout <rev> -- <path>` (the old path for renames at rev1).
fn revert_args(rev: &str, path: &str) -> Vec<String> {
    ["checkout", rev, "--", path].map(str::to_owned).to_vec()
}

/// `/command:showcompare /unified` for one file; the working tree as rev1 is
/// shown as `rev2..Working Tree`.
fn unified_invocation(full: &Path, rev1: &str, rev2: &str) -> Invocation {
    let inv = Invocation::new("showcompare")
        .with_paths([full.to_owned()])
        .with_switch("unified");
    match (rev1.is_empty(), rev2.is_empty()) {
        (false, false) => inv.with("revision1", rev1).with("revision2", rev2),
        (false, true) => inv.with("revision1", rev1),
        (true, false) => inv.with("revision1", rev2),
        (true, true) => inv,
    }
}

/// Blame target (`FileDiffDlg.cpp:642-665`): rev2, a deleted file at rev1, a
/// renamed file with rev2 = working tree under its old path at rev1.
fn blame_target(f: &ChangedFile, rev1: &str, rev2: &str) -> (String, String) {
    if f.action == Action::Deleted {
        return (f.path.clone(), rev1.to_owned());
    }
    match (&f.old_path, rev2.is_empty()) {
        (Some(old), true) if f.action == Action::Renamed => (old.clone(), rev1.to_owned()),
        _ => (f.path.clone(), rev2.to_owned()),
    }
}

/// "Save list of selected files to...": a header line, then one path per line.
fn saved_list(rev1: &str, rev2: &str, files: &[ChangedFile]) -> String {
    let mut text = format!(
        "Changed files between {} and {}\n",
        shown(rev1),
        shown(rev2)
    );
    for f in files {
        text.push_str(&f.path);
        text.push('\n');
    }
    text
}

/// "Copy paths" (`<col0>\t\r\n`) / "Copy all information" (`c0\tc1\tc2\tc3\tc4\r\n`).
fn clipboard_text(rows: &[FileRow], all: bool) -> String {
    rows.iter()
        .map(|r| {
            if all {
                format!(
                    "{}\t{}\t{}\t{}\t{}\r\n",
                    r.path, r.extension, r.status, r.added, r.removed
                )
            } else {
                format!("{}\t\r\n", r.path)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_menu(n: usize) -> (tempfile::TempDir, Rc<ChangedFilesMenu>) {
        let dir = tempfile::tempdir().unwrap();
        koopagit_core::git_cli::Git::new(dir.path())
            .run(["init", "-q"])
            .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let files: Vec<ChangedFile> = (0..n)
            .map(|i| cf(&format!("f{i}"), None, Action::Modified))
            .collect();
        let rows = Rc::new(VecModel::from(
            files.iter().map(to_row).collect::<Vec<FileRow>>(),
        ));
        let menu = Rc::new(ChangedFilesMenu {
            state: Rc::new(RefCell::new(ChangedFilesState {
                rev1: "a".into(),
                rev2: "b".into(),
                filtered: (0..n).collect(),
                files,
            })),
            rows,
            sel: RefCell::new(Selection::default()),
            cache: MenuCache::default(),
            repo: Rc::new(repo),
            settings: Settings::default(),
            reload: RefCell::new(None),
            on_current: RefCell::new(None),
            last_current: std::cell::Cell::new(None),
        });
        (dir, menu)
    }

    #[test]
    fn current_row_changes_are_reported_once() {
        let (_dir, m) = test_menu(3);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            m.set_on_current(move |c| seen.borrow_mut().push(c));
        }
        assert_eq!(m.key(1, false), 0);
        assert_eq!(*seen.borrow(), [Some(0)]);
        m.pressed(0, false, false);
        assert_eq!(*seen.borrow(), [Some(0)], "same row again: no call");
        m.pressed(2, false, false);
        m.reset_selection();
        assert_eq!(*seen.borrow(), [Some(0), Some(2), None]);
    }

    fn cf(path: &str, old: Option<&str>, action: Action) -> ChangedFile {
        ChangedFile {
            path: path.into(),
            old_path: old.map(Into::into),
            action,
            added: Some(1),
            removed: None,
            is_submodule: false,
            has_stat: true,
        }
    }

    #[test]
    fn rows_and_filter() {
        let r = cf("src/new.rs", Some("src/old.rs"), Action::Renamed);
        assert_eq!(row_name(&r), "src/new.rs (from src/old.rs)");
        assert!(matches_filter(&r, "OLD"));
        assert!(!matches_filter(&r, "lib"));
        let row = to_row(&r);
        assert_eq!(row.status.as_str(), "Rename");
        assert_eq!(row.removed.as_str(), "-");
        assert_eq!(norm("0000000000000000000000000000000000000000"), "");
        assert_eq!(parse_shown("Working Tree"), "");
        assert_eq!(shown(""), "Working Tree");
    }

    #[test]
    fn menu_helpers() {
        let renamed = cf("new.rs", Some("old.rs"), Action::Renamed);
        assert_eq!(
            blame_target(&renamed, "A", ""),
            ("old.rs".to_owned(), "A".to_owned())
        );
        assert_eq!(
            blame_target(&renamed, "A", "B"),
            ("new.rs".to_owned(), "B".to_owned())
        );
        let deleted = cf("gone.rs", None, Action::Deleted);
        assert_eq!(blame_target(&deleted, "A", "B").1, "A");
        assert_eq!(
            saved_list("A", "", &[deleted]),
            "Changed files between A and Working Tree\ngone.rs\n"
        );
        let row = to_row(&cf("a.txt", None, Action::Modified));
        assert_eq!(
            clipboard_text(std::slice::from_ref(&row), false),
            "a.txt\t\r\n"
        );
        assert_eq!(
            clipboard_text(&[row], true),
            "a.txt\t.txt\tModified\t1\t-\r\n"
        );
        let inv = unified_invocation(Path::new("/r/a"), "", "B");
        assert_eq!(inv.get("revision1"), Some("B"));
        assert!(inv.has("unified"));
        assert_eq!(revert_args("HEAD", "x").join(" "), "checkout HEAD -- x");
    }
}
