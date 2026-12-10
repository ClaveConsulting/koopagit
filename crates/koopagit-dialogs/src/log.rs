//! `/command:log` — `CLogDlg` ("Log Messages").

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use koopagit_core::Repo;
use koopagit_core::bugtraq::BugTraq;
use koopagit_core::compare::{Picked, RevPair, Side, revision_pair};
use koopagit_core::diff;
use koopagit_core::diffload::{FileDiff, file_diff, line_stats};
use koopagit_core::extras::ChangedFile;
use koopagit_core::git_cli::Git;
use koopagit_core::history::{self, FilterFields, GraphRow, LogFilter, LogLimit, ShowFilter};
use koopagit_core::launcher::Invocation;
use koopagit_core::log::{Actions, LogEntry, LogOptions, LogOrder, RefKind, Signature};
use koopagit_core::settings::{keys, workdir_key};
use koopagit_core::state::RepoState;
use koopagit_core::status::{StatusEntry, StatusOptions};
use koopagit_core::trace::Trace;
use slint::{
    ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::diffpane::{DiffPaneModel, Highlight, HighlightJob};
use crate::filelist::Item;
use crate::filelist_actions::{
    FileListEnv, FileListHandler, FileListHost, FileListMenu, LateRefresh,
};
use crate::filelist_columns::{ColumnConfig, apply_order};
use crate::filelist_menu::PopMask;
use crate::format::DateFormat;
use crate::log_menu::{self, LogAction, LogMask, LogMenuInput, MenuCommit, MenuRef};
use crate::logactions::{self, LogActions, full_refs, is_wc};
use crate::logcolumns::{Availability, ColumnState, LogColumn, Upstreams, message_cell, ref_chips};
use crate::logtools::{self, JUMP_TYPES, RefMode};
use crate::menus::{Menu, MenuCache, to_model};
use crate::selection::{Mods, Selection};
use crate::worker::{Emit, LatestWorker};
use crate::{
    ColumnChoice, Context, DialogResult, DiffPane, FileListBridge, GraphPath, LogColumnView,
    LogDialog, LogRow, MenuBlock, RefChip, StatRow, StatisticsDialog, keep_alive, spawn_launcher,
};

/// Lane width: three quarters of the Classic row height, as upstream's `DrawGraph`.
const LANE: f32 = 16.0;
/// Classic row height; the modern theme's rows are taller (`Theme.row-height`).
#[cfg(test)]
const ROW: f32 = 22.0;
/// Cubic Bézier control-point factor for a quarter ellipse.
const KAPPA: f32 = 0.552_284_8;
/// Number of branch line colours (`Lanes::COLORS_NUM`).
const LANE_COLORS: usize = 8;
/// `Colors\BranchLine1..8` defaults (`COLORREF`).
const BRANCH_LINE_DEFAULTS: [u32; LANE_COLORS] =
    [0, 255, 65280, 16711680, 8421504, 32896, 8421376, 8388736];

/// Path commands for one graph row (lane width 16, `row_height` px), in
/// drawing order and grouped by lane colour. A line takes the colour of the
/// lane it occupies at the row edge. As in upstream's `paintGraphLane`, a
/// branch leaves or joins the node along a horizontal line that bends into its
/// lane with a quarter-ellipse arc; every other line runs straight down its
/// lane. Arcs to farther lanes are drawn first so each nearer arc keeps its
/// colour up to the node, and straight lanes last so they stay unbroken where
/// a horizontal crosses them.
pub fn graph_paths(row: &GraphRow, row_height: f32) -> Vec<(usize, String)> {
    let x = |lane: usize| lane as f32 * LANE + LANE / 2.0;
    let mid = row_height / 2.0;
    let mut lines = row.lines.clone();
    lines.sort_by_key(|l| (l.from == l.to, std::cmp::Reverse(l.from.abs_diff(l.to))));
    let mut paths: Vec<(usize, String)> = Vec::new();
    for l in &lines {
        let (edge, inner, ye) = if l.upper {
            (l.from, l.to, 0.0)
        } else {
            (l.to, l.from, row_height)
        };
        let (xe, xi) = (x(edge), x(inner));
        let cmd = if edge == inner {
            format!("M {xi} {mid} L {xe} {ye} ")
        } else {
            let dir = if xe > xi { 1.0 } else { -1.0 };
            let xa = xe - dir * LANE / 2.0;
            format!(
                "M {xi} {mid} L {xa} {mid} C {} {mid} {xe} {} {xe} {ye} ",
                xa + dir * KAPPA * LANE / 2.0,
                ye + (mid - ye) * KAPPA,
            )
        };
        let color = edge % LANE_COLORS;
        match paths.last_mut() {
            Some((c, p)) if *c == color => p.push_str(&cmd),
            _ => paths.push((color, cmd)),
        }
    }
    paths
}

/// `COLORREF` (`0x00BBGGRR`) to RGB.
fn colorref_rgb(c: u32) -> [u8; 3] {
    [c as u8, (c >> 8) as u8, (c >> 16) as u8]
}

/// Dark-mode variant of a fixed colour: HSL lightness inverted, hue and
/// saturation kept (`CTheme::GetThemeColor(clr, true)`). Shifting every
/// channel by `255 - max - min` does exactly that.
fn invert_lightness(rgb: [u8; 3]) -> [u8; 3] {
    let max = i32::from(*rgb.iter().max().unwrap_or(&0));
    let min = i32::from(*rgb.iter().min().unwrap_or(&0));
    rgb.map(|v| (i32::from(v) + 255 - max - min).clamp(0, 255) as u8)
}

/// Applies the Colors 3 page (branch line colours, line width, node size).
fn apply_graph_settings(dlg: &LogDialog, settings: &koopagit_core::settings::Settings) {
    let rgb: Vec<[u8; 3]> = BRANCH_LINE_DEFAULTS
        .iter()
        .enumerate()
        .map(|(i, &d)| colorref_rgb(settings.dword(&format!(r"Colors\BranchLine{}", i + 1), d)))
        .collect();
    let model = |f: &dyn Fn([u8; 3]) -> [u8; 3]| {
        ModelRc::new(VecModel::from(
            rgb.iter()
                .map(|&c| {
                    let [r, g, b] = f(c);
                    slint::Color::from_rgb_u8(r, g, b)
                })
                .collect::<Vec<_>>(),
        ))
    };
    dlg.set_lane_colors(model(&|c| c));
    dlg.set_lane_colors_dark(model(&invert_lightness));
    dlg.set_lane_colors_default(
        BRANCH_LINE_DEFAULTS
            .iter()
            .map(|&d| colorref_rgb(d))
            .eq(rgb.iter().copied()),
    );
    let width = settings.dword(r"TortoiseProc\Graph\LogLineWidth", 2).max(1);
    let node = settings.dword(r"TortoiseProc\Graph\LogNodeSize", 10).max(1);
    dlg.set_graph_line_width(width as f32);
    // Upstream: r = laneWidth * LogNodeSize / 30, node diameter 2r.
    dlg.set_graph_node_size((2 * (LANE as u32 * node / 30)).max(2) as f32);
}

/// Graph column width for the widest row, between the header text and a cap.
fn graph_width(rows: &[GraphRow]) -> f32 {
    let lanes = rows.iter().map(|r| r.width).max().unwrap_or(0);
    (lanes as f32 * LANE).clamp(48.0, 320.0)
}

fn chip_kind(k: RefKind) -> i32 {
    match k {
        RefKind::CurrentBranch => 0,
        RefKind::LocalBranch => 1,
        RefKind::RemoteBranch => 2,
        RefKind::Tag => 3,
        RefKind::Stash => 4,
        RefKind::Other => 5,
    }
}

/// View ▸ Labels toggles.
#[derive(Debug, Clone, Copy)]
pub struct LabelFilter {
    pub tags: bool,
    pub local: bool,
    pub remote: bool,
    pub other: bool,
}

impl LabelFilter {
    pub const ALL: LabelFilter = LabelFilter {
        tags: true,
        local: true,
        remote: true,
        other: true,
    };

    pub fn shows(self, k: RefKind) -> bool {
        match k {
            RefKind::Tag => self.tags,
            RefKind::CurrentBranch | RefKind::LocalBranch => self.local,
            RefKind::RemoteBranch => self.remote,
            RefKind::Stash | RefKind::Other => self.other,
        }
    }
}

/// How the message pane shows a commit.
#[derive(Debug, Clone, Default)]
pub struct DetailsOptions {
    /// `AsteriskLogPrefix`: `* ` before the subject and before "Notes:".
    pub asterisk: bool,
    pub date: DateFormat,
}

/// The text of the message pane: `describe` is `git describe`'s answer
/// (`ShowDescribe`), `rev_no` the branch revision number
/// (`ShowBranchRevisionNumber`).
pub fn details_text(
    e: &LogEntry,
    o: &DetailsOptions,
    notes: Option<&str>,
    describe: Option<&str>,
    rev_no: Option<u32>,
) -> String {
    if is_wc(e) {
        return "Working tree changes\n".to_owned();
    }
    let date = o.date.format_local(e.author.time);
    let mut s = format!("SHA-1: {}", e.id);
    if let Some(n) = rev_no {
        s.push_str(&format!(", Branch RevNo: {n}"));
    }
    s.push('\n');
    if let Some(d) = describe.map(str::trim).filter(|d| !d.is_empty()) {
        s.push_str(&format!("Describe: {d}\n"));
    }
    s.push_str(&format!(
        "Author: {} <{}>\nDate: {date}\n",
        e.author.name, e.author.email
    ));
    if e.committer.name != e.author.name || e.committer.email != e.author.email {
        s.push_str(&format!(
            "Committer: {} <{}>\n",
            e.committer.name, e.committer.email
        ));
    }
    if !e.parents.is_empty() {
        let short: Vec<&str> = e.parents.iter().map(|p| &p[..p.len().min(8)]).collect();
        s.push_str(&format!("Parent: {}\n", short.join(", ")));
    }
    let star = if o.asterisk { "* " } else { "" };
    s.push('\n');
    s.push_str(star);
    s.push_str(e.message.trim_end());
    s.push('\n');
    if let Some(n) = notes.filter(|n| !n.trim().is_empty()) {
        s.push_str(&format!("\n{star}Notes:\n"));
        s.push_str(n.trim_end());
        s.push('\n');
    }
    s
}

/// One of the Log's paths, for "Hide/Gray Unrelated Changed Paths".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathFilter {
    /// Repository-relative, with `/` separators.
    pub path: String,
    pub is_dir: bool,
}

/// Whether `path` (or `old_path`, for a rename or copy) lies in the Log's
/// paths: it is one of them, or under one that is a folder.
pub fn is_related(path: &str, old_path: Option<&str>, filter: &[PathFilter]) -> bool {
    let inside = |p: &str| {
        filter.iter().any(|f| {
            let base = f.path.trim_end_matches('/');
            p == base
                || (f.is_dir
                    && (base.is_empty()
                        || p.strip_prefix(base)
                            .is_some_and(|rest| rest.starts_with('/'))))
        })
    };
    inside(path) || old_path.is_some_and(inside)
}

/// "Hide/Gray Unrelated Changed Paths" for one file list request.
#[derive(Debug, Clone, Default)]
struct Unrelated {
    /// 0 off, 1 hide, 2 gray.
    mode: u8,
    /// The Log's paths; empty when the setting does not apply.
    filter: Arc<Vec<PathFilter>>,
}

impl Unrelated {
    /// Whether a file is unrelated; unversioned files never are.
    fn unrelated(&self, path: &str, old_path: Option<&str>, unversioned: bool) -> bool {
        self.mode != 0
            && !self.filter.is_empty()
            && !unversioned
            && !is_related(path, old_path, &self.filter)
    }
}

/// Shows the Gravatar of a single selected entry, or blanks the box.
type ShowGravatar = dyn Fn(&LogDialog, Option<&LogEntry>);

/// View > Hide (1) or Gray (2) Unrelated Changed Paths, or neither (0).
fn hide_paths(d: &LogDialog) -> u8 {
    if d.get_hide_unrelated() {
        1
    } else if d.get_gray_unrelated() {
        2
    } else {
        0
    }
}

/// The message pane's text, and the same text without the asterisk prefix
/// for "Copy all information to clipboard".
struct Details {
    opts: DetailsOptions,
    plain: RefCell<String>,
}

impl Details {
    fn show(
        &self,
        d: &LogDialog,
        e: &LogEntry,
        notes: Option<&str>,
        describe: Option<&str>,
        rev_no: Option<u32>,
    ) {
        d.set_details(details_text(e, &self.opts, notes, describe, rev_no).into());
        let plain = DetailsOptions {
            asterisk: false,
            ..self.opts.clone()
        };
        *self.plain.borrow_mut() = details_text(e, &plain, notes, describe, rev_no);
    }

    fn clear(&self, d: &LogDialog) {
        d.set_details("".into());
        self.plain.borrow_mut().clear();
    }
}

/// `git describe`'s options (Dialogs 1, "Describe").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DescribeOptions {
    /// `DescribeStrategy`: 0 annotated tags only, 1 `--tags`, 2 `--all`.
    pub strategy: u32,
    /// `DescribeOnlyFollowFirstParent`.
    pub first_parent: bool,
    /// `DescribeAbbreviatedSize`.
    pub abbrev: u32,
    /// `DescribeAlwaysLong`.
    pub long: bool,
}

impl DescribeOptions {
    pub fn from_settings(s: &koopagit_core::settings::Settings) -> DescribeOptions {
        DescribeOptions {
            strategy: s.dword("DescribeStrategy", 0),
            first_parent: s.bool("DescribeOnlyFollowFirstParent", false),
            abbrev: s.dword("DescribeAbbreviatedSize", 7),
            long: s.bool("DescribeAlwaysLong", false),
        }
    }
}

/// `git describe`'s options, before `--end-of-options <id>`.
pub fn describe_args(o: &DescribeOptions) -> Vec<String> {
    let mut a = Vec::new();
    match o.strategy {
        1 => a.push("--tags".to_owned()),
        2 => a.push("--all".to_owned()),
        _ => {}
    }
    if o.first_parent {
        a.push("--first-parent".to_owned());
    }
    a.push(format!("--abbrev={}", o.abbrev));
    if o.long {
        a.push("--long".to_owned());
    }
    a
}

/// `git describe <options> --end-of-options <id>`; `None` when it fails
/// (no tag is reachable, for example).
fn describe(repo: &Repo, o: &DescribeOptions, id: &str) -> Option<String> {
    let mut args = vec!["describe".to_owned()];
    args.extend(describe_args(o));
    args.extend(["--end-of-options".to_owned(), id.to_owned()]);
    let out = repo.git().run(args).ok()?;
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_owned())
}

/// The number of first-parent commits up to `id`, `None` when git fails.
fn branch_rev_no(repo: &Repo, id: &str) -> Option<u32> {
    repo.git()
        .run([
            "rev-list",
            "--count",
            "--first-parent",
            "--end-of-options",
            id,
            "--",
        ])
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The log font (`LogFontName`, `LogFontSize` in points): always in the
/// message pane, and in the revision list and the changed-files list when
/// `LogFontForLogCtrl` and `LogFontForFileListCtrl` ask for it.
fn apply_log_font(dlg: &LogDialog, settings: &koopagit_core::settings::Settings) {
    let (family, points) =
        crate::diffpane::font_setting(settings, "LogFontName", "LogFontSize", "Cascadia Code", 9.0);
    let px = points * 4.0 / 3.0;
    dlg.set_message_font_family(family.clone().into());
    dlg.set_message_font_size(px);
    if settings.bool("LogFontForLogCtrl", false) {
        dlg.set_list_font_family(family.clone().into());
        dlg.set_list_font_size(px);
    }
    if settings.bool("LogFontForFileListCtrl", false) {
        dlg.set_files_font_family(family.into());
        dlg.set_files_font_size(px);
    }
}

/// The working-tree pseudo-row (`m_CommitHash` empty, parent HEAD).
fn wc_entry(head: &str, name: &str, email: &str) -> LogEntry {
    let sig = Signature {
        name: name.to_owned(),
        email: email.to_owned(),
        time: crate::format::now(),
        offset: 0,
    };
    LogEntry {
        id: String::new(),
        parents: vec![head.to_owned()],
        author: sig.clone(),
        committer: sig,
        subject: "Working tree changes".to_owned(),
        message: "Working tree changes".to_owned(),
        refs: Vec::new(),
    }
}

/// One commit's changed paths and notes, fetched for the Paths/Notes filters.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Extra {
    /// The changed paths, one per line.
    paths: Box<str>,
    notes: Box<str>,
}

/// How long typing in the filter box waits before filtering (`LOGFILTER_TIMER`).
const FILTER_DELAY_MS: u64 = 1000;

/// The most commit ids "Selection History" keeps; the oldest goes first.
const SELECTION_HISTORY_MAX: usize = 1000;

/// Commits per paths/notes `git` run: the most output held at once.
const EXTRA_CHUNK: usize = 1000;

/// One Statistics run: the list as it was when Statistics was clicked.
struct StatsWork {
    entries: Arc<Vec<LogEntry>>,
    visible: Vec<usize>,
    workdir: PathBuf,
}

#[derive(Debug, PartialEq)]
enum StatsMsg {
    /// `done` of `total` commits have their changed paths read.
    Progress {
        done: usize,
        total: usize,
    },
    Done(logtools::Statistics),
}

/// Collects the changed paths of the visible commits, `chunk` per `git`
/// run, then computes the statistics. Stops without a word when stale.
fn stats_work(
    req: StatsWork,
    is_stale: &dyn Fn() -> bool,
    send: &mut dyn FnMut(StatsMsg),
    chunk: usize,
) {
    let rows: Vec<&LogEntry> = req
        .visible
        .iter()
        .filter_map(|&i| req.entries.get(i))
        .filter(|e| !is_wc(e))
        .collect();
    let total = rows.len();
    let mut files: HashSet<Box<str>> = HashSet::new();
    let mut done = 0;
    for part in rows.chunks(chunk.max(1)) {
        if is_stale() {
            return;
        }
        let ids: Vec<&str> = part.iter().map(|e| e.id.as_str()).collect();
        let extra = load_extra_chunk(&req.workdir, &ids);
        for line in extra.values().flat_map(|x| x.paths.lines()) {
            if !files.contains(line) {
                files.insert(line.into());
            }
        }
        drop(extra);
        done += part.len();
        send(StatsMsg::Progress { done, total });
    }
    if is_stale() {
        return;
    }
    send(StatsMsg::Done(logtools::statistics(&rows, files.len())));
}

/// Loads changed paths and notes for `ids` with one `git log --no-walk --stdin`;
/// a failed run gives an empty map.
fn load_extra_chunk(workdir: &Path, ids: &[&str]) -> HashMap<String, Extra> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return out;
    }
    let Ok(mut cmd) = Git::new(workdir).command([
        "log",
        "--no-walk=unsorted",
        "--stdin",
        "--name-only",
        "--format=%x1e%H%x1f%N%x1d",
    ]) else {
        return out;
    };
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return out;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(ids.join("\n").as_bytes());
    }
    let Ok(output) = child.wait_with_output() else {
        return out;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for rec in text.split('\x1e').filter(|r| !r.trim().is_empty()) {
        let Some((id, rest)) = rec.split_once('\x1f') else {
            continue;
        };
        let (notes, names) = rest.split_once('\x1d').unwrap_or((rest, ""));
        let paths = names
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        out.insert(
            id.trim().to_owned(),
            Extra {
                paths: paths.into(),
                notes: notes.trim().into(),
            },
        );
    }
    out
}

/// One entry's paths and notes in the filter worker's cache.
enum Slot {
    NotLoaded,
    /// The chunk's output did not name the commit: no paths, no notes.
    Missing,
    Loaded(Extra),
}

/// The filter worker's paths, notes and tag text, for one loaded history.
struct ExtraCache {
    load: u64,
    /// One slot per entry of that load, by entry index.
    slots: Vec<Slot>,
    /// The Tag Info text by commit id, read once when first needed.
    tags: Option<HashMap<String, String>>,
}

impl ExtraCache {
    /// The cache for a request of `load` over `len` entries; a different
    /// load starts empty, so an edited note is read again after a reload.
    fn for_load(cache: &mut Option<ExtraCache>, load: u64, len: usize) -> &mut ExtraCache {
        if cache.as_ref().is_some_and(|c| c.load != load) {
            *cache = None;
        }
        cache.get_or_insert_with(|| ExtraCache {
            load,
            slots: (0..len).map(|_| Slot::NotLoaded).collect(),
            tags: None,
        })
    }

    /// No filter runs: keep the cache only for the same load with Paths,
    /// Notes or Tag Info ticked.
    fn idle(cache: &mut Option<ExtraCache>, load: u64, keep_extra: bool) {
        if !keep_extra || cache.as_ref().is_some_and(|c| c.load != load) {
            *cache = None;
        }
    }

    /// Loads the slots not loaded yet, `chunk` commits per `load_chunk` call;
    /// `false` when the request turned stale first.
    fn fill(
        &mut self,
        entries: &[LogEntry],
        chunk: usize,
        load_chunk: &mut dyn FnMut(&[&str]) -> HashMap<String, Extra>,
        stale: &dyn Fn() -> bool,
    ) -> bool {
        let todo: Vec<usize> = self
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, slot)| {
                matches!(slot, Slot::NotLoaded) && entries.get(i).is_some_and(|e| !is_wc(e))
            })
            .map(|(i, _)| i)
            .collect();
        for part in todo.chunks(chunk.max(1)) {
            if stale() {
                return false;
            }
            let ids: Vec<&str> = part.iter().map(|&i| entries[i].id.as_str()).collect();
            let mut got = load_chunk(&ids);
            for &i in part {
                self.slots[i] = match got.remove(&entries[i].id) {
                    Some(x) => Slot::Loaded(x),
                    None => Slot::Missing,
                };
            }
        }
        true
    }

    /// Entry `i`'s paths and notes, `None` when they are not known.
    fn get(&self, i: usize) -> (Option<&str>, Option<&str>) {
        match self.slots.get(i) {
            Some(Slot::Loaded(x)) => (Some(&x.paths), Some(&x.notes)),
            _ => (None, None),
        }
    }

    /// The Tag Info text of commit `id`, `None` when it has none or the
    /// text is not loaded.
    fn tag(&self, id: &str) -> Option<&str> {
        self.tags.as_ref()?.get(id).map(String::as_str)
    }
}

/// The Tag Info text of every annotated tag in `workdir`; a failed run
/// gives an empty map.
fn load_tag_infos(workdir: &Path) -> HashMap<String, String> {
    Repo::discover_including_bare(workdir)
        .and_then(|r| r.tag_infos())
        .unwrap_or_default()
}

/// Entries between two stale checks of a filter run.
const STALE_CHECK: usize = 1024;

/// Reads paths and notes for some commits, and the Tag Info text of every
/// commit, for [`run_filter`].
struct ExtraLoaders<'a> {
    chunk: &'a mut dyn FnMut(&[&str]) -> HashMap<String, Extra>,
    tags: &'a mut dyn FnMut() -> HashMap<String, String>,
}

/// The visible entries of load `load` for `matcher`, loading paths and notes,
/// or the tag text, into `cache` first when the matcher needs them; `None`
/// when the request turned stale. The working-tree row is always visible.
fn run_filter(
    cache: &mut Option<ExtraCache>,
    load: u64,
    entries: &[LogEntry],
    matcher: &history::LogMatcher,
    chunk: usize,
    loaders: ExtraLoaders,
    stale: &dyn Fn() -> bool,
) -> Option<Vec<usize>> {
    if matcher.needs_extra() || matcher.needs_tag_info() {
        let c = ExtraCache::for_load(cache, load, entries.len());
        if matcher.needs_extra() && !c.fill(entries, chunk, loaders.chunk, stale) {
            return None;
        }
        if matcher.needs_tag_info() && c.tags.is_none() {
            if stale() {
                return None;
            }
            c.tags = Some((loaders.tags)());
        }
    } else {
        *cache = None;
    }
    let mut visible = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if i % STALE_CHECK == 0 && stale() {
            return None;
        }
        let (paths, notes) = cache.as_ref().map_or((None, None), |c| c.get(i));
        let tag = cache.as_ref().and_then(|c| c.tag(&e.id));
        if is_wc(e) || matcher.matches(e, paths, notes, tag) {
            visible.push(i);
        }
    }
    Some(visible)
}

/// A request to the filter worker.
enum FilterWork {
    /// No filtering: makes a running filter stale and lets the worker drop
    /// its cache. `keep_extra`: Paths, Notes or Tag Info is ticked.
    Idle { load: u64, keep_extra: bool },
    Filter {
        load: u64,
        entries: Arc<Vec<LogEntry>>,
        matcher: history::LogMatcher,
        workdir: PathBuf,
    },
}

/// The visible entries of history load `load`.
struct FilterMsg {
    load: u64,
    visible: Vec<usize>,
}

/// Serves one filter request on the filter worker.
fn filter_work(cache: &mut Option<ExtraCache>, req: FilterWork, emit: &Emit<FilterMsg>) {
    match req {
        FilterWork::Idle { load, keep_extra } => ExtraCache::idle(cache, load, keep_extra),
        FilterWork::Filter {
            load,
            entries,
            matcher,
            workdir,
        } => {
            let visible = run_filter(
                cache,
                load,
                &entries,
                &matcher,
                EXTRA_CHUNK,
                ExtraLoaders {
                    chunk: &mut |ids| load_extra_chunk(&workdir, ids),
                    tags: &mut || load_tag_infos(&workdir),
                },
                &|| emit.is_stale(),
            );
            if let Some(visible) = visible {
                emit.send(FilterMsg { load, visible });
            }
        }
    }
}

/// Installs a filter result: load number, visible entries, whether a filter
/// text is set, and the invalid regular expression's message.
type Install = dyn Fn(u64, Vec<usize>, bool, Option<String>);

/// Ticks and saves the filter fields, then filters.
type SaveFields = dyn Fn(&LogDialog, FilterFields);

/// A loaded history waiting for its filter result.
struct PendingLoad {
    load: u64,
    entries: Arc<Vec<LogEntry>>,
    graph: Vec<GraphRow>,
    head: Option<String>,
    repo_state: RepoState,
}

/// What follows installing the newest filter result.
#[derive(Clone, Copy)]
enum After {
    /// Select row 0 when there is one.
    SelectFirst,
    /// Select the highlighted or HEAD row, as a history load does.
    RestoreRow,
}

/// The Log's file list: the single-version menu, or for several commits
/// the two-revision Changed Files menu; selection and keys stay with the
/// single-version controller so the diff column follows one selection.
struct LogFilesRoute {
    files: Rc<FileListMenu>,
    changes: Rc<crate::filediff::ChangedFilesMenu>,
    multi: Rc<std::cell::Cell<bool>>,
}

impl LogFilesRoute {
    fn route(self: Rc<Self>) -> crate::filelist_actions::Route {
        let me = Rc::downgrade(&self);
        // The bridge holds the only strong reference.
        let keep = self;
        Rc::new(move |id| {
            let _ = &keep;
            (id == 1)
                .then(|| me.upgrade())
                .flatten()
                .map(|r| r as Rc<dyn FileListHandler>)
        })
    }
}

impl FileListHandler for LogFilesRoute {
    fn header_clicked(&self, column: i32) {
        self.files.header_clicked(column);
    }
    fn column_resized(&self, column: i32, width: i32) {
        self.files.column_resized(column, width);
    }
    fn column_toggled(&self, column: i32) {
        self.files.column_toggled(column);
    }
    fn columns_reset(&self) {
        self.files.columns_reset();
    }
    fn pressed(&self, row: usize, toggle: bool, range: bool) {
        self.files.pressed(row, toggle, range);
    }
    fn right_pressed(&self, row: usize, shift: bool) {
        self.files.right_pressed(row, shift);
    }
    fn menu(&self, row: i32) -> ModelRc<MenuBlock> {
        if self.multi.get() {
            // Right-clicking an unselected row selects only it first.
            if let Ok(r) = usize::try_from(row)
                && !self.files.selection().contains(r)
            {
                self.files.right_pressed(r, false);
            }
            self.changes.set_selection(self.files.selection());
            FileListHandler::menu(&*self.changes, row)
        } else {
            FileListHandler::menu(&*self.files, row)
        }
    }
    fn chosen(&self, id: i32) {
        if self.multi.get() {
            self.changes.set_selection(self.files.selection());
            self.changes.chosen(id);
        } else {
            self.files.chosen(id);
        }
    }
    fn key(&self, code: i32, shift: bool) -> i32 {
        self.files.key(code, shift)
    }
    fn activate(&self, shift: bool) -> bool {
        self.files.activate(shift)
    }
    fn space(&self) {
        self.files.space();
    }
    fn copy(&self, with_status: bool) {
        self.files.copy(with_status);
    }
    fn delete(&self, permanent: bool) {
        self.files.delete(permanent);
    }
}

/// The selected rows [`revision_pair`] reads, in list order: the
/// working-tree row (always the first row), the first two selected commits
/// and the last one. At most four, whatever the selection's size.
fn compact_picked<'a>(
    sel: &Selection,
    entry: impl Fn(usize) -> Option<&'a LogEntry>,
) -> Vec<Picked> {
    let mut rows: Vec<usize> = Vec::with_capacity(4);
    let mut commits = 0;
    for r in sel.rows() {
        if commits == 2 {
            break;
        }
        let Some(e) = entry(r) else { continue };
        if !is_wc(e) {
            commits += 1;
        }
        rows.push(r);
    }
    if let Some(last) = sel
        .rows()
        .rev()
        .find(|&r| entry(r).is_some_and(|e| !is_wc(e)))
        && !rows.contains(&last)
    {
        rows.push(last);
    }
    rows.into_iter()
        .filter_map(entry)
        .map(|e| Picked {
            id: e.id.clone(),
            parent: e.parents.first().cloned(),
            wc: is_wc(e),
        })
        .collect()
}

/// `ParserFromLog`'s `LOGACTIONS_MERGED`: a file of a merge commit that
/// differs from every parent is Merged. Added and Deleted keep their text,
/// as §3.2 puts them before Merged.
fn mark_merged(list: &mut [ChangedFile], merged: &HashSet<String>) {
    use koopagit_core::status::Action;
    for f in list {
        if matches!(
            f.action,
            Action::Modified | Action::Renamed | Action::Copied
        ) && merged.contains(&f.path)
        {
            f.action = Action::Merged;
        }
    }
}

/// The selected commits whose files and diff to show.
struct LogReq {
    picked: Vec<Picked>,
    /// The one selected commit when it is a merge (two or more parents).
    merge: Option<String>,
    toggled: bool,
    contiguous: bool,
    head: Option<String>,
    /// The file to keep showing when the new list still has it.
    keep_file: Option<String>,
    opts: diff::DiffOptions,
    /// `ShowDescribe`'s options, when it is on.
    describe: Option<DescribeOptions>,
    /// `ShowBranchRevisionNumber` is on and the row's node is in lane 0.
    rev_count: bool,
    /// View > Hide/Gray Unrelated Changed Paths.
    unrelated: Unrelated,
    /// View > Show Unversioned Files.
    unversioned: bool,
    trace: Trace,
}

/// One file of the current list.
struct FileReqData {
    pair: RevPair,
    old_path: String,
    path: String,
    opts: diff::DiffOptions,
    trace: Trace,
}

enum LogWork {
    Selection(LogReq),
    File(FileReqData),
}

/// The file list of a selection.
enum LogFiles {
    /// The working-tree row alone: today's status list (staged/unstaged).
    Status(Vec<StatusEntry>, HashMap<String, (u32, u32)>),
    Changes(Vec<ChangedFile>),
}

enum LogMsg {
    Files {
        pair: Option<RevPair>,
        files: LogFiles,
        /// The merge-combined paths of a single merge commit.
        merge_paths: HashSet<String>,
        notes: Option<String>,
        /// `git describe`'s answer, when asked and it succeeded.
        describe: Option<String>,
        /// The branch revision number: `None` when not asked, `Some(None)`
        /// when git failed.
        rev_no: Option<Option<u32>>,
        /// Per listed file: shown grayed (an unrelated changed path).
        grayed: Vec<bool>,
        keep: Option<usize>,
        trace: Trace,
    },
    /// The diff of the file at `path`. Matched to its row by path, as the
    /// header sort may have moved it since the request.
    Diff {
        diff: Arc<FileDiff>,
        pair: RevPair,
        path: String,
        titles: (String, String),
        trace: Trace,
    },
    /// Syntax colouring of the diff of the file at `path`, after the diff shows.
    Highlight {
        path: String,
        highlight: Highlight,
        trace: Trace,
    },
    /// Line counts of the listed files of `pair`, by path, filled in after
    /// the diff shows.
    Stats {
        pair: RevPair,
        stats: Vec<(String, Option<(u32, u32)>)>,
    },
}

/// Line counts still to compute for the current list.
struct StatsJob {
    pair: RevPair,
    files: Vec<(String, String)>,
    done: Vec<Option<(u32, u32)>>,
    next: usize,
}

struct LogWorker {
    repo: Option<Repo>,
    stats: Option<StatsJob>,
}

impl LogWorker {
    fn work(&mut self, req: LogWork, emit: &Emit<LogMsg>) {
        let Some(repo) = &self.repo else { return };
        match req {
            LogWork::Selection(r) => {
                self.stats = None;
                let Some(pair) =
                    revision_pair(&r.picked, r.toggled, r.contiguous, r.head.as_deref())
                else {
                    emit.send(LogMsg::Files {
                        pair: None,
                        files: LogFiles::Changes(Vec::new()),
                        merge_paths: HashSet::new(),
                        notes: None,
                        describe: None,
                        rev_no: None,
                        grayed: Vec::new(),
                        keep: None,
                        trace: r.trace,
                    });
                    return;
                };
                let wc_only = matches!(r.picked.as_slice(), [p] if p.wc);
                // A single merge commit marks the files that changed against
                // every parent: Merged, and a merge-combined row in the menu.
                // A failure leaves every row a first-parent row.
                let merge_paths = match &r.merge {
                    Some(merge) if !wc_only => repo.merged_paths(merge).unwrap_or_default(),
                    _ => HashSet::new(),
                };
                let status_options = if r.unversioned {
                    StatusOptions::with_unversioned()
                } else {
                    StatusOptions::default()
                };
                let mut files = if wc_only {
                    LogFiles::Status(
                        repo.status(status_options, &[]).unwrap_or_default(),
                        // A git failure leaves the line-count columns empty.
                        repo.numstat("HEAD").unwrap_or_default(),
                    )
                } else {
                    // An error (a bad ref, or a working-tree side whose index refresh failed
                    // because `index.lock` is held) leaves the file list empty.
                    let mut list = repo.pair_changes(&pair).unwrap_or_default();
                    mark_merged(&mut list, &merge_paths);
                    LogFiles::Changes(list)
                };
                let (notes, describe, rev_no) = match r.picked.as_slice() {
                    [p] if !p.wc => (
                        repo.git().run(["notes", "show", &p.id]).ok(),
                        r.describe
                            .as_ref()
                            .and_then(|o| self::describe(repo, o, &p.id)),
                        r.rev_count.then(|| branch_rev_no(repo, &p.id)),
                    ),
                    _ => (None, None, None),
                };
                // Hide unrelated files before the file to show is picked.
                let u = &r.unrelated;
                let is_unversioned =
                    |f: &StatusEntry| f.action() == koopagit_core::status::Action::Unversioned;
                if u.mode == 1 {
                    match &mut files {
                        LogFiles::Status(list, _) => list.retain(|f| {
                            !u.unrelated(&f.path, f.old_path.as_deref(), is_unversioned(f))
                        }),
                        LogFiles::Changes(list) => {
                            list.retain(|f| !u.unrelated(&f.path, f.old_path.as_deref(), false))
                        }
                    }
                }
                let grayed: Vec<bool> = match &files {
                    _ if u.mode != 2 => Vec::new(),
                    LogFiles::Status(list, _) => list
                        .iter()
                        .map(|f| u.unrelated(&f.path, f.old_path.as_deref(), is_unversioned(f)))
                        .collect(),
                    LogFiles::Changes(list) => list
                        .iter()
                        .map(|f| u.unrelated(&f.path, f.old_path.as_deref(), false))
                        .collect(),
                };
                r.trace.stage("files resolved");
                let paths: Vec<(String, String)> = match &files {
                    LogFiles::Status(list, _) => list
                        .iter()
                        .map(|f| {
                            (
                                f.old_path.clone().unwrap_or_else(|| f.path.clone()),
                                f.path.clone(),
                            )
                        })
                        .collect(),
                    LogFiles::Changes(list) => list
                        .iter()
                        .map(|f| {
                            (
                                f.old_path.clone().unwrap_or_else(|| f.path.clone()),
                                f.path.clone(),
                            )
                        })
                        .collect(),
                };
                let keep = (!paths.is_empty()).then(|| {
                    r.keep_file
                        .as_ref()
                        .and_then(|k| paths.iter().position(|(_, p)| p == k))
                        .unwrap_or(0)
                });
                let missing_stats: Vec<bool> = match &files {
                    LogFiles::Status(..) => Vec::new(),
                    LogFiles::Changes(list) => list.iter().map(|f| f.added.is_none()).collect(),
                };
                emit.send(LogMsg::Files {
                    pair: Some(pair.clone()),
                    files,
                    merge_paths,
                    notes,
                    describe,
                    rev_no,
                    grayed,
                    keep,
                    trace: r.trace.clone(),
                });
                if let Some(index) = keep {
                    let (old_path, path) = paths[index].clone();
                    let req = FileReqData {
                        pair: pair.clone(),
                        old_path,
                        path,
                        opts: r.opts,
                        trace: r.trace,
                    };
                    self.send_file(repo, req, emit);
                }
                if missing_stats.iter().any(|m| *m) {
                    self.stats = Some(StatsJob {
                        pair,
                        done: vec![None; paths.len()],
                        files: paths,
                        next: 0,
                    });
                }
                self.run_stats(emit);
            }
            LogWork::File(req) => {
                self.send_file(repo, req, emit);
                self.run_stats(emit);
            }
        }
    }

    /// Sends the file's diff, then its colouring.
    fn send_file(&self, repo: &Repo, req: FileReqData, emit: &Emit<LogMsg>) {
        let (trace, path) = (req.trace.clone(), req.path.clone());
        let msg = load_log_file(repo, req);
        let job = match &msg {
            LogMsg::Diff { diff, .. } => Some(HighlightJob::of(&path, diff.clone())),
            _ => None,
        };
        emit.send(msg);
        if let Some(highlight) = job.and_then(|j| j.run(|| emit.is_stale())) {
            emit.send(LogMsg::Highlight {
                path,
                highlight,
                trace,
            });
        }
    }

    /// Computes outstanding line counts until done or superseded.
    fn run_stats(&mut self, emit: &Emit<LogMsg>) {
        let (Some(repo), Some(job)) = (&self.repo, &mut self.stats) else {
            return;
        };
        while job.next < job.files.len() {
            if emit.is_stale() {
                return;
            }
            let (old_path, path) = &job.files[job.next];
            let old = repo.read_side(&job.pair.base, old_path);
            let new = repo.read_side(&job.pair.target, path);
            if let (Ok(old), Ok(new)) = (old, new) {
                job.done[job.next] = line_stats(&file_diff(&old, &new, &Default::default()));
            }
            job.next += 1;
        }
        emit.send(LogMsg::Stats {
            pair: job.pair.clone(),
            stats: job
                .files
                .iter()
                .map(|(_, p)| p.clone())
                .zip(job.done.iter().copied())
                .collect(),
        });
        self.stats = None;
    }
}

/// Reads and diffs one file of the list (on the worker thread).
fn load_log_file(repo: &Repo, req: FileReqData) -> LogMsg {
    let old = repo.read_side(&req.pair.base, &req.old_path);
    let new = repo.read_side(&req.pair.target, &req.path);
    req.trace.stage("blobs read");
    let diff = match (old, new) {
        (Ok(old), Ok(new)) => file_diff(&old, &new, &req.opts),
        _ => FileDiff {
            placeholder: Some(
                "The file could not be read. Press Enter to open it in KoopaGitMerge.",
            ),
            ..FileDiff::default()
        },
    };
    req.trace.stage("diff computed");
    let titles = crate::diffpane::side_labels(repo, &req.pair, &req.old_path, &req.path);
    LogMsg::Diff {
        diff: Arc::new(diff),
        pair: req.pair,
        path: req.path,
        titles,
        trace: req.trace,
    }
}

/// The Actions cell while its marks load.
const ACTIONS_LOADING: i32 = -1;
/// The Actions cell when its marks could not be read.
const ACTIONS_FAILED: i32 = -2;
/// The most ids one actions request takes.
const ACTIONS_BATCH: usize = 100;

/// The Actions column's marks, by commit id ("" is the working-tree row),
/// and the ids drawn rows still wait for.
#[derive(Default)]
struct Marks {
    known: HashMap<String, i32>,
    /// Ids a drawn row asked for, with that row, oldest first.
    wanted: Vec<(String, usize)>,
    /// The ids in `wanted` or in the running request.
    asked: HashSet<String>,
    /// A request runs on the actions worker.
    running: bool,
    /// A zero-delay submit is scheduled.
    scheduled: bool,
}

impl Marks {
    /// The next request's ids, unless one runs: the newest
    /// [`ACTIONS_BATCH`] wanted ids. The older ones are dropped, so
    /// scrolling quickly loads what is on screen now; a row drawn again
    /// asks again. With the Actions column hidden (`shown` false), nothing
    /// is requested and nothing stays wanted.
    fn next_batch(&mut self, shown: bool) -> Option<Vec<(String, usize)>> {
        self.scheduled = false;
        if self.running {
            return None;
        }
        if !shown {
            self.wanted.clear();
            self.asked.clear();
            return None;
        }
        if self.wanted.is_empty() {
            return None;
        }
        let from = self.wanted.len().saturating_sub(ACTIONS_BATCH);
        let ids = self.wanted.split_off(from);
        for (id, _) in self.wanted.drain(..) {
            self.asked.remove(&id);
        }
        self.running = true;
        Some(ids)
    }
}

/// One actions request: ids with the row that drew them.
struct ActionsReq {
    ids: Vec<(String, usize)>,
}

/// The marks of each requested id, with its row.
type ActionsMsg = Vec<(String, usize, i32)>;

/// The bit of a working-tree file's action; unversioned files count for
/// nothing, as upstream.
fn status_actions(a: koopagit_core::status::Action) -> u8 {
    use koopagit_core::status::Action as A;
    match a {
        A::Added | A::Copied => Actions::ADDED,
        A::Modified | A::Merged => Actions::MODIFIED,
        A::Deleted | A::Missing => Actions::DELETED,
        A::Renamed => Actions::RENAMED,
        A::Unmerged => Actions::CONFLICTED,
        A::Unversioned | A::Ignored | A::AssumeValid | A::SkipWorktree => 0,
    }
}

/// Reads the marks of `req` (on the actions worker).
fn load_actions(repo: Option<&Repo>, req: ActionsReq) -> ActionsMsg {
    let Some(repo) = repo else {
        return req
            .ids
            .into_iter()
            .map(|(id, row)| (id, row, ACTIONS_FAILED))
            .collect();
    };
    let commits: Vec<&str> = req
        .ids
        .iter()
        .map(|(id, _)| id.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    let found = repo.commit_actions(&commits).unwrap_or_default();
    req.ids
        .iter()
        .map(|(id, row)| {
            let marks = if id.is_empty() {
                match repo.status(StatusOptions::default(), &[]) {
                    Ok(list) => {
                        i32::from(list.iter().fold(0, |a, f| a | status_actions(f.action())))
                    }
                    Err(_) => ACTIONS_FAILED,
                }
            } else {
                found.get(id).map_or(ACTIONS_FAILED, |a| i32::from(a.0))
            };
            (id.clone(), *row, marks)
        })
        .collect()
}

/// The gap a moved column lands in: the number of shown columns whose
/// middle lies left of `x`. `widths` are the shown columns' widths, `None`
/// for Message, which takes what the others leave of `content` (at least
/// 100 px); columns are 6 px apart.
pub fn drop_gap(widths: &[Option<f32>], content: f32, x: f32) -> usize {
    const SPACING: f32 = 6.0;
    let fixed: f32 = widths.iter().flatten().sum();
    let gaps = SPACING * widths.len().saturating_sub(1) as f32;
    let message = (content - fixed - gaps).max(100.0);
    let mut left = 0.0;
    let mut gap = 0;
    for w in widths {
        let w = w.unwrap_or(message);
        if x > left + w / 2.0 {
            gap += 1;
        }
        left += w + SPACING;
    }
    gap
}

/// The Log's rows, built when Slint asks for them (about one screen at a
/// time) from the loaded entries, the visible list and the loaded graph.
struct LogRows {
    state: Rc<RefCell<State>>,
    /// `LogDateFormat`, `UseSystemLocaleForDates`, `RelativeTimes`.
    date: DateFormat,
    /// `FullCommitMessageOnLogLine`.
    full_message: bool,
    /// `SymbolizeRefNames`.
    symbolize: bool,
    row_height: std::cell::Cell<f32>,
    notify: slint::ModelNotify,
    /// The shown columns: only their fields are filled.
    columns: Rc<RefCell<ColumnState>>,
    marks: Rc<RefCell<Marks>>,
    /// Submits the wanted marks; set once the actions worker exists.
    submit_marks: RefCell<Option<Rc<dyn Fn()>>>,
}

impl LogRows {
    /// The visible list changed.
    fn reset(&self) {
        self.notify.reset();
    }

    /// Row `r` changed (its selection flag).
    fn row_changed(&self, r: usize) {
        self.notify.row_changed(r);
    }

    /// The Actions cell of `id` drawn at `row`: its marks, or loading while
    /// they are asked for. Only borrows; the request starts from a timer.
    fn marks(&self, id: &str, row: usize) -> i32 {
        let mut m = self.marks.borrow_mut();
        if let Some(&v) = m.known.get(id) {
            return v;
        }
        if m.asked.insert(id.to_owned()) {
            m.wanted.push((id.to_owned(), row));
        }
        if !m.scheduled && !m.running {
            m.scheduled = true;
            if let Some(submit) = self.submit_marks.borrow().clone() {
                slint::Timer::single_shot(std::time::Duration::ZERO, move || submit());
            }
        }
        ACTIONS_LOADING
    }
}

impl Model for LogRows {
    type Data = LogRow;

    fn row_count(&self) -> usize {
        self.state.borrow().visible.len()
    }

    fn row_data(&self, row: usize) -> Option<LogRow> {
        let st = self.state.borrow();
        let e = st.entry(row)?;
        let cols = self.columns.borrow();
        let wc = is_wc(e);
        // Only the fields of shown columns; the working-tree row has none
        // but Actions.
        let field = |c: LogColumn, f: &dyn Fn() -> String| -> SharedString {
            if !wc && cols.is_shown(c) {
                f().into()
            } else {
                SharedString::default()
            }
        };
        let g = if st.draw_graph {
            st.graph.get(row).cloned().unwrap_or_default()
        } else {
            GraphRow::default()
        };
        Some(LogRow {
            graph: ModelRc::new(VecModel::from(
                graph_paths(&g, self.row_height.get())
                    .into_iter()
                    .map(|(color, commands)| GraphPath {
                        commands: commands.into(),
                        color: color as i32,
                    })
                    .collect::<Vec<_>>(),
            )),
            lanes: g.width as i32,
            node: g.node as i32,
            merge: e.parents.len() > 1,
            refs: ModelRc::new(VecModel::from(
                ref_chips(
                    &e.refs,
                    st.labels,
                    self.symbolize,
                    &st.upstreams,
                    st.single_remote.as_deref(),
                )
                .into_iter()
                .map(|c| RefChip {
                    name: c.name.into(),
                    kind: chip_kind(c.kind),
                    attached: c.attached,
                })
                .collect::<Vec<_>>(),
            )),
            message: message_cell(e, self.full_message).into(),
            // The working-tree row has no author or date.
            author: if is_wc(e) {
                SharedString::default()
            } else {
                e.author.name.clone().into()
            },
            date: if is_wc(e) {
                SharedString::default()
            } else {
                self.date.format_local(e.author.time).into()
            },
            sha: e.id[..e.id.len().min(8)].to_string().into(),
            is_head: st.head.as_deref() == Some(e.id.as_str()),
            selected: st.sel.contains(row),
            wc,
            actions: if cols.is_shown(LogColumn::Actions) {
                self.marks(&e.id, row)
            } else {
                0
            },
            email: field(LogColumn::Email, &|| e.author.email.clone()),
            commit_name: field(LogColumn::CommitName, &|| e.committer.name.clone()),
            commit_email: field(LogColumn::CommitEmail, &|| e.committer.email.clone()),
            commit_date: field(LogColumn::CommitDate, &|| {
                self.date.format_local(e.committer.time)
            }),
            bug_id: field(LogColumn::BugId, &|| {
                st.bugtraq
                    .as_ref()
                    .map(|b| b.bug_ids(&e.message).join(" "))
                    .unwrap_or_default()
            }),
            svn_rev: field(LogColumn::SvnRev, &|| {
                crate::logcolumns::svn_rev(&e.message)
            }),
        })
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

struct State {
    /// Loaded rows; index 0 is the working-tree row when present. Replaced
    /// whole, so a filter request takes a cheap clone.
    entries: Arc<Vec<LogEntry>>,
    /// Number of the newest history load, installed or pending.
    load: u64,
    /// Number of the history load in `entries`.
    installed: u64,
    /// A history load is running on the history worker.
    fetching: bool,
    /// A loaded history waiting for its filter result.
    pending: Option<PendingLoad>,
    /// The follow-up of the newest filter request.
    after: After,
    /// The graph over all of `entries`, computed by the loader.
    graph: Vec<GraphRow>,
    /// Whether rows draw `graph` (no filter text, so every entry is shown).
    draw_graph: bool,
    /// The ref labels the rows show (View ▸ Labels).
    labels: LabelFilter,
    /// Indices into `entries` currently shown (after the filter).
    visible: Vec<usize>,
    head: Option<String>,
    files: Vec<StatusEntry>,
    /// Per entry of `files`: shown grayed (an unrelated changed path).
    files_grayed: Vec<bool>,
    /// The line counts of `files` (for the header sort).
    files_numstat: HashMap<String, (u32, u32)>,
    /// Paths of `files` that are merge-combined rows (`MERGE_MASK`).
    merge_paths: HashSet<String>,
    /// What the file list compares, and its files when they came from a
    /// revision pair (not from the working-tree status).
    pair: Option<RevPair>,
    changes: Option<Vec<ChangedFile>>,
    sel: Selection,
    /// The selection the row flags show (only changed rows are updated).
    shown: Selection,
    /// Commit ids visited, oldest first, for "Selection History" jumps; the
    /// working-tree row is its id, the empty string. Kept across filters and
    /// reloads, at most [`SELECTION_HISTORY_MAX`].
    history: VecDeque<String>,
    mode: RefMode,
    repo_state: RepoState,
    highlight: Option<String>,
    /// Row whose menu was built with Shift held (not observable; always false).
    shift: bool,
    /// The repository's `bugtraq.*`, read with the first history load that lands.
    bugtraq: Option<BugTraq>,
    /// The local branches' upstreams, read with each load while
    /// `SymbolizeRefNames` is on.
    upstreams: Upstreams,
    /// The only remote, when there is exactly one.
    single_remote: Option<String>,
}

impl State {
    /// Whether the file list's current `row` shows the file at `path`.
    fn is_current_file(&self, row: Option<usize>, path: &str) -> bool {
        row.and_then(|r| self.files.get(r))
            .is_some_and(|f| f.path == path)
    }

    /// Stores line counts of `pair`'s files, so a header sort keeps and
    /// sorts by them. Returns the rows to update, found by path, as the
    /// rows may have been sorted since the counts were asked for. Counts of
    /// a pair that is no longer shown are dropped.
    fn take_stats(
        &mut self,
        pair: &RevPair,
        stats: Vec<(String, Option<(u32, u32)>)>,
    ) -> Vec<(usize, (u32, u32))> {
        if self.pair.as_ref() != Some(pair) {
            return Vec::new();
        }
        let mut rows = Vec::new();
        for (path, counts) in stats {
            let Some(counts) = counts else { continue };
            if let Some(i) = self.files.iter().position(|f| f.path == path) {
                self.files_numstat.insert(path, counts);
                rows.push((i, counts));
            }
        }
        rows
    }

    fn entry(&self, row: usize) -> Option<&LogEntry> {
        self.visible.get(row).map(|&i| &self.entries[i])
    }

    fn selected_entries(&self) -> Vec<LogEntry> {
        self.sel
            .rows()
            .filter_map(|r| self.entry(r).cloned())
            .collect()
    }
}

/// What the Log dialog was opened with.
#[derive(Clone)]
struct Setup {
    workdir: PathBuf,
    rel: Vec<String>,
    range: Option<String>,
    limit: LogLimit,
    include_wc: bool,
    bare: bool,
    file_log: Option<PathBuf>,
}

/// The notice bar's text while it asks [`Question::ResetColumns`].
const RESET_COLUMNS_QUESTION: &str = "Are you sure to reset columns?";

/// A question the notice bar asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    ResetColumns,
}

/// A refresh bound after the closures that call it, held weakly.
type WeakRefresh = Rc<RefCell<Option<Weak<dyn Fn()>>>>;

/// Saves the Log's settings once its window has closed.
pub type Finish = Box<dyn FnOnce(&LogDialog)>;

/// The Log's files as file-list items.
fn log_file_items(files: &[StatusEntry]) -> Vec<Item> {
    files
        .iter()
        .map(|f| Item {
            meta: Default::default(),
            entry: f.clone(),
            checked: false,
            is_dir: false,
            parent_no: 0,
        })
        .collect()
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let (dlg, finish) = build(ctx)?;
    let weak = dlg.as_weak();
    let length = |key: &'static str,
                  get: fn(&LogDialog) -> f32,
                  set: fn(&LogDialog, f32)|
     -> crate::window::Extra {
        let (w1, w2) = (weak.clone(), weak.clone());
        crate::window::Extra::length(
            key,
            move || w1.upgrade().map_or(0.0, |d| get(&d)),
            move |v| {
                if let Some(d) = w2.upgrade() {
                    set(&d, v);
                }
            },
        )
    };
    let extras = vec![
        length(
            "LeftWidth",
            LogDialog::get_left_width,
            LogDialog::set_left_width,
        ),
        length(
            "ListHeight",
            LogDialog::get_list_height,
            LogDialog::set_list_height,
        ),
        length(
            "MessageHeight",
            LogDialog::get_message_height,
            LogDialog::set_message_height,
        ),
        {
            let (w1, w2) = (weak.clone(), weak.clone());
            crate::window::Extra::flag(
                "DiffVisible",
                move || w1.upgrade().is_none_or(|d| d.get_diff_visible()),
                move |v| {
                    if let Some(d) = w2.upgrade() {
                        d.set_diff_visible(v);
                    }
                },
            )
        },
    ];
    crate::window::run_with(&dlg, crate::window::names::LOG, extras)?;
    finish(&dlg);
    Ok(0)
}

/// The Log for `workdir`, ready to show, for tests that drive it without `run`.
#[doc(hidden)]
pub fn open_for_test(workdir: PathBuf) -> DialogResult<LogDialog> {
    open_for_test_with(
        workdir,
        Vec::new(),
        Invocation::new("log"),
        koopagit_core::settings::Settings::default(),
    )
}

/// [`open_for_test`] for `paths`, with the command line `invocation` and
/// `settings` (saved to their file, if they have one).
#[doc(hidden)]
pub fn open_for_test_with(
    workdir: PathBuf,
    paths: Vec<PathBuf>,
    invocation: Invocation,
    settings: koopagit_core::settings::Settings,
) -> DialogResult<LogDialog> {
    let mut ctx = Context {
        repo: Repo::discover(&workdir)?,
        settings,
        invocation,
        paths,
    };
    Ok(build(&mut ctx)?.0)
}

/// [`open_for_test_with`], with the closure that saves the Log's settings
/// on close.
#[doc(hidden)]
pub fn open_for_test_finish(
    workdir: PathBuf,
    paths: Vec<PathBuf>,
    invocation: Invocation,
    settings: koopagit_core::settings::Settings,
) -> DialogResult<(LogDialog, Finish)> {
    let mut ctx = Context {
        repo: Repo::discover(&workdir)?,
        settings,
        invocation,
        paths,
    };
    build(&mut ctx)
}

/// The "All Branches" box for ref mode `mode`: 1 checked (all branches), 2
/// the middle state (local branches, basic refs), 0 unchecked.
fn all_branches_state(mode: &RefMode) -> i32 {
    match mode {
        RefMode::All => 1,
        RefMode::LocalBranches | RefMode::BasicRefs => 2,
        _ => 0,
    }
}

/// `LogDialog\AllBranch\<repo>`: 0 none, 1 all branches, 2 local branches,
/// 3 basic refs.
fn all_branch_setting(mode: &RefMode) -> u32 {
    match mode {
        RefMode::All => 1,
        RefMode::LocalBranches => 2,
        RefMode::BasicRefs => 3,
        _ => 0,
    }
}

/// The Walk Behavior list filter the controls choose.
fn show_filter_of(value: i32) -> ShowFilter {
    match value {
        1 => ShowFilter::Compressed,
        2 => ShowFilter::Labeled,
        _ => ShowFilter::All,
    }
}

/// The filter fields the menu ticks, with `other_bits` kept from the
/// saved value.
fn filter_fields(d: &LogDialog, other_bits: u32) -> FilterFields {
    FilterFields {
        subject: d.get_filter_subject(),
        messages: d.get_filter_messages(),
        authors: d.get_filter_authors(),
        emails: d.get_filter_emails(),
        sha1: d.get_filter_sha(),
        refnames: d.get_filter_refs(),
        paths: d.get_filter_paths(),
        notes: d.get_filter_notes(),
        tag_info: d.get_filter_tag_info(),
        other_bits,
    }
}

/// Ticks the filter menu's fields as `f` has them.
fn set_filter_fields(d: &LogDialog, f: FilterFields) {
    d.set_filter_subject(f.subject);
    d.set_filter_messages(f.messages);
    d.set_filter_authors(f.authors);
    d.set_filter_emails(f.emails);
    d.set_filter_sha(f.sha1);
    d.set_filter_refs(f.refnames);
    d.set_filter_paths(f.paths);
    d.set_filter_notes(f.notes);
    d.set_filter_tag_info(f.tag_info);
}

/// Shows `cs` in the header, the rows and the column chooser.
fn show_columns(d: &LogDialog, cs: &ColumnState, model: &VecModel<LogColumnView>) {
    model.set_vec(
        cs.shown()
            .into_iter()
            .map(|(c, w)| column_view(c, w))
            .collect::<Vec<_>>(),
    );
    d.set_column_choices(ModelRc::new(VecModel::from(
        cs.choices()
            .into_iter()
            .map(|(c, shown)| ColumnChoice {
                id: c.index() as i32,
                title: c.title().into(),
                shown,
            })
            .collect::<Vec<_>>(),
    )));
    d.set_message_shown(cs.is_shown(LogColumn::Message));
}

fn column_view(c: LogColumn, width: u32) -> LogColumnView {
    LogColumnView {
        id: c.index() as i32,
        title: c.title().into(),
        width: width as f32,
    }
}

/// The View ▸ Labels toggles the controls show.
fn labels_of(d: &LogDialog) -> LabelFilter {
    LabelFilter {
        tags: d.get_show_tags(),
        local: d.get_show_local_branches(),
        remote: d.get_show_remote_branches(),
        other: d.get_show_other_refs(),
    }
}

fn build(ctx: &mut Context) -> DialogResult<(LogDialog, Finish)> {
    let dlg = LogDialog::new()?;
    crate::window::apply_theme(&dlg);
    let repo = &ctx.repo;
    let inv = ctx.invocation.clone();
    let workdir = repo.workdir().to_owned();
    let mut settings = ctx.settings.clone();
    let wd_key = workdir_key(&workdir);

    let rel = ctx.rel_paths()?;
    let forced_whole = rel.is_empty();
    let whole_key = format!(r"TortoiseProc\ShowWholeProject\{wd_key}");
    let all_key = format!(r"LogDialog\AllBranch\{wd_key}");
    dlg.set_whole_project(forced_whole || settings.bool(&whole_key, false));
    dlg.set_whole_project_enabled(!forced_whole);

    let range = history::range_param(
        inv.get("range"),
        inv.get("startrev").or(inv.get("revstart")),
        inv.get("endrev").or(inv.get("revend")),
    );
    // AllBranch: 0 none, 1 all branches, 2 local branches, 3 basic refs.
    let all_default = settings.dword(&all_key, 0);
    let explicit_range = range.as_deref().is_some_and(|r| r != "HEAD");
    let mode = match (explicit_range, all_default) {
        (true, _) => RefMode::Head,
        (false, 1) => RefMode::All,
        (false, 2) => RefMode::LocalBranches,
        (false, 3) => RefMode::BasicRefs,
        _ => RefMode::Head,
    };
    dlg.set_all_branches_state(all_branches_state(&mode));
    // `LogOrderBy`: 1 topo (the default), 2 date, 3 author date, else none.
    let order = LogOrder::from_setting(settings.dword("LogOrderBy", 1));
    // `UseMailmap`: the walk maps every author and committer.
    let mailmap = settings.bool("UseMailmap", true);

    let now = crate::format::now();
    let limit = match inv.get("limit") {
        Some(v) => history::parse_limit_param(v, now),
        None => history::limit_from_scale(
            settings.dword(keys::NUMBER_OF_LOGS_SCALE, 0),
            settings.dword(keys::NUMBER_OF_LOGS, 1),
            now,
        ),
    };
    if let LogLimit::Since(t) = limit {
        dlg.set_date_from(logtools::format_ymd(t).into());
    }
    let date_format = DateFormat::from_settings(&settings);
    apply_log_font(&dlg, &settings);
    let details = Rc::new(Details {
        opts: DetailsOptions {
            asterisk: settings.bool("AsteriskLogPrefix", true),
            date: date_format.clone(),
        },
        plain: RefCell::default(),
    });
    let show_describe = settings
        .bool("ShowDescribe", false)
        .then(|| DescribeOptions::from_settings(&settings));
    let show_rev_no = settings.bool("ShowBranchRevisionNumber", false);
    let symbolize = settings.bool("SymbolizeRefNames", false);
    dlg.set_labels_right(settings.bool("DrawTagsBranchesOnRightSide", false));
    apply_graph_settings(&dlg, &settings);
    let diff_by_double_click = settings.bool("DiffByDoubleClickInLog", false);
    let labels_key = |k: &str| format!(r"LogDialog\{k}\{wd_key}");
    dlg.set_show_tags(settings.bool(&labels_key("ShowTags"), true));
    dlg.set_show_local_branches(settings.bool(&labels_key("ShowLocalBranches"), true));
    dlg.set_show_remote_branches(settings.bool(&labels_key("ShowRemoteBranches"), true));
    dlg.set_show_other_refs(settings.bool(&labels_key("ShowOtherRefs"), true));
    // The regex choice starts from `UseRegexFilter`; `/findtext` turns it
    // off, then `/findregex` on (LogCommand::Execute). Neither is saved.
    dlg.set_filter_regex(
        (settings.bool("UseRegexFilter", false) && !inv.has("findtext")) || inv.has("findregex"),
    );
    dlg.set_filter_case(settings.bool("FilterCaseSensitively", false));
    // `/findtype:N` sets the fields for this Log only (0: every field);
    // otherwise they come from `SelectedLogFilters`.
    let fields = FilterFields::from_bits(
        match inv
            .get("findtype")
            .and_then(|v| v.trim().parse::<u32>().ok())
        {
            Some(0) => FilterFields::ALL_BITS,
            Some(n) => n,
            None => settings.dword("SelectedLogFilters", FilterFields::ALL_BITS),
        },
    );
    set_filter_fields(&dlg, fields);
    let filter_other_bits = Rc::new(std::cell::Cell::new(fields.other_bits));
    dlg.set_jump_types(ModelRc::new(VecModel::from(
        JUMP_TYPES
            .iter()
            .map(|s| SharedString::from(*s))
            .collect::<Vec<_>>(),
    )));

    let branch = repo.current_branch()?;
    dlg.set_branch(branch.clone().unwrap_or_else(|| "HEAD".into()).into());
    dlg.set_ref_label(
        match &range {
            Some(r) if explicit_range => r.clone(),
            _ => mode.label(branch.as_deref()),
        }
        .into(),
    );
    let title_path = if dlg.get_whole_project() {
        workdir.clone()
    } else {
        ctx.title_path()
    };
    dlg.set_dialog_title(crate::window_title(&title_path, "Log Messages").into());

    if let Some(text) = inv.get("findstring") {
        dlg.set_filter_text(text.into());
    }

    let bare = repo.is_bare();
    let file_log = match (rel.as_slice(), ctx.paths.as_slice()) {
        ([_], [p]) if p.is_file() => Some(p.clone()),
        _ => None,
    };
    dlg.set_follow_enabled(file_log.is_some());
    // The Log's paths, for "Hide/Gray Unrelated Changed Paths".
    let path_filter: Arc<Vec<PathFilter>> = Arc::new(
        rel.iter()
            .map(|r| PathFilter {
                path: r.clone(),
                is_dir: workdir.join(r).is_dir(),
            })
            .collect(),
    );
    dlg.set_show_unversioned(settings.bool("AddBeforeCommit", true));
    // View > Gravatar: per repository, starting from EnableGravatar (LD:81-95).
    let gravatar_key = format!(r"LogDialog\ShowGravatar\{wd_key}");
    dlg.set_show_gravatar(if settings.get(&gravatar_key).is_some() {
        settings.bool(&gravatar_key, false)
    } else {
        settings.bool("EnableGravatar", false)
    });
    let setup = Setup {
        workdir: workdir.clone(),
        rel: rel.clone(),
        range: range.clone(),
        limit,
        include_wc: !bare && settings.bool("LogIncludeWorkingTreeChanges", true),
        bare,
        file_log: file_log.clone(),
    };

    let state = Rc::new(RefCell::new(State {
        entries: Arc::default(),
        load: 0,
        installed: 0,
        fetching: false,
        pending: None,
        after: After::SelectFirst,
        graph: Vec::new(),
        draw_graph: true,
        labels: LabelFilter::ALL,
        visible: Vec::new(),
        head: repo.head_id()?,
        files: Vec::new(),
        files_grayed: Vec::new(),
        files_numstat: HashMap::new(),
        merge_paths: HashSet::new(),
        pair: None,
        changes: None,
        sel: Selection::default(),
        shown: Selection::default(),
        history: VecDeque::new(),
        mode,
        repo_state: repo.state(),
        // `/rev` may be any revision expression; select the commit it names.
        highlight: inv.get("rev").and_then(|r| {
            repo.git()
                .run([
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{r}^{{commit}}"),
                ])
                .ok()
                .map(|id| id.trim().to_owned())
        }),
        shift: false,
        bugtraq: None,
        upstreams: Upstreams::new(),
        single_remote: None,
    }));
    let menu_cache = Rc::new(MenuCache::default());
    // The revision list's columns (`StatusColumns\logloglist*`). Bug-ID
    // becomes available once the first load has read `bugtraq.*`.
    let columns = Rc::new(RefCell::new(ColumnState::read(
        &settings,
        Availability {
            bug_id: false,
            svn_rev: repo.git_dir().join("svn").join(".metadata").exists(),
        },
    )));
    let columns_model = Rc::new(VecModel::<LogColumnView>::default());
    dlg.set_columns(ModelRc::from(columns_model.clone()));
    show_columns(&dlg, &columns.borrow(), &columns_model);
    let marks: Rc<RefCell<Marks>> = Rc::default();
    let rows_model = Rc::new(LogRows {
        state: state.clone(),
        date: date_format.clone(),
        full_message: settings.bool("FullCommitMessageOnLogLine", false),
        symbolize,
        row_height: std::cell::Cell::new(dlg.global::<crate::Theme>().get_row_height()),
        notify: Default::default(),
        columns: columns.clone(),
        marks: marks.clone(),
        submit_marks: RefCell::new(None),
    });
    dlg.set_rows(ModelRc::from(rows_model.clone()));
    // The Actions marks of drawn rows load on their own worker, one batch
    // at a time, the newest rows first.
    {
        let submit: Rc<RefCell<Weak<dyn Fn()>>> =
            Rc::new(RefCell::new(Weak::<Box<dyn Fn()>>::new() as Weak<dyn Fn()>));
        let actions_worker: Rc<LatestWorker<ActionsReq>> = {
            let rows = Rc::downgrade(&rows_model);
            let marks = marks.clone();
            let state = state.clone();
            let submit = submit.clone();
            let workdir = workdir.clone();
            Rc::new(LatestWorker::spawn(
                move || Repo::discover_including_bare(&workdir).ok(),
                |repo: &mut Option<Repo>, req: ActionsReq, emit: &Emit<ActionsMsg>| {
                    emit.send(load_actions(repo.as_ref(), req));
                },
                move |msg: ActionsMsg| {
                    let Some(rows) = rows.upgrade() else { return };
                    {
                        let mut m = marks.borrow_mut();
                        m.running = false;
                        for (id, _, v) in &msg {
                            m.asked.remove(id);
                            m.known.insert(id.clone(), *v);
                        }
                    }
                    // The rows that show an answered id; a row that moved
                    // since it asked is found by its id.
                    let changed: Vec<usize> = {
                        let st = state.borrow();
                        msg.iter()
                            .filter_map(|(id, row, _)| {
                                if st.entry(*row).is_some_and(|e| &e.id == id) {
                                    Some(*row)
                                } else {
                                    st.visible.iter().position(|&i| &st.entries[i].id == id)
                                }
                            })
                            .collect()
                    };
                    for r in changed {
                        rows.row_changed(r);
                    }
                    let next = submit.borrow().upgrade();
                    if let Some(next) = next {
                        next();
                    }
                },
            ))
        };
        let marks = marks.clone();
        let columns = columns.clone();
        let submit_marks: Rc<dyn Fn()> = Rc::new(move || {
            let shown = columns.borrow().is_shown(LogColumn::Actions);
            let ids = marks.borrow_mut().next_batch(shown);
            if let Some(ids) = ids {
                actions_worker.submit(ActionsReq { ids });
            }
        });
        *submit.borrow_mut() = Rc::downgrade(&submit_marks);
        *rows_model.submit_marks.borrow_mut() = Some(submit_marks);
    }
    let files_model = Rc::new(VecModel::<crate::FileRow>::default());
    dlg.set_files(ModelRc::from(files_model.clone()));
    let files_columns = Rc::new(VecModel::<crate::FileColumn>::default());
    dlg.set_files_columns(ModelRc::from(files_columns.clone()));
    // Re-sorts the files on a header click (bound below).
    let files_resort: LateRefresh = Rc::default();

    // Changed-files pane: file-list context menu with the LogDlg mask. Its
    // refresh re-reads the files of the selected commit (bound below, once
    // `show_selection` exists).
    // Holds `show_selection` weakly: it holds the file list, which holds
    // this, so a strong reference would keep the Log alive forever.
    let files_refresh: WeakRefresh = Rc::default();
    let files_menu = {
        let state = state.clone();
        let files_refresh = files_refresh.clone();
        let mut env = FileListEnv::working_tree(
            1,
            &workdir,
            PopMask::LOG_DLG,
            &crate::window_title(&workdir, "Log Messages"),
        );
        env.has_wc = !bare;
        FileListMenu::new(
            env,
            FileListHost {
                items: Box::new(move || {
                    let st = state.borrow();
                    st.files
                        .iter()
                        .enumerate()
                        .map(|(i, f)| Item {
                            meta: Default::default(),
                            entry: f.clone(),
                            checked: false,
                            // Index-aligned with `files` when it came from a pair.
                            is_dir: st
                                .changes
                                .as_ref()
                                .and_then(|c| c.get(i))
                                .is_some_and(|c| c.is_submodule),
                            parent_no: if st.merge_paths.contains(&f.path) {
                                crate::filelist_menu::MERGE_MASK
                            } else {
                                0
                            },
                        })
                        .collect()
                }),
                model: files_model.clone(),
                refresh: Box::new(move || {
                    let f = files_refresh.borrow().as_ref().and_then(Weak::upgrade);
                    if let Some(f) = f {
                        f();
                    }
                }),
                columns: files_columns.clone(),
                resort: {
                    let resort = files_resort.clone();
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
    // LogDlg allows only Extension, Status and the line counts.
    files_menu.set_columns(ColumnConfig::LOG, false);
    dlg.set_files_chooser(files_menu.chooser_model());
    // A range or two commits get the two-revision Changed Files menu
    // (`menus/filediff.rs`) on the same rows; everything else keeps the
    // single-version menu.
    let changes_state = Rc::new(RefCell::new(crate::filediff::ChangedFilesState {
        rev1: String::new(),
        rev2: String::new(),
        files: Vec::new(),
        filtered: Vec::new(),
    }));
    let changes_menu = crate::filediff::ChangedFilesMenu::new(
        changes_state.clone(),
        files_model.clone(),
        Rc::new(Repo::discover_including_bare(&workdir)?),
        settings.clone(),
    );
    {
        let files_refresh = files_refresh.clone();
        changes_menu.set_reload(Rc::new(move || {
            let f = files_refresh.borrow().as_ref().and_then(Weak::upgrade);
            if let Some(f) = f {
                f();
            }
        }));
    }
    let multi = Rc::new(std::cell::Cell::new(false));
    {
        let state = state.clone();
        let files_model = files_model.clone();
        let changes_state = changes_state.clone();
        let multi = multi.clone();
        let menu = Rc::downgrade(&files_menu);
        *files_resort.borrow_mut() = Some(Rc::new(move || {
            let Some(menu) = menu.upgrade() else { return };
            let st = &mut *state.borrow_mut();
            let items = log_file_items(&st.files);
            if let Some(order) = menu.sort_order(&items, &st.files_numstat) {
                apply_order(&mut st.files, &order);
                if let Some(c) = st.changes.as_mut() {
                    apply_order(c, &order);
                }
                apply_order(&mut st.files_grayed, &order);
            }
            files_model.set_vec(
                log_file_items(&st.files)
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let mut row = menu.row(item, &st.files_numstat);
                        // An unrelated changed path stays grayed.
                        if st.files_grayed.get(i) == Some(&true) {
                            row.kind = 7;
                        }
                        row
                    })
                    .collect::<Vec<_>>(),
            );
            if multi.get()
                && let Some(list) = &st.changes
            {
                let mut cs = changes_state.borrow_mut();
                cs.files = list.clone();
                cs.filtered = (0..list.len()).collect();
            }
        }));
    }
    crate::filelist_actions::install_routed(
        &dlg.global::<FileListBridge>(),
        Rc::new(LogFilesRoute {
            files: files_menu.clone(),
            changes: changes_menu.clone(),
            multi: multi.clone(),
        })
        .route(),
    );

    // The diff column: selections and files load on a worker thread; only
    // the newest request's results are applied.
    let pane = DiffPaneModel::attach(&dlg);
    crate::diffpane::setup_builtin(&dlg, &settings);
    // Set while Rust selects the shown file, so that doesn't start a load.
    let selecting = Rc::new(std::cell::Cell::new(false));
    // Set from submitting a selection until its file list is shown: the
    // file list and `st.pair` still belong to the previous selection, so a
    // file pick or an options change reloads the selection instead.
    let pending = Rc::new(std::cell::Cell::new(false));
    let worker: Rc<LatestWorker<LogWork>> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let files_model = files_model.clone();
        let files_menu = files_menu.clone();
        let pane = pane.clone();
        let selecting = selecting.clone();
        let pending = pending.clone();
        let workdir = workdir.clone();
        let details = details.clone();
        Rc::new(LatestWorker::spawn(
            move || LogWorker {
                repo: Repo::discover_including_bare(&workdir).ok(),
                stats: None,
            },
            |w: &mut LogWorker, req: LogWork, emit: &Emit<LogMsg>| w.work(req, emit),
            move |msg: LogMsg| {
                let Some(d) = weak.upgrade() else { return };
                match msg {
                    LogMsg::Files {
                        pair,
                        files,
                        merge_paths,
                        notes,
                        describe,
                        rev_no,
                        mut grayed,
                        keep,
                        trace,
                    } => {
                        pending.set(false);
                        let mut st = state.borrow_mut();
                        let current = st.sel.current().and_then(|c| st.entry(c).cloned());
                        let single = st.sel.len() == 1;
                        let (mut entries, numstat, mut changes) = match files {
                            LogFiles::Status(list, numstat) => (list, numstat, None),
                            LogFiles::Changes(list) => {
                                let numstat = list
                                    .iter()
                                    .filter_map(|f| Some((f.path.clone(), (f.added?, f.removed?))))
                                    .collect();
                                (
                                    list.iter().map(StatusEntry::from).collect(),
                                    numstat,
                                    Some(list),
                                )
                            }
                        };
                        // The header sort survives a new selection.
                        let mut keep = keep;
                        if let Some(order) =
                            files_menu.sort_order(&log_file_items(&entries), &numstat)
                        {
                            apply_order(&mut entries, &order);
                            if let Some(c) = changes.as_mut() {
                                apply_order(c, &order);
                            }
                            apply_order(&mut grayed, &order);
                            keep = keep.map(|r| order.iter().position(|&o| o == r).unwrap_or(r));
                        }
                        let rows: Vec<crate::FileRow> = log_file_items(&entries)
                            .iter()
                            .enumerate()
                            .map(|(i, item)| {
                                let mut row = files_menu.row(item, &numstat);
                                // An unrelated changed path, grayed.
                                if grayed.get(i) == Some(&true) {
                                    row.kind = 7;
                                }
                                row
                            })
                            .collect();
                        files_model.set_vec(rows);
                        st.files = entries;
                        st.files_grayed = grayed;
                        st.files_numstat = numstat;
                        st.merge_paths = merge_paths;
                        st.changes = changes;
                        d.set_files_note(
                            pair.as_ref()
                                .and_then(|p| p.note)
                                .unwrap_or_default()
                                .into(),
                        );
                        if let Some(e) = &current
                            && single
                        {
                            details.show(
                                &d,
                                e,
                                notes.as_deref(),
                                describe.as_deref(),
                                rev_no.flatten(),
                            );
                            if rev_no == Some(None) {
                                d.set_notice_error(true);
                                d.set_notice_text("Could not get rev count".into());
                                d.set_notice_buttons(ModelRc::default());
                            }
                        }
                        let version = match &pair {
                            Some(RevPair {
                                target: Side::Commit(id),
                                ..
                            }) => Some(id.clone()),
                            _ => None,
                        };
                        {
                            let mut cs = changes_state.borrow_mut();
                            match (&pair, &st.changes) {
                                (Some(p), Some(list)) if !single => {
                                    cs.rev1 = p.base.rev();
                                    cs.rev2 = p.target.rev();
                                    cs.files = list.clone();
                                    cs.filtered = (0..list.len()).collect();
                                    multi.set(true);
                                }
                                _ => {
                                    cs.files.clear();
                                    cs.filtered.clear();
                                    multi.set(false);
                                }
                            }
                        }
                        st.pair = pair;
                        d.set_info_text(info_text(&st).into());
                        drop(st);
                        selecting.set(true);
                        files_menu.set_current_version(version);
                        files_menu.after_rebuild();
                        match keep {
                            Some(row) => {
                                files_menu.select_only(row);
                                d.set_files_current(row as i32);
                            }
                            None => {
                                d.set_files_current(-1);
                                pane.clear();
                            }
                        }
                        selecting.set(false);
                        trace.stage("files shown");
                    }
                    LogMsg::Diff {
                        diff,
                        pair,
                        path,
                        titles,
                        trace,
                    } => {
                        if state
                            .borrow()
                            .is_current_file(files_menu.current_row(), &path)
                        {
                            pane.show_file(&pair, &path, diff, &titles.0, &titles.1);
                            trace.stage("model set");
                        }
                    }
                    LogMsg::Highlight {
                        path,
                        highlight,
                        trace,
                    } => {
                        if state
                            .borrow()
                            .is_current_file(files_menu.current_row(), &path)
                        {
                            pane.set_highlight(highlight);
                            trace.stage("highlighted");
                        }
                    }
                    LogMsg::Stats { pair, stats } => {
                        let updates = state.borrow_mut().take_stats(&pair, stats);
                        for (i, (a, r)) in updates {
                            if let Some(mut row) = files_model.row_data(i) {
                                row.added = a.to_string().into();
                                row.removed = r.to_string().into();
                                files_model.set_row_data(i, row);
                            }
                        }
                    }
                }
            },
        ))
    };
    let show_file: Rc<dyn Fn(Option<usize>)> = {
        let state = state.clone();
        let worker = worker.clone();
        let pane = pane.clone();
        let selecting = selecting.clone();
        let pending = pending.clone();
        let files_refresh = files_refresh.clone();
        let weak = dlg.as_weak();
        Rc::new(move |current| {
            if selecting.get() {
                return;
            }
            if pending.get() {
                // The list still shows the previous selection's files: load
                // the new selection again, keeping the picked file (by path)
                // and the current options. A file request built from the old
                // pair would supersede it and leave the old files showing.
                let reload = files_refresh.borrow().as_ref().and_then(Weak::upgrade);
                if let Some(reload) = reload {
                    reload();
                }
                return;
            }
            let Some(i) = current else {
                pane.clear();
                return;
            };
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            let (Some(pair), Some(f)) = (st.pair.clone(), st.files.get(i)) else {
                return;
            };
            let trace = Trace::start("log file");
            trace.stage("selection");
            worker.submit(LogWork::File(FileReqData {
                pair,
                old_path: f.old_path.clone().unwrap_or_else(|| f.path.clone()),
                path: f.path.clone(),
                opts: crate::diffpane::pane_options(&d, diff::DiffOptions::default()),
                trace,
            }));
        })
    };
    {
        // Weak: `show_file` holds the selection worker, whose results hold
        // the file list. The diff pane's options callback keeps it alive.
        let show_file = Rc::downgrade(&show_file);
        files_menu.set_on_current(move |current| {
            if let Some(show_file) = show_file.upgrade() {
                show_file(current);
            }
        });
    }
    {
        // The pane toolbar's whitespace/case choices: diff the file again.
        let files_menu = files_menu.clone();
        dlg.global::<DiffPane>()
            .on_options_changed(move || show_file(files_menu.current_row()));
    }
    {
        let pane = pane.clone();
        let step = move |step: i32| {
            if step < 0 {
                pane.previous_change();
            } else {
                pane.next_change();
            }
        };
        let step2 = step.clone();
        dlg.on_change_step(step);
        dlg.global::<FileListBridge>().on_change_step(move |_, s| {
            step2(s);
            true
        });
    }

    let ref_history_key = format!(r"History\LogRefs\{wd_key}");
    let ref_history = Rc::new(RefCell::new(settings.history(&ref_history_key, "ref")));

    // The Gravatar picture of the single selected commit's author, fetched on
    // its own worker only while View > Gravatar is checked.
    let gravatar: Rc<ShowGravatar> = {
        let template = settings
            .get("GravatarUrl")
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .unwrap_or(crate::gravatar::DEFAULT_URL)
            .to_owned();
        let md5 = settings.bool("GravatarUseMD5", false);
        let weak = dlg.as_weak();
        let picture_worker = Rc::new(LatestWorker::spawn(
            || (),
            move |_: &mut (), email: String, emit: &Emit<Option<SharedPixelBuffer<Rgba8Pixel>>>| {
                let picture = crate::gravatar::fetch(&email, &template, md5, &|| emit.is_stale());
                emit.send(picture);
            },
            move |picture: Option<SharedPixelBuffer<Rgba8Pixel>>| {
                if let Some(d) = weak.upgrade() {
                    d.set_gravatar(picture.map(slint::Image::from_rgba8).unwrap_or_default());
                }
            },
        ));
        // The email asked for last; the same one is not fetched again.
        let asked: Rc<RefCell<Option<String>>> = Rc::default();
        Rc::new(move |d: &LogDialog, e: Option<&LogEntry>| {
            let email = e
                .filter(|e| d.get_show_gravatar() && !is_wc(e))
                .map(|e| e.author.email.trim().to_owned())
                .filter(|m| !m.is_empty());
            let mut asked = asked.borrow_mut();
            if email == *asked {
                return;
            }
            match &email {
                // While a new picture loads, the previous one stays.
                Some(m) => picture_worker.submit(m.clone()),
                None => {
                    picture_worker.cancel();
                    d.set_gravatar(slint::Image::default());
                }
            }
            *asked = email;
        })
    };
    {
        let state = state.clone();
        let gravatar = gravatar.clone();
        let weak = dlg.as_weak();
        dlg.on_gravatar_toggled(move || {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            let e = (st.sel.len() == 1)
                .then(|| st.sel.current().and_then(|c| st.entry(c)))
                .flatten();
            gravatar(&d, e);
        });
    }

    // Reflects the selection in the model, shows the current row's details
    // and asks the worker for the selection's files and diff.
    let show_selection = {
        let state = state.clone();
        let files_model = files_model.clone();
        let rows_model = rows_model.clone();
        let weak = dlg.as_weak();
        let menu_cache = menu_cache.clone();
        let files_menu = files_menu.clone();
        let worker = worker.clone();
        let pane = pane.clone();
        let pending = pending.clone();
        let details = details.clone();
        let path_filter = path_filter.clone();
        let gravatar = gravatar.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            menu_cache.invalidate();
            let trace = Trace::start("log select");
            let changed = {
                let mut st = state.borrow_mut();
                let changed = st.shown.changed_rows(&st.sel);
                st.shown = st.sel.clone();
                changed
            };
            // The model reads the state, so it is not borrowed here.
            for r in changed {
                rows_model.row_changed(r);
            }
            let mut st = state.borrow_mut();
            let current = st.sel.current();
            d.set_current_row(current.map_or(-1, |c| c as i32));
            d.set_message_menu_enabled(st.sel.len() == 1);
            if let Some(id) = current.and_then(|c| st.entry(c)).map(|e| e.id.clone())
                && st.history.back() != Some(&id)
            {
                if st.history.len() >= SELECTION_HISTORY_MAX {
                    st.history.pop_front();
                }
                st.history.push_back(id);
            }
            let Some(e) = current.and_then(|c| st.entry(c).cloned()) else {
                details.clear(&d);
                gravatar(&d, None);
                files_model.set_vec(Vec::new());
                st.files.clear();
                st.merge_paths.clear();
                st.changes = None;
                st.pair = None;
                d.set_files_note("".into());
                d.set_info_text(info_text(&st).into());
                drop(st);
                worker.cancel();
                pending.set(false);
                pane.clear();
                files_menu.set_current_version(None);
                files_menu.after_rebuild();
                return;
            };
            // Notes arrive with the files.
            details.show(&d, &e, None, None, None);
            gravatar(&d, (st.sel.len() == 1).then_some(&e));
            trace.stage("selection");
            let picked = compact_picked(&st.sel, |r| st.entry(r));
            let keep_file = files_menu
                .current_row()
                .and_then(|i| st.files.get(i))
                .map(|f| f.path.clone());
            let merge = match st
                .sel
                .rows()
                .filter_map(|r| st.entry(r))
                .collect::<Vec<_>>()[..]
            {
                [e] if e.parents.len() > 1 && !is_wc(e) => Some(e.id.clone()),
                _ => None,
            };
            let req = LogReq {
                picked,
                merge,
                toggled: st.sel.toggled(),
                contiguous: st.sel.is_contiguous(),
                head: st.head.clone(),
                keep_file,
                opts: crate::diffpane::pane_options(&d, diff::DiffOptions::default()),
                describe: show_describe,
                unrelated: Unrelated {
                    mode: hide_paths(&d),
                    filter: if st.sel.len() == 1 && !d.get_whole_project() {
                        path_filter.clone()
                    } else {
                        Arc::default()
                    },
                },
                unversioned: d.get_show_unversioned(),
                rev_count: show_rev_no
                    && current
                        .and_then(|c| st.graph.get(c))
                        .is_some_and(|g| g.node == 0),
                trace,
            };
            drop(st);
            pending.set(true);
            worker.submit(LogWork::Selection(req));
        })
    };
    {
        let refresh: Rc<dyn Fn()> = show_selection.clone();
        *files_refresh.borrow_mut() = Some(Rc::downgrade(&refresh));
    }

    // Installs the visible entries of history load `load`: a pending load
    // becomes the current one first; a result for any other load is
    // dropped. `filtering`: a filter text is set (no graph is drawn);
    // `error`: the invalid regular expression's message.
    let install: Rc<Install> = {
        let state = state.clone();
        let rows_model = rows_model.clone();
        let weak = dlg.as_weak();
        let menu_cache = menu_cache.clone();
        let show_selection = show_selection.clone();
        Rc::new(move |load, visible, filtering, error| {
            let Some(d) = weak.upgrade() else { return };
            let labels = labels_of(&d);
            let mut st = state.borrow_mut();
            if let Some(p) = st.pending.take_if(|p| p.load == load) {
                st.entries = p.entries;
                st.graph = p.graph;
                st.head = p.head;
                st.repo_state = p.repo_state;
                st.installed = p.load;
                if !st.fetching {
                    d.set_loading(false);
                }
            } else if load != st.installed {
                return;
            }
            // Without filter text every entry is visible, so the loaded
            // graph fits; a filtered list draws no graph. "Follow renames"
            // hides the Graph column, as upstream's `Refresh` does.
            let follow = d.get_follow_renames();
            let graph: &[GraphRow] = if filtering { &[] } else { &st.graph };
            d.set_graph_width(if follow { 0.0 } else { graph_width(graph) });
            rows_model
                .row_height
                .set(d.global::<crate::Theme>().get_row_height());
            st.draw_graph = !filtering && !follow;
            st.labels = labels;
            st.visible = visible;
            st.sel = Selection::default();
            st.shown = Selection::default();
            menu_cache.invalidate();
            d.set_info_text(
                match error {
                    Some(err) => format!("Invalid regular expression: {err}"),
                    None => info_text(&st),
                }
                .into(),
            );
            let after = st.after;
            // The model reads the state; release it first.
            drop(st);
            rows_model.reset();
            let row = match after {
                After::SelectFirst => 0,
                After::RestoreRow => {
                    let st = state.borrow();
                    let target = st.highlight.clone().or(st.head.clone());
                    target
                        .and_then(|t| {
                            st.visible.iter().position(|&i| {
                                !st.entries[i].id.is_empty() && st.entries[i].id.starts_with(&t)
                            })
                        })
                        .unwrap_or(0)
                }
            };
            if !state.borrow().visible.is_empty() {
                state.borrow_mut().sel.select_only(row);
            }
            show_selection();
        })
    };

    // A non-empty filter runs on its own worker; only the newest request's
    // result reaches the list.
    let filter_worker: Rc<LatestWorker<FilterWork>> = {
        let install = install.clone();
        Rc::new(LatestWorker::spawn(
            || None::<ExtraCache>,
            filter_work,
            move |msg: FilterMsg| install(msg.load, msg.visible, true, None),
        ))
    };

    // Filters the newest entries (a pending load's, else the shown ones)
    // with the controls' filter, then runs `after`. An empty text or an
    // invalid regular expression installs at once; any other text filters on
    // the worker while the list keeps its rows.
    let request_filter: Rc<dyn Fn(After)> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let install = install.clone();
        let filter_worker = filter_worker.clone();
        let workdir = workdir.clone();
        Rc::new(move |after| {
            let Some(d) = weak.upgrade() else { return };
            let filter = LogFilter {
                text: d.get_filter_text().to_string(),
                fields: filter_fields(&d, 0),
                case_sensitive: d.get_filter_case(),
                regex: d.get_filter_regex(),
            };
            let matcher = filter.matcher();
            d.set_filter_error(matcher.is_err());
            let keep_extra = filter.fields.paths || filter.fields.notes || filter.fields.tag_info;
            let (load, entries) = {
                let mut st = state.borrow_mut();
                st.after = after;
                match &st.pending {
                    Some(p) => (p.load, p.entries.clone()),
                    None => (st.installed, st.entries.clone()),
                }
            };
            match matcher {
                Ok(None) => {
                    filter_worker.submit(FilterWork::Idle { load, keep_extra });
                    install(load, (0..entries.len()).collect(), false, None);
                }
                Err(err) => {
                    filter_worker.submit(FilterWork::Idle { load, keep_extra });
                    let wc = entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| is_wc(e))
                        .map(|(i, _)| i)
                        .collect();
                    install(load, wc, true, Some(err));
                }
                Ok(Some(matcher)) => {
                    d.set_info_text("Filtering...".into());
                    filter_worker.submit(FilterWork::Filter {
                        load,
                        entries,
                        matcher,
                        workdir: workdir.clone(),
                    });
                }
            }
        })
    };

    // History loads on its own worker thread. A newer reload makes the
    // running walk stop at its next cancel check, and only the newest
    // load's result is applied.
    let history_worker: Rc<LatestWorker<HistoryReq>> = {
        let state = state.clone();
        let request_filter = request_filter.clone();
        let weak = dlg.as_weak();
        let marks = marks.clone();
        let columns = columns.clone();
        let columns_model = columns_model.clone();
        Rc::new(LatestWorker::spawn(
            || (),
            |_: &mut (), req: HistoryReq, emit: &Emit<HistoryMsg>| match load_history(req, &|| {
                emit.is_stale()
            }) {
                Ok(msg) => emit.send(msg),
                Err(koopagit_core::Error::Cancelled) => {}
                Err(e) => emit.send(HistoryMsg::Failed(e.to_string())),
            },
            move |msg: HistoryMsg| {
                let Some(d) = weak.upgrade() else { return };
                // Only the newest load's message arrives.
                state.borrow_mut().fetching = false;
                match msg {
                    HistoryMsg::Loaded {
                        entries,
                        head,
                        repo_state,
                        graph,
                        bugtraq,
                        upstreams,
                    } => {
                        // The working tree changes between loads; commits do not.
                        marks.borrow_mut().known.remove("");
                        if let Some(b) = bugtraq {
                            let mut cs = columns.borrow_mut();
                            let available = Availability {
                                bug_id: b.has_bug_id_column(),
                                ..cs.available()
                            };
                            cs.set_available(available);
                            show_columns(&d, &cs, &columns_model);
                            state.borrow_mut().bugtraq = Some(*b);
                        }
                        // The loaded history waits for its filter result, so
                        // `visible` never indexes into the wrong entries.
                        {
                            let mut st = state.borrow_mut();
                            (st.upstreams, st.single_remote) = *upstreams;
                            st.load += 1;
                            st.pending = Some(PendingLoad {
                                load: st.load,
                                entries: Arc::new(entries),
                                graph,
                                head,
                                repo_state,
                            });
                        }
                        request_filter(After::RestoreRow);
                    }
                    HistoryMsg::Failed(e) => {
                        d.set_loading(false);
                        d.set_notice_error(true);
                        d.set_notice_text(e.into());
                        d.set_notice_buttons(ModelRc::default());
                    }
                }
            },
        ))
    };

    // (Re)loads history on the history worker.
    let reload: Rc<dyn Fn()> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let setup = setup.clone();
        let files_menu = files_menu.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let mode = state.borrow().mode.clone();
            let (since, until) =
                logtools::date_range(d.get_date_from().as_str(), d.get_date_to().as_str());
            let range = match &mode {
                RefMode::Range(r) => Some(r.clone()),
                RefMode::Head => setup.range.clone(),
                _ => None,
            };
            // `--follow` needs the file's path: not with "Show Whole Project".
            let follow =
                d.get_follow_renames() && setup.file_log.is_some() && !d.get_whole_project();
            // The file list's log entries pass the range the history shows.
            files_menu.set_displayed_range(range.clone());
            let options = LogOptions {
                all_branches: mode == RefMode::All,
                first_parent: d.get_first_parent(),
                no_merges: d.get_no_merges(),
                follow,
                full_history: d.get_full_history(),
                order,
                mailmap,
                paths: if d.get_whole_project() {
                    Vec::new()
                } else {
                    setup.rel.clone()
                },
                limit: match setup.limit {
                    LogLimit::Commits(n) => Some(n),
                    _ => None,
                },
                range,
                since,
                until,
                revs: mode.revs(),
            };
            let with_wc = setup.include_wc
                && matches!(mode, RefMode::Head | RefMode::All)
                && (setup.range.is_none() || matches!(mode, RefMode::All))
                && until.is_none();
            d.set_loading(true);
            state.borrow_mut().fetching = true;
            history_worker.submit(HistoryReq {
                workdir: setup.workdir.clone(),
                options,
                with_wc,
                show_filter: show_filter_of(d.get_show_filter()),
                labels: labels_of(&d),
                // Until a load has delivered it: a stale load's result
                // is dropped, with its `bugtraq.*`.
                bugtraq: state.borrow().bugtraq.is_none(),
                symbolize,
            });
        })
    };

    let actions = Rc::new(LogActions {
        workdir: workdir.clone(),
        file: file_log.clone(),
        log_path: ctx
            .paths
            .first()
            .cloned()
            .unwrap_or_else(|| workdir.clone()),
        date: Some(date_format),
        reload: reload.clone(),
        find: {
            let weak = dlg.as_weak();
            Rc::new(move || {
                if let Some(d) = weak.upgrade() {
                    d.invoke_focus_filter();
                }
            })
        },
        show_text: {
            let weak = dlg.as_weak();
            Rc::new(move |text: String| {
                if let Some(d) = weak.upgrade() {
                    d.set_copy_text(text.into());
                }
            })
        },
        reflog: false,
        copy_generation: Rc::default(),
    });

    {
        let reload = reload.clone();
        dlg.on_refresh(move || reload());
    }
    {
        // `LOGFILTER_TIMER`: typing and the filter options wait for a pause
        // before the list is filtered; Enter, Escape and an empty text filter
        // at once.
        let timer = Rc::new(slint::Timer::default());
        {
            let request_filter = request_filter.clone();
            let timer = timer.clone();
            dlg.on_filter_changed(move || {
                timer.stop();
                request_filter(After::SelectFirst);
            });
        }
        let request_filter = request_filter.clone();
        let mut settings = settings.clone();
        // The options as last saved, or as the command line set them:
        // written when they change, as upstream's `OnClickedInfoIcon` does,
        // never while typing.
        let saved = std::cell::Cell::new((dlg.get_filter_regex(), dlg.get_filter_case()));
        let weak = dlg.as_weak();
        dlg.on_filter_edited(move || {
            let Some(d) = weak.upgrade() else { return };
            // Only the option that changed is written, so a `/findregex`
            // or `/findtext` choice is not saved by a click on the other.
            let options = (d.get_filter_regex(), d.get_filter_case());
            let last = saved.get();
            if options != last {
                if options.0 != last.0 {
                    settings.set_bool("UseRegexFilter", options.0);
                }
                if options.1 != last.1 {
                    settings.set_bool("FilterCaseSensitively", options.1);
                }
                let _ = settings.save();
                saved.set(options);
            }
            if d.get_filter_text().is_empty() {
                timer.stop();
                request_filter(After::SelectFirst);
            } else {
                let request_filter = request_filter.clone();
                timer.start(
                    slint::TimerMode::SingleShot,
                    std::time::Duration::from_millis(FILTER_DELAY_MS),
                    move || request_filter(After::SelectFirst),
                );
            }
        });
    }
    {
        // The filter menu's fields: every choice writes `SelectedLogFilters`
        // at once, keeping the bits no field shows, then filters as
        // `filter-edited` does.
        let settings = Rc::new(RefCell::new(settings.clone()));
        let save_fields: Rc<SaveFields> = {
            let other = filter_other_bits.clone();
            Rc::new(move |d, fields| {
                set_filter_fields(d, fields);
                other.set(fields.other_bits);
                let mut s = settings.borrow_mut();
                s.set("SelectedLogFilters", fields.bits());
                let _ = s.save();
                drop(s);
                d.invoke_filter_edited();
            })
        };
        {
            let weak = dlg.as_weak();
            let other = filter_other_bits.clone();
            let save_fields = save_fields.clone();
            dlg.on_filter_field_clicked(move || {
                let Some(d) = weak.upgrade() else { return };
                save_fields(&d, filter_fields(&d, other.get()));
            });
        }
        {
            let weak = dlg.as_weak();
            let other = filter_other_bits.clone();
            let save_fields = save_fields.clone();
            dlg.on_filter_toggle_fields(move || {
                let Some(d) = weak.upgrade() else { return };
                save_fields(&d, filter_fields(&d, other.get()).toggled());
            });
        }
        let weak = dlg.as_weak();
        dlg.on_filter_all_fields(move || {
            let Some(d) = weak.upgrade() else { return };
            save_fields(&d, FilterFields::from_bits(FilterFields::ALL_BITS));
        });
    }
    // View > Hide/Gray Unrelated Changed Paths and Show Unversioned Files
    // reload the selection's file list.
    {
        let show_selection = show_selection.clone();
        dlg.on_view_files_changed(move || show_selection());
    }
    {
        // Labels change which ref chips a row shows; with Compressed Graph
        // or labeled commits only they also choose the rows
        // (`HandleShowLabels`), so the history reloads.
        let rows_model = rows_model.clone();
        let show_selection = show_selection.clone();
        let state = state.clone();
        let reload = reload.clone();
        let weak = dlg.as_weak();
        dlg.on_labels_changed(move || {
            let Some(d) = weak.upgrade() else { return };
            state.borrow_mut().labels = labels_of(&d);
            if show_filter_of(d.get_show_filter()) != ShowFilter::All {
                reload();
                return;
            }
            rows_model.reset();
            show_selection();
        });
    }
    {
        let state = state.clone();
        let show_selection = show_selection.clone();
        dlg.on_row_pressed(move |row, toggle, range| {
            state
                .borrow_mut()
                .sel
                .click(row as usize, Mods { toggle, range });
            show_selection();
        });
    }
    {
        let state = state.clone();
        let show_selection = show_selection.clone();
        dlg.on_key_move(move |delta, extend| {
            let len = state.borrow().visible.len();
            state.borrow_mut().sel.step(delta as isize, len, extend);
            show_selection();
        });
    }
    {
        let state = state.clone();
        let show_selection = show_selection.clone();
        dlg.on_select_all(move || {
            let len = state.borrow().visible.len();
            state.borrow_mut().sel.select_all(len);
            show_selection();
        });
    }
    {
        let state = state.clone();
        let workdir = workdir.clone();
        let settings = settings.clone();
        dlg.on_file_activated(move |i| {
            let st = state.borrow();
            // A range or two commits: the two-revision diff of the pair.
            if st.sel.len() > 1
                && let (Some(pair), Some(f)) = (
                    &st.pair,
                    st.changes.as_ref().and_then(|c| c.get(i as usize)),
                )
            {
                let result = Repo::discover(&workdir)
                    .map_err(Into::into)
                    .and_then(|repo| {
                        crate::filediff::do_diff(
                            &repo,
                            &settings,
                            &pair.base.rev(),
                            &pair.target.rev(),
                            f,
                            false,
                        )
                    });
                if let Err(e) = result {
                    crate::msgbox::ask_async("KoopaGit", &e.to_string(), &["OK"], |_| {});
                }
                return;
            }
            let (Some(e), Some(f)) = (
                st.sel.current().and_then(|c| st.entry(c)),
                st.files.get(i as usize),
            ) else {
                return;
            };
            let inv = Invocation::new("diff").with_paths([workdir.join(&f.path)]);
            let inv = if is_wc(e) {
                inv
            } else {
                inv.with("startrev", logactions::parent(e, 1))
                    .with("endrev", e.id.clone())
            };
            spawn_launcher(&inv);
        });
    }

    // Row context menu: right-clicking an unselected row selects only it.
    {
        let state = state.clone();
        let menu_cache = menu_cache.clone();
        let show_selection = show_selection.clone();
        let setup = setup.clone();
        dlg.on_row_menu(move |row| -> ModelRc<MenuBlock> {
            let r = row as usize;
            let changed = {
                let mut st = state.borrow_mut();
                if st.sel.contains(r) {
                    false
                } else {
                    st.sel.right_click(r);
                    true
                }
            };
            if changed {
                menu_cache.invalidate();
                // Update the highlight after the menu has been built.
                let show = show_selection.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || show());
            }
            let st = state.borrow();
            menu_cache.get(row, || log_menu::build(&menu_input(&st, &setup)))
        });
    }
    {
        let state = state.clone();
        let actions = actions.clone();
        dlg.on_menu_action(move |_row, id| {
            let Some((action, k)) = log_menu::decode(id) else {
                return;
            };
            let sel = state.borrow().selected_entries();
            actions.run(action, k, &sel);
        });
    }
    {
        let state = state.clone();
        let actions = actions.clone();
        dlg.on_row_activated(move |row| {
            if !diff_by_double_click {
                return;
            }
            let e = state.borrow().entry(row as usize).cloned();
            if let Some(e) = e {
                actions.run(LogAction::CompareWithPrevious, 1, &[e]);
            }
        });
    }
    // Keyboard (LogDlg.cpp PreTranslateMessage): Ctrl+C copies the selected
    // commits, Ctrl+V jumps to a pasted hash, Escape closes without OK.
    {
        let state = state.clone();
        let actions = actions.clone();
        dlg.on_copy_selection(move || {
            let sel = state.borrow().selected_entries();
            actions.run(LogAction::CopyFull, 0, &sel);
        });
    }
    {
        let state = state.clone();
        let show_selection = show_selection.clone();
        let weak = dlg.as_weak();
        let min_len = settings.dword("ShortHashLengthForHyperLinkInLogMessage", 7) as usize;
        dlg.on_paste_hash(move || {
            let Some(text) = crate::clipboard::text() else {
                return;
            };
            let Some(prefix) = logtools::pasted_hash(&text, min_len) else {
                return;
            };
            let target = {
                let st = state.borrow();
                let Some(cur) = st.sel.current() else { return };
                let ids: Vec<&str> = st
                    .visible
                    .iter()
                    .map(|&i| st.entries[i].id.as_str())
                    .collect();
                logtools::find_hash(&ids, cur, prefix)
            };
            match target {
                Some(t) => {
                    state.borrow_mut().sel.select_only(t);
                    show_selection();
                }
                None => {
                    if let Some(d) = weak.upgrade() {
                        d.set_notice_error(false);
                        d.set_notice_text("No more revisions found.".into());
                        d.set_notice_buttons(ModelRc::new(VecModel::from(vec![
                            SharedString::from("OK"),
                        ])));
                    }
                }
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }

    // Ref label menu (LogDlg.cpp:1368-1456), built once per open: the menu
    // asks for its model once per block.
    let ref_menu_cache = Rc::new(MenuCache::default());
    {
        let ref_menu_cache = ref_menu_cache.clone();
        dlg.on_ref_menu_opening(move || ref_menu_cache.invalidate());
    }
    {
        let ref_history = ref_history.clone();
        let workdir = workdir.clone();
        let weak = dlg.as_weak();
        dlg.on_ref_menu(move || {
            // `--follow` does not work with all branches (LogDlg.cpp:1386).
            let all_ok = !weak.upgrade().is_some_and(|d| d.get_follow_renames());
            ref_menu_cache.get(0, || {
                let fetch_head = Git::new(&workdir)
                    .output(["rev-parse", "--verify", "--quiet", "FETCH_HEAD"])
                    .is_ok_and(|o| o.success());
                let branch = Repo::discover_including_bare(&workdir)
                    .ok()
                    .and_then(|r| r.current_branch().ok().flatten());
                let mut m = Menu::new();
                m.raw(1, "Browse References", true);
                m.raw(
                    2,
                    match &branch {
                        Some(b) => format!("HEAD -> \"{b}\""),
                        None => "HEAD".to_owned(),
                    },
                    true,
                );
                m.raw(3, "FETCH_HEAD", fetch_head);
                m.raw(4, "All", all_ok);
                m.raw(5, "All basic refs", all_ok);
                m.raw(6, "All local branches", all_ok);
                m.sep();
                for (k, h) in ref_history.borrow().iter().enumerate() {
                    let label = if h.chars().count() > 150 {
                        format!("{}...", h.chars().take(150).collect::<String>())
                    } else {
                        h.clone()
                    };
                    m.raw(7 + k as i32, label, true);
                }
                m.finish()
            })
        });
    }
    // Switches the shown refs; a single range goes into the ref history.
    let apply_mode: Rc<dyn Fn(RefMode)> = {
        let state = state.clone();
        let reload = reload.clone();
        let weak = dlg.as_weak();
        let ref_history = ref_history.clone();
        let workdir = workdir.clone();
        let settings = RefCell::new(settings.clone());
        let ref_history_key = ref_history_key.clone();
        Rc::new(move |mode| {
            let Some(d) = weak.upgrade() else { return };
            if let RefMode::Range(r) = &mode {
                let mut s = settings.borrow_mut();
                s.push_history(&ref_history_key, "ref", r, 5);
                let _ = s.save();
                *ref_history.borrow_mut() = s.history(&ref_history_key, "ref");
            }
            let branch = Repo::discover_including_bare(&workdir)
                .ok()
                .and_then(|r| r.current_branch().ok().flatten());
            d.set_ref_label(mode.label(branch.as_deref()).into());
            d.set_all_branches_state(all_branches_state(&mode));
            state.borrow_mut().mode = mode;
            reload();
        })
    };
    // Leaves the all-branch modes for HEAD (or the command line's range),
    // showing it in the ref label as the Log started.
    let show_head: Rc<dyn Fn(&LogDialog)> = {
        let state = state.clone();
        let workdir = workdir.clone();
        let range = range.clone().filter(|_| explicit_range);
        Rc::new(move |d| {
            let label = match &range {
                Some(r) => r.clone(),
                None => {
                    let branch = Repo::discover_including_bare(&workdir)
                        .ok()
                        .and_then(|r| r.current_branch().ok().flatten());
                    RefMode::Head.label(branch.as_deref())
                }
            };
            d.set_ref_label(label.into());
            d.set_all_branches_state(0);
            state.borrow_mut().mode = RefMode::Head;
        })
    };
    // OnBnClickedFollowRenames: following leaves every all-branch mode.
    {
        let state = state.clone();
        let reload = reload.clone();
        let show_head = show_head.clone();
        let weak = dlg.as_weak();
        dlg.on_follow_renames_toggled(move || {
            let Some(d) = weak.upgrade() else { return };
            let all = matches!(
                state.borrow().mode,
                RefMode::All | RefMode::LocalBranches | RefMode::BasicRefs
            );
            if d.get_follow_renames() && all {
                show_head(&d);
            }
            reload();
        });
    }
    // OnBnClickedAllBranch: the box's new state picks the mode, which is
    // saved at once so Logs opened afterwards start the same way.
    {
        let state = state.clone();
        let reload = reload.clone();
        let weak = dlg.as_weak();
        let settings = RefCell::new(settings.clone());
        let all_key = all_key.clone();
        dlg.on_all_branches_toggled(move |checked| {
            let Some(d) = weak.upgrade() else { return };
            if checked == 1 {
                d.set_ref_label(RefMode::All.label(None).into());
                state.borrow_mut().mode = RefMode::All;
            } else {
                show_head(&d);
            }
            let mut s = settings.borrow_mut();
            s.set(&all_key, all_branch_setting(&state.borrow().mode));
            let _ = s.save();
            drop(s);
            reload();
        });
    }
    // OnBnClickedBrowseRef (LogDlg.cpp:3271): pick a ref, starting at the
    // shown range, and show its log.
    let browse_refs: Rc<dyn Fn()> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let workdir = workdir.clone();
        Rc::new(move || {
            let initial = match &state.borrow().mode {
                RefMode::Range(r) => r.clone(),
                _ => "HEAD".to_owned(),
            };
            let inv = Invocation::new("refbrowse")
                .with_paths([workdir.clone()])
                .with("rev", initial);
            let weak = weak.clone();
            crate::pick::launcher_picker(inv, move |full| {
                if let Some(d) = weak.upgrade() {
                    d.invoke_ref_picked(full.into());
                }
            });
        })
    };
    {
        let apply_mode = apply_mode.clone();
        dlg.on_ref_picked(move |full| apply_mode(RefMode::Range(full.to_string())));
    }
    {
        let ref_history = ref_history.clone();
        let browse_refs = browse_refs.clone();
        dlg.on_ref_menu_action(move |id| {
            let mode = match id {
                1 => return browse_refs(),
                2 => RefMode::Head,
                3 => RefMode::Range("FETCH_HEAD".into()),
                4 => RefMode::All,
                5 => RefMode::BasicRefs,
                6 => RefMode::LocalBranches,
                k => match ref_history.borrow().get((k - 7) as usize) {
                    Some(r) => RefMode::Range(r.clone()),
                    None => return,
                },
            };
            apply_mode(mode);
        });
    }
    dlg.on_browse_refs(move || browse_refs());

    // From date menu (LogDlg.cpp:1458-1533).
    {
        let scale = settings.dword(keys::NUMBER_OF_LOGS_SCALE, 0);
        let n = settings.dword(keys::NUMBER_OF_LOGS, 1);
        dlg.on_from_menu(move || {
            let mut m = Menu::new();
            m.raw(1, "No limitation", true);
            if scale >= 2 && n > 0 {
                let unit = match scale {
                    2 => "commit(s)",
                    3 => "year(s)",
                    4 => "month(s)",
                    _ => "week(s)",
                };
                m.sep();
                m.raw(2, format!("Last {n} {unit}"), true);
            }
            m.sep();
            m.raw(3, "Configure default", true);
            to_model(&m.finish())
        });
    }
    {
        let weak = dlg.as_weak();
        let reload = reload.clone();
        let workdir = workdir.clone();
        let scale = settings.dword(keys::NUMBER_OF_LOGS_SCALE, 0);
        let n = settings.dword(keys::NUMBER_OF_LOGS, 1);
        dlg.on_from_menu_action(move |id| {
            let Some(d) = weak.upgrade() else { return };
            match id {
                1 => {
                    d.set_date_from("".into());
                    d.set_date_to("".into());
                    reload();
                }
                2 => {
                    if let LogLimit::Since(t) =
                        history::limit_from_scale(scale, n, crate::format::now())
                    {
                        d.set_date_from(logtools::format_ymd(t).into());
                    }
                    reload();
                }
                3 => spawn_launcher(
                    &Invocation::new("settings")
                        .with_paths([workdir.clone()])
                        .with("page", "dialog"),
                ),
                _ => {}
            }
        });
    }

    // Message pane menu (LogDlg.cpp:1535-1590). Id 1 (Copy) is handled in Slint.
    {
        let state = state.clone();
        dlg.on_message_menu(move |has_selection| {
            let st = state.borrow();
            let real_commit = st.sel.len() == 1
                && st
                    .sel
                    .current()
                    .and_then(|c| st.entry(c))
                    .is_some_and(|e| !is_wc(e));
            match message_menu(st.sel.len(), real_commit, has_selection) {
                Some(m) => to_model(&m.finish()),
                None => ModelRc::default(),
            }
        });
    }
    {
        let state = state.clone();
        let actions = actions.clone();
        let weak = dlg.as_weak();
        let details = details.clone();
        dlg.on_message_menu_action(move |id| {
            let Some(d) = weak.upgrade() else { return };
            match id {
                2 => {
                    // Copied text never has the asterisk prefix.
                    let text = details.plain.borrow().clone();
                    if !crate::clipboard::copy(&text) {
                        d.set_copy_text(text.into());
                    }
                }
                3 => {
                    let sel = state.borrow().selected_entries();
                    actions.run(LogAction::EditNote, 0, &sel);
                }
                _ => {}
            }
        });
    }

    // Jump bar.
    {
        let state = state.clone();
        let show_selection = show_selection.clone();
        let weak = dlg.as_weak();
        dlg.on_jump(move |up| {
            let Some(d) = weak.upgrade() else { return };
            let kind = d.get_jump_type().max(0) as usize;
            let text = d.get_jump_text().to_string().to_lowercase();
            let target = {
                let st = state.borrow();
                let Some(cur) = st.sel.current() else { return };
                if cur >= st.visible.len() {
                    return;
                }
                let rows: Vec<&LogEntry> = st.visible.iter().map(|&i| &st.entries[i]).collect();
                if !text.is_empty() && kind <= 1 {
                    // Email jumps with text: search for that text instead.
                    let hit = |e: &LogEntry| {
                        let mail = if kind == 0 {
                            &e.author.email
                        } else {
                            &e.committer.email
                        };
                        mail.to_lowercase().contains(&text)
                    };
                    if up {
                        (0..cur).rev().find(|&i| hit(rows[i]))
                    } else {
                        (cur + 1..rows.len()).find(|&i| hit(rows[i]))
                    }
                } else {
                    let hist: Vec<&str> = st.history.iter().map(String::as_str).collect();
                    logtools::jump(&rows, cur, kind, up, &hist)
                }
            };
            match target {
                Some(t) => {
                    state.borrow_mut().sel.select_only(t);
                    show_selection();
                }
                None => {
                    d.set_notice_error(false);
                    d.set_notice_text("No matching revision found.".into());
                    d.set_notice_buttons(ModelRc::new(VecModel::from(vec![SharedString::from(
                        "OK",
                    )])));
                }
            }
        });
    }
    // The question the notice bar asks, if any.
    let question: Rc<std::cell::Cell<Option<Question>>> = Rc::default();
    {
        let weak = dlg.as_weak();
        let question = question.clone();
        let columns = columns.clone();
        let columns_model = columns_model.clone();
        let rows_model = rows_model.clone();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            // Another notice may have replaced the question; its buttons
            // do not answer it.
            let asked = d.get_notice_text() == RESET_COLUMNS_QUESTION;
            d.set_notice_text("".into());
            d.set_notice_buttons(ModelRc::default());
            if let (Some(Question::ResetColumns), 0, true) = (question.take(), i, asked) {
                let mut cs = columns.borrow_mut();
                *cs = ColumnState::defaults(cs.available());
                show_columns(&d, &cs, &columns_model);
                drop(cs);
                rows_model.reset();
            }
        });
    }
    // The header's column chooser, resizing and moving.
    {
        let columns = columns.clone();
        let columns_model = columns_model.clone();
        dlg.on_column_resized(move |pos, width| {
            let mut cs = columns.borrow_mut();
            let Some(&(c, _)) = cs.shown().get(pos as usize) else {
                return;
            };
            cs.set_width(c, width.max(0.0) as u32);
            let view = column_view(c, cs.width(c));
            drop(cs);
            // Only the width changes: the header cell being dragged stays.
            columns_model.set_row_data(pos as usize, view);
        });
    }
    {
        let weak = dlg.as_weak();
        let columns = columns.clone();
        dlg.on_column_drop(move |x, content| {
            let Some(d) = weak.upgrade() else { return -1 };
            let widths: Vec<Option<f32>> = columns
                .borrow()
                .shown()
                .iter()
                .map(|&(c, w)| match c {
                    LogColumn::Graph => Some(d.get_graph_width()),
                    LogColumn::Message => None,
                    _ => Some(w as f32),
                })
                .collect();
            drop_gap(&widths, content, x) as i32
        });
    }
    {
        let weak = dlg.as_weak();
        let columns = columns.clone();
        let columns_model = columns_model.clone();
        dlg.on_column_moved(move |from, gap| {
            let Some(d) = weak.upgrade() else { return };
            let (from, gap) = (from.max(0) as usize, gap.max(0) as usize);
            // The gap after the column itself is its own place.
            let to = if gap > from { gap - 1 } else { gap };
            let mut cs = columns.borrow_mut();
            cs.move_shown(from, to);
            show_columns(&d, &cs, &columns_model);
        });
    }
    {
        let weak = dlg.as_weak();
        let columns = columns.clone();
        let columns_model = columns_model.clone();
        let rows_model = rows_model.clone();
        dlg.on_column_chosen(move |id, shown| {
            let Some(d) = weak.upgrade() else { return };
            let Some(c) = LogColumn::from_index(id.max(0) as usize) else {
                return;
            };
            let mut cs = columns.borrow_mut();
            cs.set_shown(c, shown);
            show_columns(&d, &cs, &columns_model);
            drop(cs);
            // `row_data` fills the fields of the new set of columns.
            rows_model.reset();
        });
    }
    {
        let weak = dlg.as_weak();
        let question = question.clone();
        dlg.on_reset_columns(move || {
            let Some(d) = weak.upgrade() else { return };
            question.set(Some(Question::ResetColumns));
            d.set_notice_error(false);
            d.set_notice_text(RESET_COLUMNS_QUESTION.into());
            d.set_notice_buttons(ModelRc::new(VecModel::from(vec![
                SharedString::from("Yes"),
                SharedString::from("No"),
            ])));
        });
    }

    // Statistics: the changed paths are read on a worker, with progress in
    // the status line. Closing the Log drops the worker and its request.
    {
        let stats_worker: Rc<LatestWorker<StatsWork>> = {
            let weak = dlg.as_weak();
            let workdir = workdir.clone();
            Rc::new(LatestWorker::spawn(
                || (),
                |_: &mut (), req: StatsWork, emit: &Emit<StatsMsg>| {
                    stats_work(req, &|| emit.is_stale(), &mut |m| emit.send(m), EXTRA_CHUNK)
                },
                move |msg: StatsMsg| {
                    let Some(d) = weak.upgrade() else { return };
                    match msg {
                        StatsMsg::Progress { done, total } => d.set_statistics_progress(
                            format!("Collecting statistics... {done} of {total} commits").into(),
                        ),
                        StatsMsg::Done(s) => {
                            d.set_statistics_progress("".into());
                            if let Err(e) = show_statistics(&workdir, &s) {
                                eprintln!("koopagit: {e}");
                            }
                        }
                    }
                },
            ))
        };
        let state = state.clone();
        let workdir = workdir.clone();
        let weak = dlg.as_weak();
        dlg.on_statistics(move || {
            let Some(d) = weak.upgrade() else { return };
            if !d.get_statistics_progress().is_empty() {
                return;
            }
            let req = {
                let st = state.borrow();
                StatsWork {
                    entries: st.entries.clone(),
                    visible: st.visible.clone(),
                    workdir: workdir.clone(),
                }
            };
            let total = req
                .visible
                .iter()
                .filter(|&&i| req.entries.get(i).is_some_and(|e| !is_wc(e)))
                .count();
            d.set_statistics_progress(
                format!("Collecting statistics... 0 of {total} commits").into(),
            );
            stats_worker.submit(req);
        });
    }
    {
        let weak = dlg.as_weak();
        // `/outfile:<file>`: the dialog is a commit picker; OK writes the
        // selected commit's SHA-1 to the file (`LogCommand.cpp`).
        let outfile = ctx.invocation.get_path("outfile");
        let state = state.clone();
        dlg.on_ok(move || {
            if let Some(file) = &outfile {
                let st = state.borrow();
                let picked = st
                    .sel
                    .current()
                    .into_iter()
                    .chain(st.sel.rows())
                    .filter_map(|r| st.entry(r))
                    .map(|e| e.id.clone())
                    .find(|id| !id.is_empty() && id.chars().any(|c| c != '0'));
                if let Some(id) = picked
                    && let Err(e) = std::fs::write(file, format!("{id}\n"))
                {
                    eprintln!("koopagit: {e}");
                }
            }
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }

    reload();
    let state_for_finish = state.clone();
    let finish: Finish = Box::new(move |dlg: &LogDialog| {
        let state = state_for_finish;
        let labels_key = |k: &str| format!(r"LogDialog\{k}\{wd_key}");
        if !forced_whole {
            settings.set_bool(&whole_key, dlg.get_whole_project());
        }
        let mode = state.borrow().mode.clone();
        settings.set(&all_key, all_branch_setting(&mode));
        settings.set_bool(&labels_key("ShowTags"), dlg.get_show_tags());
        settings.set_bool(
            &labels_key("ShowLocalBranches"),
            dlg.get_show_local_branches(),
        );
        settings.set_bool(
            &labels_key("ShowRemoteBranches"),
            dlg.get_show_remote_branches(),
        );
        settings.set_bool(&labels_key("ShowOtherRefs"), dlg.get_show_other_refs());
        settings.set_bool(
            &format!(r"LogDialog\ShowGravatar\{wd_key}"),
            dlg.get_show_gravatar(),
        );
        // View > Show Unversioned Files shares the Commit dialog's key.
        settings.set_bool("AddBeforeCommit", dlg.get_show_unversioned());
        // `CColumnManager::WriteSettings` in `OnDestroy`.
        columns.borrow().write(&mut settings);
        let _ = settings.save();
    });
    Ok((dlg, finish))
}

/// Builds the menu input for the current selection.
fn menu_input(st: &State, setup: &Setup) -> LogMenuInput {
    let rows: Vec<&LogEntry> = st.visible.iter().map(|&i| &st.entries[i]).collect();
    let mut inp = menu_input_for(
        &rows,
        &st.sel,
        st.head.as_deref(),
        &st.repo_state,
        LogMask::default_log(),
    );
    inp.has_wc = !setup.bare;
    inp.file_log = setup.file_log.is_some();
    inp.shift = st.shift;
    inp
}

/// The log-menu input for `sel` over the list `rows` (top to bottom). Shared
/// by the Log dialog and the Sync dialog's commit lists.
pub fn menu_input_for(
    rows: &[&LogEntry],
    sel: &Selection,
    head: Option<&str>,
    rs: &RepoState,
    mask: LogMask,
) -> LogMenuInput {
    let picked: Vec<usize> = sel.to_vec();
    let chosen: Vec<&LogEntry> = picked
        .iter()
        .filter_map(|&r| rows.get(r).copied())
        .collect();
    // The subjects of the selected commits' parents, from one pass over the
    // rows that stops once every parent is found.
    let wanted: HashSet<&str> = chosen
        .iter()
        .flat_map(|e| e.parents.iter().map(String::as_str))
        .collect();
    let mut subjects: HashMap<&str, &str> = HashMap::with_capacity(wanted.len());
    for e in rows {
        if subjects.len() == wanted.len() {
            break;
        }
        if !is_wc(e) && wanted.contains(e.id.as_str()) {
            subjects.entry(e.id.as_str()).or_insert(e.subject.as_str());
        }
    }
    let selected: Vec<MenuCommit> = chosen
        .iter()
        .map(|e| MenuCommit {
            id: e.id.clone(),
            parent_labels: e
                .parents
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let subject = subjects.get(p.as_str()).copied().unwrap_or("");
                    log_menu::parent_label(k + 1, subject, p)
                })
                .collect(),
            refs: full_refs(e).into_iter().map(MenuRef::new).collect(),
            is_head: head == Some(e.id.as_str()),
            is_stash: e.refs.iter().any(|r| r.kind == RefKind::Stash),
            has_bisect_ref: e.refs.iter().any(|r| r.name.starts_with("refs/bisect/")),
            reflog_ref: None,
            rolled_up: false,
        })
        .collect();
    // `combine_ok` only asks about selected ids.
    let parent_of: HashMap<&str, &str> = chosen
        .iter()
        .filter_map(|e| e.parents.first().map(|p| (e.id.as_str(), p.as_str())))
        .collect();
    let sel_ids: Vec<&str> = selected.iter().map(|c| c.id.as_str()).collect();
    LogMenuInput {
        mask,
        contiguous: sel.is_contiguous(),
        bottom_selected: picked.last().is_some_and(|&r| r + 1 == rows.len()),
        combine_ok: head.is_some_and(|h| logtools::combine_ok(&sel_ids, &parent_of, h)),
        selected,
        current_branch: rs.branch.clone(),
        has_wc: true,
        merge_active: rs.merge_active,
        bisect_active: rs.bisect_active,
        stash_exists: rs.has_stash,
        has_submodules: rs.has_submodules,
        git_svn: rs.is_git_svn,
        file_log: false,
        cherry_pick_mode: false,
        rollup_possible: false,
        shift: false,
        reflog: false,
        rebase_row_started: false,
    }
}

/// `Showing %ld revision(s), from revision %s to revision %s - %ld revision(s)
/// selected, %ld file(s) selected`.
fn info_text(st: &State) -> String {
    let real: Vec<&LogEntry> = st
        .visible
        .iter()
        .map(|&i| &st.entries[i])
        .filter(|e| !is_wc(e))
        .collect();
    let short = |e: Option<&&LogEntry>| e.map(|e| e.id[..8].to_owned()).unwrap_or_default();
    format!(
        "Showing {} revision(s), from revision {} to revision {} - {} revision(s) selected, {} file(s) selected",
        real.len(),
        short(real.last()),
        short(real.first()),
        st.sel.len(),
        0
    )
}

fn show_statistics(workdir: &std::path::Path, s: &logtools::Statistics) -> DialogResult {
    let dlg = StatisticsDialog::new()?;
    dlg.set_dialog_title(crate::window_title(workdir, "Statistics").into());
    let row = |l: &str, v: String| StatRow {
        label: l.into(),
        value: v.into(),
    };
    dlg.set_summary(ModelRc::new(VecModel::from(vec![
        row("Number of weeks", s.weeks.to_string()),
        row("Number of authors", s.authors.to_string()),
        row("Total commits", s.commits.to_string()),
        row("Total file changes", s.files_changed.to_string()),
        row("Most active author", s.most_active_author.clone()),
        row("Commits/week (avg.)", s.avg_commits_per_week.to_string()),
        row("Commits/week (min.)", s.least_commits_per_week.to_string()),
        row("Commits/week (max.)", s.most_commits_per_week.to_string()),
    ])));
    dlg.set_per_author(ModelRc::new(VecModel::from(
        s.per_author
            .iter()
            .map(|(a, n)| row(a, n.to_string()))
            .collect::<Vec<_>>(),
    )));
    dlg.set_per_week(ModelRc::new(VecModel::from(
        s.per_week
            .iter()
            .map(|(w, n)| row(w, n.to_string()))
            .collect::<Vec<_>>(),
    )));
    let weak = dlg.as_weak();
    dlg.on_dismiss(move || {
        if let Some(d) = weak.upgrade() {
            let _ = d.hide();
        }
    });
    crate::window::prepare(&dlg);
    dlg.show()?;
    keep_alive(dlg);
    Ok(())
}

/// One history load: what `reload` read from the controls.
struct HistoryReq {
    workdir: PathBuf,
    options: LogOptions,
    with_wc: bool,
    /// Compressed Graph or labeled commits only.
    show_filter: ShowFilter,
    /// The ref labels shown (View ▸ Labels), which the show filter keeps.
    labels: LabelFilter,
    /// Read `bugtraq.*` (the first load).
    bugtraq: bool,
    /// Read the local branches' upstreams and the remotes
    /// (`SymbolizeRefNames`).
    symbolize: bool,
}

/// A finished history load.
enum HistoryMsg {
    Loaded {
        entries: Vec<LogEntry>,
        head: Option<String>,
        repo_state: RepoState,
        graph: Vec<GraphRow>,
        bugtraq: Option<Box<BugTraq>>,
        /// The local branches' upstreams, and the remote when there is one.
        upstreams: Box<(Upstreams, Option<String>)>,
    },
    Failed(String),
}

/// Reads history for `req` on the worker thread, with the working-tree row,
/// the Walk Behavior list filter, and the graph over the kept entries.
fn load_history(
    req: HistoryReq,
    cancelled: &dyn Fn() -> bool,
) -> koopagit_core::Result<HistoryMsg> {
    let repo = Repo::discover_including_bare(&req.workdir)?;
    let head = repo.head_id().ok().flatten();
    let repo_state = repo.state();
    let (name, email) = repo.user_identity();
    let mut entries = repo.log_cancellable(&req.options, cancelled)?;
    if req.with_wc
        && let Some(h) = &head
    {
        entries.insert(0, wc_entry(h, &name, &email));
    }
    let labels = req.labels;
    let (entries, graph_parents) =
        history::show_filter(entries, req.show_filter, head.as_deref(), &|k| {
            labels.shows(k)
        });
    let graph = history::graph(
        entries
            .iter()
            .zip(&graph_parents)
            .map(|(e, p)| (e.id.as_str(), p.as_slice())),
    );
    let (upstreams, single_remote) = if req.symbolize {
        let remotes = repo.remotes();
        let upstreams = repo
            .git()
            .run([
                "for-each-ref",
                "--format=%(refname)%00%(upstream)",
                "refs/heads",
            ])
            .map(|out| crate::logcolumns::parse_upstreams(&out, &remotes))
            .unwrap_or_default();
        let single = match remotes.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        };
        (upstreams, single)
    } else {
        Default::default()
    };
    Ok(HistoryMsg::Loaded {
        entries,
        head,
        repo_state,
        graph,
        bugtraq: req.bugtraq.then(|| Box::new(repo.bugtraq())),
        upstreams: Box::new((upstreams, single_remote)),
    })
}

/// The message pane's menu (LogDlg.cpp:1522-1590). Upstream opens it only when
/// exactly one row is selected.
fn message_menu(selected: usize, real_commit: bool, has_text_selection: bool) -> Option<Menu> {
    if selected != 1 {
        return None;
    }
    let mut m = Menu::new();
    m.raw(1, "Cop&y", has_text_selection);
    m.sep();
    m.raw(2, "Copy all information to clipboard", true);
    if real_commit {
        m.sep();
        m.raw(3, "Edit &Notes", true);
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_state() -> State {
        State {
            visible: Vec::new(),
            graph: Vec::new(),
            draw_graph: false,
            labels: LabelFilter::ALL,
            entries: Arc::default(),
            load: 0,
            installed: 0,
            fetching: false,
            pending: None,
            after: After::SelectFirst,
            head: None,
            files: Vec::new(),
            files_grayed: Vec::new(),
            files_numstat: HashMap::new(),
            merge_paths: HashSet::new(),
            pair: None,
            changes: None,
            sel: Selection::default(),
            shown: Selection::default(),
            history: VecDeque::new(),
            mode: RefMode::Head,
            repo_state: RepoState::default(),
            highlight: None,
            shift: false,
            bugtraq: None,
            upstreams: Upstreams::new(),
            single_remote: None,
        }
    }

    #[test]
    fn stats_and_diffs_find_their_rows_by_path_after_a_sort() {
        let pair = |c: &str| RevPair {
            base: Side::EmptyTree,
            target: Side::Commit(c.into()),
            note: None,
        };
        let file = |p: &str| StatusEntry {
            path: p.into(),
            old_path: None,
            staged: None,
            unstaged: Some(koopagit_core::status::Action::Modified),
        };
        let mut st = empty_state();
        st.pair = Some(pair("c1"));
        // Sorted by Path descending: the load order was a.txt, b.txt.
        st.files = vec![file("b.txt"), file("a.txt")];
        let stats = vec![
            ("a.txt".to_owned(), Some((1, 0))),
            ("b.txt".to_owned(), Some((5, 2))),
        ];
        assert!(st.take_stats(&pair("c0"), stats.clone()).is_empty());
        assert_eq!(
            st.take_stats(&pair("c1"), stats),
            [(1, (1, 0)), (0, (5, 2))]
        );
        assert_eq!(st.files_numstat.get("b.txt"), Some(&(5, 2)));
        assert!(st.is_current_file(Some(1), "a.txt"));
        assert!(!st.is_current_file(Some(0), "a.txt"));
        assert!(!st.is_current_file(None, "a.txt"));
    }

    #[test]
    fn mark_merged_keeps_added_and_deleted() {
        use koopagit_core::status::Action;
        let f = |path: &str, action| ChangedFile {
            path: path.into(),
            old_path: None,
            action,
            added: None,
            removed: None,
            is_submodule: false,
            has_stat: false,
        };
        let mut list = vec![
            f("both.rs", Action::Modified),
            f("renamed.rs", Action::Renamed),
            f("one.rs", Action::Modified),
            f("new.rs", Action::Added),
            f("gone.rs", Action::Deleted),
        ];
        let merged: HashSet<String> = ["both.rs", "renamed.rs", "new.rs", "gone.rs"]
            .into_iter()
            .map(String::from)
            .collect();
        mark_merged(&mut list, &merged);
        let actions: Vec<Action> = list.iter().map(|f| f.action).collect();
        assert_eq!(
            actions,
            [
                Action::Merged,
                Action::Merged,
                Action::Modified,
                Action::Added,
                Action::Deleted,
            ]
        );
    }
    use koopagit_core::history::GraphLine;
    use koopagit_core::log::RefLabel;

    #[test]
    fn message_menu_needs_exactly_one_row() {
        use crate::menus::Entry;
        assert!(message_menu(0, false, false).is_none());
        assert!(message_menu(2, true, true).is_none());
        let items: Vec<(String, bool)> = message_menu(1, true, false)
            .unwrap()
            .finish()
            .iter()
            .filter_map(|e| match e {
                Entry::Item(l) => Some((l.title.clone(), l.enabled)),
                _ => None,
            })
            .collect();
        assert_eq!(
            items,
            [
                ("Cop&y".to_owned(), false),
                ("Copy all information to clipboard".to_owned(), true),
                ("Edit &Notes".to_owned(), true),
            ]
        );
        let m = message_menu(1, false, true).unwrap().finish();
        assert_eq!(m.len(), 1 + 1 + 1, "copy, separator, copy all");
    }

    fn commit(id: &str, parents: &[&str], refs: Vec<RefLabel>) -> LogEntry {
        let sig = Signature {
            name: "A".into(),
            email: "a@example.com".into(),
            time: 1_700_000_000,
            offset: 0,
        };
        LogEntry {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: sig.clone(),
            committer: sig,
            subject: format!("subject {id}"),
            message: String::new(),
            refs,
        }
    }

    /// Rows: the working tree, then h, h1 .. h6 on one first-parent chain.
    fn chain_rows() -> Vec<LogEntry> {
        let mut rows = vec![wc_entry("h", "A", "a@example.com")];
        let ids = ["h", "h1", "h2", "h3", "h4", "h5", "h6"];
        for (k, id) in ids.iter().enumerate() {
            let parents: Vec<&str> = ids.get(k + 1).into_iter().copied().collect();
            rows.push(commit(id, &parents, Vec::new()));
        }
        rows
    }

    #[test]
    fn compact_picked_gives_the_same_pair() {
        let rows = chain_rows();
        let full = |sel: &Selection| -> Vec<Picked> {
            sel.rows()
                .filter_map(|r| rows.get(r))
                .map(|e| Picked {
                    id: e.id.clone(),
                    parent: e.parents.first().cloned(),
                    wc: is_wc(e),
                })
                .collect()
        };
        let mut checked = 0;
        for mask in 0u32..(1 << rows.len()) {
            if mask.count_ones() > 6 {
                continue;
            }
            for toggled in [false, true] {
                let mut sel = Selection::default();
                for r in (0..rows.len()).filter(|r| mask & (1 << r) != 0) {
                    sel.click(
                        r,
                        Mods {
                            toggle: true,
                            range: false,
                        },
                    );
                }
                let (a, b) = (full(&sel), compact_picked(&sel, |r| rows.get(r)));
                assert!(b.len() <= 4);
                for head in [None, Some("h")] {
                    assert_eq!(
                        revision_pair(&a, toggled, sel.is_contiguous(), head),
                        revision_pair(&b, toggled, sel.is_contiguous(), head),
                        "rows {mask:b}"
                    );
                }
                assert_eq!(
                    matches!(a.as_slice(), [p] if p.wc),
                    matches!(b.as_slice(), [p] if p.wc)
                );
                assert_eq!(
                    matches!(a.as_slice(), [p] if !p.wc),
                    matches!(b.as_slice(), [p] if !p.wc)
                );
                checked += 1;
            }
        }
        assert!(checked > 200);
    }

    /// Today's map-based parent labels and `combine_ok`.
    fn menu_reference(
        rows: &[&LogEntry],
        sel: &Selection,
        head: Option<&str>,
    ) -> (Vec<Vec<String>>, bool) {
        let ids: HashMap<&str, &LogEntry> = rows
            .iter()
            .filter(|e| !is_wc(e))
            .map(|e| (e.id.as_str(), *e))
            .collect();
        let selected: Vec<&LogEntry> = sel.rows().filter_map(|r| rows.get(r).copied()).collect();
        let labels = selected
            .iter()
            .map(|e| {
                e.parents
                    .iter()
                    .enumerate()
                    .map(|(k, p)| {
                        let subject = ids
                            .get(p.as_str())
                            .map(|e| e.subject.as_str())
                            .unwrap_or("");
                        log_menu::parent_label(k + 1, subject, p)
                    })
                    .collect()
            })
            .collect();
        let parent_of: HashMap<&str, &str> = rows
            .iter()
            .filter_map(|e| e.parents.first().map(|p| (e.id.as_str(), p.as_str())))
            .collect();
        let sel_ids: Vec<&str> = selected.iter().map(|e| e.id.as_str()).collect();
        let ok = head.is_some_and(|h| logtools::combine_ok(&sel_ids, &parent_of, h));
        (labels, ok)
    }

    #[test]
    fn menu_input_matches_the_map_based_labels() {
        let rows = chain_rows();
        let refs: Vec<&LogEntry> = rows.iter().collect();
        let sel = |rs: &[usize]| {
            let mut s = Selection::default();
            for &r in rs {
                s.click(
                    r,
                    Mods {
                        toggle: true,
                        range: false,
                    },
                );
            }
            s
        };
        let cases = [
            sel(&[1, 2, 3]), // HEAD, HEAD~1, HEAD~2: combinable
            sel(&[2, 4]),    // parents visible
            sel(&[7]),       // root commit: no parent
            sel(&[0, 1]),    // working tree and HEAD
            sel(&[1, 3]),
        ];
        for s in &cases {
            let inp = menu_input_for(
                &refs,
                s,
                Some("h"),
                &RepoState::default(),
                LogMask::default_log(),
            );
            let labels: Vec<Vec<String>> = inp
                .selected
                .iter()
                .map(|c| c.parent_labels.clone())
                .collect();
            assert_eq!(
                (labels, inp.combine_ok),
                menu_reference(&refs, s, Some("h"))
            );
        }
        // A parent that is not in the list.
        let short: Vec<&LogEntry> = refs[..3].to_vec();
        let s = sel(&[2]);
        let inp = menu_input_for(
            &short,
            &s,
            Some("h"),
            &RepoState::default(),
            LogMask::default_log(),
        );
        let labels: Vec<Vec<String>> = inp
            .selected
            .iter()
            .map(|c| c.parent_labels.clone())
            .collect();
        assert_eq!(
            (labels, inp.combine_ok),
            menu_reference(&short, &s, Some("h"))
        );
        let inp = menu_input_for(
            &refs,
            &cases[0],
            Some("h"),
            &RepoState::default(),
            LogMask::default_log(),
        );
        assert!(inp.combine_ok);
    }

    #[test]
    fn log_rows_are_built_on_demand_from_the_state() {
        let head = "b".repeat(40);
        let root = "a".repeat(40);
        let entries = vec![
            wc_entry(&head, "Me", "me@example.com"),
            commit(
                &head,
                &[&root],
                vec![
                    RefLabel {
                        kind: RefKind::CurrentBranch,
                        name: "main".into(),
                    },
                    RefLabel {
                        kind: RefKind::Tag,
                        name: "v1".into(),
                    },
                ],
            ),
            commit(&root, &[], Vec::new()),
        ];
        let graph = history::graph(
            entries
                .iter()
                .map(|e| (e.id.as_str(), e.parents.as_slice())),
        );
        let state = Rc::new(RefCell::new(State {
            visible: vec![0, 1, 2],
            graph,
            draw_graph: true,
            labels: LabelFilter {
                tags: false,
                ..LabelFilter::ALL
            },
            entries: Arc::new(entries),
            load: 0,
            installed: 0,
            fetching: false,
            pending: None,
            after: After::SelectFirst,
            head: Some(head.clone()),
            files: Vec::new(),
            files_grayed: Vec::new(),
            files_numstat: HashMap::new(),
            merge_paths: HashSet::new(),
            pair: None,
            changes: None,
            sel: Selection::default(),
            shown: Selection::default(),
            history: VecDeque::new(),
            mode: RefMode::Head,
            repo_state: RepoState::default(),
            highlight: None,
            shift: false,
            bugtraq: None,
            upstreams: Upstreams::new(),
            single_remote: None,
        }));
        let columns = Rc::new(RefCell::new(ColumnState::defaults(Availability::default())));
        let marks: Rc<RefCell<Marks>> = Rc::default();
        let rows = LogRows {
            state: state.clone(),
            date: DateFormat::default(),
            full_message: false,
            symbolize: false,
            row_height: std::cell::Cell::new(ROW),
            notify: Default::default(),
            columns: columns.clone(),
            marks: marks.clone(),
            submit_marks: RefCell::new(None),
        };
        assert_eq!(rows.row_count(), 3);
        assert!(rows.row_data(3).is_none());

        let wc = rows.row_data(0).unwrap();
        assert!(wc.wc);
        assert_eq!(wc.author, "");
        assert_eq!(wc.date, "");

        let r = rows.row_data(1).unwrap();
        assert_eq!(r.sha, "bbbbbbbb");
        assert_eq!(r.message, format!("subject {head}"));
        assert_eq!(r.author, "A");
        assert!(r.is_head && !r.wc && !r.merge && !r.selected);
        assert_eq!(
            r.refs
                .iter()
                .map(|c| c.name.to_string())
                .collect::<Vec<_>>(),
            ["main"],
            "tags hidden"
        );
        assert!(r.graph.row_count() > 0);
        assert_eq!(r.lanes, state.borrow().graph[1].width as i32);

        state.borrow_mut().sel.select_only(2);
        assert!(rows.row_data(2).unwrap().selected);
        assert!(!rows.row_data(1).unwrap().selected);

        // A filtered list draws no graph.
        {
            let mut st = state.borrow_mut();
            st.draw_graph = false;
            st.visible = vec![2];
        }
        assert_eq!(rows.row_count(), 1);
        let r = rows.row_data(0).unwrap();
        assert_eq!(r.sha, "aaaaaaaa");
        assert_eq!(r.graph.row_count(), 0);
        assert_eq!(r.lanes, 0);

        // Hidden columns stay empty; shown ones are filled, but not on the
        // working-tree row.
        assert_eq!(r.email, "");
        columns.borrow_mut().set_shown(LogColumn::Email, true);
        columns.borrow_mut().set_shown(LogColumn::CommitName, true);
        let r = rows.row_data(0).unwrap();
        assert_eq!(r.email, "a@example.com");
        assert_eq!(r.commit_name, "A");
        assert_eq!(r.commit_email, "");
        state.borrow_mut().visible = vec![0, 1, 2];
        assert_eq!(rows.row_data(0).unwrap().email, "");

        // Actions: loading, each id asked once, then the known marks.
        marks.borrow_mut().wanted.clear();
        marks.borrow_mut().asked.clear();
        assert_eq!(rows.row_data(1).unwrap().actions, ACTIONS_LOADING);
        assert_eq!(rows.row_data(1).unwrap().actions, ACTIONS_LOADING);
        assert_eq!(rows.row_data(0).unwrap().actions, ACTIONS_LOADING);
        assert_eq!(
            marks.borrow().wanted,
            [(head.clone(), 1), (String::new(), 0)]
        );
        marks.borrow_mut().known.insert(head.clone(), 3);
        assert_eq!(rows.row_data(1).unwrap().actions, 3);
        // Hidden: nothing asked.
        columns.borrow_mut().set_shown(LogColumn::Actions, false);
        assert_eq!(rows.row_data(2).unwrap().actions, 0);
        assert_eq!(marks.borrow().wanted.len(), 2);
    }

    #[test]
    fn marks_batches_take_the_newest_ids_and_drop_the_rest() {
        let mut m = Marks::default();
        for i in 0..ACTIONS_BATCH + 20 {
            let id = format!("c{i}");
            m.asked.insert(id.clone());
            m.wanted.push((id, i));
        }
        m.scheduled = true;
        // The newest 100 ids; the rows scrolled past are no longer asked.
        let batch = m.next_batch(true).unwrap();
        assert_eq!(batch.len(), ACTIONS_BATCH);
        assert_eq!(batch[0], ("c20".to_owned(), 20));
        assert!(m.wanted.is_empty());
        assert!(!m.asked.contains("c0"));
        assert!(m.asked.contains("c20"));
        assert!(m.running && !m.scheduled);
        // One request at a time.
        m.wanted.push(("x".into(), 0));
        m.asked.insert("x".into());
        assert!(m.next_batch(true).is_none());
        // With the Actions column hidden, nothing more is requested.
        m.running = false;
        assert!(m.next_batch(false).is_none());
        assert!(m.wanted.is_empty() && !m.asked.contains("x"));
        assert!(!m.running);
    }

    #[test]
    fn a_moved_column_lands_in_the_gap_nearest_its_middle() {
        // Graph 64, Actions 90, Message (the rest), Date 130 in 600 px:
        // Message is 600 - 284 - 18 = 298 px wide.
        let widths = [Some(64.0), Some(90.0), None, Some(130.0)];
        assert_eq!(drop_gap(&widths, 600.0, 0.0), 0);
        assert_eq!(drop_gap(&widths, 600.0, 40.0), 1);
        assert_eq!(drop_gap(&widths, 600.0, 100.0), 1);
        assert_eq!(drop_gap(&widths, 600.0, 200.0), 2);
        assert_eq!(drop_gap(&widths, 600.0, 400.0), 3);
        assert_eq!(drop_gap(&widths, 600.0, 599.0), 4);
        // Message never gets narrower than 100 px.
        assert_eq!(drop_gap(&widths, 100.0, 200.0), 2);
    }

    #[test]
    fn graph_paths_curve_into_lanes() {
        let line = |from, to, upper| GraphLine { from, to, upper };
        // Node in lane 0 forking to lane 1; lane 2 converges into the node.
        let row = GraphRow {
            node: 0,
            lines: vec![line(0, 0, true), line(2, 0, true), line(0, 1, false)],
            width: 3,
        };
        let paths = graph_paths(&row, ROW);
        // Farthest first: horizontal to the lane boundary, then a quarter
        // ellipse up into lane 2.
        assert_eq!(paths[0].0, 2);
        assert!(paths[0].1.starts_with("M 8 11 L 32 11 C 36.41"));
        assert!(paths[0].1.ends_with(" 40 0 "));
        // ... then down into lane 1.
        assert_eq!(paths[1].0, 1);
        assert!(paths[1].1.starts_with("M 8 11 L 16 11 C 20.41"));
        assert!(paths[1].1.contains(" 24 15.92"));
        // Straight lines on top.
        assert_eq!(paths[2], (0, "M 8 11 L 8 0 ".to_string()));
        assert_eq!(paths.len(), 3);
        assert!(graph_paths(&GraphRow::default(), ROW).is_empty());
    }

    #[test]
    fn dark_lane_colours_invert_lightness() {
        assert_eq!(invert_lightness(colorref_rgb(0)), [255, 255, 255]);
        assert_eq!(invert_lightness(colorref_rgb(255)), [255, 0, 0]);
        assert_eq!(invert_lightness(colorref_rgb(32896)), [255, 255, 127]);
    }

    #[test]
    fn details_wc_and_labels() {
        let sig = Signature {
            name: "Ann".into(),
            email: "a@x".into(),
            time: 0,
            offset: 0,
        };
        let e = LogEntry {
            id: "0123456789abcdef".into(),
            parents: vec!["fedcba9876543210".into()],
            author: sig.clone(),
            committer: sig,
            subject: "Subject".into(),
            message: "Subject\n\nBody\n".into(),
            refs: vec![RefLabel {
                kind: RefKind::Tag,
                name: "v1".into(),
            }],
        };
        let iso = DateFormat {
            system_locale: false,
            ..DateFormat::default()
        };
        let plain = DetailsOptions {
            asterisk: false,
            date: iso.clone(),
        };
        let d = details_text(&e, &plain, Some("Reviewed"), None, None);
        assert!(d.starts_with(&format!(
            "SHA-1: 0123456789abcdef\nAuthor: Ann <a@x>\nDate: {}\n",
            iso.format_local(0)
        )));
        assert!(d.contains("Parent: fedcba98\n\nSubject\n"));
        assert!(d.ends_with("Body\n\nNotes:\nReviewed\n"));
        // AsteriskLogPrefix: before the subject and before "Notes:".
        let star = DetailsOptions {
            asterisk: true,
            date: iso.clone(),
        };
        let d = details_text(&e, &star, Some("Reviewed"), None, None);
        assert!(d.contains("Parent: fedcba98\n\n* Subject\n\nBody\n"));
        assert!(d.ends_with("Body\n\n* Notes:\nReviewed\n"));
        let d = details_text(&e, &star, None, None, None);
        assert!(d.ends_with("* Subject\n\nBody\n"));
        // Describe and the branch revision number.
        let d = details_text(&e, &plain, None, Some("v1-3-g0123456\n"), Some(42));
        assert!(d.starts_with(
            "SHA-1: 0123456789abcdef, Branch RevNo: 42\nDescribe: v1-3-g0123456\nAuthor: Ann <a@x>\n"
        ));
        let d = details_text(&e, &plain, None, Some(""), None);
        assert!(d.starts_with("SHA-1: 0123456789abcdef\nAuthor: "));
        let wc = wc_entry("fedcba98", "Ann", "a@x");
        assert!(is_wc(&wc));
        assert_eq!(
            details_text(&wc, &star, None, None, None),
            "Working tree changes\n"
        );
        let f = LabelFilter {
            tags: false,
            local: true,
            remote: true,
            other: true,
        };
        assert!(!f.shows(RefKind::Tag));
        assert!(f.shows(RefKind::CurrentBranch));
    }

    #[test]
    fn related_paths() {
        let f = |path: &str, is_dir: bool| PathFilter {
            path: path.into(),
            is_dir,
        };
        let filter = [f("src/foo.c", false), f("docs", true)];
        assert!(is_related("src/foo.c", None, &filter));
        assert!(!is_related("src/foo.cpp", None, &filter));
        assert!(is_related("docs/a/b.md", None, &filter));
        assert!(is_related("docs", None, &filter));
        assert!(!is_related("docs2/x", None, &filter));
        assert!(!is_related("src/bar.c", None, &filter));
        // A rename whose old path matches.
        assert!(is_related("src/bar.c", Some("src/foo.c"), &filter));
        assert!(is_related("x.md", Some("docs/x.md"), &filter));
        // A folder given with a trailing slash.
        assert!(is_related("lib/a.rs", None, &[f("lib/", true)]));
        assert!(!is_related("a", None, &[]));
    }

    #[test]
    fn describe_args_follow_the_settings() {
        let o = DescribeOptions {
            strategy: 0,
            first_parent: false,
            abbrev: 7,
            long: false,
        };
        assert_eq!(describe_args(&o), ["--abbrev=7"]);
        assert_eq!(
            describe_args(&DescribeOptions { strategy: 1, ..o }),
            ["--tags", "--abbrev=7"]
        );
        assert_eq!(
            describe_args(&DescribeOptions { strategy: 2, ..o }),
            ["--all", "--abbrev=7"]
        );
        assert_eq!(
            describe_args(&DescribeOptions {
                first_parent: true,
                abbrev: 12,
                long: true,
                ..o
            }),
            ["--first-parent", "--abbrev=12", "--long"]
        );
        let s = koopagit_core::settings::Settings::default();
        assert_eq!(DescribeOptions::from_settings(&s), o);
    }

    #[test]
    fn describe_and_rev_count_run_git() {
        let (dir, ids) = repo_with_commits(3);
        let repo = Repo::discover(dir.path()).unwrap();
        let o = DescribeOptions {
            strategy: 0,
            first_parent: false,
            abbrev: 7,
            long: false,
        };
        // No tag is reachable.
        assert_eq!(describe(&repo, &o, &ids[0]), None);
        Git::new(dir.path())
            .run(["tag", "-a", "-m", "t", "v1", &ids[2]])
            .unwrap();
        assert_eq!(
            describe(&repo, &o, &ids[0]),
            Some(format!("v1-2-g{}", &ids[0][..7]))
        );
        assert_eq!(branch_rev_no(&repo, &ids[0]), Some(3));
        assert_eq!(branch_rev_no(&repo, &ids[2]), Some(1));
        assert_eq!(
            branch_rev_no(&repo, "0000000000000000000000000000000000000000"),
            None
        );
    }

    /// A repository with `n` commits, each adding `f<i>.txt`; returns it
    /// with the ids, newest first.
    fn repo_with_commits(n: usize) -> (tempfile::TempDir, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@x"]).unwrap();
        let mut ids = Vec::new();
        for i in 0..n {
            std::fs::write(dir.path().join(format!("f{i}.txt")), "a").unwrap();
            git.run(["add", "."]).unwrap();
            git.run(["commit", "-qm", &format!("c{i}")]).unwrap();
            ids.insert(0, git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned());
        }
        (dir, ids)
    }

    #[test]
    fn extra_loader_reads_paths_and_notes() {
        let (dir, ids) = repo_with_commits(2);
        let git = Git::new(dir.path());
        git.run(["notes", "add", "-m", "Reviewed-by: X", &ids[0]])
            .unwrap();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let extra = load_extra_chunk(dir.path(), &refs);
        assert_eq!(&*extra[&ids[0]].paths, "f1.txt");
        assert_eq!(&*extra[&ids[0]].notes, "Reviewed-by: X");
        assert_eq!(&*extra[&ids[1]].paths, "f0.txt");
        assert_eq!(&*extra[&ids[1]].notes, "");
    }

    #[test]
    fn statistics_worker_reports_progress_and_the_result() {
        let (dir, ids) = repo_with_commits(3);
        // The working-tree row first, as the Log lists it.
        let mut entries = vec![wc_entry(&ids[0], "T", "t@x")];
        for (k, id) in ids.iter().enumerate() {
            let parents: Vec<&str> = ids.get(k + 1).into_iter().map(String::as_str).collect();
            entries.push(commit(id, &parents, Vec::new()));
        }
        let entries = Arc::new(entries);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let files: HashSet<String> = load_extra_chunk(dir.path(), &refs)
            .values()
            .flat_map(|x| x.paths.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect();
        let rows: Vec<&LogEntry> = entries[1..].iter().collect();
        let expected = logtools::statistics(&rows, files.len());
        assert_eq!(expected.files_changed, 3);
        let req = || StatsWork {
            entries: entries.clone(),
            visible: (0..entries.len()).collect(),
            workdir: dir.path().to_owned(),
        };
        let mut sent = Vec::new();
        stats_work(req(), &|| false, &mut |m| sent.push(m), 2);
        assert_eq!(
            sent,
            [
                StatsMsg::Progress { done: 2, total: 3 },
                StatsMsg::Progress { done: 3, total: 3 },
                StatsMsg::Done(expected),
            ]
        );
        let mut sent = Vec::new();
        stats_work(req(), &|| true, &mut |m| sent.push(m), 2);
        assert!(sent.is_empty(), "a stale request sends nothing");
    }

    fn extra(paths: &str, notes: &str) -> Extra {
        Extra {
            paths: paths.into(),
            notes: notes.into(),
        }
    }

    /// A fake chunk loader: knows `known` ids, records every request.
    fn fake_loader(
        known: &[&str],
        asked: &RefCell<Vec<Vec<String>>>,
    ) -> impl FnMut(&[&str]) -> HashMap<String, Extra> {
        let known: Vec<String> = known.iter().map(|s| s.to_string()).collect();
        move |ids: &[&str]| {
            asked
                .borrow_mut()
                .push(ids.iter().map(|s| s.to_string()).collect());
            ids.iter()
                .filter(|id| known.iter().any(|k| k == *id))
                .map(|id| {
                    (
                        id.to_string(),
                        extra(&format!("{id}.rs"), &format!("note {id}")),
                    )
                })
                .collect()
        }
    }

    fn entries3() -> Vec<LogEntry> {
        vec![
            wc_entry("c", "Me", "me@x"),
            commit("c", &["b"], Vec::new()),
            commit("b", &["a"], Vec::new()),
            commit("a", &[], Vec::new()),
        ]
    }

    fn matcher(text: &str, paths: bool, notes: bool) -> history::LogMatcher {
        LogFilter {
            text: text.into(),
            fields: FilterFields {
                paths,
                notes,
                ..FilterFields::default()
            },
            ..Default::default()
        }
        .matcher()
        .unwrap()
        .unwrap()
    }

    #[test]
    fn extra_cache_fills_in_chunks_and_marks_missing_ids() {
        let entries = entries3();
        let asked = RefCell::new(Vec::new());
        let mut cache = None;
        let c = ExtraCache::for_load(&mut cache, 1, entries.len());
        assert!(
            c.fill(&entries, 2, &mut fake_loader(&["c", "a"], &asked), &|| {
                false
            })
        );
        // The working-tree row is never asked for.
        assert_eq!(*asked.borrow(), [vec!["c", "b"], vec!["a"]]);
        assert_eq!(c.get(1), (Some("c.rs"), Some("note c")));
        assert_eq!(c.get(2), (None, None), "missing");
        assert_eq!(c.get(0), (None, None), "working tree");
        // A newer request for the same load asks for nothing again.
        let c = ExtraCache::for_load(&mut cache, 1, entries.len());
        assert!(c.fill(&entries, 2, &mut fake_loader(&["b"], &asked), &|| false));
        assert_eq!(asked.borrow().len(), 2);
        assert_eq!(c.get(2), (None, None), "still missing");
    }

    #[test]
    fn extra_cache_is_cleared_for_a_new_load_and_dropped_when_idle() {
        let entries = entries3();
        let asked = RefCell::new(Vec::new());
        let mut cache = None;
        let c = ExtraCache::for_load(&mut cache, 1, entries.len());
        assert!(c.fill(
            &entries,
            10,
            &mut fake_loader(&["c", "b", "a"], &asked),
            &|| false
        ));
        // A request for a new load clears the slots.
        let c = ExtraCache::for_load(&mut cache, 2, entries.len());
        assert_eq!(c.get(1), (None, None));
        assert!(c.fill(
            &entries,
            10,
            &mut fake_loader(&["c", "b", "a"], &asked),
            &|| false
        ));
        assert_eq!(asked.borrow().len(), 2, "loaded again");
        // Idle for the same load with Paths or Notes ticked keeps it.
        ExtraCache::idle(&mut cache, 2, true);
        assert!(cache.as_ref().is_some_and(|c| c.get(1).0.is_some()));
        // Idle for another load drops it, and so does unticking both.
        ExtraCache::idle(&mut cache, 3, true);
        assert!(cache.is_none());
        let c = ExtraCache::for_load(&mut cache, 2, entries.len());
        assert!(c.fill(&entries, 10, &mut fake_loader(&["c"], &asked), &|| false));
        ExtraCache::idle(&mut cache, 2, false);
        assert!(cache.is_none());
    }

    #[test]
    fn filter_run_matches_notes_and_stops_when_stale() {
        let entries = entries3();
        let asked = RefCell::new(Vec::new());
        let mut cache = None;
        let m = matcher("note b", false, true);
        let visible = run_filter(
            &mut cache,
            1,
            &entries,
            &m,
            10,
            ExtraLoaders {
                chunk: &mut fake_loader(&["c", "b", "a"], &asked),
                tags: &mut HashMap::new,
            },
            &|| false,
        );
        assert_eq!(visible, Some(vec![0, 2]));
        // Paths and notes are not needed: the cache is dropped.
        let visible = run_filter(
            &mut cache,
            1,
            &entries,
            &matcher("subject a", false, false),
            10,
            ExtraLoaders {
                chunk: &mut fake_loader(&[], &asked),
                tags: &mut HashMap::new,
            },
            &|| false,
        );
        assert_eq!(visible, Some(vec![0, 3]));
        assert!(cache.is_none());
        // A stale request loads nothing and sends nothing.
        let visible = run_filter(
            &mut cache,
            1,
            &entries,
            &m,
            10,
            ExtraLoaders {
                chunk: &mut fake_loader(&["c", "b", "a"], &asked),
                tags: &mut HashMap::new,
            },
            &|| true,
        );
        assert_eq!(visible, None);
        assert_eq!(asked.borrow().len(), 1);
    }

    #[test]
    fn filter_run_reads_tag_text_once_per_load() {
        let entries = entries3();
        let asked = RefCell::new(Vec::new());
        let tag_runs = std::cell::Cell::new(0);
        let mut tags = || {
            tag_runs.set(tag_runs.get() + 1);
            HashMap::from([(
                "b".to_owned(),
                "tag v1\ntagger T <t@x>\n\nrelease".to_owned(),
            )])
        };
        let tag_matcher = |text: &str, tag_info: bool| {
            LogFilter {
                text: text.into(),
                fields: FilterFields {
                    tag_info,
                    ..FilterFields::from_bits(0)
                },
                ..Default::default()
            }
            .matcher()
            .unwrap()
            .unwrap()
        };
        let mut cache = None;
        let mut run = |load: u64,
                       m: &history::LogMatcher,
                       tags: &mut dyn FnMut() -> HashMap<String, String>| {
            run_filter(
                &mut cache,
                load,
                &entries,
                m,
                10,
                ExtraLoaders {
                    chunk: &mut fake_loader(&[], &asked),
                    tags,
                },
                &|| false,
            )
        };
        assert_eq!(
            run(1, &tag_matcher("release", true), &mut tags),
            Some(vec![0, 2])
        );
        assert_eq!(
            run(1, &tag_matcher("v1", true), &mut tags),
            Some(vec![0, 2])
        );
        assert_eq!(tag_runs.get(), 1, "read once for the load");
        // Unticked, the tag text matches nothing.
        assert_eq!(
            run(1, &tag_matcher("release", false), &mut tags),
            Some(vec![0])
        );
        // A new load reads it again; paths and notes are never asked for.
        assert_eq!(
            run(2, &tag_matcher("release", true), &mut tags),
            Some(vec![0, 2])
        );
        assert_eq!(tag_runs.get(), 2);
        assert!(asked.borrow().is_empty());
    }
}
