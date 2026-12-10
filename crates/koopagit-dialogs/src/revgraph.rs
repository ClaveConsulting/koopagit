//! `/command:revisiongraph` — the Revision Graph window (`CRevisionGraphDlg`).

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::log::{RefKind, RefLabel};
use koopagit_core::revgraph::{self, RgNode, RgOptions};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::menu_actions;
use crate::menus::{Entry, Menu, MenuCache};
use crate::progress::{EndRules, ProgressJob};
use crate::worker::{Emit, LatestWorker};
use crate::{
    Context, DialogResult, GraphNode, MessageBox, RevisionGraphDialog, keep_alive, spawn_launcher,
};

const NODE_W: f32 = 170.0;
const NODE_H: f32 = 46.0;
const COL_GAP: f32 = 40.0;
const ROW_GAP: f32 = 26.0;
/// `git diff` "working tree" pseudo revision (`GitRev::GetWorkingCopyRef`).
const WORKING_TREE: &str = "0000000000000000000000000000000000000000";

menu_actions! {
    /// Node context menu (`CRevisionGraphWnd::OnContextMenu`).
    pub enum RgAction {
        ShowLog = 1,
        BrowseRepo = 2,
        Switch = 3,
        SwitchToRev = 4,
        CopyRefs = 5,
        Delete = 6,
        CompareHeads = 7,
        UnidiffHeads = 8,
        CompareWorkingTree = 9,
        CompareRevs = 10,
        UnidiffRevs = 11,
    }
}

/// Raw ids for per-ref submenu entries.
const SWITCH_BASE: i32 = 100;
const DELETE_BASE: i32 = 200;
const DELETE_ALL: i32 = 299;

/// Branch names offered by "Switch/Checkout to" (local branches except the current one).
fn switch_names(labels: &[RefLabel]) -> Vec<String> {
    labels
        .iter()
        .filter(|l| l.kind == RefKind::LocalBranch)
        .map(|l| l.name.clone())
        .collect()
}

/// The first remote branch or tag, for "Switch/Checkout to this...".
fn switch_rev(labels: &[RefLabel]) -> Option<String> {
    labels
        .iter()
        .find(|l| matches!(l.kind, RefKind::RemoteBranch | RefKind::Tag))
        .map(|l| match l.kind {
            RefKind::RemoteBranch => format!("remotes/{}", l.name),
            _ => l.name.clone(),
        })
}

fn deletable(labels: &[RefLabel]) -> Vec<RefLabel> {
    labels
        .iter()
        .filter(|l| {
            matches!(
                l.kind,
                RefKind::LocalBranch | RefKind::RemoteBranch | RefKind::Tag
            )
        })
        .cloned()
        .collect()
}

/// Builds the node menu for the current selection (`selected` = node indices,
/// at most two, the clicked node first).
pub fn node_menu(nodes: &[RgNode], selected: &[usize]) -> Vec<Entry> {
    let mut m = Menu::new();
    m.item(RgAction::ShowLog, "Show &log");
    match selected {
        [one] => {
            let labels = &nodes[*one].labels;
            m.item(RgAction::BrowseRepo, "&Browse repository");
            let names = switch_names(labels);
            match names.as_slice() {
                [] => {
                    if switch_rev(labels).is_some() {
                        m.item(RgAction::SwitchToRev, "Sw&itch/Checkout to this...");
                    }
                }
                [b] => {
                    m.item(RgAction::Switch, format!("&Switch/Checkout to \"{b}\""));
                }
                many => {
                    let children = many
                        .iter()
                        .enumerate()
                        .map(|(i, b)| crate::menus::Leaf {
                            id: SWITCH_BASE + i as i32,
                            title: b.clone(),
                            enabled: true,
                        })
                        .collect();
                    m.sub("&Switch/Checkout to", children);
                }
            }
            m.item(RgAction::CopyRefs, "Copy ref names");
            let del = deletable(labels);
            match del.as_slice() {
                [] => {}
                [r] => {
                    m.item(RgAction::Delete, format!("&Delete {}", r.name));
                }
                many => {
                    let mut children: Vec<crate::menus::Leaf> = many
                        .iter()
                        .enumerate()
                        .map(|(i, r)| crate::menus::Leaf {
                            id: DELETE_BASE + i as i32,
                            title: r.name.clone(),
                            enabled: true,
                        })
                        .collect();
                    children.push(crate::menus::Leaf {
                        id: DELETE_ALL,
                        title: "All".to_owned(),
                        enabled: true,
                    });
                    m.sub("&Delete branch/tag", children);
                }
            }
            m.item(RgAction::CompareHeads, "Compare &HEAD revisions");
            m.item(RgAction::UnidiffHeads, "Unified &diff of HEAD revisions");
            m.item(RgAction::CompareWorkingTree, "Compare with &working tree");
        }
        [_, _] => {
            m.item(RgAction::CompareRevs, "&Compare revisions");
            m.item(RgAction::UnidiffRevs, "&Unified diff");
        }
        _ => {}
    }
    m.finish()
}

fn node_kind(n: &RgNode, child_count: usize) -> i32 {
    let has = |k: RefKind| n.labels.iter().any(|l| l.kind == k);
    if has(RefKind::CurrentBranch) {
        1
    } else if has(RefKind::LocalBranch) {
        2
    } else if has(RefKind::RemoteBranch) {
        3
    } else if has(RefKind::Tag) {
        4
    } else if n.parents.len() > 1 || child_count > 1 {
        5
    } else {
        0
    }
}

/// The view data of one loaded graph, built on the worker thread: one row per
/// node (none selected), the edge path commands and the size, at zoom 1.
pub struct GraphView {
    pub rows: Vec<GraphNode>,
    pub edges: String,
    pub width: f32,
    pub height: f32,
}

/// An empty graph's view: no rows, no edges, one node's size.
fn empty_view() -> GraphView {
    GraphView {
        rows: Vec::new(),
        edges: "M 0 0".to_owned(),
        width: NODE_W,
        height: NODE_H,
    }
}

/// Lays out `nodes` and builds the view data for Slint.
pub fn build_view(nodes: &[RgNode]) -> GraphView {
    let layout = revgraph::layout(nodes);
    let mut children = vec![0usize; nodes.len()];
    for &(_, p) in &layout.edges {
        children[p] += 1;
    }
    let pos = |i: usize| {
        let (row, col) = layout.cells[i];
        (
            col as f32 * (NODE_W + COL_GAP),
            row as f32 * (NODE_H + ROW_GAP),
        )
    };
    let rows: Vec<GraphNode> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let (x, y) = pos(i);
            GraphNode {
                x,
                y,
                title: n.id.chars().take(8).collect::<String>().into(),
                labels: n
                    .labels
                    .iter()
                    .map(|l| l.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into(),
                subject: n.subject.as_str().into(),
                kind: node_kind(n, children[i]),
                selected: false,
                index: i as i32,
            }
        })
        .collect();
    let mut edges = String::new();
    for &(c, p) in &layout.edges {
        let (cx, cy) = pos(c);
        let (px, py) = pos(p);
        edges.push_str(&format!(
            "M {} {} L {} {} ",
            cx + NODE_W / 2.0,
            cy + NODE_H,
            px + NODE_W / 2.0,
            py
        ));
    }
    if edges.is_empty() {
        edges.push_str("M 0 0");
    }
    let width = layout.columns as f32 * (NODE_W + COL_GAP) - COL_GAP;
    let height = (nodes.len().max(1)) as f32 * (NODE_H + ROW_GAP) - ROW_GAP;
    GraphView {
        rows,
        edges,
        width: width.max(NODE_W),
        height: height.max(NODE_H),
    }
}

/// What the worker sends: the loaded nodes and the view data built from them.
struct Loaded {
    nodes: Vec<RgNode>,
    view: GraphView,
}

/// The edits the dialog makes to the model of shown nodes. The dialog's
/// `VecModel` implements it; tests record the calls.
trait RowSink {
    fn set_row(&self, pos: usize, row: GraphNode);
    fn insert(&self, pos: usize, row: GraphNode);
    fn remove(&self, pos: usize);
    fn replace_all(&self, rows: Vec<GraphNode>);
}

impl RowSink for VecModel<GraphNode> {
    fn set_row(&self, pos: usize, row: GraphNode) {
        self.set_row_data(pos, row);
    }
    fn insert(&self, pos: usize, row: GraphNode) {
        VecModel::insert(self, pos, row);
    }
    fn remove(&self, pos: usize) {
        VecModel::remove(self, pos);
    }
    fn replace_all(&self, rows: Vec<GraphNode>) {
        self.set_vec(rows);
    }
}

/// The node indices that should exist as elements, given the visible area
/// (`top` to `bottom`, graph coordinates at zoom 1) of a graph of `count`
/// nodes and the `current` shown range. Node `i` sits in row `i`. `None`
/// while the rows needed are all inside `current`; otherwise the needed rows
/// widened by their own length above and below, so the model changes about
/// once per viewport height scrolled.
fn window_for(top: f32, bottom: f32, count: usize, current: &Range<usize>) -> Option<Range<usize>> {
    let pitch = NODE_H + ROW_GAP;
    let start = ((top / pitch).floor().max(0.0) as usize).min(count);
    let end = ((bottom / pitch).ceil().max(0.0) as usize + 1)
        .min(count)
        .max(start);
    if start >= current.start && end <= current.end {
        return None;
    }
    let margin = end - start;
    Some(start.saturating_sub(margin)..(end + margin).min(count))
}

/// Moves the model from showing `old` to showing `new`, both ranges of node
/// indices into `rows`. Overlapping rows stay: the ends are edited. Ranges
/// that do not overlap replace the model's contents.
fn change_window(rows: &[GraphNode], sink: &impl RowSink, old: &Range<usize>, new: &Range<usize>) {
    if old == new {
        return;
    }
    if old.is_empty() || new.is_empty() || new.end <= old.start || new.start >= old.end {
        sink.replace_all(rows[new.clone()].to_vec());
        return;
    }
    // Rows that left the range: the tail first, so positions stay valid.
    for i in (new.end.min(old.end)..old.end).rev() {
        sink.remove(i - old.start);
    }
    for _ in old.start..new.start.max(old.start) {
        sink.remove(0);
    }
    // Rows that entered it.
    let mut len = old.end.min(new.end) - old.start.max(new.start);
    for (pos, i) in (new.start..old.start).enumerate() {
        sink.insert(pos, rows[i].clone());
        len += 1;
    }
    if new.end > old.end {
        for row in &rows[old.end..new.end] {
            sink.insert(len, row.clone());
            len += 1;
        }
    }
}

/// Brings the shown range in line with the dialog's visible area.
fn sync_window(d: &RevisionGraphDialog, st: &mut State, sink: &impl RowSink) {
    let Some(new) = window_for(
        d.get_view_top(),
        d.get_view_bottom(),
        st.rows.len(),
        &st.shown,
    ) else {
        return;
    };
    change_window(&st.rows, sink, &st.shown, &new);
    st.shown = new;
}

/// The selection after a click on node `i` (Ctrl or Cmd adds; at most two, the
/// oldest is dropped).
fn next_selection(selected: &[usize], i: usize, add: bool) -> Vec<usize> {
    if add && !selected.contains(&i) {
        let mut s = selected.to_vec();
        if s.len() >= 2 {
            s.remove(0);
        }
        s.push(i);
        s
    } else {
        vec![i]
    }
}

/// Moves the selection from `old` to `new`: sets `selected` on exactly the
/// rows that changed, and updates the model for those that are shown. `shown`
/// is the range of node indices the model holds, starting at its first row.
fn apply_selection(
    rows: &mut [GraphNode],
    sink: &impl RowSink,
    shown: &Range<usize>,
    old: &[usize],
    new: &[usize],
) {
    let changed = old
        .iter()
        .filter(|i| !new.contains(i))
        .map(|&i| (i, false))
        .chain(new.iter().filter(|i| !old.contains(i)).map(|&i| (i, true)));
    for (i, selected) in changed {
        rows[i].selected = selected;
        if shown.contains(&i) {
            sink.set_row(i - shown.start, rows[i].clone());
        }
    }
}

fn delete_args(l: &RefLabel) -> Vec<String> {
    match l.kind {
        RefKind::Tag => vec!["tag".into(), "-d".into(), "--".into(), l.name.clone()],
        RefKind::RemoteBranch => {
            let (remote, branch) = l.name.split_once('/').unwrap_or((&l.name, ""));
            vec![
                "push".into(),
                remote.to_owned(),
                "--delete".into(),
                format!("refs/heads/{branch}"),
            ]
        }
        _ => vec!["branch".into(), "-D".into(), "--".into(), l.name.clone()],
    }
}

struct State {
    workdir: PathBuf,
    options: RgOptions,
    nodes: Vec<RgNode>,
    selected: Vec<usize>,
    menu: MenuCache,
    /// The loaded graph's rows, kept until the next load.
    rows: Vec<GraphNode>,
    /// The node indices the dialog's model holds.
    shown: Range<usize>,
}

impl State {
    fn rev(&self, i: usize) -> String {
        self.nodes[i].id.clone()
    }

    fn launch(&self, cmd: &str) -> Invocation {
        Invocation::new(cmd).with_paths([self.workdir.clone()])
    }
}

/// Sets the Git menu's enabled state and the status text from the selection.
fn show_selection(d: &RevisionGraphDialog, st: &State) {
    d.set_one_selected(st.selected.len() == 1);
    d.set_two_selected(st.selected.len() == 2);
    d.set_status_text(
        format!(
            "{} node(s){}",
            st.nodes.len(),
            match st.selected.as_slice() {
                [] => String::new(),
                s => format!(", {} selected", s.len()),
            }
        )
        .into(),
    );
}

/// `/command:revisiongraph`.
pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let dlg = build(ctx.repo.workdir().to_owned())?;
    dlg.set_dialog_title(ctx.window_title("Revision Graph").into());
    crate::window::run(&dlg, crate::window::names::REV_GRAPH)?;
    Ok(0)
}

/// The Revision Graph for `workdir`, ready to show, for tests that drive it
/// without `run`.
#[doc(hidden)]
pub fn open_for_test(workdir: PathBuf) -> DialogResult<RevisionGraphDialog> {
    build(workdir)
}

fn build(workdir: PathBuf) -> DialogResult<RevisionGraphDialog> {
    let dlg = RevisionGraphDialog::new()?;
    let state = Rc::new(RefCell::new(State {
        workdir: workdir.clone(),
        options: RgOptions::default(),
        nodes: Vec::new(),
        selected: Vec::new(),
        menu: MenuCache::default(),
        rows: Vec::new(),
        shown: 0..0,
    }));
    // The one model of shown nodes; loads and selections edit it in place.
    let model: Rc<VecModel<GraphNode>> = Rc::new(VecModel::default());
    dlg.set_nodes(ModelRc::from(model.clone()));

    let worker: Rc<LatestWorker<RgOptions>> = {
        let state = state.clone();
        let model = model.clone();
        let weak = dlg.as_weak();
        let workdir = workdir.clone();
        Rc::new(LatestWorker::spawn(
            move || Repo::discover(&workdir).ok(),
            |repo: &mut Option<Repo>, options: RgOptions, emit: &Emit<Loaded>| {
                let nodes = repo
                    .as_ref()
                    .and_then(|r| r.revision_graph(&options).ok())
                    .unwrap_or_default();
                let view = build_view(&nodes);
                emit.send(Loaded { nodes, view });
            },
            move |loaded: Loaded| {
                let Some(d) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                let GraphView {
                    rows,
                    edges,
                    width,
                    height,
                } = loaded.view;
                st.nodes = loaded.nodes;
                st.rows = rows;
                // Only the nodes near the viewport become elements.
                st.shown = 0..0;
                sync_window(&d, &mut st, &*model);
                d.set_edges(edges.into());
                d.set_graph_width(width);
                d.set_graph_height(height);
                d.set_loading(false);
                show_selection(&d, &st);
            },
        ))
    };

    // Every load starts here: dialog open, F5, a View toggle, after a Delete
    // or Switch. The graph is empty and `Loading...` shows until it lands.
    let start_load: Rc<dyn Fn()> = {
        let state = state.clone();
        let model = model.clone();
        let weak = dlg.as_weak();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            worker.submit(st.options);
            st.nodes.clear();
            st.selected.clear();
            st.rows.clear();
            st.shown = 0..0;
            st.menu.invalidate();
            model.replace_all(Vec::new());
            let empty = empty_view();
            d.set_edges(empty.edges.into());
            d.set_graph_width(empty.width);
            d.set_graph_height(empty.height);
            d.set_branchings_and_merges(st.options.branchings_and_merges);
            d.set_all_tags(st.options.all_tags);
            d.set_one_selected(false);
            d.set_two_selected(false);
            d.set_loading(true);
            d.set_status_text("Loading...".into());
        })
    };
    start_load();

    {
        let state = state.clone();
        let model = model.clone();
        let weak = dlg.as_weak();
        dlg.on_node_clicked(move |i, add| {
            let Some(d) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let i = i as usize;
            if i >= st.rows.len() {
                return;
            }
            let old = std::mem::take(&mut st.selected);
            let new = next_selection(&old, i, add);
            let State { rows, shown, .. } = &mut *st;
            apply_selection(rows, &*model, shown, &old, &new);
            st.selected = new;
            st.menu.invalidate();
            show_selection(&d, &st);
        });
    }
    {
        let state = state.clone();
        let model = model.clone();
        let weak = dlg.as_weak();
        dlg.on_viewport_changed(move || {
            let Some(d) = weak.upgrade() else { return };
            sync_window(&d, &mut state.borrow_mut(), &*model);
        });
    }
    {
        let state = state.clone();
        dlg.on_node_double_clicked(move |i| {
            let st = state.borrow();
            let id = st.rev(i as usize);
            spawn_launcher(&st.launch("log").with("endrev", id.clone()).with("rev", id));
        });
    }
    {
        let state = state.clone();
        dlg.on_menu_for(move |_| {
            let st = state.borrow();
            st.menu.get(st.selected.len() as i32, || {
                node_menu(&st.nodes, &st.selected)
            })
        });
    }
    {
        let state = state.clone();
        let start_load = start_load.clone();
        let weak = dlg.as_weak();
        dlg.on_menu_chosen(move |_, id| {
            let Some(d) = weak.upgrade() else { return };
            handle(&state, &start_load, &d, id);
        });
    }
    {
        let state = state.clone();
        let start_load = start_load.clone();
        let weak = dlg.as_weak();
        dlg.on_git_action(move |a| {
            let Some(d) = weak.upgrade() else { return };
            let id = match a {
                1 => RgAction::CompareRevs,
                2 => RgAction::CompareHeads,
                3 => RgAction::UnidiffRevs,
                _ => RgAction::UnidiffHeads,
            };
            handle(&state, &start_load, &d, id as i32);
        });
    }
    for (toggle, which) in [(0, "b"), (1, "t")] {
        let state = state.clone();
        let start_load = start_load.clone();
        let f = move || {
            {
                let mut st = state.borrow_mut();
                if which == "b" {
                    st.options.branchings_and_merges = !st.options.branchings_and_merges;
                } else {
                    st.options.all_tags = !st.options.all_tags;
                }
            }
            start_load();
        };
        if toggle == 0 {
            dlg.on_toggle_branchings(f);
        } else {
            dlg.on_toggle_all_tags(f);
        }
    }
    {
        let start_load = start_load.clone();
        dlg.on_reload(move || start_load());
    }
    {
        let weak = dlg.as_weak();
        dlg.on_toggle_arrows(move || {
            if let Some(d) = weak.upgrade() {
                d.set_arrows_to_merges(!d.get_arrows_to_merges());
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_zoom_fit(move |how| {
            let Some(d) = weak.upgrade() else { return };
            let size = d.window().size().to_logical(d.window().scale_factor());
            let zw = (size.width - 60.0) / (d.get_graph_width() + 40.0);
            let zh = (size.height - 80.0) / (d.get_graph_height() + 40.0);
            let z = match how {
                1 => zh,
                2 => zw,
                _ => zw.min(zh),
            };
            d.set_zoom(z.clamp(0.2, 4.0));
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_save_graph(move || {
            let Some(d) = weak.upgrade() else { return };
            let Some(path) =
                crate::pick::save_file("Save graph as", Some(&workdir), "revisiongraph.png", &[])
            else {
                return;
            };
            match d.window().take_snapshot() {
                Ok(buf) => {
                    let png =
                        crate::snapshot::encode_png(buf.width(), buf.height(), buf.as_bytes());
                    if let Err(e) = std::fs::write(&path, png) {
                        d.set_status_text(format!("{}: {e}", path.display()).into());
                    }
                }
                Err(e) => d.set_status_text(e.to_string().into()),
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_exit(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    Ok(dlg)
}

fn compare(st: &State, a: &str, b: &str, unified: bool) {
    let mut inv = st
        .launch("showcompare")
        .with("revision1", a)
        .with("revision2", b);
    if unified {
        inv = inv.with_switch("unified");
    }
    spawn_launcher(&inv);
}

fn run_git_then_reload(
    state: &Rc<RefCell<State>>,
    start_load: &Rc<dyn Fn()>,
    title: &str,
    cmds: Vec<Vec<String>>,
) {
    let workdir = state.borrow().workdir.clone();
    let job = ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: crate::window_title(&workdir, title),
        git: koopagit_core::git_cli::Git::new(&workdir),
        commands: cmds,
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::IfNoErrors,
    };
    let start_load = start_load.clone();
    match crate::progress::start(job, move |_| start_load()) {
        Ok(p) => keep_alive(p),
        Err(e) => eprintln!("revision graph: {e}"),
    }
}

/// Asks before deleting refs (`CAppUtils::DeleteRef`), without a nested loop.
fn confirm_delete(state: &Rc<RefCell<State>>, start_load: &Rc<dyn Fn()>, refs: Vec<RefLabel>) {
    let Ok(mb) = MessageBox::new() else { return };
    crate::window::apply_theme(&mb);
    let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
    mb.set_dialog_title("KoopaGit".into());
    mb.set_text(format!("Do you really want to delete {}?", names.join(", ")).into());
    let buttons: Vec<SharedString> = vec!["Delete".into(), "Cancel".into()];
    mb.set_buttons(ModelRc::new(VecModel::from(buttons)));
    let weak = mb.as_weak();
    let state = state.clone();
    let start_load = start_load.clone();
    mb.on_clicked(move |i| {
        if let Some(m) = weak.upgrade() {
            let _ = m.hide();
        }
        if i == 0 {
            let cmds = refs.iter().map(delete_args).collect();
            run_git_then_reload(&state, &start_load, "Delete", cmds);
        }
    });
    if mb.show().is_ok() {
        keep_alive(mb);
    }
}

fn handle(state: &Rc<RefCell<State>>, start_load: &Rc<dyn Fn()>, d: &RevisionGraphDialog, id: i32) {
    let (sel, labels) = {
        let st = state.borrow();
        let Some(&first) = st.selected.first() else {
            return;
        };
        (st.selected.clone(), st.nodes[first].labels.clone())
    };
    let first = sel[0];
    let st = state.borrow();
    match id {
        SWITCH_BASE..DELETE_BASE => {
            if let Some(b) = switch_names(&labels).get((id - SWITCH_BASE) as usize) {
                let b = b.clone();
                drop(st);
                switch_to(state, start_load, &b);
            }
            return;
        }
        DELETE_BASE..DELETE_ALL => {
            if let Some(r) = deletable(&labels).get((id - DELETE_BASE) as usize).cloned() {
                drop(st);
                confirm_delete(state, start_load, vec![r]);
            }
            return;
        }
        DELETE_ALL => {
            drop(st);
            confirm_delete(state, start_load, deletable(&labels));
            return;
        }
        _ => {}
    }
    use crate::menus::ActionId;
    let Some(action) = RgAction::from_id(id) else {
        return;
    };
    match action {
        RgAction::ShowLog => {
            let inv = match sel.as_slice() {
                [a, b] => st
                    .launch("log")
                    .with("startrev", st.rev(*a))
                    .with("endrev", st.rev(*b)),
                _ => st
                    .launch("log")
                    .with("endrev", st.rev(first))
                    .with("rev", st.rev(first)),
            };
            spawn_launcher(&inv);
        }
        RgAction::BrowseRepo => {
            let rev = labels
                .first()
                .map(|l| l.name.clone())
                .unwrap_or_else(|| st.rev(first));
            spawn_launcher(&st.launch("repobrowser").with("rev", rev));
        }
        RgAction::Switch => {
            if let Some(b) = switch_names(&labels).first().cloned() {
                drop(st);
                switch_to(state, start_load, &b);
            }
        }
        RgAction::SwitchToRev => {
            if let Some(r) = switch_rev(&labels) {
                spawn_launcher(&st.launch("switch").with("rev", r));
            }
        }
        RgAction::CopyRefs => {
            let text = if labels.is_empty() {
                st.rev(first)
            } else {
                labels
                    .iter()
                    .map(|l| l.name.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n")
            };
            if !crate::clipboard::copy(&text) {
                d.set_status_text(text.into());
            }
        }
        RgAction::Delete => {
            let refs = deletable(&labels);
            drop(st);
            confirm_delete(state, start_load, refs);
        }
        RgAction::CompareHeads | RgAction::UnidiffHeads => compare(
            &st,
            &st.rev(first),
            "HEAD",
            action == RgAction::UnidiffHeads,
        ),
        RgAction::CompareWorkingTree => compare(&st, &st.rev(first), WORKING_TREE, false),
        RgAction::CompareRevs | RgAction::UnidiffRevs => {
            if let [a, b] = sel.as_slice() {
                compare(
                    &st,
                    &st.rev(*a),
                    &st.rev(*b),
                    action == RgAction::UnidiffRevs,
                );
            }
        }
    }
}

fn switch_to(state: &Rc<RefCell<State>>, start_load: &Rc<dyn Fn()>, branch: &str) {
    run_git_then_reload(
        state,
        start_load,
        "Switch/Checkout",
        vec![vec![
            "checkout".to_owned(),
            "--end-of-options".to_owned(),
            branch.to_owned(),
            "--".to_owned(),
        ]],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::Entry;

    fn titles(e: &[Entry]) -> Vec<String> {
        e.iter()
            .map(|e| match e {
                Entry::Item(l) => l.title.replace('&', ""),
                Entry::Sub {
                    title, children, ..
                } => format!(
                    "[{}: {}]",
                    title.replace('&', ""),
                    children
                        .iter()
                        .map(|c| c.title.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                Entry::Separator => "---".into(),
            })
            .collect()
    }

    fn node(id: &str, labels: &[(RefKind, &str)]) -> RgNode {
        RgNode {
            id: id.into(),
            parents: vec![],
            subject: String::new(),
            labels: labels
                .iter()
                .map(|(k, n)| RefLabel {
                    kind: *k,
                    name: (*n).into(),
                })
                .collect(),
        }
    }

    #[test]
    fn menu_follows_upstream_order_and_conditions() {
        let nodes = vec![
            node("a", &[(RefKind::LocalBranch, "dev")]),
            node(
                "b",
                &[
                    (RefKind::LocalBranch, "x"),
                    (RefKind::LocalBranch, "y"),
                    (RefKind::Tag, "v1"),
                ],
            ),
            node("c", &[(RefKind::RemoteBranch, "origin/z")]),
            node("d", &[]),
        ];
        assert_eq!(
            titles(&node_menu(&nodes, &[0])),
            [
                "Show log",
                "Browse repository",
                "Switch/Checkout to \"dev\"",
                "Copy ref names",
                "Delete dev",
                "Compare HEAD revisions",
                "Unified diff of HEAD revisions",
                "Compare with working tree"
            ]
        );
        let b = titles(&node_menu(&nodes, &[1]));
        assert!(b.contains(&"[Switch/Checkout to: x,y]".to_owned()));
        assert!(b.contains(&"[Delete branch/tag: x,y,v1,All]".to_owned()));
        assert!(
            titles(&node_menu(&nodes, &[2])).contains(&"Switch/Checkout to this...".to_owned())
        );
        assert_eq!(
            titles(&node_menu(&nodes, &[0, 3])),
            ["Show log", "Compare revisions", "Unified diff"]
        );
    }

    #[test]
    fn model_positions_and_edges() {
        let mut a = node("a", &[(RefKind::CurrentBranch, "main")]);
        a.parents = vec!["b".into()];
        let b = node("b", &[]);
        let GraphView {
            rows: g,
            edges,
            width: w,
            height: h,
        } = build_view(&[a, b]);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].kind, 1);
        assert!(!g[1].selected && !g[0].selected);
        assert_eq!((g[0].index, g[1].index), (0, 1));
        assert!(g[1].y > g[0].y);
        assert!(edges.starts_with("M 85 46 L 85 72"));
        assert!(w >= NODE_W && h > NODE_H);
    }

    /// A sink that wraps a real `VecModel` (the dialog's model type) and
    /// records every call made to it.
    #[derive(Default)]
    struct Recorder {
        calls: RefCell<Vec<String>>,
        rows: VecModel<GraphNode>,
    }

    impl RowSink for Recorder {
        fn set_row(&self, pos: usize, row: GraphNode) {
            self.calls.borrow_mut().push(format!("set {pos}"));
            RowSink::set_row(&self.rows, pos, row);
        }
        fn insert(&self, pos: usize, row: GraphNode) {
            self.calls.borrow_mut().push(format!("insert {pos}"));
            RowSink::insert(&self.rows, pos, row);
        }
        fn remove(&self, pos: usize) {
            self.calls.borrow_mut().push(format!("remove {pos}"));
            RowSink::remove(&self.rows, pos);
        }
        fn replace_all(&self, rows: Vec<GraphNode>) {
            self.calls.borrow_mut().push("reset".into());
            RowSink::replace_all(&self.rows, rows);
        }
    }

    fn chain(n: usize) -> Vec<GraphNode> {
        (0..n)
            .map(|i| GraphNode {
                index: i as i32,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn selection_changes_only_the_affected_rows() {
        let mut rows = chain(10);
        let sink = Recorder::default();
        sink.replace_all(rows.clone());
        sink.calls.borrow_mut().clear();
        let shown = 0..10;

        apply_selection(&mut rows, &sink, &shown, &[], &[1]);
        sink.calls.borrow_mut().clear();
        // Node 1 to node 3.
        let new = next_selection(&[1], 3, false);
        apply_selection(&mut rows, &sink, &shown, &[1], &new);
        assert_eq!(*sink.calls.borrow(), ["set 1", "set 3"]);
        assert!(rows[3].selected && !rows[1].selected);
        assert!(
            sink.rows.row_data(3).unwrap().selected && !sink.rows.row_data(1).unwrap().selected
        );

        // Ctrl-click adds node 5; node 3 stays.
        sink.calls.borrow_mut().clear();
        let new2 = next_selection(&new, 5, true);
        assert_eq!(new2, [3, 5]);
        apply_selection(&mut rows, &sink, &shown, &new, &new2);
        assert_eq!(*sink.calls.borrow(), ["set 5"]);

        // A third node drops the oldest.
        assert_eq!(next_selection(&new2, 7, true), [5, 7]);
        // Clicking a selected node with Ctrl keeps both and collapses without it.
        assert_eq!(next_selection(&new2, 5, true), [5]);
    }

    #[test]
    fn selection_outside_the_shown_range_records_no_model_call() {
        let mut rows = chain(10);
        let sink = Recorder::default();
        sink.replace_all(rows[4..8].to_vec());
        sink.calls.borrow_mut().clear();
        apply_selection(&mut rows, &sink, &(4..8), &[], &[9]);
        assert!(rows[9].selected);
        assert!(sink.calls.borrow().is_empty());
        // Inside the range, the model position is relative to its first row.
        apply_selection(&mut rows, &sink, &(4..8), &[9], &[5]);
        assert_eq!(*sink.calls.borrow(), ["set 1"]);
        assert!(!rows[9].selected && sink.rows.row_data(1).unwrap().selected);
    }

    #[test]
    fn window_for_follows_the_viewport_with_a_margin() {
        let pitch = NODE_H + ROW_GAP;
        // From nothing: the needed rows (0..10) plus one viewport below.
        assert_eq!(window_for(0.0, 640.0, 1000, &(0..0)), Some(0..20));
        // Inside the current range: nothing changes.
        assert_eq!(window_for(300.0, 940.0, 1000, &(0..20)), None);
        // Scrolled past it: needed rows 13..24 plus 11 on each side.
        assert_eq!(window_for(1000.0, 1640.0, 1000, &(0..20)), Some(2..35));
        // Both ends clamp to the graph.
        assert_eq!(window_for(0.0, 640.0, 12, &(0..0)), Some(0..12));
        assert_eq!(
            window_for(pitch * 995.0, pitch * 1005.0, 1000, &(0..20)),
            Some(990..1000)
        );
        // A view above the graph (negative top) starts at row 0.
        assert_eq!(window_for(-20.0, 600.0, 1000, &(0..0)), Some(0..20));
        // An empty graph shows nothing, and stays as it is when it already does.
        assert_eq!(window_for(0.0, 640.0, 0, &(3..9)), Some(0..0));
        assert_eq!(window_for(0.0, 640.0, 0, &(0..0)), None);
    }

    #[test]
    fn range_change_edits_the_ends_in_place() {
        let rows = chain(200);
        let sink = Recorder::default();
        sink.replace_all(rows[10..30].to_vec());
        let indexes = |s: &Recorder| -> Vec<i32> { s.rows.iter().map(|r| r.index).collect() };

        // Down by four rows: four leave at the top, four enter at the bottom.
        sink.calls.borrow_mut().clear();
        change_window(&rows, &sink, &(10..30), &(14..34));
        assert_eq!(indexes(&sink), (14..34).collect::<Vec<_>>());
        assert_eq!(
            *sink.calls.borrow(),
            [
                "remove 0",
                "remove 0",
                "remove 0",
                "remove 0",
                "insert 16",
                "insert 17",
                "insert 18",
                "insert 19"
            ]
        );

        // Up by six rows: six leave at the bottom, six enter at the top.
        sink.calls.borrow_mut().clear();
        change_window(&rows, &sink, &(14..34), &(8..28));
        assert_eq!(indexes(&sink), (8..28).collect::<Vec<_>>());
        assert_eq!(sink.calls.borrow().len(), 12);
        assert!(!sink.calls.borrow().contains(&"reset".to_owned()));

        // A wider range keeps the old rows and adds both ends.
        sink.calls.borrow_mut().clear();
        change_window(&rows, &sink, &(8..28), &(5..40));
        assert_eq!(indexes(&sink), (5..40).collect::<Vec<_>>());
        assert_eq!(sink.calls.borrow().len(), 3 + 12);

        // A narrower range removes both ends only.
        sink.calls.borrow_mut().clear();
        change_window(&rows, &sink, &(5..40), &(10..20));
        assert_eq!(indexes(&sink), (10..20).collect::<Vec<_>>());
        assert_eq!(sink.calls.borrow().len(), 5 + 20);

        // No overlap: the contents are replaced.
        sink.calls.borrow_mut().clear();
        change_window(&rows, &sink, &(10..20), &(100..120));
        assert_eq!(indexes(&sink), (100..120).collect::<Vec<_>>());
        assert_eq!(*sink.calls.borrow(), ["reset"]);

        // From and to an empty range.
        change_window(&rows, &sink, &(100..120), &(0..0));
        assert!(sink.rows.row_count() == 0);
        change_window(&rows, &sink, &(0..0), &(0..3));
        assert_eq!(indexes(&sink), [0, 1, 2]);
    }
}
