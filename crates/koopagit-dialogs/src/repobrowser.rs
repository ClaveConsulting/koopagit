//! `/command:repobrowser [/rev:<ref>]` — `CRepositoryBrowser`: browse the tree
//! of a revision.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::extras::{EntryKind, TreeEntry, format_size, revert_args, revert_input};
use koopagit_core::launcher::Invocation;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::diffcmd::{rev_title, start_diff, wt_title};
use crate::filelist_columns::{ListSort, logical_cmp};
use crate::menus::repobrowser::{MenuState, RepoBrowserAction, SelectionType, menu};
use crate::menus::{ActionId, MenuCache};
use crate::selection::{Mods, Selection};
use crate::{Context, DialogResult, RepoBrowserDialog, RepoEntryRow, TreeNodeRow, spawn_launcher};

/// A node of the folder tree (`""` is the root, shown as `/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub path: String,
    pub depth: usize,
    pub has_children: bool,
}

/// The folders listed so far, by folder path (`""` is the root), each
/// sorted folders first.
pub type Levels = HashMap<String, Vec<TreeEntry>>;

/// Folders visible in the tree: the root, then children of expanded folders.
/// Only listed folders are walked, so the cost is the number of rows.
pub fn visible_nodes(levels: &Levels, expanded: &BTreeSet<String>) -> Vec<Node> {
    fn folders<'a>(levels: &'a Levels, dir: &str) -> impl Iterator<Item = &'a TreeEntry> {
        levels
            .get(dir)
            .into_iter()
            .flatten()
            .take_while(|e| e.kind == EntryKind::Folder)
    }
    fn walk(
        levels: &Levels,
        expanded: &BTreeSet<String>,
        dir: &str,
        depth: usize,
        out: &mut Vec<Node>,
    ) {
        for e in folders(levels, dir) {
            out.push(Node {
                path: e.path.clone(),
                depth,
                has_children: e.has_subfolders,
            });
            if expanded.contains(&e.path) {
                walk(levels, expanded, &e.path, depth + 1, out);
            }
        }
    }
    let mut out = vec![Node {
        path: String::new(),
        depth: 0,
        has_children: folders(levels, "").next().is_some(),
    }];
    if expanded.contains("") {
        walk(levels, expanded, "", 1, &mut out);
    }
    out
}

/// The info label (`UpdateInfoLabel`).
pub fn info_text(dir: &str, items: &[TreeEntry], selected: &[&TreeEntry]) -> String {
    match selected {
        [] => {
            let files = items.iter().filter(|e| e.kind == EntryKind::File).count();
            let subs = items
                .iter()
                .filter(|e| e.kind == EntryKind::Submodule)
                .count();
            let name = if dir.is_empty() {
                "/"
            } else {
                dir.rsplit('/').next().unwrap_or(dir)
            };
            format!(
                "{name}\nShowing {files} files, {subs} submodules and {} folders, {} items in total",
                items.len() - files - subs,
                items.len()
            )
        }
        [one] => match one.kind {
            EntryKind::Submodule => format!("Submodule \"{}\"\nRevision {}", one.name, one.oid),
            EntryKind::Folder => one.name.clone(),
            EntryKind::File => format!(
                "{}\nSize {}",
                one.name,
                one.size.map(format_size).unwrap_or_default()
            ),
        },
        many => format!("{} items selected", many.len()),
    }
}

/// `CRepoListCompareFunc`: Filename (column 0) logically, Extension (1)
/// without case, Size (2) by bytes with no size smallest; a tie compares the
/// name. After the direction, folders and submodules stay above files.
pub fn sort_entries(entries: &mut [TreeEntry], key: ListSort) {
    let ext = |e: &TreeEntry| {
        if e.kind == EntryKind::File {
            crate::filelist::extension(&e.name).to_lowercase()
        } else {
            String::new()
        }
    };
    entries.sort_by(|a, b| {
        let o = match key.column {
            1 => ext(a).cmp(&ext(b)),
            2 => a.size.cmp(&b.size),
            _ => Ordering::Equal,
        }
        .then_with(|| logical_cmp(&a.name, &b.name));
        let o = if key.ascending { o } else { o.reverse() };
        (a.kind == EntryKind::File)
            .cmp(&(b.kind == EntryKind::File))
            .then(o)
    });
}

fn entry_row(e: &TreeEntry, selected: bool) -> RepoEntryRow {
    let file = e.kind == EntryKind::File;
    RepoEntryRow {
        name: e.name.clone().into(),
        extension: if file {
            crate::filelist::extension(&e.name).into()
        } else {
            SharedString::new()
        },
        size: if file {
            e.size.map(format_size).unwrap_or_default().into()
        } else {
            SharedString::new()
        },
        kind: match e.kind {
            EntryKind::File => 0,
            EntryKind::Folder => 1,
            EntryKind::Submodule => 2,
        },
        selected,
    }
}

struct State {
    rev: String,
    /// Root tree id of `rev`, resolved when the revision was loaded.
    tree: String,
    levels: Levels,
    expanded: BTreeSet<String>,
    nodes: Vec<Node>,
    dir: String,
    /// The shown folder's children in the list's order.
    shown: Vec<TreeEntry>,
    /// The header sort; it stays for the window's life (`None`: tree order).
    sort: Option<ListSort>,
    selection: Selection,
    marked: Option<(String, String)>,
}

impl State {
    /// The shown folder's children, as listed.
    fn listed(&self) -> &[TreeEntry] {
        &self.shown
    }

    /// Fills `shown` from the shown folder's level, in the header's order.
    fn reshow(&mut self) {
        self.shown = self.levels.get(&self.dir).cloned().unwrap_or_default();
        if let Some(key) = self.sort {
            sort_entries(&mut self.shown, key);
        }
    }

    /// A header click: sorts the list and keeps the selected entries (and
    /// the current one) selected by name.
    fn sort_by_header(&mut self, column: i32) {
        self.sort = Some(ListSort::click(self.sort, column));
        let name = |r: usize| self.shown.get(r).map(|e| e.name.clone());
        let selected: Vec<String> = self.selection.rows().filter_map(name).collect();
        let current = self.selection.current().and_then(name);
        self.reshow();
        let row = |n: &String| self.shown.iter().position(|e| &e.name == n);
        let rows: Vec<usize> = selected.iter().filter_map(row).collect();
        let current = current.as_ref().and_then(row);
        self.selection.set(rows, current);
    }

    fn selected(&self) -> Vec<&TreeEntry> {
        let listed = self.listed();
        self.selection
            .rows()
            .filter_map(|r| listed.get(r))
            .collect()
    }

    /// Lists `dir` from the loaded tree unless it is listed already.
    fn list(&mut self, repo: &Repo, dir: &str) -> koopagit_core::Result<()> {
        if !self.levels.contains_key(dir) {
            let level = repo.tree_level(&self.tree, dir)?;
            self.levels.insert(dir.to_owned(), level);
        }
        Ok(())
    }

    /// Shows `dir`: lists it and its ancestors, and expands the path to it,
    /// like selecting it in the tree. Nothing changes when listing fails.
    fn enter(&mut self, repo: &Repo, dir: &str) -> koopagit_core::Result<()> {
        let mut paths = vec![String::new()];
        let mut p = String::new();
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            if !p.is_empty() {
                p.push('/');
            }
            p.push_str(part);
            paths.push(p.clone());
        }
        for path in &paths {
            self.list(repo, path)?;
        }
        self.dir = dir.to_owned();
        self.reshow();
        self.expanded.extend(paths);
        self.selection = Selection::default();
        self.nodes = visible_nodes(&self.levels, &self.expanded);
        Ok(())
    }
}

/// Pending question in the notice bar.
#[derive(Clone, PartialEq, Eq)]
enum Ask {
    None,
    SubmoduleUpdate(String),
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let repo = Rc::new(Repo::discover(ctx.repo.workdir())?);
    let settings = Rc::new(ctx.settings.clone());
    let rev = ctx
        .invocation
        .get("rev")
        .filter(|r| !r.is_empty())
        .unwrap_or("HEAD")
        .to_owned();
    let dlg = RepoBrowserDialog::new()?;
    crate::window::apply_theme(&dlg);
    dlg.set_dialog_title(ctx.window_title("Repository Browser").into());
    dlg.set_path_text(repo.workdir().to_string_lossy().as_ref().into());
    dlg.set_revision(rev.clone().into());
    let mut refs = vec!["HEAD".to_owned()];
    refs.extend(repo.local_branches().unwrap_or_default());
    refs.extend(
        repo.remote_branches()
            .unwrap_or_default()
            .into_iter()
            .map(|b| format!("remotes/{b}")),
    );
    refs.extend(repo.tags().unwrap_or_default());
    dlg.set_refs(crate::remote_util::strings(&refs));

    let state = Rc::new(RefCell::new(State {
        rev,
        tree: String::new(),
        levels: Levels::new(),
        expanded: BTreeSet::new(),
        nodes: Vec::new(),
        dir: String::new(),
        shown: Vec::new(),
        sort: None,
        selection: Selection::default(),
        marked: None,
    }));
    let entry_model = Rc::new(VecModel::<RepoEntryRow>::default());
    let tree_model = Rc::new(VecModel::<TreeNodeRow>::default());
    dlg.set_entries(ModelRc::from(entry_model.clone()));
    dlg.set_tree(ModelRc::from(tree_model.clone()));
    let cache = Rc::new(MenuCache::default());
    let tree_cache = Rc::new(MenuCache::default());
    let ask = Rc::new(RefCell::new(Ask::None));
    // Which tree node the tree menu was opened on.
    let tree_menu_node = Rc::new(Cell::new(usize::MAX));

    let render = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let entry_model = entry_model.clone();
        let tree_model = tree_model.clone();
        let cache = cache.clone();
        let tree_cache = tree_cache.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            tree_model.set_vec(
                st.nodes
                    .iter()
                    .map(|n| TreeNodeRow {
                        name: if n.path.is_empty() {
                            "/".into()
                        } else {
                            n.path.rsplit('/').next().unwrap_or(&n.path).into()
                        },
                        depth: n.depth as i32,
                        expanded: st.expanded.contains(&n.path),
                        has_children: n.has_children,
                        selected: n.path == st.dir,
                    })
                    .collect::<Vec<_>>(),
            );
            entry_model.set_vec(
                st.listed()
                    .iter()
                    .enumerate()
                    .map(|(r, e)| entry_row(e, st.selection.contains(r)))
                    .collect::<Vec<_>>(),
            );
            d.set_info(info_text(&st.dir, st.listed(), &st.selected()).into());
            cache.invalidate();
            tree_cache.invalidate();
        })
    };
    let render_selection = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let entry_model = entry_model.clone();
        let cache = cache.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            for r in 0..entry_model.row_count() {
                if let Some(mut row) = entry_model.row_data(r) {
                    let sel = st.selection.contains(r);
                    if row.selected != sel {
                        row.selected = sel;
                        entry_model.set_row_data(r, row);
                    }
                }
            }
            d.set_info(info_text(&st.dir, st.listed(), &st.selected()).into());
            cache.invalidate();
        })
    };
    let load = {
        let state = state.clone();
        let repo = repo.clone();
        let render = render.clone();
        let weak = dlg.as_weak();
        Rc::new(move |rev: &str| {
            let Some(d) = weak.upgrade() else { return };
            match repo.tree_id(rev) {
                Ok(tree) => {
                    let mut st = state.borrow_mut();
                    st.rev = rev.to_owned();
                    st.tree = tree;
                    st.levels.clear();
                    st.expanded = BTreeSet::from([String::new()]);
                    match st.enter(&repo, "") {
                        Ok(()) => d.set_notice_text(SharedString::new()),
                        Err(e) => notice(&d, &e.to_string(), &[], true),
                    }
                    // A failed enter leaves the old folder with no level.
                    st.reshow();
                }
                Err(e) => {
                    notice(&d, &format!("\"{rev}\" is invalid.\n{e}"), &[], true);
                }
            }
            render();
        })
    };
    let initial = state.borrow().rev.clone();
    load(&initial);
    {
        let state = state.clone();
        let render = render.clone();
        let weak = dlg.as_weak();
        dlg.on_sort_clicked(move |column| {
            let Some(d) = weak.upgrade() else { return };
            let key = {
                let mut st = state.borrow_mut();
                st.sort_by_header(column);
                st.sort
            };
            if let Some(k) = key {
                d.set_sort_column(k.column);
                d.set_sort_ascending(k.ascending);
            }
            render();
        });
    }

    {
        let weak = dlg.as_weak();
        let load = load.clone();
        dlg.on_revision_changed(move || {
            if let Some(d) = weak.upgrade() {
                let rev = d.get_revision().trim().to_owned();
                if !rev.is_empty() {
                    load(&rev);
                }
            }
        });
    }
    {
        let state = state.clone();
        let render = render.clone();
        let repo = repo.clone();
        let weak = dlg.as_weak();
        dlg.on_tree_clicked(move |i| {
            let path = state.borrow().nodes.get(i as usize).map(|n| n.path.clone());
            if let Some(p) = path {
                let res = state.borrow_mut().enter(&repo, &p);
                if let (Err(e), Some(d)) = (res, weak.upgrade()) {
                    notice(&d, &e.to_string(), &[], true);
                }
                render();
            }
        });
    }
    {
        let state = state.clone();
        let render = render.clone();
        let repo = repo.clone();
        let weak = dlg.as_weak();
        dlg.on_tree_toggled(move |i| {
            let mut st = state.borrow_mut();
            let Some(n) = st.nodes.get(i as usize).cloned() else {
                return;
            };
            if !st.expanded.remove(&n.path) {
                // Expanding lists the folder the first time.
                if let Err(e) = st.list(&repo, &n.path) {
                    drop(st);
                    if let Some(d) = weak.upgrade() {
                        notice(&d, &e.to_string(), &[], true);
                    }
                    return;
                }
                st.expanded.insert(n.path.clone());
            }
            st.nodes = visible_nodes(&st.levels, &st.expanded);
            drop(st);
            render();
        });
    }
    {
        let state = state.clone();
        let render_selection = render_selection.clone();
        dlg.on_entry_clicked(move |i, toggle, range| {
            state
                .borrow_mut()
                .selection
                .click(i as usize, Mods { toggle, range });
            render_selection();
        });
    }

    // One action handler for list and tree menus.
    let perform = {
        let state = state.clone();
        let repo = repo.clone();
        let settings = settings.clone();
        let weak = dlg.as_weak();
        let render = render.clone();
        let ask = ask.clone();
        Rc::new(move |action: RepoBrowserAction, targets: Vec<TreeEntry>| {
            let Some(d) = weak.upgrade() else { return };
            let rev = state.borrow().rev.clone();
            let abs = |e: &TreeEntry| repo.workdir().join(&e.path);
            let first = targets.first().cloned();
            match action {
                RepoBrowserAction::Open
                | RepoBrowserAction::OpenWith
                | RepoBrowserAction::OpenWithAlternativeEditor => {
                    let Some(e) = first else { return };
                    match e.kind {
                        EntryKind::Folder => {
                            let res = state.borrow_mut().enter(&repo, &e.path);
                            if let Err(err) = res {
                                notice(&d, &err.to_string(), &[], true);
                            }
                            render();
                        }
                        EntryKind::Submodule => {
                            let sub = abs(&e);
                            let has = Repo::discover(&sub)
                                .ok()
                                .and_then(|r| r.resolve_commit(&e.oid))
                                .is_some();
                            if has {
                                spawn_launcher(
                                    &Invocation::new("repobrowser")
                                        .with_paths([sub])
                                        .with("rev", e.oid.clone()),
                                );
                            } else {
                                *ask.borrow_mut() = Ask::SubmoduleUpdate(e.path.clone());
                                notice(
                                    &d,
                                    &format!(
                                        "Commit {} not found in \"{}\". Update submodule now?",
                                        e.oid, e.path
                                    ),
                                    &["Yes", "No"],
                                    false,
                                );
                            }
                        }
                        EntryKind::File => match repo.extract_blob(&rev, &e.path) {
                            Ok(file) => {
                                // `CRepositoryBrowser::OpenFile` (RepositoryBrowser.cpp:1304).
                                let res = if action == RepoBrowserAction::OpenWithAlternativeEditor
                                {
                                    crate::editor::launch(&file)
                                } else {
                                    crate::osopen::open(&file)
                                };
                                if let Err(err) = res {
                                    notice(&d, &err.to_string(), &[], true);
                                }
                            }
                            Err(err) => notice(&d, &err.to_string(), &[], true),
                        },
                    }
                }
                RepoBrowserAction::CompareWorkingTree => {
                    let Some(e) = first else { return };
                    match repo.extract_blob(&rev, &e.path) {
                        Ok(left) => start_diff(
                            &settings,
                            &left,
                            &abs(&e),
                            &rev_title(&repo, &e.path, &rev),
                            &wt_title(&e.path),
                            false,
                            None,
                        ),
                        Err(err) => notice(&d, &err.to_string(), &[], true),
                    }
                }
                RepoBrowserAction::ShowLog => {
                    let Some(e) = first else { return };
                    let mut inv = Invocation::new("log")
                        .with_paths([abs(&e)])
                        .with("endrev", rev.clone())
                        .with("rev", rev.clone());
                    if e.kind == EntryKind::Submodule {
                        inv = inv.with_switch("submodule");
                    }
                    spawn_launcher(&inv);
                }
                RepoBrowserAction::ShowLogSubmodule => {
                    let Some(e) = first else { return };
                    spawn_launcher(
                        &Invocation::new("log")
                            .with_paths([abs(&e)])
                            .with("rev", e.oid.clone())
                            .with("endrev", e.oid.clone()),
                    );
                }
                RepoBrowserAction::Blame => {
                    let Some(e) = first else { return };
                    spawn_launcher(
                        &Invocation::new("blame")
                            .with_paths([abs(&e)])
                            .with("endrev", rev.clone()),
                    );
                }
                RepoBrowserAction::SaveAs => {
                    let Some(e) = first else { return };
                    if let Some(dest) =
                        crate::pick::save_file("Save revision to", None, &e.name, &[])
                    {
                        match repo.save_blob(&rev, &e.path, &dest) {
                            Ok(()) => {}
                            Err(koopagit_core::Error::GitFailed { stderr, .. }) => notice(
                                &d,
                                &format!(
                                    "Failed to checkout file \"{}\" of revision {rev} to \"{}\".\n{stderr}",
                                    e.path,
                                    dest.display(),
                                ),
                                &[],
                                true,
                            ),
                            Err(err) => notice(&d, &err.to_string(), &[], true),
                        }
                    }
                }
                RepoBrowserAction::Revert => {
                    // One call for every selected item, paths on standard input.
                    let input = revert_input(targets.iter().map(|e| e.path.as_str()));
                    match repo.git().output_with_input(revert_args(&rev), &input) {
                        Ok(o) if o.success() => notice(
                            &d,
                            &format!("{} files reverted to {rev}.", targets.len()),
                            &[],
                            false,
                        ),
                        Ok(o) => notice(&d, &o.stderr, &[], true),
                        Err(err) => notice(&d, &err.to_string(), &[], true),
                    }
                }
                RepoBrowserAction::MarkForComparison => {
                    let Some(e) = first else { return };
                    match repo.resolve_commit(&rev) {
                        Some(hash) => state.borrow_mut().marked = Some((e.path.clone(), hash)),
                        None => notice(
                            &d,
                            &format!("Could not get SHA-1 for \"{rev}^{{}}\"."),
                            &[],
                            true,
                        ),
                    }
                }
                RepoBrowserAction::DiffWithMarked => {
                    let Some(e) = first else { return };
                    let Some((mpath, mrev)) = state.borrow().marked.clone() else {
                        return;
                    };
                    let base = repo.extract_blob(&mrev, &mpath);
                    let mine = repo.extract_blob(&rev, &e.path);
                    match (base, mine) {
                        (Ok(b), Ok(m)) => start_diff(
                            &settings,
                            &b,
                            &m,
                            &rev_title(&repo, &mpath, &mrev),
                            &rev_title(&repo, &e.path, &rev),
                            false,
                            None,
                        ),
                        (Err(err), _) | (_, Err(err)) => notice(&d, &err.to_string(), &[], true),
                    }
                }
                RepoBrowserAction::CopyPaths | RepoBrowserAction::CopyHash => {
                    let text: String = targets
                        .iter()
                        .map(|e| {
                            let v = if action == RepoBrowserAction::CopyPaths {
                                &e.name
                            } else {
                                &e.oid
                            };
                            format!("{v}\r\n")
                        })
                        .collect();
                    if !crate::clipboard::copy(&text) {
                        notice(&d, &text, &[], false);
                    }
                }
            }
        })
    };

    {
        let state = state.clone();
        let perform = perform.clone();
        dlg.on_entry_activated(move |i| {
            let e = {
                let st = state.borrow();
                st.listed().get(i as usize).cloned()
            };
            if let Some(e) = e {
                perform(RepoBrowserAction::Open, vec![e]);
            }
        });
    }
    {
        let state = state.clone();
        let render_selection = render_selection.clone();
        dlg.on_entry_key(move |delta, extend| {
            {
                let mut st = state.borrow_mut();
                let len = st.listed().len();
                if delta == 0 {
                    st.selection.select_all(len);
                } else {
                    st.selection.step(delta as isize, len, extend);
                }
            }
            render_selection();
        });
    }
    {
        // Enter in the file list (`OnOK`): folders are entered, files opened,
        // only with exactly one item selected.
        let state = state.clone();
        let perform = perform.clone();
        dlg.on_entry_enter(move || {
            let targets: Vec<TreeEntry> = state.borrow().selected().into_iter().cloned().collect();
            if targets.len() == 1 {
                perform(RepoBrowserAction::Open, targets);
            }
        });
    }
    {
        // F5: re-read the revision and return to the folder that was shown.
        let state = state.clone();
        let load = load.clone();
        let render = render.clone();
        let repo = repo.clone();
        dlg.on_refresh(move || {
            let (rev, dir) = {
                let st = state.borrow();
                (st.rev.clone(), st.dir.clone())
            };
            load(&rev);
            // Back to the folder that was shown, when the new tree still has it.
            if !dir.is_empty() && state.borrow_mut().enter(&repo, &dir).is_ok() {
                render();
            }
        });
    }
    {
        let state = state.clone();
        let cache = cache.clone();
        let render_selection = render_selection.clone();
        let repo = repo.clone();
        dlg.on_menu_for(move |row| {
            let changed = {
                let mut st = state.borrow_mut();
                let before = st.selection.clone();
                st.selection.right_click(row as usize);
                before != st.selection
            };
            if changed {
                cache.invalidate();
                let render_selection = render_selection.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || render_selection());
            }
            cache.get(row, || {
                let st = state.borrow();
                let sel = st.selected();
                let kinds: Vec<(bool, bool)> = sel
                    .iter()
                    .map(|e| (e.kind == EntryKind::Folder, e.kind == EntryKind::Submodule))
                    .collect();
                menu(
                    SelectionType::of(&kinds),
                    &MenuState {
                        count: sel.len(),
                        first_is_submodule: sel
                            .first()
                            .is_some_and(|e| e.kind == EntryKind::Submodule),
                        has_wc: !repo.workdir().as_os_str().is_empty(),
                        marked: st.marked.as_ref().map(|(p, h)| {
                            let short: String = h.chars().take(8).collect();
                            format!("{p}:{short}")
                        }),
                    },
                )
            })
        });
    }
    {
        let state = state.clone();
        let perform = perform.clone();
        dlg.on_menu_action(move |id| {
            let Some(action) = RepoBrowserAction::from_id(id) else {
                return;
            };
            let targets: Vec<TreeEntry> = state.borrow().selected().into_iter().cloned().collect();
            perform(action, targets);
        });
    }
    {
        let state = state.clone();
        let tree_cache = tree_cache.clone();
        let tree_menu_node = tree_menu_node.clone();
        dlg.on_tree_menu_for(move |node| {
            tree_menu_node.set(node as usize);
            tree_cache.get(node, || {
                let st = state.borrow();
                // OnContextMenu_RepoTree: the clicked folder, ONLY_FOLDERS.
                if st.nodes.get(node as usize).is_none() {
                    return Vec::new();
                }
                menu(
                    SelectionType::OnlyFolders,
                    &MenuState {
                        count: 1,
                        has_wc: true,
                        ..Default::default()
                    },
                )
            })
        });
    }
    {
        let state = state.clone();
        let perform = perform.clone();
        dlg.on_tree_menu_action(move |node, id| {
            let Some(action) = RepoBrowserAction::from_id(id) else {
                return;
            };
            let target = {
                let st = state.borrow();
                st.nodes.get(node as usize).map(|n| {
                    // The folder's entry is in its parent's level.
                    let parent = n.path.rsplit_once('/').map_or("", |(p, _)| p);
                    st.levels
                        .get(parent)
                        .and_then(|level| level.iter().find(|e| e.path == n.path))
                        .cloned()
                        .unwrap_or(TreeEntry {
                            path: String::new(),
                            name: "/".to_owned(),
                            kind: EntryKind::Folder,
                            oid: String::new(),
                            size: None,
                            executable: false,
                            symlink: false,
                            has_subfolders: false,
                        })
                })
            };
            if let Some(t) = target {
                perform(action, vec![t]);
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let ask = ask.clone();
        let workdir = repo.workdir().to_owned();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            notice(&d, "", &[], false);
            if let Ask::SubmoduleUpdate(path) = std::mem::replace(&mut *ask.borrow_mut(), Ask::None)
                && i == 0
            {
                spawn_launcher(
                    &Invocation::new("subupdate")
                        .with("bkpath", workdir.to_string_lossy().into_owned())
                        .with("selectedpath", path),
                );
            }
        });
    }
    for ok in [true, false] {
        let weak = dlg.as_weak();
        let h = move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        };
        if ok {
            dlg.on_ok(h);
        } else {
            dlg.on_cancel(h);
        }
    }

    crate::window::run(&dlg, crate::window::names::REPO_BROWSER)?;
    Ok(0)
}

fn notice(d: &RepoBrowserDialog, text: &str, buttons: &[&str], error: bool) {
    d.set_notice_text(text.into());
    let labels: Vec<SharedString> = buttons.iter().map(|b| (*b).into()).collect();
    d.set_notice_buttons(ModelRc::new(VecModel::from(labels)));
    d.set_notice_error(error);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str, kind: EntryKind, has_subfolders: bool) -> TreeEntry {
        TreeEntry {
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            kind,
            oid: "abc".into(),
            size: (kind == EntryKind::File).then_some(10),
            executable: false,
            symlink: false,
            has_subfolders,
        }
    }

    fn rows(levels: &Levels, expanded: &[&str]) -> Vec<(String, usize, bool)> {
        let expanded = expanded.iter().map(|p| (*p).to_owned()).collect();
        visible_nodes(levels, &expanded)
            .into_iter()
            .map(|n| (n.path, n.depth, n.has_children))
            .collect()
    }

    #[test]
    fn entries_sort_with_folders_first_both_ways() {
        let sized = |name: &str, size| TreeEntry {
            size: Some(size),
            ..e(name, EntryKind::File, false)
        };
        let mut v = vec![
            sized("file10.TXT", 5),
            e("src", EntryKind::Folder, false),
            sized("file2.rs", 50),
            e("lib", EntryKind::Submodule, false),
            sized("a.txt", 5),
        ];
        let names = |v: &[TreeEntry]| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        let key = |column, ascending| ListSort { column, ascending };
        sort_entries(&mut v, key(0, true));
        assert_eq!(names(&v), ["lib", "src", "a.txt", "file2.rs", "file10.TXT"]);
        sort_entries(&mut v, key(0, false));
        assert_eq!(names(&v), ["src", "lib", "file10.TXT", "file2.rs", "a.txt"]);
        // Extension without case; a tie compares the name.
        sort_entries(&mut v, key(1, true));
        assert_eq!(names(&v), ["lib", "src", "file2.rs", "a.txt", "file10.TXT"]);
        // Size by bytes, ties by name.
        sort_entries(&mut v, key(2, false));
        assert_eq!(names(&v), ["src", "lib", "file2.rs", "file10.TXT", "a.txt"]);
    }

    #[test]
    fn header_sort_keeps_the_selection_by_name() {
        let mut st = State {
            rev: "HEAD".into(),
            tree: String::new(),
            levels: [(
                String::new(),
                vec![
                    e("b", EntryKind::File, false),
                    e("a", EntryKind::File, false),
                    e("c", EntryKind::File, false),
                ],
            )]
            .into(),
            expanded: BTreeSet::new(),
            nodes: Vec::new(),
            dir: String::new(),
            shown: Vec::new(),
            sort: None,
            selection: Selection::default(),
            marked: None,
        };
        st.reshow();
        st.selection.set([0, 2], Some(2));
        st.sort_by_header(0);
        let names: Vec<&str> = st.listed().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert_eq!(st.selection.to_vec(), [1, 2]);
        assert_eq!(st.selection.current(), Some(2));
        st.sort_by_header(0);
        assert_eq!(st.sort.map(|k| k.ascending), Some(false));
        assert_eq!(st.selection.to_vec(), [0, 1]);
        assert_eq!(st.selection.current(), Some(0));
    }

    fn row(path: &str, depth: usize, has_children: bool) -> (String, usize, bool) {
        (path.to_owned(), depth, has_children)
    }

    #[test]
    fn tree_nodes_over_levels() {
        let levels: Levels = [
            (
                "",
                vec![
                    e("src", EntryKind::Folder, true),
                    e("a.txt", EntryKind::File, false),
                    e("vendor", EntryKind::Submodule, false),
                ],
            ),
            (
                "src",
                vec![
                    e("src/lib", EntryKind::Folder, true),
                    e("src/main.rs", EntryKind::File, false),
                ],
            ),
            (
                "src/lib",
                vec![
                    e("src/lib/deep", EntryKind::Folder, false),
                    e("src/lib/x.rs", EntryKind::File, false),
                ],
            ),
            (
                "src/lib/deep",
                vec![e("src/lib/deep/y.rs", EntryKind::File, false)],
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        assert_eq!(rows(&levels, &[]), [row("", 0, true)]);
        assert_eq!(
            rows(&levels, &[""]),
            [row("", 0, true), row("src", 1, true)]
        );
        assert_eq!(
            rows(&levels, &["", "src"]),
            [
                row("", 0, true),
                row("src", 1, true),
                row("src/lib", 2, true)
            ]
        );
        assert_eq!(
            rows(&levels, &["", "src", "src/lib"]),
            [
                row("", 0, true),
                row("src", 1, true),
                row("src/lib", 2, true),
                row("src/lib/deep", 3, false)
            ]
        );
        // A root without folders has no expander.
        let flat: Levels = [(String::new(), vec![e("a.txt", EntryKind::File, false)])].into();
        assert_eq!(rows(&flat, &[""]), [row("", 0, false)]);

        let items = &levels[""];
        assert_eq!(
            info_text("", items, &[]),
            "/\nShowing 1 files, 1 submodules and 1 folders, 3 items in total"
        );
        assert_eq!(info_text("", items, &[&items[1]]), "a.txt\nSize 10 bytes");
        assert_eq!(
            info_text("", items, &[&items[2]]),
            "Submodule \"vendor\"\nRevision abc"
        );
        assert_eq!(
            info_text("", items, &[&items[1], &items[0]]),
            "2 items selected"
        );
    }
}
