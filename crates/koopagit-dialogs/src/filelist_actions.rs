//! The file list's selection, context menu and menu actions
//! (`CGitStatusListCtrl`, spec-menus §1.4–1.6).
//!
//! A dialog wires a [`FileList`](crate::FileRow) like this:
//!
//! ```ignore
//! let menu = FileListMenu::new(env, FileListHost { items, model, refresh });
//! FileListMenu::install(&dlg.global::<FileListBridge>(), &[menu.clone()]);
//! // after every model rebuild:
//! menu.after_rebuild();
//! ```
//!
//! and sets `list-id` / `menu-enabled: true` on the `FileList` in Slint.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use koopagit_core::Repo;
use koopagit_core::fileops;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::listops::{self, BatchReport, IndexFlag};
use koopagit_core::settings::Settings;
use koopagit_core::status::Action as StatusAction;
use slint::{Model, ModelRc, VecModel};

use crate::filelist::Item;
use crate::filelist_columns::{self as fc, Column, ColumnConfig, ColumnLayout, SortKey};
use crate::filelist_menu::{self as fm, FileAction as A, ListInfo, PopMask, RowInfo, st};
use crate::menus::{ActionId, MenuCache};
use crate::progress::{EndRules, PostAction, ProgressJob};
use crate::selection::{Mods, Selection};
use crate::{FileColumn, FileListBridge, FileRow, MenuBlock, keep_alive, msgbox, spawn_launcher};

/// Whether opening `count` diff viewers needs a question first
/// (`CheckMultipleDiffs`: more than `max(3, NumDiffWarning)`).
pub fn exceeds_diff_limit(count: usize, setting: u32) -> bool {
    count > setting.max(3) as usize
}

/// `IDS_STATUSLIST_WARN_MAXDIFF`.
pub fn max_diff_text(count: usize) -> String {
    format!(
        "You have selected {count} items to show the diff for.\nFor every of these items a new instance of the diff viewer will be started.\nDo you really want to show the diff for so many items at once?"
    )
}

/// Which side of a [`CompareStep::Null`] diff is the empty file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullSide {
    Left,
    Right,
}

/// What Compare does for one row (`CGitStatusListCtrl::StartDiff`).
#[derive(Debug, Clone, PartialEq)]
pub enum CompareStep {
    /// Spawn the launcher (`/command:diff …`).
    Launch(Invocation),
    /// `rev:path` against an empty file on `side`.
    Null {
        rev: String,
        path: String,
        side: NullSide,
    },
    /// A merge-combined row: the merge tool on four versions.
    ThreeWay { commit: String, path: String },
}

/// The list's state that [`compare_step`] needs, resolved by the caller.
#[derive(Debug, Clone, Default)]
pub struct CompareEnv {
    pub workdir: PathBuf,
    /// The revision shown; `None` = working tree.
    pub current_version: Option<String>,
    pub amend: bool,
    /// The repository has a commit (`HEAD` resolves).
    pub has_commits: bool,
    /// `<current_version>~1` resolves.
    pub has_parent: bool,
}

/// The revision that still holds a deleted row that is not a folder: the
/// base of a working tree list, else the row's parent. The dispatcher asks
/// git whether the row is a gitlink there, since a deleted submodule has no
/// folder left to say so. `None` for other rows.
pub fn deleted_side_rev(row: &RowInfo, env: &CompareEnv) -> Option<String> {
    if row.is_dir || row.flags & st::DEL == 0 {
        return None;
    }
    match &env.current_version {
        None if !env.has_commits => None,
        None => Some(if env.amend { "HEAD~1" } else { "HEAD" }.to_owned()),
        Some(cv) => Some(fm::parent_rev(cv, row.parent_no)),
    }
}

/// Decides what Compare runs for `row`. Runs no git.
pub fn compare_step(row: &RowInfo, env: &CompareEnv) -> CompareStep {
    let full = env.workdir.join(&row.path);
    let mut inv = Invocation::new("diff").with_paths([full]);
    if row.is_dir {
        inv = inv.with_switch("submodule");
    }
    let Some(cv) = &env.current_version else {
        let base = if env.amend { "HEAD~1" } else { "HEAD" };
        if !row.is_dir && env.has_commits && row.flags & st::DEL != 0 {
            return CompareStep::Null {
                rev: base.to_owned(),
                path: row.path.clone(),
                side: NullSide::Right,
            };
        }
        if env.amend && env.has_commits {
            inv = inv.with("startrev", "HEAD~1");
        }
        return CompareStep::Launch(inv);
    };
    let parent = fm::parent_rev(cv, row.parent_no);
    if !row.is_dir {
        if row.parent_no & fm::MERGE_MASK != 0 {
            return CompareStep::ThreeWay {
                commit: cv.clone(),
                path: row.path.clone(),
            };
        }
        let null = |rev: &str, side| CompareStep::Null {
            rev: rev.to_owned(),
            path: row.path.clone(),
            side,
        };
        if row.flags & st::DEL != 0 {
            return null(&parent, NullSide::Right);
        }
        if row.flags & st::ADD != 0 || !env.has_parent {
            return null(cv, NullSide::Left);
        }
    }
    CompareStep::Launch(inv.with("startrev", parent).with("endrev", cv.clone()))
}

/// The git command whose output "Show changes as unified diff" appends for
/// `row` (`CGitStatusListCtrl`'s `IDGITLC_GNUDIFF1` loop).
pub fn unified_command(row: &RowInfo, env: &CompareEnv) -> Vec<String> {
    let s = |v: &str| v.to_owned();
    let mut args = match &env.current_version {
        None => vec![
            s("diff"),
            s("--no-color"),
            s("--end-of-options"),
            s(if env.amend { "HEAD~1" } else { "HEAD" }),
        ],
        Some(cv) if row.parent_no & fm::MERGE_MASK != 0 => vec![
            s("diff-tree"),
            s("-p"),
            s("-m"),
            s("--no-color"),
            s("--no-commit-id"),
            s("-r"),
            s("--end-of-options"),
            cv.clone(),
        ],
        Some(cv) if row.flags & st::ADD != 0 && !env.has_parent => vec![
            s("diff-tree"),
            s("-p"),
            s("--root"),
            s("--no-color"),
            s("--no-commit-id"),
            s("-r"),
            s("--end-of-options"),
            cv.clone(),
        ],
        Some(cv) => vec![
            s("diff"),
            s("--no-color"),
            s("--end-of-options"),
            fm::parent_rev(cv, row.parent_no),
            cv.clone(),
        ],
    };
    args.extend([s("--"), row.path.clone()]);
    args
}

/// Runs `commands` in order and joins their output. The first failure stops
/// the loop; the text so far comes back with git's error.
fn collect_unified(git: &Git, commands: &[Vec<String>]) -> (String, Option<String>) {
    let mut text = String::new();
    for c in commands {
        match git.run(c) {
            Ok(out) => text.push_str(&out),
            Err(e) => return (text, Some(e.to_string())),
        }
    }
    (text, None)
}

/// Whether "Show log of submodule" reads the commit `current_version`
/// records for the row: in a commit list, for a row that is not deleted,
/// with `LogSubmoduleShowRevision` (`setting`) on.
pub fn wants_submodule_rev(
    action: A,
    row: &RowInfo,
    current_version: Option<&str>,
    setting: u32,
) -> bool {
    action == A::LogSubmodule
        && current_version.is_some()
        && row.flags & st::DEL == 0
        && setting != 0
}

/// The command line of "Show log", "Show log before rename/copy" and "Show
/// log of submodule" for `row` (`GitStatusListCtrl.cpp`). `submodule_rev` is
/// the commit the shown revision records for a submodule. `None` when the
/// action is not a log entry or a rename has no old path.
pub fn log_invocation(
    action: A,
    row: &RowInfo,
    env: &FileListEnv,
    submodule_rev: Option<&str>,
) -> Option<Invocation> {
    let full = |rel: &str| env.workdir.join(rel);
    let with_range = |inv: Invocation| match &env.displayed_range {
        Some(r) => inv.with("range", r.clone()),
        None => inv,
    };
    let folder = |inv: Invocation| {
        if row.is_dir {
            inv.with_switch("submodule")
        } else {
            inv
        }
    };
    match action {
        A::Log => {
            let inv = folder(Invocation::new("log").with_paths([full(&row.path)]));
            Some(match (&env.displayed_range, &env.current_version) {
                (Some(_), _) => with_range(inv),
                (None, Some(cv)) => inv.with("endrev", cv.clone()).with("rev", cv.clone()),
                (None, None) => inv,
            })
        }
        A::LogOldName => {
            let old = row.old_path.as_deref()?;
            Some(with_range(folder(
                Invocation::new("log").with_paths([full(old)]),
            )))
        }
        A::LogSubmodule => {
            let inv = Invocation::new("log").with_paths([full(&row.path)]);
            Some(match submodule_rev {
                Some(h) => inv.with("endrev", h).with("rev", h),
                None => inv,
            })
        }
        _ => None,
    }
}

/// Runs a [`CompareStep`] that does not start the launcher: extracts the
/// files and opens the diff or merge tool.
fn run_compare_step(step: CompareStep, workdir: &Path, alternative: bool) -> crate::DialogResult {
    use crate::diffcmd::{MergeFiles, MergeNames, rev_title, start_diff, start_merge};
    let settings = Settings::load_default();
    match step {
        CompareStep::Launch(inv) => {
            let inv = if alternative {
                inv.with_switch("alternative")
            } else {
                inv
            };
            spawn_launcher(&inv);
        }
        CompareStep::Null { rev, path, side } => {
            let repo = Repo::discover(workdir)?;
            let real = repo.extract_blob(&rev, &path)?;
            let empty = koopagit_core::tempfiles::new_file("empty", "")?.0;
            let (real_title, empty_title) =
                (rev_title(&repo, &path, &rev), format!("{path}: (empty)"));
            let ((left, left_title), (right, right_title)) = match side {
                NullSide::Left => ((empty, empty_title), (real, real_title)),
                NullSide::Right => ((real, real_title), (empty, empty_title)),
            };
            start_diff(
                &settings,
                &left,
                &right,
                &left_title,
                &right_title,
                alternative,
                None,
            );
        }
        CompareStep::ThreeWay { commit, path } => {
            let repo = Repo::discover(workdir)?;
            let merged = repo.extract_blob(&commit, &path)?;
            let mine = repo.extract_blob(&format!("{commit}^1"), &path)?;
            let theirs = repo.extract_blob(&format!("{commit}^2"), &path)?;
            let merge_base = repo
                .git()
                .run([
                    "merge-base",
                    "--end-of-options",
                    &format!("{commit}^1"),
                    &format!("{commit}^2"),
                ])
                .ok()
                .map(|o| o.trim().to_owned())
                .filter(|b| !b.is_empty());
            let base = match merge_base {
                Some(b) => repo.extract_blob(&b, &path)?,
                None => koopagit_core::tempfiles::new_file("empty", "")?.0,
            };
            let merged_name = rev_title(&repo, &path, &commit);
            start_merge(
                &settings,
                MergeFiles {
                    base: &base,
                    theirs: &theirs,
                    mine: &mine,
                    merged: &merged,
                },
                MergeNames {
                    base: "BASE",
                    theirs: "REMOTE",
                    mine: "LOCAL",
                    merged: &merged_name,
                },
                alternative,
                &[],
                repo.workdir(),
            );
        }
    }
    Ok(())
}

/// Copies a "Restore after commit" backup back over `dest`, touches it so the
/// change is noticed (`CopyFile` + `CPathUtils::Touch`) and removes the backup.
pub fn restore_backup(backup: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::copy(backup, dest)?;
    std::fs::File::options()
        .write(true)
        .open(dest)?
        .set_modified(std::time::SystemTime::now())?;
    let _ = std::fs::remove_file(backup);
    Ok(())
}

/// Restores every backup into `workdir` (`CCommitDlg::RestoreFiles`).
pub fn restore_all(workdir: &Path, backups: &HashMap<String, PathBuf>) {
    for (rel, backup) in backups {
        let _ = restore_backup(backup, &workdir.join(rel));
    }
}

/// A refresh function bound after the menu is created (the dialog's reload
/// closure usually needs the menu itself).
pub type LateRefresh = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

/// The owning dialog's data, as closures over its own state.
pub struct FileListHost {
    /// The rows behind the list, in model order.
    pub items: Box<dyn Fn() -> Vec<Item>>,
    pub model: Rc<VecModel<FileRow>>,
    /// Reloads the list (the dialog's F5 path); must end with `after_rebuild()`.
    pub refresh: Box<dyn Fn()>,
    /// The `FileList.columns` model.
    pub columns: Rc<VecModel<FileColumn>>,
    /// Sorts the dialog's rows with [`FileListMenu::sort`] and rebuilds the
    /// model, without reloading.
    pub resort: Box<dyn Fn()>,
}

/// The `FileList.columns` and `FileList.chooser` rows of `layout`: every
/// allowed column (Path first), and the chooser's entries without Path.
/// `captions` renames Path and Status (Changed Files: "File", "Action").
pub fn file_columns(
    layout: &ColumnLayout,
    sort: Option<SortKey>,
    captions: (&str, &str),
) -> (Vec<FileColumn>, Vec<FileColumn>) {
    let cols: Vec<FileColumn> = Column::ALL
        .iter()
        .filter(|&&c| c == Column::Path || layout.is_allowed(c))
        .map(|&c| FileColumn {
            id: c.id(),
            title: match c {
                Column::Path => captions.0,
                Column::Status => captions.1,
                _ => c.title(),
            }
            .into(),
            width: layout.width(c) as f32,
            visible: layout.is_visible(c),
            right: c.right(),
            sort: sort_mark(sort, c),
        })
        .collect();
    let chooser = cols.iter().filter(|c| c.id != 0).cloned().collect();
    (cols, chooser)
}

/// `FileColumn.sort` of `column`: 0 not sorted, 1 ascending, 2 descending.
fn sort_mark(sort: Option<SortKey>, column: Column) -> i32 {
    match sort {
        Some(k) if k.column == column => {
            if k.ascending {
                1
            } else {
                2
            }
        }
        _ => 0,
    }
}

/// Moves the sort arrow in `columns` to `sort`, keeping every other field
/// (a width the user just dragged stays).
pub fn set_sort_marks(columns: &VecModel<FileColumn>, sort: Option<SortKey>) {
    for i in 0..columns.row_count() {
        let Some(mut col) = columns.row_data(i) else {
            continue;
        };
        let mark = Column::from_id(col.id).map_or(0, |c| sort_mark(sort, c));
        if col.sort != mark {
            col.sort = mark;
            columns.set_row_data(i, col);
        }
    }
}

/// Dialog-level settings of one list.
#[derive(Debug, Clone)]
pub struct FileListEnv {
    /// Matches the `FileList`'s `list-id` in Slint.
    pub list_id: i32,
    pub workdir: PathBuf,
    pub mask: PopMask,
    pub has_wc: bool,
    /// Commit dialog amending without "Show diff to last commit": diffs and
    /// reverts use `HEAD~1`.
    pub amend: bool,
    /// The revision shown; `None` = working tree.
    pub current_version: Option<String>,
    /// SyncDlg's `m_Rev1`/`m_Rev2`.
    pub revisions: Option<(String, String)>,
    /// Window title used for progress dialogs started from the menu.
    pub title: String,
    /// The range the Log shows (`m_sDisplayedBranch`); `None` elsewhere.
    pub displayed_range: Option<String>,
}

impl FileListEnv {
    pub fn working_tree(list_id: i32, workdir: &Path, mask: PopMask, title: &str) -> Self {
        FileListEnv {
            list_id,
            workdir: workdir.to_owned(),
            mask,
            has_wc: true,
            amend: false,
            current_version: None,
            revisions: None,
            title: title.to_owned(),
            displayed_range: None,
        }
    }
}

/// A file remembered by "Mark for comparison".
#[derive(Debug, Clone)]
struct Marked {
    full: PathBuf,
    rel: String,
    rev: Option<String>,
}

/// A dialog's handler for a row (Enter) and for the rows' new check state (Space).
type RowHook = Rc<dyn Fn(usize)>;
type ToggleHook = Rc<dyn Fn(&[usize], bool)>;
/// A dialog's handler for a new current row (`None`: no current row).
pub(crate) type CurrentHook = Rc<dyn Fn(Option<usize>)>;

/// What a FileListBridge callback set needs from one list's controller.
pub trait FileListHandler {
    fn pressed(&self, row: usize, toggle: bool, range: bool);
    fn right_pressed(&self, row: usize, shift: bool);
    fn menu(&self, row: i32) -> ModelRc<MenuBlock>;
    fn chosen(&self, id: i32);
    /// FileListBridge key codes; returns the new current row (-1 = none).
    fn key(&self, code: i32, shift: bool) -> i32;
    /// Enter (`shift`: Shift is held); `false` lets the list activate its
    /// current row itself.
    fn activate(&self, shift: bool) -> bool;
    fn space(&self) {}
    fn copy(&self, with_status: bool);
    fn delete(&self, _permanent: bool) {}
    fn header_clicked(&self, _column: i32) {}
    fn column_resized(&self, _column: i32, _width: i32) {}
    fn column_toggled(&self, _column: i32) {}
    fn columns_reset(&self) {}
}

/// Finds the handler of a list by `list-id`.
pub type Route = Rc<dyn Fn(i32) -> Option<Rc<dyn FileListHandler>>>;

/// Installs bridge callbacks that route to `route(list_id)`.
pub fn install_routed(bridge: &FileListBridge<'_>, route: Route) {
    {
        let route = route.clone();
        bridge.on_pressed(move |list, row, toggle, range| {
            if let Some(h) = route(list) {
                h.pressed(row as usize, toggle, range);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_right_pressed(move |list, row, shift| {
            if let Some(h) = route(list) {
                h.right_pressed(row as usize, shift);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_menu(move |list, row| match route(list) {
            Some(h) => h.menu(row),
            None => ModelRc::default(),
        });
    }
    {
        let route = route.clone();
        bridge.on_chosen(move |list, _row, id| {
            if let Some(h) = route(list) {
                h.chosen(id);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_key(move |list, code, shift| route(list).map_or(-1, |h| h.key(code, shift)));
    }
    {
        let route = route.clone();
        bridge.on_activate(move |list, shift| route(list).is_some_and(|h| h.activate(shift)));
    }
    {
        let route = route.clone();
        bridge.on_space(move |list| {
            if let Some(h) = route(list) {
                h.space();
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_copy(move |list, with_status| {
            if let Some(h) = route(list) {
                h.copy(with_status);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_delete(move |list, permanent| {
            if let Some(h) = route(list) {
                h.delete(permanent);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_header_clicked(move |list, column| {
            if let Some(h) = route(list) {
                h.header_clicked(column);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_column_resized(move |list, column, width| {
            if let Some(h) = route(list) {
                h.column_resized(column, width);
            }
        });
    }
    {
        let route = route.clone();
        bridge.on_column_toggled(move |list, column| {
            if let Some(h) = route(list) {
                h.column_toggled(column);
            }
        });
    }
    bridge.on_columns_reset(move |list| {
        if let Some(h) = route(list) {
            h.columns_reset();
        }
    });
}

impl FileListHandler for FileListMenu {
    fn pressed(&self, row: usize, toggle: bool, range: bool) {
        self.click(row, Mods { toggle, range });
    }
    fn right_pressed(&self, row: usize, shift: bool) {
        self.shift.set(shift);
        self.right_click(row);
    }
    fn menu(&self, row: i32) -> ModelRc<MenuBlock> {
        FileListMenu::menu(self, row)
    }
    fn chosen(&self, id: i32) {
        self.run(id);
    }
    fn key(&self, code: i32, shift: bool) -> i32 {
        FileListMenu::key(self, code, shift)
    }
    fn activate(&self, _shift: bool) -> bool {
        FileListMenu::activate(self)
    }
    fn space(&self) {
        FileListMenu::space(self);
    }
    fn copy(&self, with_status: bool) {
        FileListMenu::copy(self, with_status);
    }
    fn delete(&self, permanent: bool) {
        self.delete_key(permanent);
    }
    fn header_clicked(&self, column: i32) {
        FileListMenu::header_clicked(self, column);
    }
    fn column_resized(&self, column: i32, width: i32) {
        FileListMenu::column_resized(self, column, width);
    }
    fn column_toggled(&self, column: i32) {
        FileListMenu::column_toggled(self, column);
    }
    fn columns_reset(&self) {
        FileListMenu::columns_reset(self);
    }
}

pub struct FileListMenu {
    env: RefCell<FileListEnv>,
    host: FileListHost,
    selection: RefCell<Selection>,
    cache: MenuCache,
    shift: Cell<bool>,
    backups: RefCell<HashMap<String, PathBuf>>,
    marked: RefCell<Option<Marked>>,
    /// The dialog's per-row activation (Enter) and check-mark change (Space).
    on_activate: RefCell<Option<RowHook>>,
    on_toggle: RefCell<Option<ToggleHook>>,
    /// Called when the current row changes.
    on_current: RefCell<Option<CurrentHook>>,
    last_current: Cell<Option<usize>>,
    /// Paths locked on the LFS server, once `git lfs locks` answered.
    lfs_locks: RefCell<Option<std::collections::HashSet<String>>>,
    /// Counts lock loads, so only the latest one is kept.
    lfs_load: Cell<u64>,
    /// Called when the set of selected rows changes.
    on_selection: RefCell<Option<Rc<dyn Fn()>>>,
    last_selected: RefCell<Vec<usize>>,
    me: RefCell<Weak<FileListMenu>>,
    /// The visible columns and widths (`ColumnManager`).
    layout: RefCell<ColumnLayout>,
    /// The header-click sort; lives for the window, never saved.
    sort_key: Cell<Option<SortKey>>,
    /// `FileList.chooser`: the column chooser's entries.
    chooser: Rc<VecModel<FileColumn>>,
    /// `RelativeTimes`: Last Modified as "3 days ago".
    relative_times: Cell<bool>,
}

impl FileListMenu {
    pub fn new(env: FileListEnv, host: FileListHost) -> Rc<Self> {
        let menu = Rc::new(FileListMenu {
            env: RefCell::new(env),
            host,
            selection: RefCell::new(Selection::default()),
            cache: MenuCache::default(),
            shift: Cell::new(false),
            backups: RefCell::new(HashMap::new()),
            marked: RefCell::new(None),
            on_activate: RefCell::new(None),
            on_toggle: RefCell::new(None),
            on_current: RefCell::new(None),
            last_current: Cell::new(None),
            lfs_locks: RefCell::new(None),
            lfs_load: Cell::new(0),
            on_selection: RefCell::new(None),
            last_selected: RefCell::new(Vec::new()),
            me: RefCell::new(Weak::new()),
            layout: RefCell::new(ColumnLayout::new(ColumnConfig::FILE_DIFF, false)),
            sort_key: Cell::new(None),
            chooser: Rc::new(VecModel::default()),
            relative_times: Cell::new(false),
        });
        *menu.me.borrow_mut() = Rc::downgrade(&menu);
        menu
    }

    /// Routes the window's `FileListBridge` events to `lists` by `list-id`.
    pub fn install(bridge: &FileListBridge<'_>, lists: &[Rc<FileListMenu>]) {
        let lists: Vec<Weak<FileListMenu>> = lists.iter().map(Rc::downgrade).collect();
        install_routed(
            bridge,
            Rc::new(move |id: i32| {
                lists
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|l| l.env.borrow().list_id == id)
                    .map(|l| l as Rc<dyn FileListHandler>)
            }),
        );
    }

    /// Loads this dialog's saved columns (`ColumnManager::ReadSettings`) and
    /// fills the columns and chooser models. Call once after [`Self::new`].
    pub fn set_columns(&self, config: ColumnConfig, uses_lfs: bool) {
        let settings = Settings::load_default();
        self.relative_times
            .set(settings.bool("RelativeTimes", false));
        *self.layout.borrow_mut() = ColumnLayout::load(&settings, config, uses_lfs);
        self.update_columns();
    }

    /// The `FileList.chooser` model.
    pub fn chooser_model(&self) -> ModelRc<FileColumn> {
        ModelRc::from(self.chooser.clone())
    }

    fn update_columns(&self) {
        let (cols, chooser) = file_columns(
            &self.layout.borrow(),
            self.sort_key.get(),
            ("Path", "Status"),
        );
        self.host.columns.set_vec(cols);
        self.chooser.set_vec(chooser);
    }

    /// Whether Last Modified or Size is shown (a load reads times and sizes).
    pub fn wants_time_size(&self) -> bool {
        let l = self.layout.borrow();
        l.is_visible(Column::LastModified) || l.is_visible(Column::Size)
    }

    /// Whether LFS Lock Owner is shown (a load runs `git lfs locks`).
    pub fn wants_lfs(&self) -> bool {
        self.layout.borrow().is_visible(Column::LfsLockOwner)
    }

    /// Whether a line-count column is shown (a load reads the numstat).
    pub fn wants_numstat(&self) -> bool {
        let l = self.layout.borrow();
        l.is_visible(Column::LinesAdded) || l.is_visible(Column::LinesRemoved)
    }

    /// A model row for `item`, with Last Modified as `RelativeTimes` says.
    pub fn row(&self, item: &Item, numstat: &HashMap<String, (u32, u32)>) -> FileRow {
        let now = self.relative_times.get().then(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        });
        crate::filelist::to_row_styled(item, numstat, now)
    }

    /// Applies the current sort to `items`; nothing without a sort.
    pub fn sort(&self, items: &mut Vec<Item>, numstat: &HashMap<String, (u32, u32)>) {
        if let Some(order) = self.sort_order(items, numstat) {
            fc::apply_order(items, &order);
        }
    }

    /// The current sort as old indexes, for dialogs with parallel lists.
    pub fn sort_order(
        &self,
        items: &[Item],
        numstat: &HashMap<String, (u32, u32)>,
    ) -> Option<Vec<usize>> {
        self.sort_key
            .get()
            .map(|k| fc::sort_order(items, numstat, k))
    }

    /// A header click: sorts by the column (again: reversed), keeping the
    /// selected files and the current file.
    pub fn header_clicked(&self, column: i32) {
        let Some(c) = Column::from_id(column) else {
            return;
        };
        self.sort_key.set(Some(fc::click(self.sort_key.get(), c)));
        let before = (self.host.items)();
        let (paths, current) = {
            let sel = self.selection.borrow();
            let path = |i: usize| before.get(i).map(|it| it.entry.path.clone());
            (
                sel.rows().filter_map(path).collect::<Vec<_>>(),
                sel.current().and_then(path),
            )
        };
        (self.host.resort)();
        let after = (self.host.items)();
        let index: HashMap<&str, usize> = after
            .iter()
            .enumerate()
            .map(|(i, it)| (it.entry.path.as_str(), i))
            .collect();
        let rows: Vec<usize> = paths
            .iter()
            .filter_map(|p| index.get(p.as_str()).copied())
            .collect();
        let current = current.and_then(|p| index.get(p.as_str()).copied());
        self.selection.borrow_mut().set(rows, current);
        self.after_rebuild();
        self.update_columns();
    }

    /// The chooser shows or hides a column. Showing a column whose data a
    /// load reads only when shown reloads the list.
    pub fn column_toggled(&self, column: i32) {
        let Some(c) = Column::from_id(column) else {
            return;
        };
        let needs_data = |l: &ColumnLayout| {
            [
                Column::LastModified,
                Column::Size,
                Column::LfsLockOwner,
                Column::LinesAdded,
                Column::LinesRemoved,
            ]
            .iter()
            .filter(|&&c| l.is_visible(c))
            .count()
        };
        let reload = {
            let mut l = self.layout.borrow_mut();
            let before = needs_data(&l);
            l.toggle(c);
            needs_data(&l) > before
        };
        self.layout_changed(reload);
    }

    /// "Reset columns", after a Yes/No question.
    pub fn columns_reset(&self) {
        self.confirm(
            "Do you really want to reset the columns to their default settings?",
            |m| {
                let reload = {
                    let mut l = m.layout.borrow_mut();
                    let before = l.visible_mask();
                    l.reset();
                    l.visible_mask() & !before != 0
                };
                m.layout_changed(reload);
            },
        );
    }

    /// The user dragged a column to `width` logical pixels.
    pub fn column_resized(&self, column: i32, width: i32) {
        let Some(c) = Column::from_id(column) else {
            return;
        };
        self.layout.borrow_mut().set_width(c, width.max(0) as u32);
        self.save_layout();
    }

    fn layout_changed(&self, reload: bool) {
        self.save_layout();
        self.update_columns();
        if reload {
            (self.host.refresh)();
        }
    }

    fn save_layout(&self) {
        let mut settings = Settings::load_default();
        self.layout.borrow().save(&mut settings);
        let _ = settings.save();
    }

    /// The selection (for a handler that shares this list's rows).
    pub(crate) fn selection(&self) -> Selection {
        self.selection.borrow().clone()
    }

    /// Enter runs `f` on every selected row (`OnNMReturn`). Without it the list
    /// activates only its current row.
    pub fn set_on_activate(&self, f: impl Fn(usize) + 'static) {
        *self.on_activate.borrow_mut() = Some(Rc::new(f));
    }

    /// Space changes check marks through `f` (rows, checked), called once with
    /// every affected row, as clicks on the rows' checkboxes would. Without it
    /// Space does nothing.
    pub fn set_on_toggle(&self, f: impl Fn(&[usize], bool) + 'static) {
        *self.on_toggle.borrow_mut() = Some(Rc::new(f));
    }

    /// Re-applies the selection after the dialog rebuilt its model.
    pub fn after_rebuild(&self) {
        let len = self.host.model.row_count();
        self.selection.borrow_mut().clamp(len);
        self.apply_selection();
        self.cache.invalidate();
        self.load_lfs_locks();
    }

    /// Reads the LFS locks in the background for a working tree list whose
    /// menu can show LFS Lock or Unlock (`FillLFSLocks`), when the LFS Lock
    /// Owner column is hidden (the column's own load covers it otherwise).
    /// A failure leaves the state unknown, so both entries show; no message
    /// is shown.
    fn load_lfs_locks(&self) {
        let (workdir, wanted) = {
            let env = self.env.borrow();
            (
                env.workdir.clone(),
                env.current_version.is_none()
                    && env.mask.has(PopMask::LFS_LOCK | PopMask::LFS_UNLOCK)
                    && !self.wants_lfs(),
            )
        };
        if !wanted || !Repo::discover(&workdir).is_ok_and(|r| r.state().uses_lfs) {
            return;
        }
        let load = self.lfs_load.get() + 1;
        self.lfs_load.set(load);
        let me = self.me.borrow().clone();
        crate::worker::background(
            move || {
                Repo::discover(&workdir)
                    .and_then(|r| r.lfs_locked_paths())
                    .ok()
            },
            move |locks| {
                if let Some(m) = me.upgrade()
                    && m.lfs_load.get() == load
                {
                    *m.lfs_locks.borrow_mut() = locks;
                    m.cache.invalidate();
                }
            },
        );
    }

    /// Paths (repository-relative) known to be LFS-locked; `None` when the list
    /// has no lock column, so the menu offers both "LFS Lock" and "LFS Unlock".
    pub fn set_lfs_locks(&self, locked: Option<HashSet<String>>) {
        *self.lfs_locks.borrow_mut() = locked;
        self.cache.invalidate();
    }

    /// Changes the shown revision (Log changed-files pane); clears the selection.
    pub fn set_current_version(&self, rev: Option<String>) {
        self.env.borrow_mut().current_version = rev;
        *self.selection.borrow_mut() = Selection::default();
        self.cache.invalidate();
        self.notify_current();
        self.notify_selection();
    }

    /// The range the Log loaded its history with, for the log entries' `/range:`.
    pub fn set_displayed_range(&self, range: Option<String>) {
        self.env.borrow_mut().displayed_range = range;
    }

    /// SyncDlg's two revisions for "Compare revisions".
    pub fn set_revisions(&self, revs: Option<(String, String)>) {
        self.env.borrow_mut().revisions = revs;
        self.cache.invalidate();
    }

    pub fn set_amend(&self, amend: bool) {
        self.env.borrow_mut().amend = amend;
        self.cache.invalidate();
    }

    /// Rows currently selected (model order).
    pub fn selected_rows(&self) -> Vec<usize> {
        self.selection.borrow().to_vec()
    }

    /// "Restore after commit" backups: repository path → backup file.
    pub fn backups(&self) -> HashMap<String, PathBuf> {
        self.backups.borrow().clone()
    }

    /// Replaces the backups, e.g. with those of a previous Commit dialog round.
    pub fn set_backups(&self, backups: HashMap<String, PathBuf>) {
        *self.backups.borrow_mut() = backups;
    }

    /// Takes the backups out, leaving none.
    pub fn take_backups(&self) -> HashMap<String, PathBuf> {
        std::mem::take(&mut *self.backups.borrow_mut())
    }

    fn click(&self, row: usize, mods: Mods) {
        self.selection.borrow_mut().click(row, mods);
        self.apply_selection();
        self.cache.invalidate();
    }

    fn right_click(&self, row: usize) {
        self.selection.borrow_mut().right_click(row);
        self.apply_selection();
        self.cache.invalidate();
    }

    /// Navigation keys; returns the new current row (-1 = none).
    fn key(&self, code: i32, shift: bool) -> i32 {
        let len = self.host.model.row_count();
        let current = {
            let mut sel = self.selection.borrow_mut();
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
        self.cache.invalidate();
        current.map_or(-1, |c| c as i32)
    }

    /// Enter: activates every selected row; `false` when the dialog has no hook.
    fn activate(&self) -> bool {
        let Some(f) = self.on_activate.borrow().clone() else {
            return false;
        };
        let rows = self.selection.borrow().to_vec();
        self.check_multiple_diffs(rows.len(), move |_| {
            for row in rows {
                f(row);
            }
        });
        true
    }

    /// `CGitStatusListCtrl::CheckMultipleDiffs`: runs `then` at once for a few
    /// diffs, and asks first when `count` exceeds `max(3, NumDiffWarning)`.
    pub fn check_multiple_diffs(&self, count: usize, then: impl FnOnce(&FileListMenu) + 'static) {
        let setting = Settings::load_default().dword("NumDiffWarning", 10);
        if exceeds_diff_limit(count, setting) {
            self.confirm(&max_diff_text(count), then);
        } else {
            then(self);
        }
    }

    /// Space: flips the current row's check mark and gives every selected row
    /// the same state when the current row is part of the selection.
    fn space(&self) {
        let Some(f) = self.on_toggle.borrow().clone() else {
            return;
        };
        let (current, rows) = {
            let sel = self.selection.borrow();
            let Some(current) = sel.current() else { return };
            let rows = if sel.contains(current) {
                sel.to_vec()
            } else {
                vec![current]
            };
            (current, rows)
        };
        let model = &self.host.model;
        let Some(checked) = model.row_data(current).map(|r| !r.checked) else {
            return;
        };
        let rows: Vec<usize> = rows
            .into_iter()
            .filter(|&row| match model.row_data(row) {
                Some(mut data) => {
                    // A partially staged row shows as checked; Space unchecks it.
                    if data.checked != checked || data.partial {
                        data.checked = checked;
                        data.partial = false;
                        model.set_row_data(row, data);
                    }
                    true
                }
                None => false,
            })
            .collect();
        f(&rows, checked);
    }

    /// Ctrl+C copies the selected relative paths; Ctrl+Shift+C adds the status column.
    fn copy(&self, with_status: bool) {
        let text = self.copy_text(with_status);
        if text.is_empty() {
            return;
        }
        if !crate::clipboard::copy(&text) {
            msgbox::ask_async("Copy to clipboard", &text, &["OK"], |_| {});
        }
    }

    /// `CopySelectedEntriesToClipboard(GITSLC_COLFILENAME [| GITSLC_COLSTATUS])`:
    /// relative paths, or a title line and then path and status per row.
    fn copy_text(&self, with_status: bool) -> String {
        let items = (self.host.items)();
        let model = &self.host.model;
        let sel = self.selection.borrow();
        if sel.is_empty() {
            return String::new();
        }
        let mut lines = Vec::new();
        if with_status {
            lines.push("Path\tStatus".to_owned());
        }
        for i in sel.rows() {
            let Some(item) = items.get(i) else { continue };
            if with_status {
                let status = model.row_data(i).map(|r| r.status).unwrap_or_default();
                lines.push(format!("{}\t{status}", item.entry.path));
            } else {
                lines.push(item.entry.path.clone());
            }
        }
        join_lines(lines.into_iter())
    }

    /// Delete / Shift+Delete: only when the list allows "Delete" and the current
    /// row is unversioned or ignored; then deletes every selected row.
    fn delete_key(&self, permanent: bool) {
        if !self.env.borrow().mask.allows(A::Delete) {
            return;
        }
        let items = (self.host.items)();
        let current = self.selection.borrow().current();
        let deletable = current.and_then(|c| items.get(c)).is_some_and(|i| {
            matches!(
                i.entry.action(),
                StatusAction::Unversioned | StatusAction::Ignored
            )
        });
        let selected = self.selected_items();
        if !deletable || selected.is_empty() {
            return;
        }
        if permanent {
            let text = match selected.as_slice() {
                [one] => format!(
                    "Are you sure you want to permanently delete \"{}\"?",
                    one.entry.path
                ),
                _ => format!(
                    "Are you sure you want to permanently delete these {} items?",
                    selected.len()
                ),
            };
            self.confirm(&text, move |m| m.report(m.delete_files(&selected, true)));
        } else {
            self.report(self.delete_files(&selected, false));
        }
    }

    fn report(&self, r: crate::DialogResult) {
        if let Err(e) = r {
            msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
        }
    }

    fn apply_selection(&self) {
        {
            let sel = self.selection.borrow();
            let model = &self.host.model;
            for i in 0..model.row_count() {
                if let Some(mut row) = model.row_data(i) {
                    let want = sel.contains(i);
                    if row.selected != want {
                        row.selected = want;
                        model.set_row_data(i, row);
                    }
                }
            }
        }
        self.notify_current();
        self.notify_selection();
    }

    /// Calls `f` whenever the set of selected rows changes (the patch pane).
    pub fn set_on_selection(&self, f: impl Fn() + 'static) {
        *self.on_selection.borrow_mut() = Some(Rc::new(f));
    }

    fn notify_selection(&self) {
        let rows = self.selection.borrow().to_vec();
        if *self.last_selected.borrow() == rows {
            return;
        }
        *self.last_selected.borrow_mut() = rows;
        let hook = self.on_selection.borrow().clone();
        if let Some(f) = hook {
            f();
        }
    }

    /// Makes `row` the only selected and current row.
    pub fn select_only(&self, row: usize) {
        self.selection.borrow_mut().select_only(row);
        self.apply_selection();
    }

    /// The current row, if any.
    pub fn current_row(&self) -> Option<usize> {
        self.selection.borrow().current()
    }

    /// Calls `f` whenever the current row changes (click, keys, select-all, reset).
    pub fn set_on_current(&self, f: impl Fn(Option<usize>) + 'static) {
        *self.on_current.borrow_mut() = Some(Rc::new(f));
    }

    fn notify_current(&self) {
        let current = self.selection.borrow().current();
        if self.last_current.replace(current) != current {
            let hook = self.on_current.borrow().clone();
            if let Some(f) = hook {
                f(current);
            }
        }
    }

    fn menu(&self, row: i32) -> ModelRc<MenuBlock> {
        let Ok(r) = usize::try_from(row) else {
            return ModelRc::default();
        };
        if !self.selection.borrow().contains(r) {
            self.right_click(r);
        }
        self.cache.get(row, || self.build(r))
    }

    fn selected_items(&self) -> Vec<Item> {
        let items = (self.host.items)();
        self.selection
            .borrow()
            .rows()
            .filter_map(|i| items.get(i).cloned())
            .collect()
    }

    fn row_info(&self, repo: Option<&Repo>, item: &Item) -> RowInfo {
        let env = self.env.borrow();
        let mut flags = fm::status_flags(item.entry.action());
        if env.current_version.is_none()
            && flags & (st::UNV | st::IGN) == 0
            && let Some(repo) = repo
        {
            let (assume, skip) = repo.index_flags(env.workdir.join(&item.entry.path));
            if assume {
                flags |= st::ASSUMEVALID;
            }
            if skip {
                flags |= st::SKIPWORKTREE;
            }
        }
        RowInfo {
            path: item.entry.path.clone(),
            old_path: item.entry.old_path.clone(),
            flags,
            is_dir: item.is_dir,
            has_backup: self.backups.borrow().contains_key(&item.entry.path),
            // The LFS Lock Owner column when shown, else the background load.
            lfs_locked: if self.wants_lfs() {
                Some(item.meta.lfs_owner.as_ref().is_some_and(|o| !o.is_empty()))
            } else {
                self.lfs_locks
                    .borrow()
                    .as_ref()
                    .map(|locks| locks.contains(&item.entry.path))
            },
            parent_no: item.parent_no,
        }
    }

    /// The list's state; the parent title is that of the focused row's parent.
    fn list_info(&self, repo: Option<&Repo>, parent_no: u32) -> ListInfo {
        let env = self.env.borrow();
        let state = repo.map(Repo::state).unwrap_or_default();
        let parent_title = env.current_version.as_ref().and_then(|cv| {
            let parent = fm::parent_rev(cv, parent_no);
            let out = Git::new(&env.workdir)
                .run([
                    "log",
                    "-1",
                    "--format=%s%x00%h",
                    "--end-of-options",
                    &parent,
                    "--",
                ])
                .ok()?;
            let (subject, short) = out.trim_end().split_once('\0')?;
            Some((subject.to_owned(), short.to_owned()))
        });
        ListInfo {
            current_version: env.current_version.clone(),
            has_wc: env.has_wc,
            amend: env.amend,
            has_two_revisions: env.revisions.is_some(),
            initial_repo: state.head.is_none(),
            rebase_active: state.rebase_active,
            uses_lfs: state.uses_lfs,
            shift: self.shift.get(),
            parent_title,
            marked_label: self.marked_label(),
        }
    }

    fn marked_label(&self) -> Option<String> {
        if let Some(m) = self.marked.borrow().as_ref() {
            let short = |r: &str| r.chars().take(8).collect::<String>();
            return Some(match &m.rev {
                Some(rev) => format!("{}:{}", m.rel, short(rev)),
                None => m.rel.clone(),
            });
        }
        let stored = Settings::load_default().string(DIFF_LATER, "");
        (!stored.is_empty()).then_some(stored)
    }

    fn build(&self, row: usize) -> Vec<crate::menus::Entry> {
        let workdir = self.env.borrow().workdir.clone();
        let repo = Repo::discover(&workdir).ok();
        let items = (self.host.items)();
        let sel: Vec<RowInfo> = self
            .selection
            .borrow()
            .rows()
            .filter_map(|i| items.get(i))
            .map(|it| self.row_info(repo.as_ref(), it))
            .collect();
        let Some(focused) = items.get(row).map(|it| self.row_info(repo.as_ref(), it)) else {
            return Vec::new();
        };
        let mask = self.env.borrow().mask;
        let info = self.list_info(repo.as_ref(), focused.parent_no);
        fm::build(&sel, &focused, mask, &info)
    }

    // ------------------------------------------------------------ actions

    fn run(&self, id: i32) {
        let Some(action) = A::from_id(id) else { return };
        let items = self.selected_items();
        if items.is_empty() {
            return;
        }
        if let Err(e) = self.dispatch(action, &items) {
            msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
        }
        self.cache.invalidate();
    }

    fn refresh_later(&self) -> impl Fn() + 'static {
        let me = self.me.borrow().clone();
        move || {
            if let Some(m) = me.upgrade() {
                (m.host.refresh)();
            }
        }
    }

    fn git(&self) -> Git {
        Git::new(&self.env.borrow().workdir)
    }

    fn full(&self, rel: &str) -> PathBuf {
        self.env.borrow().workdir.join(rel)
    }

    /// Runs git command lines in a progress window, refreshing the list after.
    fn progress(&self, title: &str, commands: Vec<Vec<String>>, post: Vec<PostAction>) {
        self.progress_then(title, commands, post, || {});
    }

    /// [`Self::progress`], running `on_success` before the refresh when every
    /// command succeeded.
    fn progress_then(
        &self,
        title: &str,
        commands: Vec<Vec<String>>,
        post: Vec<PostAction>,
        on_success: impl Fn() + 'static,
    ) {
        let job = ProgressJob {
            end: EndRules::default(),
            prepare: None,
            title: format!("{} - {title}", self.env.borrow().title),
            git: self.git(),
            commands,
            post_actions: post,
            close_on_end: CloseOnEnd::IfNoOptions,
        };
        let refresh = self.refresh_later();
        let done = move |ok: bool| {
            if ok {
                on_success();
            }
            refresh();
        };
        match crate::progress::start(job, done) {
            Ok(d) => keep_alive(d),
            Err(e) => eprintln!("koopagit: {e}"),
        }
    }

    /// Asks a yes/no question without blocking; runs `then` on "Yes".
    fn confirm(&self, text: &str, then: impl FnOnce(&FileListMenu) + 'static) {
        self.confirm_with(text, &["Yes", "No"], 0, then);
    }

    /// Like [`Self::confirm`] with other buttons and Enter on `default`;
    /// `then` runs for the first button.
    fn confirm_with(
        &self,
        text: &str,
        buttons: &[&str],
        default: usize,
        then: impl FnOnce(&FileListMenu) + 'static,
    ) {
        let me = self.me.borrow().clone();
        msgbox::ask_async_default("KoopaGit", text, buttons, default, move |a| {
            if a == Some(0)
                && let Some(m) = me.upgrade()
            {
                then(&m);
            }
        });
    }

    fn dispatch(&self, action: A, items: &[Item]) -> crate::DialogResult {
        let rels: Vec<String> = items.iter().map(|i| i.entry.path.clone()).collect();
        let fulls: Vec<PathBuf> = rels.iter().map(|r| self.full(r)).collect();
        let env = self.env.borrow().clone();
        let base = if env.amend { "HEAD~1" } else { "HEAD" };
        let first = &items[0];
        // The parent entries follow the row the menu was opened on.
        let focus_parent = self
            .selection
            .borrow()
            .current()
            .and_then(|c| (self.host.items)().get(c).map(|i| i.parent_no))
            .unwrap_or(first.parent_no);
        let first_full = fulls[0].clone();
        match action {
            A::EditConflict => {
                spawn_launcher(&Invocation::new("conflicteditor").with_paths([first_full]))
            }
            A::ResolveConflict | A::ResolveTheirs | A::ResolveMine => {
                let rels = rels.clone();
                self.confirm(
                    "Are you sure you want to mark the conflicted file(s) as resolved?",
                    move |m| {
                        let cmds = match action {
                            A::ResolveTheirs => listops::resolve_side(true, &rels),
                            A::ResolveMine => listops::resolve_side(false, &rels),
                            _ => fileops::resolve(&rels),
                        };
                        let workdir = m.env.borrow().workdir.clone();
                        m.progress_then("Resolve", cmds, vec![], move || {
                            crate::fileops::remove_merge_temp_files(&workdir, &rels);
                        });
                    },
                );
            }
            A::Add | A::AddExe | A::AddLink => {
                let cmds = match action {
                    A::AddExe => listops::add_executable(&rels),
                    A::AddLink => listops::add_as_symlink(&self.git(), &rels)?,
                    _ => fileops::add(&rels),
                };
                let mut post = Vec::new();
                if env.mask.has(PopMask::COMMIT) {
                    post.push(PostAction::on_success(
                        "Commit...",
                        Invocation::new("commit").with_paths(fulls.clone()),
                    ));
                }
                self.progress("Add", cmds, post);
            }
            A::Commit => spawn_launcher(&Invocation::new("commit").with_paths(fulls)),
            A::Compare => {
                let repo = Repo::discover_including_bare(&env.workdir).ok();
                let resolves = |rev: &str| {
                    repo.as_ref().is_some_and(|r| {
                        r.git()
                            .output(["rev-parse", "--verify", "-q", "--end-of-options", rev])
                            .is_ok_and(|o| o.success())
                    })
                };
                let cenv = CompareEnv {
                    workdir: env.workdir.clone(),
                    current_version: env.current_version.clone(),
                    amend: env.amend,
                    has_commits: resolves("HEAD"),
                    has_parent: env
                        .current_version
                        .as_ref()
                        .is_some_and(|cv| resolves(&format!("{cv}~1"))),
                };
                // A deleted submodule has no folder: ask git whether the row
                // was a gitlink, so it opens the Submodule Diff window.
                let rows: Vec<RowInfo> = items
                    .iter()
                    .map(|i| {
                        let mut row = self.row_info(repo.as_ref(), i);
                        if let (Some(r), Some(rev)) = (&repo, deleted_side_rev(&row, &cenv)) {
                            row.is_dir =
                                koopagit_core::subdiff::is_gitlink(r, &row.path, Some(&rev));
                        }
                        row
                    })
                    .collect();
                let alternative = self.shift.get();
                self.check_multiple_diffs(rows.len(), move |_| {
                    for row in &rows {
                        let step = compare_step(row, &cenv);
                        if let Err(e) = run_compare_step(step, &cenv.workdir, alternative) {
                            tell(&e.to_string());
                            break;
                        }
                    }
                });
            }
            A::GnuDiff1 => {
                // One text from one git command per row, in one window.
                let repo = Repo::discover_including_bare(&env.workdir).ok();
                let has_parent = env.current_version.as_ref().is_some_and(|cv| {
                    repo.as_ref().is_some_and(|r| {
                        r.git()
                            .output([
                                "rev-parse",
                                "--verify",
                                "-q",
                                "--end-of-options",
                                &format!("{cv}~1"),
                            ])
                            .is_ok_and(|o| o.success())
                    })
                });
                let cenv = CompareEnv {
                    workdir: env.workdir.clone(),
                    current_version: env.current_version.clone(),
                    amend: env.amend,
                    has_commits: true,
                    has_parent,
                };
                let commands: Vec<Vec<String>> = items
                    .iter()
                    .map(|i| unified_command(&self.row_info(repo.as_ref(), i), &cenv))
                    .collect();
                let title = env
                    .current_version
                    .clone()
                    .unwrap_or_else(|| base.to_owned());
                let workdir = env.workdir.clone();
                crate::worker::background(
                    move || collect_unified(&Git::new(&workdir), &commands),
                    move |(text, error): (String, Option<String>)| {
                        let stem: String = title.chars().take(8).collect();
                        crate::diffcmd::show_patch(&stem, &text, Some(&title));
                        if let Some(e) = error {
                            tell(&e);
                        }
                    },
                );
            }
            A::CompareWc | A::CompareParentWc => {
                if let Some(cv) = &env.current_version {
                    let rev = if action == A::CompareParentWc {
                        fm::parent_rev(cv, focus_parent)
                    } else {
                        cv.clone()
                    };
                    let fulls = fulls.clone();
                    self.check_multiple_diffs(fulls.len(), move |_| {
                        for full in &fulls {
                            spawn_launcher(
                                &Invocation::new("diff")
                                    .with_paths([full.clone()])
                                    .with("startrev", rev.clone()),
                            );
                        }
                    });
                }
            }
            A::CompareTwoRevisions | A::GnuDiff2Revisions => {
                if let Some((r1, r2)) = env.revisions.clone() {
                    let count = fulls.len();
                    let fulls = fulls.clone();
                    let launch = move |_: &FileListMenu| {
                        for full in &fulls {
                            let mut inv = Invocation::new("diff").with_paths([full.clone()]);
                            inv = if action == A::GnuDiff2Revisions {
                                inv.with("startrev", r2.clone())
                                    .with("endrev", r1.clone())
                                    .with_switch("unified")
                            } else {
                                inv.with("startrev", r1.clone()).with("endrev", r2.clone())
                            };
                            spawn_launcher(&inv);
                        }
                    };
                    // The unified diff opens no viewer per file and never asks.
                    if action == A::GnuDiff2Revisions {
                        launch(self);
                    } else {
                        self.check_multiple_diffs(count, launch);
                    }
                }
            }
            A::CompareTwoFiles => {
                if fulls.len() == 2 {
                    let mut inv = Invocation::new("diff")
                        .with("path", fulls[0].as_os_str())
                        .with("path2", fulls[1].as_os_str());
                    if let Some(cv) = &env.current_version {
                        inv = inv.with("startrev", cv.clone()).with("endrev", cv.clone());
                    }
                    spawn_launcher(&inv);
                }
            }
            A::Revert => {
                let entries: Vec<_> = items.iter().map(|i| i.entry.clone()).collect();
                let modified = items.iter().any(|i| {
                    !i.is_dir
                        && matches!(
                            i.entry.action(),
                            StatusAction::Modified | StatusAction::Renamed
                        )
                });
                let go = move |m: &FileListMenu| {
                    // Amending reverts to the amended commit's parent.
                    let workdir = m.env.borrow().workdir.clone();
                    let targets = crate::fileops::revert_targets(&workdir, entries.clone());
                    let plan = match fileops::revert(base, &targets) {
                        Ok(plan) => plan,
                        Err(e) => {
                            crate::msgbox::error("KoopaGit", &e);
                            return;
                        }
                    };
                    if Settings::load_default().bool("RevertWithRecycleBin", true) {
                        let backup: Vec<PathBuf> = entries
                            .iter()
                            .filter(|e| e.action() != StatusAction::Added)
                            .map(|e| m.full(&e.path))
                            .filter(|p| p.is_file())
                            .collect();
                        // Keep the files: trash copies, the checkout restores them.
                        trash_copies(&backup);
                    }
                    let post = crate::fileops::handle_submodules(&workdir, base, &plan.submodules)
                        .into_iter()
                        .collect();
                    m.progress("Revert", plan.commands(), post);
                };
                if modified {
                    self.confirm(
                        &format!(
                            "Are you sure you want to revert {} item(s)? You will lose ALL changes since the last update!",
                            items.len()
                        ),
                        go,
                    );
                } else {
                    go(self);
                }
            }
            A::SkipWorktree | A::AssumeValid | A::UnsetIgnoreLocalChanges => {
                let rels = rels.clone();
                let text = match action {
                    A::SkipWorktree => {
                        "Do you really want to mark the selected files as \"skip-worktree\"? Local changes to them will be ignored."
                    }
                    A::AssumeValid => {
                        "Do you really want to mark the selected files as \"assume-unchanged\"? Local changes to them will be ignored."
                    }
                    _ => {
                        "Do you really want to remove the \"skip-worktree\" and \"assume-unchanged\" flags from the selected files?"
                    }
                };
                // GitStatusListCtrl.cpp:2865: MB_DEFBUTTON2.
                self.confirm_with(text, &["Yes", "No"], 1, move |m| {
                    let cmds = match action {
                        A::SkipWorktree => {
                            listops::set_index_flag(IndexFlag::SkipWorktree, true, &rels)
                        }
                        A::AssumeValid => {
                            listops::set_index_flag(IndexFlag::AssumeUnchanged, true, &rels)
                        }
                        _ => listops::clear_index_flags(&rels),
                    };
                    let git = m.git();
                    for c in cmds {
                        if let Err(e) = git.run(c) {
                            msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
                            break;
                        }
                    }
                    (m.host.refresh)();
                });
            }
            A::CreateRestore => {
                let dir = koopagit_core::tempfiles::session_dir()?.join("restore");
                for (rel, full) in rels.iter().zip(&fulls) {
                    if !full.is_file() {
                        continue;
                    }
                    let backup = dir.join(rel);
                    if let Some(p) = backup.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    std::fs::copy(full, &backup)?;
                    self.backups.borrow_mut().insert(rel.clone(), backup);
                }
            }
            A::RestorePath => {
                let rels = rels.clone();
                // GitStatusListCtrl.cpp:2196 (IDS_STATUSLIST_RESTOREPATH).
                self.confirm_with(
                    "Do you really want to restore the copy? You will lose all changes that you have done after creating the copy.",
                    &["&Restore", "Abort"],
                    1,
                    move |m| {
                        for rel in &rels {
                            let backup = m.backups.borrow_mut().remove(rel);
                            if let Some(b) = backup {
                                let _ = restore_backup(&b, &m.full(rel));
                            }
                        }
                        (m.host.refresh)();
                    },
                );
            }
            A::LfsLock | A::LfsUnlock => {
                let lock = action == A::LfsLock;
                let title = format!(
                    "{} - {}",
                    env.title,
                    if lock { "LFS Lock" } else { "LFS Unlock" }
                );
                let job = crate::lfs::lock_job(
                    self.git(),
                    title,
                    &env.workdir,
                    lock,
                    false,
                    &rels,
                    CloseOnEnd::IfNoOptions,
                );
                let refresh = self.refresh_later();
                match crate::progress::start(job, move |_| refresh()) {
                    Ok(d) => keep_alive(d),
                    Err(e) => eprintln!("koopagit: {e}"),
                }
            }
            A::RevertToRev | A::RevertToParent => {
                let Some(cv) = env.current_version.clone() else {
                    return Ok(());
                };
                let rev = if action == A::RevertToParent {
                    fm::parent_rev(&cv, focus_parent)
                } else {
                    cv
                };
                if Settings::load_default().bool("RevertWithRecycleBin", true) {
                    trash_copies(
                        &fulls
                            .iter()
                            .filter(|p| p.is_file())
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                }
                // Added files are deleted and dropped from the index when
                // reverted to the parent; the rest are checked out.
                let (mut checkout, mut added) = (Vec::new(), Vec::new());
                for it in items {
                    if action == A::RevertToParent && it.entry.action() == StatusAction::Added {
                        added.push(it.entry.path.clone());
                    } else if action == A::RevertToParent {
                        checkout.push(it.entry.old_path.clone().unwrap_or(it.entry.path.clone()));
                    } else {
                        checkout.push(it.entry.path.clone());
                    }
                }
                let workdir = env.workdir.clone();
                let job_rev = rev.clone();
                crate::worker::background(
                    move || {
                        for path in &added {
                            let _ = std::fs::remove_file(workdir.join(path));
                        }
                        listops::revert_batch(&Git::new(&workdir), &job_rev, &checkout, &added)
                    },
                    move |report: BatchReport| tell(&revert_summary(&rev, &report)),
                );
            }
            A::Log | A::LogSubmodule | A::LogOldName => {
                let repo = Repo::discover_including_bare(&env.workdir).ok();
                let row = self.row_info(repo.as_ref(), first);
                let mut submodule_rev = None;
                if let Some(cv) = &env.current_version
                    && let Some(r) = &repo
                    && wants_submodule_rev(
                        action,
                        &row,
                        Some(cv),
                        Settings::load_default().dword("LogSubmoduleShowRevision", 1),
                    )
                {
                    match r.submodule_commit(cv, &first.entry.path) {
                        Ok(hash) => submodule_rev = Some(hash),
                        // As upstream: show git's error, then open the log anyway.
                        Err(e) => tell(&e.to_string()),
                    }
                }
                if let Some(inv) = log_invocation(action, &row, &env, submodule_rev.as_deref()) {
                    spawn_launcher(&inv);
                }
            }
            A::Blame => {
                let mut inv = Invocation::new("blame").with_paths([first_full]);
                if let Some(cv) = &env.current_version {
                    inv = inv.with("endrev", cv.clone());
                }
                spawn_launcher(&inv);
            }
            A::Export => {
                let Some(dir) = crate::pick::folder("Export selection to", Some(&env.workdir))
                else {
                    return Ok(());
                };
                let paths: Vec<String> = items
                    .iter()
                    .filter(|i| !i.is_dir)
                    .map(|i| i.entry.path.clone())
                    .collect();
                let rev = env.current_version.clone().unwrap_or_default();
                let workdir = env.workdir.clone();
                crate::worker::background(
                    // The Log may show a bare repository.
                    move || match Repo::discover_including_bare(&workdir) {
                        Ok(repo) => listops::export_files(&repo, &rev, &paths, &dir),
                        Err(e) => BatchReport {
                            done: 0,
                            failed: paths.into_iter().map(|p| (p, e.to_string())).collect(),
                        },
                    },
                    |report: BatchReport| {
                        if let Some(text) = export_failures(&report) {
                            tell(&text);
                        }
                    },
                );
            }
            A::SaveAs => {
                let name = save_as_name(&first.entry.path, env.current_version.as_deref());
                let start = first_full.parent().map(Path::to_owned);
                if let Some(dest) =
                    crate::pick::save_file("Save revision to", start.as_deref(), &name, &[])
                {
                    self.save(&env, &first.entry.path, &dest)?;
                }
            }
            A::ViewRev | A::Open | A::OpenWith => {
                let file = match &env.current_version {
                    None => first_full,
                    Some(cv) => {
                        Repo::discover(&env.workdir)?.extract_blob(cv, &first.entry.path)?
                    }
                };
                // `CGitStatusListCtrl::OpenFile` (GitStatusListCtrl.cpp:4673).
                match action {
                    A::OpenWith => crate::osopen::open_with(&file),
                    A::ViewRev => crate::editor::launch(&file)?,
                    _ => open_path(&file),
                }
            }
            A::Explore => explore_to(&first_full),
            A::PrepareDiff => {
                *self.marked.borrow_mut() = Some(Marked {
                    full: first_full.clone(),
                    rel: first.entry.path.clone(),
                    rev: env.current_version.clone(),
                });
                let mut s = Settings::load_default();
                s.set(DIFF_LATER, first_full.to_string_lossy());
                let _ = s.save();
            }
            A::PrepareDiffCompare => {
                let marked = self.marked.borrow_mut().take();
                let (left, right) = match marked {
                    Some(m) => {
                        let repo = Repo::discover(&env.workdir)?;
                        let left = match &m.rev {
                            Some(r) => repo.extract_blob(r, &m.rel)?,
                            None => m.full,
                        };
                        let right = match &env.current_version {
                            Some(cv) => repo.extract_blob(cv, &first.entry.path)?,
                            None => first_full,
                        };
                        (left, right)
                    }
                    None => {
                        let stored = Settings::load_default().string(DIFF_LATER, "");
                        if stored.is_empty() {
                            return Ok(());
                        }
                        (PathBuf::from(stored), first_full)
                    }
                };
                let mut s = Settings::load_default();
                s.remove(DIFF_LATER);
                let _ = s.save();
                spawn_launcher(
                    &Invocation::new("diff")
                        .with("path", left.as_os_str())
                        .with("path2", right.as_os_str()),
                );
            }
            A::Delete => self.delete_files(items, false)?,
            A::Ignore | A::IgnoreMask => {
                let mut inv = Invocation::new("ignore").with_paths(fulls);
                if action == A::IgnoreMask {
                    inv = inv.with_switch("onlymask");
                }
                spawn_launcher(&inv);
            }
            A::IgnoreFolder => {
                if let Some(dir) = first_full.parent() {
                    spawn_launcher(&Invocation::new("ignore").with_paths([dir.to_owned()]));
                }
            }
            A::CopyFull | A::CopyRelPaths | A::CopyFileNames | A::CopyExt => {
                let text = match action {
                    A::CopyFull => {
                        join_lines(fulls.iter().map(|p| p.to_string_lossy().into_owned()))
                    }
                    A::CopyRelPaths => join_lines(rels.iter().cloned()),
                    A::CopyFileNames => join_lines(
                        rels.iter()
                            .map(|r| r.rsplit('/').next().unwrap_or(r).to_owned()),
                    ),
                    _ => self.copy_all_information(),
                };
                if !crate::clipboard::copy(&text) {
                    msgbox::ask_async("Copy to clipboard", &text, &["OK"], |_| {});
                }
            }
            A::Changelists | A::RestoreBit => {}
        }
        Ok(())
    }

    /// `DeleteSelectedFiles`: to the trash, or removed for good when `permanent`
    /// (Shift+Delete).
    fn delete_files(&self, items: &[Item], permanent: bool) -> crate::DialogResult {
        let missing: Vec<String> = items
            .iter()
            .filter(|i| i.entry.action() == StatusAction::Missing)
            .map(|i| i.entry.path.clone())
            .collect();
        if !missing.is_empty() {
            self.git().run_all(listops::unstage_if_present(&missing))?;
        }
        let on_disk: Vec<PathBuf> = items
            .iter()
            .map(|i| self.full(&i.entry.path))
            .filter(|p| p.exists())
            .collect();
        let failed = if permanent {
            on_disk
                .into_iter()
                .filter(|p| {
                    if p.is_dir() {
                        std::fs::remove_dir_all(p).is_err()
                    } else {
                        std::fs::remove_file(p).is_err()
                    }
                })
                .collect()
        } else {
            crate::trashcan::move_to_trash(&on_disk)
        };
        if !failed.is_empty() {
            msgbox::ask_async(
                "KoopaGit",
                &format!(
                    "Could not {}:\n{}",
                    if permanent {
                        "delete"
                    } else {
                        "move to the trash"
                    },
                    failed
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                &["OK"],
                |_| {},
            );
        }
        (self.host.refresh)();
        Ok(())
    }

    /// Writes the file at the shown revision to `dest`: a copy of the working
    /// tree file, or `git show rev:path` streamed to disk.
    fn save(&self, env: &FileListEnv, rel: &str, dest: &Path) -> crate::DialogResult {
        match &env.current_version {
            None => {
                let src = env.workdir.join(rel);
                // Copying a file onto itself would truncate it.
                let same = matches!(
                    (src.canonicalize(), dest.canonicalize()),
                    (Ok(a), Ok(b)) if a == b
                );
                if !same {
                    std::fs::copy(&src, dest)?;
                }
            }
            Some(cv) => listops::save_blob(&Git::new(&env.workdir), cv, rel, dest)?,
        }
        Ok(())
    }

    /// `COPYEXT`: header line, then every visible column tab-separated (CRLF).
    fn copy_all_information(&self) -> String {
        let model = &self.host.model;
        let mut lines = vec!["Path\tExtension\tStatus\tLines added\tLines removed".to_owned()];
        for i in self.selection.borrow().rows() {
            if let Some(r) = model.row_data(i) {
                lines.push(format!(
                    "{}\t{}\t{}\t{}\t{}",
                    r.path, r.extension, r.status, r.added, r.removed
                ));
            }
        }
        lines.join("\r\n")
    }
}

/// Setting shared with the shell's "Diff later".
const DIFF_LATER: &str = "DiffLater";

fn join_lines(lines: impl Iterator<Item = String>) -> String {
    lines.collect::<Vec<_>>().join("\r\n")
}

/// `<base>-<shorthash><ext>` (or the file name for the working tree).
pub fn save_as_name(rel: &str, rev: Option<&str>) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let Some(rev) = rev else {
        return name.to_owned();
    };
    let short: String = rev.chars().take(8).collect();
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{}-{short}{}", &name[..i], &name[i..]),
        _ => format!("{name}-{short}"),
    }
}

/// The message after "Revert to revision" in Changed Files: none when every
/// file was reverted.
pub(crate) fn revert_failures(rev: &str, report: &BatchReport) -> Option<String> {
    (!report.failed.is_empty()).then(|| {
        let header = format!(
            "{} of {} files could not be reverted to {rev}:",
            report.failed.len(),
            report.total()
        );
        with_failure_lines(header, report)
    })
}

/// The message after "Revert to this revision" / "Revert to parent
/// revision" in the file list: the count, then any failures.
fn revert_summary(rev: &str, report: &BatchReport) -> String {
    let done = format!("{} files reverted to {rev}.", report.done);
    if report.failed.is_empty() {
        done
    } else {
        with_failure_lines(done + "\n", report)
    }
}

/// The message after "Export selection to...": none when every file was
/// exported.
pub(crate) fn export_failures(report: &BatchReport) -> Option<String> {
    (!report.failed.is_empty()).then(|| {
        let header = format!(
            "{} of {} files could not be exported:",
            report.failed.len(),
            report.total()
        );
        with_failure_lines(header, report)
    })
}

fn with_failure_lines(header: String, report: &BatchReport) -> String {
    let mut lines = vec![header];
    lines.extend(report.failure_lines());
    lines.join("\n")
}

/// Shows `text` in one "KoopaGit" message box.
pub(crate) fn tell(text: &str) {
    msgbox::ask_async("KoopaGit", text, &["OK"], |_| {});
}

/// `RevertWithRecycleBin`: puts copies of the files in the trash before they
/// are overwritten, so the old content can be recovered from there.
fn trash_copies(files: &[PathBuf]) {
    let dir = std::env::temp_dir().join("koopagit").join(format!(
        "revert-{}-{}",
        std::process::id(),
        crate::format::now()
    ));
    let mut copies = Vec::new();
    for f in files {
        let Some(name) = f.file_name() else { continue };
        let target = dir.join(copies.len().to_string()).join(name);
        if let Some(p) = target.parent()
            && std::fs::create_dir_all(p).is_err()
        {
            continue;
        }
        if std::fs::copy(f, &target).is_ok() {
            copies.push(target);
        }
    }
    let _ = crate::trashcan::move_to_trash(&copies);
    let _ = std::fs::remove_dir_all(&dir);
}

fn open_path(p: &Path) {
    let r = if cfg!(target_os = "macos") {
        koopagit_core::process::spawn_detached(std::process::Command::new("open").arg(p))
    } else if cfg!(windows) {
        koopagit_core::process::spawn_detached(
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(p),
        )
    } else {
        koopagit_core::process::spawn_detached(std::process::Command::new("xdg-open").arg(p))
    };
    if let Err(e) = r {
        eprintln!("koopagit: open {}: {e}", p.display());
    }
}

fn explore_to(p: &Path) {
    let r = if cfg!(target_os = "macos") {
        koopagit_core::process::spawn_detached(std::process::Command::new("open").arg("-R").arg(p))
    } else if cfg!(windows) {
        koopagit_core::process::spawn_detached(
            std::process::Command::new("explorer").arg(format!("/select,{}", p.display())),
        )
    } else {
        koopagit_core::process::spawn_detached(
            std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)),
        )
    };
    if let Err(e) = r {
        eprintln!("koopagit: explore {}: {e}", p.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::status::StatusEntry;

    #[test]
    fn sort_marks_move_and_keep_widths() {
        let layout = ColumnLayout::new(ColumnConfig::FILE_DIFF, false);
        let model = VecModel::from(file_columns(&layout, None, ("File", "Action")).0);
        let mut ext = model.row_data(1).unwrap();
        ext.width = 222.0;
        model.set_row_data(1, ext);
        let key = |column, ascending| Some(SortKey { column, ascending });
        set_sort_marks(&model, key(Column::Extension, false));
        let marks = |m: &VecModel<FileColumn>| {
            (0..m.row_count())
                .map(|i| m.row_data(i).unwrap().sort)
                .collect::<Vec<_>>()
        };
        assert_eq!(marks(&model)[..3], [0, 2, 0]);
        set_sort_marks(&model, key(Column::Path, true));
        assert_eq!(marks(&model)[..3], [1, 0, 0]);
        assert_eq!(model.row_data(1).unwrap().width, 222.0);
    }

    #[test]
    fn batch_messages() {
        let ok = BatchReport {
            done: 3,
            failed: vec![],
        };
        assert_eq!(revert_failures("A", &ok), None);
        assert_eq!(export_failures(&ok), None);
        assert_eq!(revert_summary("A", &ok), "3 files reverted to A.");
        let bad = BatchReport {
            done: 2,
            failed: vec![("x.txt".into(), "error: no".into())],
        };
        assert_eq!(
            revert_failures("A", &bad).unwrap(),
            "1 of 3 files could not be reverted to A:\nx.txt: error: no"
        );
        assert_eq!(
            export_failures(&bad).unwrap(),
            "1 of 3 files could not be exported:\nx.txt: error: no"
        );
        assert_eq!(
            revert_summary("A", &bad),
            "2 files reverted to A.\n\nx.txt: error: no"
        );
    }

    #[test]
    fn save_as_names() {
        assert_eq!(
            save_as_name("src/a.rs", Some("0123456789abcdef")),
            "a-01234567.rs"
        );
        assert_eq!(
            save_as_name("Makefile", Some("abcdef0123")),
            "Makefile-abcdef01"
        );
        assert_eq!(save_as_name("dir/x.txt", None), "x.txt");
    }

    fn item(path: &str, a: StatusAction) -> Item {
        Item {
            meta: Default::default(),
            entry: StatusEntry {
                path: path.into(),
                old_path: None,
                staged: None,
                unstaged: Some(a),
            },
            checked: false,
            is_dir: false,
            parent_no: 0,
            staging: None,
        }
    }

    #[test]
    fn header_click_sorts_and_keeps_selection() {
        let dir = tempfile::tempdir().unwrap();
        let items = Rc::new(RefCell::new(vec![
            item("b.txt", StatusAction::Modified),
            item("c.txt", StatusAction::Added),
            item("a.txt", StatusAction::Modified),
        ]));
        let model = Rc::new(VecModel::<FileRow>::default());
        let columns = Rc::new(VecModel::<FileColumn>::default());
        let late: LateRefresh = Rc::default();
        let menu = {
            let it = items.clone();
            let late = late.clone();
            FileListMenu::new(
                FileListEnv::working_tree(0, dir.path(), PopMask::CHANGED_DLG, "Working Tree"),
                FileListHost {
                    items: Box::new(move || it.borrow().clone()),
                    model: model.clone(),
                    refresh: Box::new(|| {}),
                    columns: columns.clone(),
                    resort: Box::new(move || {
                        if let Some(f) = late.borrow().clone() {
                            f();
                        }
                    }),
                },
            )
        };
        // The dialog's load path: sort, then rebuild the rows.
        let rebuild = {
            let (items, model, weak) = (items.clone(), model.clone(), Rc::downgrade(&menu));
            Rc::new(move || {
                let Some(m) = weak.upgrade() else { return };
                m.sort(&mut items.borrow_mut(), &HashMap::new());
                model.set_vec(
                    items
                        .borrow()
                        .iter()
                        .map(|i| m.row(i, &HashMap::new()))
                        .collect::<Vec<_>>(),
                );
                m.after_rebuild();
            })
        };
        *late.borrow_mut() = Some(rebuild.clone());
        *menu.layout.borrow_mut() = ColumnLayout::new(ColumnConfig::CHANGED, false);
        menu.update_columns();
        rebuild();
        let paths = || {
            items
                .borrow()
                .iter()
                .map(|i| i.entry.path.clone())
                .collect::<Vec<_>>()
        };
        // Select b.txt and a.txt, with a.txt current.
        menu.click(0, Mods::default());
        menu.click(
            2,
            Mods {
                toggle: true,
                range: false,
            },
        );
        menu.header_clicked(Column::Path.id());
        assert_eq!(paths(), ["a.txt", "b.txt", "c.txt"]);
        assert_eq!(menu.selected_rows(), [0, 1]);
        assert_eq!(menu.current_row(), Some(0));
        assert!(model.row_data(0).unwrap().selected);
        assert!(!model.row_data(2).unwrap().selected);
        assert_eq!(columns.row_data(0).unwrap().sort, 1);
        menu.header_clicked(Column::Path.id());
        assert_eq!(paths(), ["c.txt", "b.txt", "a.txt"]);
        assert_eq!(menu.selected_rows(), [1, 2]);
        assert_eq!(menu.current_row(), Some(2));
        assert_eq!(columns.row_data(0).unwrap().sort, 2);
        // A reload in load order keeps the sort.
        *items.borrow_mut() = vec![
            item("a.txt", StatusAction::Modified),
            item("d.txt", StatusAction::Modified),
        ];
        rebuild();
        assert_eq!(paths(), ["d.txt", "a.txt"]);
        // The chooser lists every allowed column but Path.
        assert_eq!(menu.chooser.row_count(), 7);
        assert!(menu.wants_time_size() && !menu.wants_lfs() && menu.wants_numstat());
    }

    #[test]
    fn selection_drives_menu_and_model() {
        let dir = tempfile::tempdir().unwrap();
        let items = vec![
            item("a.txt", StatusAction::Modified),
            item("b.txt", StatusAction::Unversioned),
            item("c.txt", StatusAction::Modified),
        ];
        let model = Rc::new(VecModel::from(
            items
                .iter()
                .map(|i| crate::filelist::to_row(i, &HashMap::new()))
                .collect::<Vec<_>>(),
        ));
        let refreshed = Rc::new(Cell::new(0));
        let r2 = refreshed.clone();
        let it2 = items.clone();
        let menu = FileListMenu::new(
            FileListEnv::working_tree(0, dir.path(), PopMask::CHANGED_DLG, "Working Tree"),
            FileListHost {
                items: Box::new(move || it2.clone()),
                model: model.clone(),
                refresh: Box::new(move || r2.set(r2.get() + 1)),
                columns: Rc::new(VecModel::default()),
                resort: Box::new(|| {}),
            },
        );
        menu.click(0, Mods::default());
        menu.click(
            2,
            Mods {
                toggle: true,
                range: false,
            },
        );
        assert_eq!(menu.selected_rows(), [0, 2]);
        assert!(model.row_data(0).unwrap().selected);
        assert!(!model.row_data(1).unwrap().selected);
        // Right-click on an unselected row selects only it.
        let blocks = menu.menu(1);
        assert_eq!(menu.selected_rows(), [1]);
        assert!(blocks.row_count() > 0);
        // The unversioned row's menu starts with "Add".
        let first = blocks.row_data(0).unwrap().items.row_data(0).unwrap();
        assert_eq!(first.title.as_str(), "Add");
        menu.key(2, false);
        assert_eq!(menu.selected_rows(), [0, 1, 2]);
        assert_eq!(menu.copy_all_information().lines().count(), 4);
        // Shrinking the model clamps the selection.
        model.remove(2);
        menu.after_rebuild();
        assert_eq!(menu.selected_rows(), [0, 1]);
        assert_eq!(refreshed.get(), 0);
    }

    #[test]
    fn list_keys() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        let items = vec![
            item("a.txt", StatusAction::Modified),
            item("b.txt", StatusAction::Unversioned),
            item("c.txt", StatusAction::Added),
        ];
        let model = Rc::new(VecModel::from(
            items
                .iter()
                .map(|i| crate::filelist::to_row(i, &HashMap::new()))
                .collect::<Vec<_>>(),
        ));
        let refreshed = Rc::new(Cell::new(0));
        let r2 = refreshed.clone();
        let it2 = items.clone();
        let menu = FileListMenu::new(
            FileListEnv::working_tree(0, dir.path(), PopMask::COMMIT_DLG, "Commit"),
            FileListHost {
                items: Box::new(move || it2.clone()),
                model: model.clone(),
                refresh: Box::new(move || r2.set(r2.get() + 1)),
                columns: Rc::new(VecModel::default()),
                resort: Box::new(|| {}),
            },
        );
        // Without hooks the dialog's own handling applies.
        assert!(!menu.activate());
        let activated = Rc::new(RefCell::new(Vec::new()));
        let toggled = Rc::new(RefCell::new(Vec::new()));
        {
            let a = activated.clone();
            menu.set_on_activate(move |r| a.borrow_mut().push(r));
            let t = toggled.clone();
            menu.set_on_toggle(move |r, c| t.borrow_mut().push((r.to_vec(), c)));
        }
        // Down from nothing focuses the first row; Shift+End extends to the last.
        assert_eq!(menu.key(1, false), 0);
        assert_eq!(menu.key(4, true), 2);
        assert_eq!(menu.selected_rows(), [0, 1, 2]);
        assert!(menu.activate());
        assert_eq!(*activated.borrow(), [0, 1, 2]);
        // Space on a selected row applies its new state to the whole selection,
        // in one call to the dialog.
        menu.space();
        assert_eq!(*toggled.borrow(), [(vec![0, 1, 2], true)]);
        assert!((0..3).all(|i| model.row_data(i).unwrap().checked));
        assert_eq!(menu.copy_text(false), "a.txt\r\nb.txt\r\nc.txt");
        assert_eq!(
            menu.copy_text(true),
            "Path\tStatus\r\na.txt\tModified\r\nb.txt\tUnknown\r\nc.txt\tAdded"
        );
        // Delete needs the current row to be unversioned: c.txt (Added) blocks it.
        menu.delete_key(false);
        assert!(dir.path().join("a.txt").exists());
        assert_eq!(refreshed.get(), 0);
        // A list without "Delete" in its mask ignores the key altogether.
        menu.env.borrow_mut().mask = PopMask(PopMask::ALL.0 ^ PopMask::DELETE);
        assert_eq!(menu.key(0, false), 1);
        menu.delete_key(false);
        assert_eq!(refreshed.get(), 0);
        // With "Delete" allowed and b.txt current, the selection goes (b.txt is not on disk).
        menu.env.borrow_mut().mask = PopMask::COMMIT_DLG;
        menu.delete_key(false);
        assert_eq!(refreshed.get(), 1);
        // Shift+Delete removes for good (after its confirmation).
        std::fs::write(dir.path().join("b.txt"), "b").unwrap();
        menu.delete_files(&items[1..2], true).unwrap();
        assert!(!dir.path().join("b.txt").exists());
    }

    /// What the old per-row Space gave: the current row's state flipped, applied
    /// to every selected row (or to the current row alone).
    fn per_row_space(checked: &[bool], selected: &[usize], current: usize) -> Vec<bool> {
        let mut out = checked.to_vec();
        let new = !checked[current];
        let rows = if selected.contains(&current) {
            selected.to_vec()
        } else {
            vec![current]
        };
        for r in rows {
            out[r] = new;
        }
        out
    }

    #[test]
    fn space_batch_matches_per_row_toggles() {
        let dir = tempfile::tempdir().unwrap();
        let mut items: Vec<Item> = (0..5)
            .map(|i| item(&format!("f{i}.txt"), StatusAction::Modified))
            .collect();
        for i in [1, 3] {
            items[i].checked = true;
        }
        let before: Vec<bool> = items.iter().map(|i| i.checked).collect();
        let model = Rc::new(VecModel::from(
            items
                .iter()
                .map(|i| crate::filelist::to_row(i, &HashMap::new()))
                .collect::<Vec<_>>(),
        ));
        let it2 = items.clone();
        let menu = FileListMenu::new(
            FileListEnv::working_tree(0, dir.path(), PopMask::COMMIT_DLG, "Commit"),
            FileListHost {
                items: Box::new(move || it2.clone()),
                model: model.clone(),
                refresh: Box::new(|| {}),
                columns: Rc::new(VecModel::default()),
                resort: Box::new(|| {}),
            },
        );
        let calls = Rc::new(RefCell::new(Vec::new()));
        {
            let c = calls.clone();
            menu.set_on_toggle(move |r, v| c.borrow_mut().push((r.to_vec(), v)));
        }
        // Space with no current row does nothing.
        menu.space();
        assert!(calls.borrow().is_empty());
        // Select rows 0..=3 with row 0 current (unchecked): all become checked.
        menu.click(0, Mods::default());
        menu.click(
            3,
            Mods {
                toggle: false,
                range: true,
            },
        );
        let current = menu.selection.borrow().current().unwrap();
        let selected = menu.selected_rows();
        menu.space();
        let expect = per_row_space(&before, &selected, current);
        let got: Vec<bool> = (0..5).map(|i| model.row_data(i).unwrap().checked).collect();
        assert_eq!(got, expect);
        assert_eq!(calls.borrow().len(), 1);
        assert_eq!(calls.borrow()[0], (selected, expect[current]));
    }

    fn crow(path: &str, flags: u32) -> RowInfo {
        RowInfo {
            path: path.into(),
            flags,
            ..Default::default()
        }
    }

    fn cenv(cv: Option<&str>) -> CompareEnv {
        CompareEnv {
            workdir: PathBuf::from("/w"),
            current_version: cv.map(str::to_owned),
            amend: false,
            has_commits: true,
            has_parent: true,
        }
    }

    /// The launch's arguments after `/command:diff`, sorted.
    fn launch_args(step: CompareStep) -> Vec<String> {
        match step {
            CompareStep::Launch(inv) => {
                let mut a: Vec<String> = inv
                    .to_args()
                    .into_iter()
                    .skip(1)
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                a.sort();
                a
            }
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    fn sorted<const N: usize>(v: [String; N]) -> Vec<String> {
        let mut v = v.to_vec();
        v.sort();
        v
    }

    #[test]
    fn deleted_rows_are_looked_up_at_the_revision_that_has_them() {
        let gone = crow("sub", st::DEL);
        assert_eq!(
            deleted_side_rev(&gone, &cenv(None)).as_deref(),
            Some("HEAD")
        );
        let amend = CompareEnv {
            amend: true,
            ..cenv(None)
        };
        assert_eq!(deleted_side_rev(&gone, &amend).as_deref(), Some("HEAD~1"));
        let mut second = crow("sub", st::DEL);
        second.parent_no = 1;
        assert_eq!(
            deleted_side_rev(&second, &cenv(Some("abc"))).as_deref(),
            Some("abc^2")
        );
        // Rows that are not deleted, folders, and a repository without commits.
        assert_eq!(
            deleted_side_rev(&crow("a", st::MODIFIED), &cenv(None)),
            None
        );
        let mut dir = crow("sub", st::DEL);
        dir.is_dir = true;
        assert_eq!(deleted_side_rev(&dir, &cenv(None)), None);
        let none = CompareEnv {
            has_commits: false,
            ..cenv(None)
        };
        assert_eq!(deleted_side_rev(&gone, &none), None);
    }

    #[test]
    fn submodule_log_reads_the_recorded_commit_only_when_upstream_does() {
        let sub = crow("sub", st::MODIFIED);
        let gone = crow("sub", st::DEL);
        assert!(wants_submodule_rev(A::LogSubmodule, &sub, Some("abc"), 1));
        // The setting off, a deleted row, the working tree, another entry.
        assert!(!wants_submodule_rev(A::LogSubmodule, &sub, Some("abc"), 0));
        assert!(!wants_submodule_rev(A::LogSubmodule, &gone, Some("abc"), 1));
        assert!(!wants_submodule_rev(A::LogSubmodule, &sub, None, 1));
        assert!(!wants_submodule_rev(A::Log, &sub, Some("abc"), 1));
    }

    #[test]
    fn compare_step_in_the_working_tree() {
        let path = |p: &str| format!("/path:{}", Path::new("/w").join(p).display());
        let wt = cenv(None);
        let amend = CompareEnv {
            amend: true,
            ..cenv(None)
        };
        // A submodule.
        let mut sub = crow("sub", st::MODIFIED);
        sub.is_dir = true;
        assert_eq!(
            launch_args(compare_step(&sub, &wt)),
            sorted([path("sub"), "/submodule".into()])
        );
        assert_eq!(
            launch_args(compare_step(&sub, &amend)),
            sorted([path("sub"), "/submodule".into(), "/startrev:HEAD~1".into()])
        );
        // No commits yet: today's empty-left diff.
        let none = CompareEnv {
            has_commits: false,
            ..cenv(None)
        };
        let gone = crow("gone.txt", st::MISS | st::DEL);
        assert_eq!(
            launch_args(compare_step(&gone, &none)),
            sorted([path("gone.txt")])
        );
        // Deleted or missing: base against an empty file.
        assert_eq!(
            compare_step(&gone, &wt),
            CompareStep::Null {
                rev: "HEAD".into(),
                path: "gone.txt".into(),
                side: NullSide::Right
            }
        );
        assert_eq!(
            compare_step(&gone, &amend),
            CompareStep::Null {
                rev: "HEAD~1".into(),
                path: "gone.txt".into(),
                side: NullSide::Right
            }
        );
        // Added and other rows launch as today.
        let added = crow("n.txt", st::ADD);
        assert_eq!(
            launch_args(compare_step(&added, &wt)),
            sorted([path("n.txt")])
        );
        let modified = crow("m.txt", st::MODIFIED);
        assert_eq!(
            launch_args(compare_step(&modified, &wt)),
            sorted([path("m.txt")])
        );
        assert_eq!(
            launch_args(compare_step(&modified, &amend)),
            sorted([path("m.txt"), "/startrev:HEAD~1".into()])
        );
    }

    #[test]
    fn compare_step_in_a_commit_list() {
        let path = |p: &str| format!("/path:{}", Path::new("/w").join(p).display());
        let c = cenv(Some("abc"));
        let mut sub = crow("sub", st::MODIFIED);
        sub.is_dir = true;
        assert_eq!(
            launch_args(compare_step(&sub, &c)),
            sorted([
                path("sub"),
                "/submodule".into(),
                "/startrev:abc^1".into(),
                "/endrev:abc".into()
            ])
        );
        let merged = RowInfo {
            parent_no: fm::MERGE_MASK,
            ..crow("m.txt", st::MODIFIED)
        };
        assert_eq!(
            compare_step(&merged, &c),
            CompareStep::ThreeWay {
                commit: "abc".into(),
                path: "m.txt".into()
            }
        );
        let deleted = crow("d.txt", st::DEL);
        assert_eq!(
            compare_step(&deleted, &c),
            CompareStep::Null {
                rev: "abc^1".into(),
                path: "d.txt".into(),
                side: NullSide::Right
            }
        );
        let added = crow("n.txt", st::ADD);
        assert_eq!(
            compare_step(&added, &c),
            CompareStep::Null {
                rev: "abc".into(),
                path: "n.txt".into(),
                side: NullSide::Left
            }
        );
        let modified = crow("m.txt", st::MODIFIED);
        let root = CompareEnv {
            has_parent: false,
            ..cenv(Some("abc"))
        };
        assert_eq!(
            compare_step(&modified, &root),
            CompareStep::Null {
                rev: "abc".into(),
                path: "m.txt".into(),
                side: NullSide::Left
            }
        );
        assert_eq!(
            launch_args(compare_step(&modified, &c)),
            sorted([
                path("m.txt"),
                "/startrev:abc^1".into(),
                "/endrev:abc".into()
            ])
        );
        // Parent index 1 diffs the second parent against the commit.
        let second = RowInfo {
            parent_no: 1,
            ..modified.clone()
        };
        assert_eq!(
            launch_args(compare_step(&second, &c)),
            sorted([
                path("m.txt"),
                "/startrev:abc^2".into(),
                "/endrev:abc".into()
            ])
        );
    }

    #[test]
    fn unified_commands_per_row() {
        let line = |row: &RowInfo, env: &CompareEnv| unified_command(row, env).join(" ");
        let modified = crow("a b.txt", st::MODIFIED);
        assert_eq!(
            line(&modified, &cenv(None)),
            "diff --no-color --end-of-options HEAD -- a b.txt"
        );
        let amend = CompareEnv {
            amend: true,
            ..cenv(None)
        };
        assert_eq!(
            line(&modified, &amend),
            "diff --no-color --end-of-options HEAD~1 -- a b.txt"
        );
        let c = cenv(Some("abc"));
        assert_eq!(
            line(&modified, &c),
            "diff --no-color --end-of-options abc^1 abc -- a b.txt"
        );
        let second = RowInfo {
            parent_no: 1,
            ..modified.clone()
        };
        assert_eq!(
            line(&second, &c),
            "diff --no-color --end-of-options abc^2 abc -- a b.txt"
        );
        let merged = RowInfo {
            parent_no: fm::MERGE_MASK,
            ..modified.clone()
        };
        assert_eq!(
            line(&merged, &c),
            "diff-tree -p -m --no-color --no-commit-id -r --end-of-options abc -- a b.txt"
        );
        let root = CompareEnv {
            has_parent: false,
            ..cenv(Some("abc"))
        };
        let added = crow("n.txt", st::ADD);
        assert_eq!(
            line(&added, &root),
            "diff-tree -p --root --no-color --no-commit-id -r --end-of-options abc -- n.txt"
        );
    }

    #[test]
    fn unified_text_stops_at_the_first_failure() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        let ok = vec!["--version".to_owned()];
        let bad = vec!["no-such-command".to_owned()];
        let (text, err) = collect_unified(&git, &[ok.clone(), ok.clone()]);
        assert_eq!(text.matches("git version").count(), 2);
        assert!(err.is_none());
        let (text, err) = collect_unified(&git, &[ok.clone(), bad, ok]);
        assert_eq!(text.matches("git version").count(), 1);
        assert!(err.is_some());
    }

    #[test]
    fn log_invocations() {
        let args = |inv: Option<Invocation>| {
            let mut a: Vec<String> = inv
                .unwrap()
                .to_args()
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            a.sort();
            a.join(" ")
        };
        let p = |rel: &str| format!("/path:{}", Path::new("/w").join(rel).display());
        let mut env = FileListEnv::working_tree(0, Path::new("/w"), PopMask::LOG_DLG, "Log");
        env.current_version = Some("abc".into());
        let file = crow("a.txt", st::MODIFIED);
        let mut sub = crow("sub", st::MODIFIED);
        sub.is_dir = true;
        // Show log without a range: the current version.
        assert_eq!(
            args(log_invocation(A::Log, &file, &env, None)),
            format!("/command:log /endrev:abc {} /rev:abc", p("a.txt"))
        );
        assert_eq!(
            args(log_invocation(A::Log, &sub, &env, None)),
            format!("/command:log /endrev:abc {} /rev:abc /submodule", p("sub"))
        );
        // With a displayed range: the range and no revisions.
        env.displayed_range = Some("main..dev".into());
        assert_eq!(
            args(log_invocation(A::Log, &file, &env, None)),
            format!("/command:log {} /range:main..dev", p("a.txt"))
        );
        // Before rename/copy: the old path and the range.
        let mut renamed = crow("new.txt", st::REPLACED);
        renamed.old_path = Some("old.txt".into());
        assert_eq!(
            args(log_invocation(A::LogOldName, &renamed, &env, None)),
            format!("/command:log {} /range:main..dev", p("old.txt"))
        );
        assert!(log_invocation(A::LogOldName, &file, &env, None).is_none());
        // Show log of submodule: no /submodule, no range, the recorded hash.
        assert_eq!(
            args(log_invocation(A::LogSubmodule, &sub, &env, Some("f00d"))),
            format!("/command:log /endrev:f00d {} /rev:f00d", p("sub"))
        );
        // Without a hash (setting off, deleted row, lookup failed): no revisions.
        assert_eq!(
            args(log_invocation(A::LogSubmodule, &sub, &env, None)),
            format!("/command:log {}", p("sub"))
        );
    }

    #[test]
    fn diff_limit_follows_num_diff_warning() {
        assert!(!exceeds_diff_limit(10, 10));
        assert!(exceeds_diff_limit(11, 10));
        assert!(!exceeds_diff_limit(3, 1));
        assert!(exceeds_diff_limit(4, 1));
        assert!(!exceeds_diff_limit(1, 0));
        assert_eq!(
            max_diff_text(11),
            "You have selected 11 items to show the diff for.\nFor every of these items a new instance of the diff viewer will be started.\nDo you really want to show the diff for so many items at once?"
        );
    }

    #[test]
    fn restore_all_copies_back_touches_and_drops_backups() {
        use std::time::{Duration, SystemTime};
        let work = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("sub")).unwrap();
        std::fs::write(work.path().join("sub/a.txt"), "edited\n").unwrap();
        let backup = store.path().join("a.txt");
        std::fs::write(&backup, "original\n").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options()
            .write(true)
            .open(&backup)
            .unwrap()
            .set_modified(old)
            .unwrap();

        let backups = HashMap::from([("sub/a.txt".to_owned(), backup.clone())]);
        restore_all(work.path(), &backups);

        let dest = work.path().join("sub/a.txt");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "original\n");
        assert!(std::fs::metadata(&dest).unwrap().modified().unwrap() > old);
        assert!(!backup.exists(), "backup is removed after restoring");
    }

    /// The menu's LFS entries for `row`.
    fn lfs_titles(menu: &FileListMenu, row: i32) -> Vec<String> {
        let blocks = menu.menu(row);
        (0..blocks.row_count())
            .flat_map(|b| {
                let items = blocks.row_data(b).unwrap().items;
                (0..items.row_count())
                    .map(|i| items.row_data(i).unwrap().title.to_string())
                    .filter(|t| t.starts_with("LFS "))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn stored_lfs_locks_choose_lock_or_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let st = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(st.success());
        std::fs::create_dir(dir.path().join(".git/lfs")).unwrap();
        let items = vec![
            item("a.bin", StatusAction::Modified),
            item("b.bin", StatusAction::Modified),
        ];
        let model = Rc::new(VecModel::from(
            items
                .iter()
                .map(|i| crate::filelist::to_row(i, &HashMap::new()))
                .collect::<Vec<_>>(),
        ));
        let it2 = items.clone();
        let menu = FileListMenu::new(
            FileListEnv::working_tree(0, dir.path(), PopMask::LFS_LOCKS_DLG, "LFS Locks"),
            FileListHost {
                items: Box::new(move || it2.clone()),
                model,
                refresh: Box::new(|| {}),
                columns: Rc::new(VecModel::default()),
                resort: Box::new(|| {}),
            },
        );
        // No stored set: the list has no lock column, so both entries show.
        assert_eq!(lfs_titles(&menu, 0), ["LFS Lock", "LFS Unlock"]);
        menu.set_lfs_locks(Some(["a.bin".to_owned()].into_iter().collect()));
        assert_eq!(lfs_titles(&menu, 0), ["LFS Unlock"]);
        assert_eq!(lfs_titles(&menu, 1), ["LFS Lock"]);
        menu.set_lfs_locks(None);
        assert_eq!(lfs_titles(&menu, 0), ["LFS Lock", "LFS Unlock"]);
    }
}
