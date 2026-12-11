//! KoopaGitBlame (TortoiseGitBlame): the blame window, its rows, columns,
//! age colours and line menu.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::blame::{
    Blame, BlameLine, BlameOptions, DetectMoved, KEY_DETECT, KEY_FIRST_PARENT, KEY_IGNORE_WS,
    is_uncommitted,
};
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::format::colorref_rgb;
use crate::menus::viewers as vmenu;
use crate::viewers::set_style_from;
use crate::{BlameRow, BlameViewer, DialogResult, spawn_launcher};

/// The View menu's column toggles and "Color by age, continuous"
/// (`TortoiseGitBlame\Workspace\<Name>`, upstream's `theApp.GetInt`).
pub const KEY_SHOW_AUTHOR: &str = r"TortoiseGitBlame\Workspace\ShowAuthor";
pub const KEY_SHOW_DATE: &str = r"TortoiseGitBlame\Workspace\ShowDate";
pub const KEY_SHOW_FILENAME: &str = r"TortoiseGitBlame\Workspace\ShowFilename";
pub const KEY_SHOW_ORIG_LINE: &str = r"TortoiseGitBlame\Workspace\ShowOriginalLineNumber";
pub const KEY_COLOR_AGE: &str = r"TortoiseGitBlame\Workspace\ColorAge";

/// The Blame page's tab size.
pub const KEY_TAB_SIZE: &str = "BlameTabSize";

/// The age colours (`COLORREF`) and upstream's defaults: `BlameNewColor`
/// RGB(255,255,80), `BlameOldColor` white, and the dark keys no settings page
/// shows, RGB(80,80,0) and RGB(32,32,32).
pub const KEY_NEW_COLOR: &str = "BlameNewColor";
pub const KEY_OLD_COLOR: &str = "BlameOldColor";
pub const KEY_NEW_COLOR_DARK: &str = "BlameNewColorDark";
pub const KEY_OLD_COLOR_DARK: &str = "BlameOldColorDark";
pub const DEFAULT_NEW_COLOR: u32 = 5_308_415;
pub const DEFAULT_OLD_COLOR: u32 = 16_777_215;
pub const DEFAULT_NEW_COLOR_DARK: u32 = 20_560;
pub const DEFAULT_OLD_COLOR_DARK: u32 = 2_105_376;

/// The widest the file name column gets, in characters.
pub const MAX_FILENAME_COLS: usize = 40;

/// What the View menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlameView {
    pub author: bool,
    pub date: bool,
    pub filename: bool,
    pub orig_line: bool,
    pub color_age: bool,
}

impl Default for BlameView {
    /// Upstream's defaults: only the author shows, and lines are coloured by
    /// age.
    fn default() -> Self {
        BlameView {
            author: true,
            date: false,
            filename: false,
            orig_line: false,
            color_age: true,
        }
    }
}

impl BlameView {
    pub fn from_settings(s: &Settings) -> Self {
        let d = BlameView::default();
        BlameView {
            author: s.bool(KEY_SHOW_AUTHOR, d.author),
            date: s.bool(KEY_SHOW_DATE, d.date),
            filename: s.bool(KEY_SHOW_FILENAME, d.filename),
            orig_line: s.bool(KEY_SHOW_ORIG_LINE, d.orig_line),
            color_age: s.bool(KEY_COLOR_AGE, d.color_age),
        }
    }
}

/// The "Recently modified" and "Older" colours, for a light and a dark
/// background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgeColors {
    pub new_light: [u8; 3],
    pub old_light: [u8; 3],
    pub new_dark: [u8; 3],
    pub old_dark: [u8; 3],
}

impl Default for AgeColors {
    fn default() -> Self {
        AgeColors {
            new_light: colorref_rgb(DEFAULT_NEW_COLOR),
            old_light: colorref_rgb(DEFAULT_OLD_COLOR),
            new_dark: colorref_rgb(DEFAULT_NEW_COLOR_DARK),
            old_dark: colorref_rgb(DEFAULT_OLD_COLOR_DARK),
        }
    }
}

impl AgeColors {
    pub fn from_settings(s: &Settings) -> Self {
        let c = |key, default| colorref_rgb(s.dword(key, default));
        AgeColors {
            new_light: c(KEY_NEW_COLOR, DEFAULT_NEW_COLOR),
            old_light: c(KEY_OLD_COLOR, DEFAULT_OLD_COLOR),
            new_dark: c(KEY_NEW_COLOR_DARK, DEFAULT_NEW_COLOR_DARK),
            old_dark: c(KEY_OLD_COLOR_DARK, DEFAULT_OLD_COLOR_DARK),
        }
    }
}

/// Upstream's `InterColor`: per channel `(new * slider + old * (100 - slider)) / 100`,
/// with `slider` clamped to 0..=100.
pub fn inter_color(old: [u8; 3], new: [u8; 3], slider: u32) -> [u8; 3] {
    let s = slider.min(100);
    std::array::from_fn(|i| ((u32::from(new[i]) * s + u32::from(old[i]) * (100 - s)) / 100) as u8)
}

/// Upstream's slider for a commit at `rank` (0 = newest) of `n` commits.
pub fn age_slider(rank: usize, n: usize) -> u32 {
    (n.saturating_sub(rank) * 100 / (n + 1)) as u32
}

fn color([r, g, b]: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

/// The blame's commits in the order their first line comes; a row's
/// `commit-index` is the commit's place in it.
pub fn commit_list(blame: &Blame) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    blame
        .lines
        .iter()
        .filter(|l| seen.insert(l.commit.as_str()))
        .map(|l| l.commit.clone())
        .collect()
}

/// The width of the file name column: the longest line file name, at most
/// `MAX_FILENAME_COLS`.
pub fn filename_cols(blame: &Blame) -> usize {
    blame
        .lines
        .iter()
        .map(|l| l.filename.chars().count())
        .max()
        .unwrap_or(0)
        .clamp(1, MAX_FILENAME_COLS)
}

/// The rows of a blame, tabs expanded to `tab` columns. A row starts a group
/// when its commit differs from the previous row's, or, with the file name
/// shown, its file name does, or the original line number is shown.
pub fn blame_rows(
    blame: &Blame,
    view: &BlameView,
    tab: usize,
    colors: &AgeColors,
) -> Vec<BlameRow> {
    let index: HashMap<String, i32> = commit_list(blame)
        .into_iter()
        .enumerate()
        .map(|(i, c)| (c, i as i32))
        .collect();
    let ranks = blame.age_order();
    let n = ranks.len();
    let mut rows = Vec::with_capacity(blame.lines.len());
    let mut prev: Option<(&str, &str)> = None;
    for l in &blame.lines {
        let first = match prev {
            None => true,
            Some((commit, file)) => {
                commit != l.commit || (view.filename && file != l.filename) || view.orig_line
            }
        };
        prev = Some((&l.commit, &l.filename));
        let c = blame.commits.get(&l.commit);
        let rank = ranks.get(&l.commit).copied();
        let slider = rank.map_or(0, |r| age_slider(r, n));
        rows.push(BlameRow {
            line_no: l.final_line.to_string().into(),
            commit: l.commit.chars().take(8).collect::<String>().into(),
            author: c.map(|c| c.author.clone()).unwrap_or_default().into(),
            date: c
                .map(|c| crate::format::short_datetime(c.author_time, c.author_offset))
                .unwrap_or_default()
                .into(),
            filename: l.filename.as_str().into(),
            orig_line: l.orig_line.to_string().into(),
            text: koopagit_core::diff::display_line(&l.content, tab).into(),
            commit_index: index.get(&l.commit).copied().unwrap_or(-1),
            first_of_group: first,
            age_light: color(inter_color(colors.old_light, colors.new_light, slider)),
            age_dark: color(inter_color(colors.old_dark, colors.new_dark, slider)),
            aged: rank.is_some(),
        });
    }
    rows
}

/// Body lines the tooltip shows before it cuts with `...`; a line counts once
/// per `TIP_LINE_CHARS` characters.
pub const TIP_BODY_LINES: usize = 15;
pub const TIP_LINE_CHARS: usize = 70;
/// The most characters of a tooltip before it is cut with `...`.
pub const TIP_MAX_CHARS: usize = 8000;

/// A body cut after `TIP_BODY_LINES` lines, as upstream counts them.
fn cut_body(body: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut count = 0;
    for line in body.lines() {
        let n = line.chars().count().div_ceil(TIP_LINE_CHARS).max(1);
        if count + n > TIP_BODY_LINES {
            out.push("...");
            break;
        }
        count += n;
        out.push(line);
    }
    out.join("\n")
}

/// The tooltip over line `i`'s blame columns: revision, the file name when
/// lines may come from another file (`rel` differs, or the detect level is
/// "From modified files" or above), author, date and message with the body
/// from `bodies` when it has the commit.
pub fn tooltip_text(
    blame: &Blame,
    i: usize,
    rel: &str,
    detect: DetectMoved,
    bodies: &HashMap<String, String>,
) -> String {
    let Some(l) = blame.lines.get(i) else {
        return String::new();
    };
    let c = blame.commits.get(&l.commit).cloned().unwrap_or_default();
    let mut t = format!("Revision: {}\n", l.commit);
    if l.filename != rel || detect.index() >= DetectMoved::FromModifiedFiles.index() {
        t.push_str(&format!("File name: {}\n", l.filename));
    }
    t.push_str(&format!(
        "Author: {} <{}>\nDate: {}\nMessage:\n{}",
        c.author,
        c.author_mail,
        crate::format::short_datetime(c.author_time, c.author_offset),
        c.summary
    ));
    if let Some(body) = bodies.get(&l.commit).filter(|b| !b.trim().is_empty()) {
        t.push('\n');
        t.push_str(&cut_body(body));
    }
    if t.chars().count() > TIP_MAX_CHARS {
        t = t.chars().take(TIP_MAX_CHARS).collect();
        t.push_str("...");
    }
    t
}

/// Reads the bodies of `state`'s commits on a worker; the tooltips show them
/// once they arrive. A stale or failed read leaves the tooltips without.
fn load_bodies(d: &BlameViewer, state: &Rc<RefCell<State>>, workdir: &Path) {
    let (generation, ids) = {
        let st = state.borrow();
        (st.generation, commit_list(&st.blame))
    };
    let workdir = workdir.to_owned();
    let weak = d.as_weak();
    let state = state.clone();
    crate::worker::background(
        move || Repo::discover(&workdir).and_then(|r| r.commit_bodies(&ids)),
        move |result| {
            let Some(d) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.generation != generation {
                return;
            }
            if let Ok(bodies) = result {
                st.bodies = bodies;
                d.set_tips_version(d.get_tips_version() + 1);
            }
        },
    );
}

/// The path of line `l` in its commit, for the line menu: the line's own
/// file name (lines copied from another file have that file's), else the
/// commit's, else the blamed path `rel`.
pub fn line_path(blame: &Blame, l: &BlameLine, rel: &str) -> String {
    [
        Some(l.filename.as_str()),
        blame.commits.get(&l.commit).map(|c| c.filename.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|f| !f.is_empty())
    .unwrap_or(rel)
    .to_owned()
}

/// What the window's callbacks share; a new blame replaces it.
struct State {
    blame: Blame,
    /// The options `blame` ran with, but the revision.
    options: BlameOptions,
    view: BlameView,
    tab: usize,
    colors: AgeColors,
    settings: Settings,
    /// Counts the blame runs, so a run a later choice made stale is dropped.
    generation: u64,
    /// The commit bodies for the tooltips, once read.
    bodies: HashMap<String, String>,
    /// The line menus; a new blame clears them.
    menus: Rc<crate::menus::MenuCache>,
}

impl State {
    fn rows(&self) -> Vec<BlameRow> {
        blame_rows(&self.blame, &self.view, self.tab, &self.colors)
    }
}

/// Shows the rows and column toggles of `st` in `d`.
fn show(d: &BlameViewer, st: &State) {
    let rows = st.rows();
    d.set_max_cols(crate::viewers::max_cols(
        rows.iter().map(|r| r.text.as_str()),
    ));
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    d.set_filename_cols(filename_cols(&st.blame) as i32);
    show_view(d, &st.view);
}

fn show_view(d: &BlameViewer, v: &BlameView) {
    d.set_show_author(v.author);
    d.set_show_date(v.date);
    d.set_show_filename(v.filename);
    d.set_show_orig_line(v.orig_line);
    d.set_color_age(v.color_age);
}

/// Shows the View menu's blame options.
fn show_options(d: &BlameViewer, o: &BlameOptions) {
    let level = o.detect.index();
    d.set_detect_0(level == 0);
    d.set_detect_1(level == 1);
    d.set_detect_2(level == 2);
    d.set_detect_3(level == 3);
    d.set_detect_4(level == 4);
    d.set_ignore_whitespace(o.ignore_whitespace);
    d.set_first_parent(o.first_parent);
}

/// The detect level of the View menu's flags: the first one set.
pub fn detect_level(flags: [bool; 5]) -> DetectMoved {
    DetectMoved::from_index(flags.iter().position(|&f| f).unwrap_or(0) as u32)
}

/// The column toggles and colour choice the window shows.
fn window_view(d: &BlameViewer) -> BlameView {
    BlameView {
        author: d.get_show_author(),
        date: d.get_show_date(),
        filename: d.get_show_filename(),
        orig_line: d.get_show_orig_line(),
        color_age: d.get_color_age(),
    }
}

/// Writes the key of each View menu toggle that differs between `old` and
/// `new`; the others keep what the settings hold.
pub fn store_view(s: &mut Settings, old: &BlameView, new: &BlameView) {
    for (key, a, b) in [
        (KEY_SHOW_AUTHOR, old.author, new.author),
        (KEY_SHOW_DATE, old.date, new.date),
        (KEY_SHOW_FILENAME, old.filename, new.filename),
        (KEY_SHOW_ORIG_LINE, old.orig_line, new.orig_line),
        (KEY_COLOR_AGE, old.color_age, new.color_age),
    ] {
        if a != b {
            s.set_bool(key, b);
        }
    }
}

/// Writes the key of each View menu blame option that differs between `old`
/// and `new`, to the keys the settings page shows.
pub fn store_options(s: &mut Settings, old: &BlameOptions, new: &BlameOptions) {
    if old.detect != new.detect {
        s.set(KEY_DETECT, new.detect.index());
    }
    if old.ignore_whitespace != new.ignore_whitespace {
        s.set_bool(KEY_IGNORE_WS, new.ignore_whitespace);
    }
    if old.first_parent != new.first_parent {
        s.set_bool(KEY_FIRST_PARENT, new.first_parent);
    }
}

/// The current row after a new blame of `len` lines: the same line number,
/// clamped to the new length; none stays none.
pub fn keep_line(current: i32, len: usize) -> i32 {
    if current < 0 || len == 0 {
        -1
    } else {
        current.min(len as i32 - 1)
    }
}

/// Runs the blame again with `state`'s options on a worker. The status line
/// says `Blaming...` until it ends; a stale result is dropped, an error keeps
/// the old rows.
fn reblame(
    d: &BlameViewer,
    state: &Rc<RefCell<State>>,
    workdir: &Path,
    rel: &str,
    rev: Option<&str>,
) {
    let (generation, opts) = {
        let mut st = state.borrow_mut();
        st.generation += 1;
        (
            st.generation,
            BlameOptions {
                rev: rev.map(str::to_owned),
                ..st.options.clone()
            },
        )
    };
    d.set_status_text("Blaming...".into());
    let (job_dir, rel) = (workdir.to_owned(), rel.to_owned());
    let workdir = workdir.to_owned();
    let weak = d.as_weak();
    let state = state.clone();
    crate::worker::background(
        move || Repo::discover(&job_dir).and_then(|r| r.blame(&rel, &opts)),
        move |result| {
            let Some(d) = weak.upgrade() else { return };
            if state.borrow().generation != generation {
                return;
            }
            match result {
                Ok(blame) => {
                    {
                        let mut st = state.borrow_mut();
                        st.blame = blame;
                        st.bodies.clear();
                        st.menus.invalidate();
                        show(&d, &st);
                        d.set_current(keep_line(d.get_current(), st.blame.lines.len()));
                        d.set_status_text(format!("{} line(s)", st.blame.lines.len()).into());
                    }
                    d.set_tips_version(d.get_tips_version() + 1);
                    load_bodies(&d, &state, &workdir);
                }
                Err(e) => {
                    d.set_status_text(e.to_string().into());
                    // The old rows stay; read their bodies again if this
                    // run dropped the first read.
                    if state.borrow().bodies.is_empty() {
                        load_bodies(&d, &state, &workdir);
                    }
                }
            }
        },
    );
}

/// TortoiseGitBlame for a repository-relative path. Double-click opens the log
/// at the line's commit.
pub fn run_blame(repo: &Repo, rel: &str, rev: Option<&str>, line: Option<usize>) -> DialogResult {
    let settings = Settings::load_default();
    let options = BlameOptions::from_settings(&settings);
    let blame = repo.blame(
        rel,
        &BlameOptions {
            rev: rev.map(str::to_owned),
            ..options.clone()
        },
    )?;
    let dlg = BlameViewer::new()?;
    set_style_from(
        &dlg,
        &settings,
        "BlameFontName",
        "BlameFontSize",
        "Cascadia Code",
        13.0,
    );
    let abs = repo.workdir().join(rel);
    dlg.set_dialog_title(
        format!(
            "{} - {} - KoopaGitBlame",
            abs.display(),
            rev.unwrap_or("Working Tree")
        )
        .into(),
    );
    let state = Rc::new(RefCell::new(State {
        tab: crate::diffpane::tab_setting(&settings, KEY_TAB_SIZE),
        view: BlameView::from_settings(&settings),
        colors: AgeColors::from_settings(&settings),
        options,
        blame,
        settings,
        generation: 0,
        bodies: HashMap::new(),
        menus: Rc::new(crate::menus::MenuCache::default()),
    }));
    {
        let st = state.borrow();
        show(&dlg, &st);
        show_options(&dlg, &st.options);
        dlg.set_status_text(format!("{} line(s)", st.blame.lines.len()).into());
    }
    load_bodies(&dlg, &state, repo.workdir());
    {
        let state = state.clone();
        let rel = rel.to_owned();
        dlg.on_line_tip(move |i, _| {
            let st = state.borrow();
            usize::try_from(i)
                .map(|i| tooltip_text(&st.blame, i, &rel, st.options.detect, &st.bodies))
                .unwrap_or_default()
                .into()
        });
    }
    {
        let weak = dlg.as_weak();
        let state = state.clone();
        dlg.on_view_changed(move |_| {
            let Some(d) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let view = window_view(&d);
            let regroup = view.filename != st.view.filename || view.orig_line != st.view.orig_line;
            let old = st.view;
            st.view = view;
            store_view(&mut st.settings, &old, &view);
            let _ = st.settings.save();
            // The file name and original line columns change the groups;
            // the others only what the window shows.
            if regroup {
                d.set_rows(ModelRc::new(VecModel::from(st.rows())));
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let state = state.clone();
        let workdir = repo.workdir().to_owned();
        let (rel, rev) = (rel.to_owned(), rev.map(str::to_owned));
        dlg.on_options_changed(move || {
            let Some(d) = weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let old = st.options.clone();
                st.options.detect = detect_level([
                    d.get_detect_0(),
                    d.get_detect_1(),
                    d.get_detect_2(),
                    d.get_detect_3(),
                    d.get_detect_4(),
                ]);
                st.options.ignore_whitespace = d.get_ignore_whitespace();
                st.options.first_parent = d.get_first_parent();
                let new = st.options.clone();
                store_options(&mut st.settings, &old, &new);
                let _ = st.settings.save();
            }
            reblame(&d, &state, &workdir, &rel, rev.as_deref());
        });
    }
    {
        let workdir = repo.workdir().to_owned();
        dlg.on_open_settings(move || {
            spawn_launcher(
                &Invocation::new("settings")
                    .with_paths([workdir.clone()])
                    .with("page", "blame"),
            );
        });
    }
    {
        let weak = dlg.as_weak();
        let state = state.clone();
        dlg.on_selected(move |i| {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            if let Some(l) = st.blame.lines.get(i as usize)
                && let Some(c) = st.blame.commits.get(&l.commit)
            {
                d.set_status_text(
                    format!(
                        "{}  {} <{}>  {}  {}",
                        &c.id[..c.id.len().min(8)],
                        c.author,
                        c.author_mail,
                        crate::format::short_datetime(c.author_time, c.author_offset),
                        c.summary
                    )
                    .into(),
                );
            }
        });
    }
    {
        let state = state.clone();
        let abs = abs.clone();
        dlg.on_activated(move |i| {
            let commit = match state.borrow().blame.lines.get(i as usize) {
                Some(l) => l.commit.clone(),
                None => return,
            };
            if is_uncommitted(&commit) {
                return; // "Not Committed Yet"
            }
            spawn_launcher(
                &Invocation::new("log")
                    .with_paths([abs.clone()])
                    .with("rev", commit),
            );
        });
    }
    // Line menu (spec-menus.md §9.1).
    let previous = {
        let state = state.clone();
        let workdir = repo.workdir().to_owned();
        let rel = rel.to_owned();
        move |i: i32| -> Vec<koopagit_core::blame::PreviousFile> {
            let (commit, file) = {
                let st = state.borrow();
                let Some(l) = usize::try_from(i).ok().and_then(|i| st.blame.lines.get(i)) else {
                    return Vec::new();
                };
                (l.commit.clone(), line_path(&st.blame, l, &rel))
            };
            if is_uncommitted(&commit) {
                return Vec::new();
            }
            Repo::discover(&workdir)
                .and_then(|r| r.previous_files(&commit, &file))
                .unwrap_or_default()
        }
    };
    {
        let previous = previous.clone();
        let cache = state.borrow().menus.clone();
        dlg.on_line_menu(move |i| {
            let previous = previous.clone();
            cache.get(i, move || vmenu::blame_line(previous(i).len()))
        });
    }
    {
        let state = state.clone();
        let workdir = repo.workdir().to_owned();
        let rel = rel.to_owned();
        dlg.on_line_menu_action(move |i, id| {
            let Some((action, parent)) = vmenu::decode_blame(id) else {
                return;
            };
            let (sha, orig_line, file) = {
                let st = state.borrow();
                let Some(l) = usize::try_from(i).ok().and_then(|i| st.blame.lines.get(i)) else {
                    return;
                };
                (
                    l.commit.clone(),
                    l.orig_line,
                    workdir.join(line_path(&st.blame, l, &rel)),
                )
            };
            let prev = previous(i);
            let target = prev.get(parent.saturating_sub(1));
            match action {
                vmenu::BlameAction::BlamePrevious => {
                    if let Some(p) = target {
                        spawn_launcher(
                            &Invocation::new("blame")
                                .with_paths([workdir.join(&p.path)])
                                .with("endrev", p.parent.clone())
                                .with("line", orig_line.to_string()),
                        );
                    }
                }
                vmenu::BlameAction::CompareWithPrevious => {
                    if let Some(p) = target {
                        spawn_launcher(
                            &Invocation::new("diff")
                                .with_paths([workdir.join(&p.path)])
                                .with("startrev", p.parent.clone())
                                .with("endrev", sha),
                        );
                    }
                }
                vmenu::BlameAction::ShowLog => spawn_launcher(
                    &Invocation::new("log")
                        .with_paths([file])
                        .with("rev", sha.clone())
                        .with("endrev", sha),
                ),
                vmenu::BlameAction::CopySha => {
                    let _ = crate::clipboard::copy(&sha);
                }
                vmenu::BlameAction::CopyLog => {
                    // The §2.4 "Full data" format, as the Log copies it.
                    let entry = koopagit_core::Repo::discover(&workdir)
                        .ok()
                        .and_then(|r| r.log_entries(std::slice::from_ref(&sha)).ok())
                        .and_then(|e| e.into_iter().next());
                    if let Some(e) = entry {
                        let commit = crate::logactions::full_copy_commit(&workdir, &e);
                        let text = crate::log_menu::copy_text(
                            crate::log_menu::LogAction::CopyFull,
                            &[commit],
                            false,
                        );
                        let _ = crate::clipboard::copy(&text);
                    }
                }
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let state = state.clone();
        dlg.on_copy(move || {
            let Some(d) = weak.upgrade() else { return };
            let st = state.borrow();
            if let Some(l) = usize::try_from(d.get_current())
                .ok()
                .and_then(|i| st.blame.lines.get(i))
            {
                let _ = crate::clipboard::copy(l.content.trim_end_matches(['\r', '\n']));
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_close_viewer(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    if let Some(l) = line {
        let n = state.borrow().blame.lines.len();
        let row = l.saturating_sub(1).min(n.saturating_sub(1));
        dlg.set_current(row as i32);
    }
    crate::window::run(&dlg, crate::window::names::BLAME)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::blame::parse_porcelain;

    fn sha(c: char) -> String {
        c.to_string().repeat(40)
    }

    #[test]
    fn inter_color_ends_middle_and_clamp() {
        let (old, new) = ([255, 255, 255], [255, 255, 80]);
        assert_eq!(inter_color(old, new, 0), old);
        assert_eq!(inter_color(old, new, 100), new);
        assert_eq!(inter_color(old, new, 150), new);
        // (80 * 50 + 255 * 50) / 100 = 167.5, integer maths.
        assert_eq!(inter_color(old, new, 50), [255, 255, 167]);
        assert_eq!(
            inter_color([0, 100, 200], [200, 100, 0], 25),
            [50, 100, 150]
        );
    }

    #[test]
    fn age_slider_is_upstreams() {
        assert_eq!(age_slider(0, 1), 50);
        assert_eq!([age_slider(0, 2), age_slider(1, 2)], [66, 33]);
        assert_eq!(
            [age_slider(0, 3), age_slider(1, 3), age_slider(2, 3)],
            [75, 50, 25]
        );
    }

    #[test]
    fn default_colours_for_one_two_and_three_commits() {
        let c = AgeColors::default();
        assert_eq!(c.new_light, [255, 255, 80]);
        assert_eq!(c.old_light, [255, 255, 255]);
        assert_eq!(c.new_dark, [80, 80, 0]);
        assert_eq!(c.old_dark, [32, 32, 32]);
        let light = |rank, n| inter_color(c.old_light, c.new_light, age_slider(rank, n))[2];
        assert_eq!(light(0, 1), 167);
        assert_eq!([light(0, 2), light(1, 2)], [139, 197]);
        assert_eq!([light(0, 3), light(1, 3), light(2, 3)], [123, 167, 211]);
        let dark = |rank, n| inter_color(c.old_dark, c.new_dark, age_slider(rank, n));
        assert_eq!(dark(0, 1), [56, 56, 16]);
    }

    #[test]
    fn view_and_colours_from_the_settings() {
        let mut s = Settings::default();
        assert_eq!(BlameView::from_settings(&s), BlameView::default());
        assert_eq!(AgeColors::from_settings(&s), AgeColors::default());
        s.set(KEY_SHOW_AUTHOR, 0);
        s.set(KEY_SHOW_DATE, 1);
        s.set(KEY_SHOW_FILENAME, 1);
        s.set(KEY_SHOW_ORIG_LINE, 1);
        s.set(KEY_COLOR_AGE, 0);
        s.set(KEY_NEW_COLOR, 255);
        s.set(KEY_OLD_COLOR_DARK, 0);
        assert_eq!(
            BlameView::from_settings(&s),
            BlameView {
                author: false,
                date: true,
                filename: true,
                orig_line: true,
                color_age: false,
            }
        );
        let c = AgeColors::from_settings(&s);
        assert_eq!((c.new_light, c.old_dark), ([255, 0, 0], [0, 0, 0]));
    }

    #[test]
    fn view_and_options_are_stored_where_they_are_read() {
        let mut s = Settings::default();
        let v = BlameView {
            author: false,
            date: true,
            filename: true,
            orig_line: false,
            color_age: false,
        };
        store_view(&mut s, &BlameView::default(), &v);
        assert_eq!(BlameView::from_settings(&s), v);
        assert_eq!(s.get(KEY_SHOW_AUTHOR), Some("0"));
        assert_eq!(s.get(KEY_SHOW_DATE), Some("1"));
        // Unchanged toggles write nothing.
        assert_eq!(s.get(KEY_SHOW_ORIG_LINE), None);
        let o = BlameOptions {
            detect: DetectMoved::AtFileCreation,
            ignore_whitespace: true,
            first_parent: true,
            ..BlameOptions::default()
        };
        store_options(&mut s, &BlameOptions::default(), &o);
        assert_eq!(s.get(KEY_DETECT), Some("3"));
        // Only the changed option is written: a detect level the settings
        // page saved meanwhile stays.
        let mut page = Settings::default();
        page.set(KEY_DETECT, 2);
        store_options(
            &mut page,
            &BlameOptions::default(),
            &BlameOptions {
                ignore_whitespace: true,
                ..BlameOptions::default()
            },
        );
        assert_eq!(page.get(KEY_DETECT), Some("2"));
        assert_eq!(page.get(KEY_IGNORE_WS), Some("1"));
        assert_eq!(page.get(KEY_FIRST_PARENT), None);
        let back = BlameOptions::from_settings(&s);
        assert_eq!(
            (back.detect, back.ignore_whitespace, back.first_parent),
            (DetectMoved::AtFileCreation, true, true)
        );
    }

    #[test]
    fn detect_level_and_kept_line() {
        assert_eq!(detect_level([false; 5]), DetectMoved::Disabled);
        assert_eq!(
            detect_level([false, false, true, false, false]),
            DetectMoved::FromModifiedFiles
        );
        assert_eq!(
            detect_level([false, false, false, false, true]),
            DetectMoved::FromExistingFiles
        );
        assert_eq!(keep_line(-1, 10), -1);
        assert_eq!(keep_line(4, 10), 4);
        assert_eq!(keep_line(40, 10), 9);
        assert_eq!(keep_line(3, 0), -1);
    }

    #[test]
    fn tooltip_text_with_and_without_a_body() {
        let b = sample();
        let a = sha('a');
        let none = HashMap::new();
        let head = format!("Revision: {a}\nAuthor: A <>\nDate: 1970-01-01 00:00\nMessage:\ns");
        assert_eq!(tooltip_text(&b, 0, "x", DetectMoved::Disabled, &none), head);
        let bodies = HashMap::from([(a.clone(), "one\n\ntwo".to_owned())]);
        assert_eq!(
            tooltip_text(&b, 0, "x", DetectMoved::Disabled, &bodies),
            format!("{head}\none\n\ntwo")
        );
        // A blank body adds nothing; past the end gives nothing.
        let blank = HashMap::from([(a.clone(), String::new())]);
        assert_eq!(
            tooltip_text(&b, 0, "x", DetectMoved::Disabled, &blank),
            head
        );
        assert_eq!(tooltip_text(&b, 9, "x", DetectMoved::Disabled, &none), "");
    }

    #[test]
    fn tooltip_file_name_rule() {
        let b = sample();
        let has = |i, d| tooltip_text(&b, i, "x", d, &HashMap::new()).contains("\nFile name: ");
        // Line 2 comes from y, not from the blamed x.
        assert!(!has(0, DetectMoved::Disabled));
        assert!(has(1, DetectMoved::Disabled));
        assert!(!has(0, DetectMoved::WithinFile));
        assert!(has(0, DetectMoved::FromModifiedFiles));
        assert!(has(0, DetectMoved::FromExistingFiles));
        assert!(
            tooltip_text(&b, 1, "x", DetectMoved::Disabled, &HashMap::new())
                .contains("\nFile name: y\nAuthor: ")
        );
    }

    #[test]
    fn tooltip_cuts_long_bodies_and_long_text() {
        let b = sample();
        let a = sha('a');
        let tip = |body: String| {
            tooltip_text(
                &b,
                0,
                "x",
                DetectMoved::Disabled,
                &HashMap::from([(a.clone(), body)]),
            )
        };
        let body_of = |t: String| t.split_once("\ns\n").unwrap().1.to_owned();
        // 15 short lines stay; a 16th is cut.
        let lines = |n: usize| {
            (1..=n)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(body_of(tip(lines(15))), lines(15));
        assert_eq!(body_of(tip(lines(16))), format!("{}\n...", lines(15)));
        // A 71-character line counts twice: 7 of them and one short line fill 15.
        let long = "y".repeat(71);
        let body = format!("{}\nz\nw", [long.as_str(); 7].join("\n"));
        assert_eq!(
            body_of(tip(body)),
            format!("{}\nz\n...", [long.as_str(); 7].join("\n"))
        );
        // One line longer than 15 lines' worth is cut at once.
        assert_eq!(body_of(tip("q".repeat(9000))), "...");
    }

    #[test]
    fn tooltip_whole_text_is_cut_at_8000() {
        let mut b = sample();
        let a = sha('a');
        b.commits.get_mut(&a).unwrap().summary = "s".repeat(9000);
        let t = tooltip_text(&b, 0, "x", DetectMoved::Disabled, &HashMap::new());
        assert_eq!(t.chars().count(), TIP_MAX_CHARS + 3);
        assert!(t.ends_with("s..."));
    }

    /// a (time 300) lines 1 and 2 from x and y; b (time 100) line 3;
    /// uncommitted line 4 with a tab.
    fn sample() -> Blame {
        parse_porcelain(&format!(
            "{a} 1 1 1\nauthor A\ncommitter-time 300\nsummary s\nfilename x\n\tl1\n\
             {a} 5 2 1\nfilename y\n\tl2\n\
             {b} 3 3 1\nauthor B\ncommitter-time 100\nsummary t\nfilename x\n\tl3\n\
             {z} 4 4 1\nauthor Not Committed Yet\ncommitter-time 900\nsummary u\nfilename x\n\t\tl4\n",
            a = sha('a'),
            b = sha('b'),
            z = sha('0'),
        ))
    }

    #[test]
    fn rows_group_by_commit_and_the_shown_columns() {
        let b = sample();
        let first = |v: BlameView| {
            blame_rows(&b, &v, 4, &AgeColors::default())
                .iter()
                .map(|r| r.first_of_group)
                .collect::<Vec<_>>()
        };
        let base = BlameView::default();
        assert_eq!(first(base), [true, false, true, true]);
        assert_eq!(
            first(BlameView {
                filename: true,
                ..base
            }),
            [true, true, true, true]
        );
        assert_eq!(
            first(BlameView {
                orig_line: true,
                ..base
            }),
            [true, true, true, true]
        );
        // The other toggles change nothing.
        assert_eq!(
            first(BlameView {
                author: false,
                date: true,
                color_age: false,
                ..base
            }),
            [true, false, true, true]
        );
    }

    #[test]
    fn rows_carry_file_names_ages_and_commit_indexes() {
        let b = sample();
        let rows = blame_rows(&b, &BlameView::default(), 8, &AgeColors::default());
        let f = |g: &dyn Fn(&BlameRow) -> String| rows.iter().map(g).collect::<Vec<_>>();
        assert_eq!(f(&|r| r.filename.to_string()), ["x", "y", "x", "x"]);
        assert_eq!(f(&|r| r.orig_line.to_string()), ["1", "5", "3", "4"]);
        assert_eq!(f(&|r| r.text.to_string()), ["l1", "l2", "l3", "        l4"]);
        assert_eq!(
            rows.iter().map(|r| r.commit_index).collect::<Vec<_>>(),
            [0, 0, 1, 2]
        );
        assert_eq!(
            rows.iter().map(|r| r.aged).collect::<Vec<_>>(),
            [true, true, true, false]
        );
        // a is the newer of two ranked commits: slider 66; b: 33.
        let c = AgeColors::default();
        assert_eq!(
            rows[0].age_light,
            color(inter_color(c.old_light, c.new_light, 66))
        );
        assert_eq!(
            rows[2].age_light,
            color(inter_color(c.old_light, c.new_light, 33))
        );
        assert_eq!(
            rows[2].age_dark,
            color(inter_color(c.old_dark, c.new_dark, 33))
        );
        assert_eq!(filename_cols(&b), 1);
        // The line menu uses each line's own path: line 2 came from y.
        let paths: Vec<String> = b.lines.iter().map(|l| line_path(&b, l, "r")).collect();
        assert_eq!(paths, ["x", "y", "x", "x"]);
        let mut bare = b.lines[0].clone();
        bare.filename.clear();
        assert_eq!(line_path(&b, &bare, "r"), "x");
        bare.commit = sha('c');
        assert_eq!(line_path(&b, &bare, "r"), "r");
        assert_eq!(filename_cols(&Blame::default()), 1);
    }
}
