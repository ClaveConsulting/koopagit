//! Rust side of the shared side-by-side diff pane (`DiffPane` global in
//! diffpane.slint): the row model with its folds, the overview ruler, the
//! current difference and navigation, and each side's caret, selection and
//! copy.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use koopagit_core::Repo;
use koopagit_core::compare::RevPair;
use koopagit_core::diff::{self, RowKind};
use koopagit_core::diffload::{FileDiff, ViewRow, fold, locate, ruler_marks};
use koopagit_core::highlight::{Span, highlight_until};
use koopagit_core::linecols::{LONG_LINE_COLS, Line};
use koopagit_core::settings::Settings;
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use crate::diffcaret::{self, Caret, Drawn, Lines, Move, Pos, SideView};
use crate::{DiffPane, DiffRow, RulerMark, Seg, TextSpan};

/// TortoiseGitMerge's font settings, which the pane uses.
const FONT_NAME: &str = r"TortoiseGitMerge\LogFontName";
const FONT_SIZE: &str = r"TortoiseGitMerge\LogFontSize";

/// TortoiseGitMerge's tab size, which the pane uses.
pub const TAB_SIZE: &str = r"TortoiseGitMerge\TabSize";

/// The largest tab size a setting may give; a mistyped value above it would
/// make every tab a page wide.
pub const MAX_TAB_SIZE: usize = 64;

/// A tab size from settings: the number under `key`, or
/// `DEFAULT_TAB_SIZE` when missing, not a number, 0 or above
/// `MAX_TAB_SIZE`.
pub fn tab_setting(s: &Settings, key: &str) -> usize {
    s.get(key)
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| (1..=MAX_TAB_SIZE).contains(v))
        .unwrap_or(diff::DEFAULT_TAB_SIZE)
}

/// The pane font: `TortoiseGitMerge\LogFontName` and `LogFontSize` (in
/// pixels), defaulting to the bundled Cascadia Code at 13.
pub fn font_from_settings(s: &Settings) -> (String, f32) {
    font_setting(s, FONT_NAME, FONT_SIZE, "Cascadia Code", 13.0)
}

/// A font from settings: the family under `name_key` and the pixel size
/// (4 to 72) under `size_key`, each falling back to its default when missing,
/// blank or invalid.
pub fn font_setting(
    s: &Settings,
    name_key: &str,
    size_key: &str,
    default_name: &str,
    default_size: f32,
) -> (String, f32) {
    let name = s
        .get(name_key)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(default_name);
    let size = s
        .get(size_key)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| (4.0..=72.0).contains(v))
        .unwrap_or(default_size);
    (name.to_owned(), size)
}

/// Gives `c`'s pane the font and the tab size from `s`.
pub fn apply_font<C>(c: &C, s: &Settings)
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    let (name, size) = font_from_settings(s);
    let g = c.global::<DiffPane>();
    g.set_font_family(name.into());
    g.set_font_size(size);
    g.set_tab_size(tab_setting(s, TAB_SIZE) as i32);
}

/// The tab size `apply_font` gave `c`'s pane.
pub fn pane_tab_size<C>(c: &C) -> usize
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    usize::try_from(c.global::<DiffPane>().get_tab_size())
        .ok()
        .filter(|v| (1..=MAX_TAB_SIZE).contains(v))
        .unwrap_or(diff::DEFAULT_TAB_SIZE)
}

/// Sets up the pane of a built-in diff (Compare Revisions, the Log): its
/// font from `s`, and no editing.
pub fn setup_builtin<C>(c: &C, s: &Settings)
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    apply_font(c, s);
    c.global::<DiffPane>().set_read_only(true);
}

/// The diff options of the pane toolbar's whitespace and case choices, on
/// top of `base` (whose whitespace choice applies when it ignores more),
/// with the pane's tab size.
pub fn pane_options<C>(c: &C, base: diff::DiffOptions) -> diff::DiffOptions
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    let g = c.global::<DiffPane>();
    let pane = match g.get_whitespace() {
        1 => diff::Whitespace::IgnoreChanges,
        2 => diff::Whitespace::IgnoreAll,
        _ => diff::Whitespace::Compare,
    };
    let rank = |w: diff::Whitespace| match w {
        diff::Whitespace::Compare => 0,
        diff::Whitespace::IgnoreChanges => 1,
        diff::Whitespace::IgnoreAll => 2,
    };
    diff::DiffOptions {
        whitespace: if rank(pane) > rank(base.whitespace) {
            pane
        } else {
            base.whitespace
        },
        ignore_case: base.ignore_case || g.get_ignore_case(),
        tab_size: pane_tab_size(c),
        ..base
    }
}

/// The header labels of a built-in pane: each side's revision, the left one
/// with its old path when the file was renamed.
pub fn side_labels(repo: &Repo, pair: &RevPair, old_path: &str, path: &str) -> (String, String) {
    let left = if old_path == path {
        repo.side_label(&pair.base)
    } else {
        repo.side_title(&pair.base, old_path)
    };
    (left, repo.side_label(&pair.target))
}

/// `path` split for the pane header: the folder with its trailing `/`, and
/// the file name.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rfind(['/', '\\']) {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    }
}

/// "change 2 of 12" for the current difference (`current` a diff row),
/// "12 changes" when none is current, empty without differences.
pub fn change_text(blocks: &[usize], rows: &[diff::AlignedRow], current: Option<usize>) -> String {
    let n = blocks.len();
    if n == 0 {
        return String::new();
    }
    let at = current
        .filter(|&c| rows.get(c).is_some_and(|r| r.kind != RowKind::Equal))
        .and_then(|c| blocks.iter().rposition(|&b| b <= c));
    match at {
        Some(i) => format!("change {} of {n}", i + 1),
        None if n == 1 => "1 change".to_owned(),
        None => format!("{n} changes"),
    }
}

/// Columns sent to the view for one side of a row: `[start, end)`.
type Cols = (usize, usize);

/// Columns per step of the column window.
pub const WINDOW_CHUNK: usize = 512;

/// The column window for a view scrolled `h_offset` sideways, `text_width`
/// wide, `char_width` per column: the visible columns widened to 512-column
/// chunks, with one chunk of margin each side. Before the view is laid out
/// (`text_width` 0) the visible width is one chunk.
pub fn column_window(h_offset: f32, text_width: f32, char_width: f32) -> Cols {
    let cw = if char_width > 0.0 { char_width } else { 1.0 };
    let first = (h_offset.max(0.0) / cw).floor() as usize;
    let last = if text_width > 0.0 {
        ((h_offset.max(0.0) + text_width) / cw).ceil() as usize
    } else {
        first + WINDOW_CHUNK
    };
    let start = (first / WINDOW_CHUNK).saturating_sub(1) * WINDOW_CHUNK;
    let end = (last.div_ceil(WINDOW_CHUNK) + 1) * WINDOW_CHUNK;
    (start, end)
}

/// The columns of `line` (`len` chars) the view gets: all of a line of up
/// to `LONG_LINE_COLS`, only `window` of a longer one.
fn shown_cols(len: usize, window: Cols) -> Cols {
    if len > LONG_LINE_COLS {
        (window.0.min(len), window.1.min(len))
    } else {
        (0, len)
    }
}

/// Byte offsets of chars of one line, walking forward from the last one
/// asked for (and from the line's index when asked for an earlier one).
struct ByteCursor<'a> {
    line: Line<'a>,
    ch: usize,
    byte: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(line: Line<'a>, ch: usize) -> Self {
        ByteCursor {
            line,
            ch,
            byte: line.byte_of(ch),
        }
    }

    fn byte(&mut self, ch: usize) -> usize {
        if ch < self.ch {
            *self = ByteCursor::new(self.line, ch);
        }
        for c in self.line.text[self.byte..].chars().take(ch - self.ch) {
            self.byte += c.len_utf8();
        }
        self.ch = ch;
        self.byte
    }
}

/// One side's spans within its shown columns (`shown_cols`): coloured runs
/// when `hl` has them for this line, else a single plain span; none for
/// padding and empty lines. Spans keep their absolute column; one that
/// crosses the window's edge is cut there.
fn line_spans(line: Option<Line>, hl: Option<&[Span]>, window: Cols) -> ModelRc<TextSpan> {
    let Some(line) = line.filter(|l| !l.is_empty()) else {
        return ModelRc::new(VecModel::default());
    };
    let (ws, we) = shown_cols(line.len(), window);
    let mut at = ByteCursor::new(line, ws);
    let mut out = Vec::new();
    let mut push = |col: usize, len: usize, cls: i32| {
        let (a, b) = (col.max(ws), (col + len).min(we));
        if a >= b {
            return;
        }
        let (ba, bb) = (at.byte(a), at.byte(b));
        out.push(TextSpan {
            text: line.text[ba..bb].into(),
            col: a as i32,
            cls,
        });
    };
    match hl.filter(|s| !s.is_empty()) {
        None => push(ws, we - ws, 0),
        Some(spans) => {
            // The first span that ends after the window's start.
            let k = spans.partition_point(|s| s.col + s.len <= ws);
            let mut col = ws;
            for s in &spans[k..] {
                if s.col >= we {
                    break;
                }
                if s.col > col {
                    push(col, s.col - col, 0);
                }
                push(s.col, s.len, s.class as i32);
                col = col.max(s.col + s.len);
            }
            if col < we {
                push(col, we - col, 0);
            }
        }
    }
    ModelRc::new(VecModel::from(out))
}

/// Syntax colouring of both sides of a diff, by display line.
#[derive(Debug, Clone, Default)]
pub struct Highlight {
    pub left: Option<Vec<Vec<Span>>>,
    pub right: Option<Vec<Vec<Span>>>,
}

/// What the worker needs to colour a diff after it has been sent: the same
/// diff the pane shows, shared, not a copy of its lines.
pub struct HighlightJob {
    path: String,
    diff: Arc<FileDiff>,
}

impl HighlightJob {
    pub fn of(path: &str, diff: Arc<FileDiff>) -> Self {
        HighlightJob {
            path: path.to_owned(),
            diff,
        }
    }

    /// Colours both sides (slow for big files: worker thread only). `None`
    /// when the file type is unknown or `cancelled` fired.
    pub fn run(self, cancelled: impl Fn() -> bool) -> Option<Highlight> {
        let left = highlight_until(&self.path, &self.diff.left, &cancelled);
        let right = highlight_until(&self.path, &self.diff.right, &cancelled);
        (left.is_some() || right.is_some()).then_some(Highlight { left, right })
    }
}

/// Every row of `diff`, nothing folded, no colouring, the column window at
/// its start.
pub fn diff_rows(diff: &FileDiff) -> Vec<DiffRow> {
    let hl = Highlight::default();
    let window = column_window(0.0, 0.0, 1.0);
    (0..diff.rows.len())
        .map(|k| data_row(diff, &hl, k, window))
        .collect()
}

fn kind_code(kind: RowKind) -> i32 {
    match kind {
        RowKind::Equal => 0,
        RowKind::Removed => 1,
        RowKind::Added => 2,
        RowKind::Changed => 3,
    }
}

/// Row `k` of `diff`, coloured from `hl`, long lines cut to `window`.
fn data_row(diff: &FileDiff, hl: &Highlight, k: usize, window: Cols) -> DiffRow {
    let number = |i: Option<usize>| i.map(|i| (i + 1).to_string()).unwrap_or_default().into();
    let r = &diff.rows[k];
    let seg = diff.segments.get(k).and_then(|s| s.as_ref());
    let side = |side: usize, idx: Option<usize>, hl: &Option<Vec<Vec<Span>>>, segs| {
        let line = idx.and_then(|i| diff.shown_line_at(side, i));
        let spans = idx.and_then(|i| hl.as_ref()?.get(i)).map(Vec::as_slice);
        let cols = line.map_or((0, 0), |l| shown_cols(l.len(), window));
        (
            line_spans(line, spans, window),
            seg_model(segs, line.is_some_and(|l| l.len() > LONG_LINE_COLS), cols),
        )
    };
    let (lspans, lsegs) = side(0, r.left, &hl.left, seg.map(|s| &s.0));
    let (rspans, rsegs) = side(1, r.right, &hl.right, seg.map(|s| &s.1));
    DiffRow {
        lno: number(r.left),
        rno: number(r.right),
        kind: kind_code(r.kind),
        lspans,
        rspans,
        lsegs,
        rsegs,
        fold: 0,
    }
}

/// Changed-character ranges for the view; those of a long line (`cut`)
/// are cut to its shown columns `cols`.
fn seg_model(v: Option<&Vec<std::ops::Range<usize>>>, cut: bool, cols: Cols) -> ModelRc<Seg> {
    let v = v.map_or(&[][..], Vec::as_slice);
    let v = if cut {
        &v[v.partition_point(|r| r.end <= cols.0)..]
    } else {
        v
    };
    let out: Vec<Seg> = v
        .iter()
        .map(|r| {
            if cut {
                r.start.max(cols.0)..r.end.min(cols.1)
            } else {
                r.clone()
            }
        })
        .take_while(|r| !cut || r.start < cols.1)
        .filter(|r| !cut || r.start < r.end)
        .map(|r| Seg {
            col: r.start as i32,
            len: (r.end - r.start) as i32,
        })
        .collect();
    ModelRc::new(VecModel::from(out))
}

/// The pane row for `v`: a diff row or a fold bar.
fn view_row(diff: &FileDiff, hl: &Highlight, v: ViewRow, window: Cols) -> DiffRow {
    match v {
        ViewRow::Row(k) => data_row(diff, hl, k, window),
        ViewRow::Fold { count, .. } => DiffRow {
            kind: 4,
            fold: count as i32,
            ..DiffRow::default()
        },
    }
}

/// What the list's rows are built from.
struct RowsState {
    diff: Arc<FileDiff>,
    /// The colouring of `diff`.
    hl: Highlight,
    /// The diff's rows with long unchanged runs folded into bars.
    view: Vec<ViewRow>,
    /// The columns of long lines sent to the view.
    window: Cols,
    /// The diff rows with a long line on either side, sorted.
    long_rows: Vec<usize>,
}

impl Default for RowsState {
    fn default() -> Self {
        RowsState {
            diff: Arc::default(),
            hl: Highlight::default(),
            view: Vec::new(),
            window: column_window(0.0, 0.0, 1.0),
            long_rows: Vec::new(),
        }
    }
}

/// The diff rows of `diff` with a display line over `LONG_LINE_COLS`
/// chars on either side, sorted.
fn long_rows(diff: &FileDiff) -> Vec<usize> {
    let long = |side: usize, idx: Option<usize>| {
        idx.and_then(|i| diff.long_lines.get(side, i))
            .is_some_and(|l| l.display.len() > LONG_LINE_COLS)
    };
    if diff.long_lines.left.is_empty() && diff.long_lines.right.is_empty() {
        return Vec::new();
    }
    (0..diff.rows.len())
        .filter(|&k| long(0, diff.rows[k].left) || long(1, diff.rows[k].right))
        .collect()
}

/// A notification `DiffRows` sent (kept for the tests).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    Reset,
    Changed(usize),
    Added(usize, usize),
}

/// The pane's list: builds each `DiffRow` when the list asks for it, from
/// the diff, the view and the colouring. Nothing is cached, and no borrow is
/// held across a notification, so the list may ask for rows from inside one.
#[derive(Default)]
pub struct DiffRows {
    state: RefCell<RowsState>,
    notify: ModelNotify,
    #[cfg(test)]
    notes: RefCell<Vec<Note>>,
    #[cfg(test)]
    built: Cell<usize>,
}

impl Model for DiffRows {
    type Data = DiffRow;

    fn row_count(&self) -> usize {
        self.state.borrow().view.len()
    }

    fn row_data(&self, i: usize) -> Option<DiffRow> {
        let s = self.state.borrow();
        let v = *s.view.get(i)?;
        #[cfg(test)]
        self.built.set(self.built.get() + 1);
        Some(view_row(&s.diff, &s.hl, v, s.window))
    }

    /// The view never writes the pane's rows.
    fn set_row_data(&self, _row: usize, _data: DiffRow) {}

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl DiffRows {
    fn reset(&self) {
        #[cfg(test)]
        self.notes.borrow_mut().push(Note::Reset);
        self.notify.reset();
    }

    fn changed(&self, i: usize) {
        #[cfg(test)]
        self.notes.borrow_mut().push(Note::Changed(i));
        self.notify.row_changed(i);
    }

    fn added(&self, i: usize, count: usize) {
        #[cfg(test)]
        self.notes.borrow_mut().push(Note::Added(i, count));
        self.notify.row_added(i, count);
    }

    /// Shows `diff` as `view`, without colouring.
    pub fn set_diff(&self, diff: Arc<FileDiff>, view: Vec<ViewRow>) {
        {
            let mut s = self.state.borrow_mut();
            s.long_rows = long_rows(&diff);
            s.diff = diff;
            s.hl = Highlight::default();
            s.view = view;
        }
        self.reset();
    }

    /// Shows the current diff as `view` (the whole-file toggle).
    pub fn set_view(&self, view: Vec<ViewRow>) {
        self.state.borrow_mut().view = view;
        self.reset();
    }

    /// Opens the fold bar at list row `i` in place: the bar becomes its
    /// first row and the others are added below it. This is the view `fold`
    /// builds with the bar's `first` expanded. Returns that `first`; `None`
    /// when row `i` is no fold bar.
    pub fn open_fold(&self, i: usize) -> Option<usize> {
        let (first, count) = {
            let mut s = self.state.borrow_mut();
            let Some(&ViewRow::Fold { first, count }) = s.view.get(i) else {
                return None;
            };
            s.view
                .splice(i..=i, (first..first + count).map(ViewRow::Row));
            (first, count)
        };
        self.changed(i);
        if count > 1 {
            self.added(i + 1, count - 1);
        }
        Some(first)
    }

    /// Colours the current diff with `hl`; `false`, and nothing changes,
    /// when `hl` was computed for another diff.
    pub fn set_highlight(&self, hl: Highlight) -> bool {
        let text_rows: Vec<usize> = {
            let mut s = self.state.borrow_mut();
            let fits = |h: &Option<Vec<Vec<Span>>>, lines: &[String]| {
                h.as_ref().is_none_or(|h| h.len() == lines.len())
            };
            if !fits(&hl.left, &s.diff.left) || !fits(&hl.right, &s.diff.right) {
                return false;
            }
            s.hl = hl;
            s.view
                .iter()
                .enumerate()
                .filter(|(_, v)| matches!(v, ViewRow::Row(_)))
                .map(|(i, _)| i)
                .collect()
        };
        for i in text_rows {
            self.changed(i);
        }
        true
    }

    /// Sends long lines' columns `window` from now on; notifies the shown
    /// rows of long lines when it moved.
    pub fn set_window(&self, window: Cols) {
        let moved: Vec<usize> = {
            let mut s = self.state.borrow_mut();
            if s.window == window {
                return;
            }
            s.window = window;
            s.long_rows
                .iter()
                .filter_map(|&k| locate(&s.view, k)?.ok())
                .collect()
        };
        for i in moved {
            self.changed(i);
        }
    }

    /// The diff shown.
    pub fn diff(&self) -> Arc<FileDiff> {
        self.state.borrow().diff.clone()
    }

    /// Runs `f` on the diff and the view.
    pub fn with<R>(&self, f: impl FnOnce(&FileDiff, &[ViewRow]) -> R) -> R {
        let s = self.state.borrow();
        f(&s.diff, &s.view)
    }

    /// List row `i` of the view.
    pub fn get(&self, i: usize) -> Option<ViewRow> {
        self.state.borrow().view.get(i).copied()
    }

    /// Where diff row `row` is in the view (see `diffload::locate`).
    pub fn locate(&self, row: usize) -> Option<Result<usize, usize>> {
        locate(&self.state.borrow().view, row)
    }

    /// Rows in the view.
    pub fn len(&self) -> usize {
        self.state.borrow().view.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The ruler's marks for `diff`.
fn marks(diff: &FileDiff) -> Vec<RulerMark> {
    ruler_marks(&diff.rows)
        .into_iter()
        .map(|m| RulerMark {
            start: m.start,
            len: m.len,
            kind: kind_code(m.kind),
        })
        .collect()
}

/// The text one side of a row shows, spans placed at their columns.
pub fn side_text(spans: &ModelRc<TextSpan>) -> String {
    let mut out = String::new();
    let mut col = 0;
    for s in spans.iter() {
        let at = usize::try_from(s.col).unwrap_or(0);
        out.extend(std::iter::repeat_n(' ', at.saturating_sub(col)));
        out.push_str(&s.text);
        col = at.max(col) + s.text.chars().count();
    }
    out
}

/// Chars in the longest display line of `diff`.
fn max_cols(diff: &FileDiff) -> i32 {
    let longest = diff
        .left
        .iter()
        .chain(&diff.right)
        .map(|l| l.chars().count());
    longest.max().unwrap_or(0) as i32
}

/// What a key pressed in a side does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKey {
    /// A caret move; `true` extends the selection (Shift).
    Move(Move, bool),
    SelectAll,
    Copy,
    /// The previous (-1) or next (1) change.
    Change(i32),
    /// Opens a fold bar under the caret.
    Enter,
}

/// The action of a key pressed in a side: `key` the key text, `ctrl` Ctrl or
/// ⌘, `page` the rows PgUp/PgDn move. `None` for keys the pane leaves alone.
pub fn pane_key_action(
    key: &str,
    shift: bool,
    ctrl: bool,
    alt: bool,
    page: usize,
) -> Option<PaneKey> {
    if alt {
        return None;
    }
    let is = |k: Key| SharedString::from(k) == key;
    if is(Key::Return) {
        return (!shift && !ctrl).then_some(PaneKey::Enter);
    }
    // F7 / Shift+F7: the next / previous change, as in KoopaGitMerge.
    if is(Key::F7) {
        return (!ctrl).then_some(PaneKey::Change(if shift { -1 } else { 1 }));
    }
    if ctrl {
        if key.eq_ignore_ascii_case("a") {
            return Some(PaneKey::SelectAll);
        }
        if key.eq_ignore_ascii_case("c") || is(Key::Insert) {
            return Some(PaneKey::Copy);
        }
        // Ctrl+Shift+Up/Down step files (the view's own keys).
        if is(Key::UpArrow) {
            return (!shift).then_some(PaneKey::Change(-1));
        }
        if is(Key::DownArrow) {
            return (!shift).then_some(PaneKey::Change(1));
        }
    }
    let m = if is(Key::LeftArrow) {
        if ctrl { Move::WordLeft } else { Move::Left }
    } else if is(Key::RightArrow) {
        if ctrl { Move::WordRight } else { Move::Right }
    } else if is(Key::UpArrow) {
        Move::Up
    } else if is(Key::DownArrow) {
        Move::Down
    } else if is(Key::Home) {
        if ctrl { Move::DocStart } else { Move::Home }
    } else if is(Key::End) {
        if ctrl { Move::DocEnd } else { Move::End }
    } else if is(Key::PageUp) && !ctrl {
        Move::PageUp(page)
    } else if is(Key::PageDown) && !ctrl {
        Move::PageDown(page)
    } else {
        return None;
    };
    Some(PaneKey::Move(m, shift))
}

/// What the model needs from the window that holds the pane.
trait Access {
    fn current(&self) -> i32;
    fn set_current(&self, row: i32);
    fn set_current_range(&self, start: i32, end: i32);
    fn scroll_y(&self) -> f32;
    fn set_scroll_y(&self, y: f32);
    fn set_titles(&self, left: &str, right: &str);
    fn set_infos(&self, left: &str, right: &str);
    fn set_path(&self, path: &str);
    fn set_change_text(&self, text: &str);
    fn set_placeholder(&self, text: &str);
    fn row_height(&self) -> f32;
    fn set_max_cols(&self, cols: i32);
    fn max_cols(&self) -> i32;
    fn h_offset(&self) -> f32;
    fn set_h_offset(&self, x: f32);
    fn whole_file(&self) -> bool;
    fn set_whole_file(&self, on: bool);
    fn set_marks(&self, marks: Vec<RulerMark>);
    fn focus_side(&self) -> i32;
    fn caret_side(&self) -> i32;
    fn set_caret_side(&self, side: i32);
    fn set_drawn(&self, d: Drawn, on_fold: bool);
    fn view_height(&self) -> f32;
    fn text_width(&self) -> f32;
    fn char_width(&self) -> f32;
}

struct Window<C: ComponentHandle>(slint::Weak<C>);

impl<C: ComponentHandle> Window<C>
where
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    fn pane(&self, f: impl FnOnce(DiffPane<'_>)) {
        if let Some(c) = self.0.upgrade() {
            f(c.global::<DiffPane>());
        }
    }

    fn get<T>(&self, none: T, f: impl FnOnce(DiffPane<'_>) -> T) -> T {
        self.0.upgrade().map_or(none, |c| f(c.global::<DiffPane>()))
    }
}

impl<C> Access for Window<C>
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    fn current(&self) -> i32 {
        self.0
            .upgrade()
            .map_or(-1, |c| c.global::<DiffPane>().get_current())
    }
    fn set_current(&self, row: i32) {
        self.pane(|g| g.set_current(row));
    }
    fn set_current_range(&self, start: i32, end: i32) {
        self.pane(|g| {
            g.set_current_start(start);
            g.set_current_end(end);
        });
    }
    fn scroll_y(&self) -> f32 {
        self.0
            .upgrade()
            .map_or(0.0, |c| c.global::<DiffPane>().get_scroll_y())
    }
    fn set_scroll_y(&self, y: f32) {
        self.pane(|g| g.set_scroll_y(y));
    }
    fn set_titles(&self, left: &str, right: &str) {
        self.pane(|g| {
            g.set_left_title(left.into());
            g.set_right_title(right.into());
        });
    }
    fn set_infos(&self, left: &str, right: &str) {
        self.pane(|g| {
            g.set_left_info(left.into());
            g.set_right_info(right.into());
        });
    }
    fn set_path(&self, path: &str) {
        let (dir, name) = split_path(path);
        self.pane(|g| {
            g.set_path_dir(dir.into());
            g.set_path_name(name.into());
        });
    }
    fn set_change_text(&self, text: &str) {
        self.pane(|g| g.set_change_text(text.into()));
    }
    fn set_placeholder(&self, text: &str) {
        self.pane(|g| g.set_placeholder(text.into()));
    }
    fn row_height(&self) -> f32 {
        self.0
            .upgrade()
            .map_or(19.0, |c| c.global::<DiffPane>().get_row_height())
    }
    fn set_max_cols(&self, cols: i32) {
        self.pane(|g| g.set_max_cols(cols));
    }
    fn max_cols(&self) -> i32 {
        self.get(0, |g| g.get_max_cols())
    }
    fn h_offset(&self) -> f32 {
        self.get(0.0, |g| g.get_h_offset())
    }
    fn set_h_offset(&self, x: f32) {
        self.pane(|g| g.set_h_offset(x));
    }
    fn whole_file(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|c| c.global::<DiffPane>().get_whole_file())
    }
    fn set_whole_file(&self, on: bool) {
        self.pane(|g| g.set_whole_file(on));
    }
    fn set_marks(&self, marks: Vec<RulerMark>) {
        self.pane(|g| g.set_marks(ModelRc::new(VecModel::from(marks))));
    }
    fn focus_side(&self) -> i32 {
        self.get(-1, |g| g.get_focus_side())
    }
    fn caret_side(&self) -> i32 {
        self.get(1, |g| g.get_caret_side())
    }
    fn set_caret_side(&self, side: i32) {
        self.pane(|g| g.set_caret_side(side));
    }
    fn set_drawn(&self, d: Drawn, on_fold: bool) {
        self.pane(|g| {
            g.set_caret_on_fold(on_fold);
            g.set_caret_row(d.row);
            g.set_caret_col(d.col);
            g.set_sel_start_row(d.sel_start.0);
            g.set_sel_start_col(d.sel_start.1);
            g.set_sel_end_row(d.sel_end.0);
            g.set_sel_end_col(d.sel_end.1);
        });
    }
    fn view_height(&self) -> f32 {
        self.get(0.0, |g| g.get_view_height())
    }
    fn text_width(&self) -> f32 {
        self.get(0.0, |g| g.get_text_width())
    }
    fn char_width(&self) -> f32 {
        self.get(7.0, |g| g.get_char_width())
    }
}

/// The pane of one window. The list shows `view`: the diff's rows with long
/// unchanged runs folded into bars. Callers speak in diff rows (`FileDiff::rows`
/// indices: `jump`, `DiffPane.current`); the model maps them to list rows.
pub struct DiffPaneModel {
    /// The list's rows: the diff, its colouring and the view.
    rows: Rc<DiffRows>,
    /// `Fold::first` of the folds the user opened in this diff.
    expanded: RefCell<BTreeSet<usize>>,
    /// The `whole-file` setting `view` was built with.
    whole_file: Cell<bool>,
    /// The comparison and path `show_file` last showed (none after `set`
    /// or `clear`).
    file: RefCell<Option<(RevPair, String)>>,
    /// Each side's caret and selection (0 left, 1 right).
    carets: RefCell<[Caret; 2]>,
    /// The side whose caret the last key scrolled into view, until that
    /// key is released (`key_released`).
    followed: Cell<Option<usize>>,
    window: Box<dyn Access>,
}

impl DiffPaneModel {
    /// Gives `c`'s pane its row model and handles its fold bars, ruler and
    /// toolbar steps.
    pub fn attach<C>(c: &C) -> Rc<Self>
    where
        C: ComponentHandle + 'static,
        for<'a> DiffPane<'a>: slint::Global<'a, C>,
    {
        let rows = Rc::new(DiffRows::default());
        let g = c.global::<DiffPane>();
        g.set_rows(ModelRc::from(rows.clone()));
        let pane = Rc::new(DiffPaneModel {
            rows,
            expanded: RefCell::default(),
            whole_file: Cell::new(g.get_whole_file()),
            file: RefCell::default(),
            carets: RefCell::default(),
            followed: Cell::default(),
            window: Box::new(Window(c.as_weak())),
        });
        let weak = Rc::downgrade(&pane);
        g.on_expand_fold(move |i| {
            if let (Some(p), Ok(i)) = (weak.upgrade(), usize::try_from(i)) {
                p.expand_fold(i);
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_whole_file_changed(move || {
            if let Some(p) = weak.upgrade() {
                p.refresh_whole_file();
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_next_change(move || {
            if let Some(p) = weak.upgrade() {
                p.next_change();
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_previous_change(move || {
            if let Some(p) = weak.upgrade() {
                p.previous_change();
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_ruler_row(move |f| weak.upgrade().map_or(0, |p| p.ruler_row(f)));
        let weak = Rc::downgrade(&pane);
        g.on_ruler_fraction(move |i, end| {
            weak.upgrade()
                .map_or(f32::from(u8::from(end)), |p| p.ruler_fraction(i, end))
        });
        let weak = Rc::downgrade(&pane);
        g.on_pane_key(move |side, key, shift, ctrl, alt| {
            match (weak.upgrade(), usize::try_from(side)) {
                (Some(p), Ok(side)) => p.pane_key(side, &key, shift, ctrl, alt),
                _ => false,
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_columns_changed(move || {
            if let Some(p) = weak.upgrade() {
                p.update_columns();
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_key_released(move || {
            if let Some(p) = weak.upgrade() {
                p.key_released();
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_side_focus(move |side, gained| {
            if let (Some(p), Ok(side)) = (weak.upgrade(), usize::try_from(side)) {
                p.side_focus(side, gained);
            }
        });
        let weak = Rc::downgrade(&pane);
        g.on_pointer(move |side, row, col, kind, shift| {
            if let (Some(p), Ok(side)) = (weak.upgrade(), usize::try_from(side)) {
                p.pointer(side, row, col, kind, shift);
            }
        });
        pane
    }

    /// Shows the diff of `path` under `pair`, with its header. Another file
    /// starts at its first change (`set`); the same file again (diffed anew,
    /// e.g. after a whitespace/case option changed) keeps the reader's place
    /// (`replace`).
    pub fn show_file(
        &self,
        pair: &RevPair,
        path: &str,
        diff: Arc<FileDiff>,
        left_title: &str,
        right_title: &str,
    ) {
        let same = self
            .file
            .borrow()
            .as_ref()
            .is_some_and(|(p, f)| p == pair && f == path);
        self.set_path(path);
        if same {
            self.window.set_titles(left_title, right_title);
            self.replace(diff);
        } else {
            self.set(diff, left_title, right_title);
        }
        *self.file.borrow_mut() = Some((pair.clone(), path.to_owned()));
    }

    /// Shows `diff` folded and jumps to its first change.
    pub fn set(&self, diff: Arc<FileDiff>, left_title: &str, right_title: &str) {
        self.file.borrow_mut().take();
        self.window.set_titles(left_title, right_title);
        let first = diff.blocks.first().copied();
        self.expanded.borrow_mut().clear();
        self.window.set_current(-1);
        let at = Caret::at(Pos {
            row: first.unwrap_or(0),
            ch: 0,
        });
        *self.carets.borrow_mut() = [at; 2];
        self.show(diff);
        self.window.set_h_offset(0.0);
        self.update_columns();
        match first {
            Some(row) => self.jump(row),
            None => self.window.set_scroll_y(0.0),
        }
    }

    /// Shows `diff` in place of the current one, keeping the scroll position,
    /// the current difference and the opened folds that still start at the
    /// same row (after an edit in KoopaGitMerge).
    pub fn replace(&self, diff: Arc<FileDiff>) {
        let rows = diff.rows.len() as i32;
        let folds: BTreeSet<usize> = fold(&diff.rows, false, &BTreeSet::new())
            .into_iter()
            .filter_map(|v| match v {
                ViewRow::Fold { first, .. } => Some(first),
                ViewRow::Row(_) => None,
            })
            .collect();
        self.expanded.borrow_mut().retain(|f| folds.contains(f));
        for (side, c) in self.carets.borrow_mut().iter_mut().enumerate() {
            let v = SideView {
                diff: &diff,
                view: &[],
                side,
            };
            diffcaret::clamp(&v, c);
            // Its rows changed: the goal column no longer applies.
            c.goal = None;
        }
        self.show(diff);
        if self.window.current() >= rows {
            self.window.set_current(-1);
        }
        self.update_current_range();
    }

    /// The file the pane shows, for its header (empty for none).
    pub fn set_path(&self, path: &str) {
        self.window.set_path(path);
    }

    fn show(&self, diff: Arc<FileDiff>) {
        self.window
            .set_placeholder(diff.placeholder.unwrap_or_default());
        let lines = |n: usize| match (diff.placeholder, n) {
            (Some(_), _) => String::new(),
            (None, 1) => "1 line".to_owned(),
            (None, n) => format!("{n} lines"),
        };
        self.window
            .set_infos(&lines(diff.left.len()), &lines(diff.right.len()));
        self.window.set_max_cols(max_cols(&diff));
        self.window.set_marks(marks(&diff));
        self.whole_file.set(self.window.whole_file());
        let view = fold(&diff.rows, self.whole_file.get(), &self.expanded.borrow());
        self.rows.set_diff(diff, view);
        self.update_current_range();
        self.sync_caret();
    }

    /// Folds the view again after the whole-file setting changed.
    fn rebuild(&self) {
        let diff = self.rows.diff();
        self.whole_file.set(self.window.whole_file());
        let view = fold(&diff.rows, self.whole_file.get(), &self.expanded.borrow());
        self.rows.set_view(view);
        self.update_current_range();
        self.sync_caret();
    }

    /// Highlights the list rows of the current block.
    fn update_current_range(&self) {
        let diff = self.rows.diff();
        let range = usize::try_from(self.window.current())
            .ok()
            .filter(|&c| c < diff.rows.len())
            .and_then(|c| {
                let start = self.view_row_of(c)?;
                let len = if diff.rows[c].kind == RowKind::Equal {
                    1
                } else {
                    let rest = &diff.rows[c..];
                    rest.iter()
                        .position(|r| r.kind == RowKind::Equal)
                        .unwrap_or(rest.len())
                };
                Some((start as i32, (start + len) as i32))
            });
        let (start, end) = range.unwrap_or((-1, -1));
        self.window.set_current_range(start, end);
        let current = usize::try_from(self.window.current()).ok();
        self.window
            .set_change_text(&change_text(&diff.blocks, &diff.rows, current));
    }

    /// The list row showing diff row `row`; `None` while it is folded away.
    pub fn view_row_of(&self, row: usize) -> Option<usize> {
        self.rows.locate(row)?.ok()
    }

    /// The diff row list row `i` shows; `None` for a fold bar.
    pub fn file_row(&self, i: usize) -> Option<usize> {
        match self.rows.get(i)? {
            ViewRow::Row(k) => Some(k),
            ViewRow::Fold { .. } => None,
        }
    }

    /// Opens the fold bar at list row `i`, leaving the rows above in place.
    pub fn expand_fold(&self, i: usize) {
        let y = self.window.scroll_y();
        let Some(first) = self.rows.open_fold(i) else {
            return;
        };
        self.expanded.borrow_mut().insert(first);
        self.update_current_range();
        self.sync_caret();
        self.window.set_scroll_y(y);
    }

    /// Shows the whole file (`true`) or folds unchanged runs again.
    pub fn set_whole_file(&self, on: bool) {
        self.window.set_whole_file(on);
        self.refresh_whole_file();
    }

    /// Rebuilds after `whole-file` changed, keeping the top row in view.
    fn refresh_whole_file(&self) {
        if self.window.whole_file() == self.whole_file.get() {
            return;
        }
        let h = self.window.row_height().max(1.0);
        let top = (-self.window.scroll_y() / h).max(0.0) as usize;
        let anchor = match self.rows.get(top) {
            Some(ViewRow::Row(k)) => Some(k),
            Some(ViewRow::Fold { first, .. }) => Some(first),
            None => None,
        };
        self.rebuild();
        if let Some(k) = anchor {
            let i = self.rows.locate(k).map_or(0, |r| r.unwrap_or_else(|f| f));
            self.window.set_scroll_y(-(i as f32) * h);
        }
    }

    /// The list row nearest to `fraction` of the whole diff (a fold bar when
    /// that part is folded).
    fn ruler_row(&self, fraction: f32) -> i32 {
        self.rows.with(|diff, view| {
            let n = diff.rows.len();
            if n == 0 {
                return 0;
            }
            let row = ((fraction.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
            locate(view, row).map_or(0, |r| r.unwrap_or_else(|f| f) as i32)
        })
    }

    /// Where list row `i` (clamped to the list) starts, or ends with `end`,
    /// as a fraction of the whole diff; a fold bar spans the rows it hides.
    fn ruler_fraction(&self, i: i32, end: bool) -> f32 {
        self.rows.with(|diff, view| {
            let n = diff.rows.len();
            if n == 0 || view.is_empty() {
                return f32::from(u8::from(end));
            }
            let i = usize::try_from(i).unwrap_or(0).min(view.len() - 1);
            let (first, count) = match view[i] {
                ViewRow::Row(k) => (k, 1),
                ViewRow::Fold { first, count } => (first, count),
            };
            let row = if end { first + count } else { first };
            row as f32 / n as f32
        })
    }

    /// Colours the rows of the current diff (only the spans change, so
    /// scroll position and selection stay); folded rows get it when shown.
    /// Ignored when `hl` was computed for a different diff. Taken by value:
    /// the pane keeps it without a copy.
    pub fn set_highlight(&self, hl: Highlight) {
        self.rows.set_highlight(hl);
    }

    /// An empty pane.
    pub fn clear(&self) {
        self.file.borrow_mut().take();
        self.window.set_titles("", "");
        self.window.set_path("");
        self.expanded.borrow_mut().clear();
        self.window.set_current(-1);
        *self.carets.borrow_mut() = Default::default();
        self.show(Arc::default());
        self.window.set_scroll_y(0.0);
    }

    /// Makes diff row `row` the current difference and scrolls it into view
    /// with a little context above, opening the fold that hides it.
    pub fn jump(&self, row: usize) {
        let hidden = self.rows.locate(row).and_then(Result::err);
        if let Some(i) = hidden {
            self.expand_fold(i);
        }
        self.window.set_current(row as i32);
        self.update_current_range();
        let i = self.view_row_of(row).unwrap_or(row);
        let y = i.saturating_sub(3) as f32 * self.window.row_height();
        self.window.set_scroll_y(-y);
    }

    fn current(&self) -> Option<usize> {
        usize::try_from(self.window.current()).ok()
    }

    /// Moves to the next difference; `false` at the last one.
    pub fn next_change(&self) -> bool {
        let next = diff::next_block(&self.rows.diff().blocks, self.current());
        next.map(|row| self.jump(row)).is_some()
    }

    /// Moves to the previous difference; `false` at the first one.
    pub fn previous_change(&self) -> bool {
        let prev = diff::prev_block(&self.rows.diff().blocks, self.current());
        prev.map(|row| self.jump(row)).is_some()
    }

    pub fn current_diff(&self) -> Arc<FileDiff> {
        self.rows.diff()
    }

    /// Runs `f` on side `side`'s view and caret.
    fn with_caret<R>(&self, side: usize, f: impl FnOnce(&SideView, &mut Caret) -> R) -> R {
        self.rows.with(|diff, view| {
            let v = SideView { diff, view, side };
            f(&v, &mut self.carets.borrow_mut()[side])
        })
    }

    /// The side whose caret is drawn.
    fn caret_side(&self) -> usize {
        usize::from(self.window.caret_side() != 0)
    }

    /// Draws the caret and selection of `caret-side`.
    fn sync_caret(&self) {
        let (d, on_fold) = self.with_caret(self.caret_side(), |v, c| {
            let d = diffcaret::drawn(v, c);
            let i = usize::try_from(d.row).ok();
            let on_fold = matches!(i.and_then(|i| v.view.get(i)), Some(ViewRow::Fold { .. }));
            (d, on_fold)
        });
        self.window.set_drawn(d, on_fold);
    }

    /// Scrolls the list and the text so side `side`'s caret is in view.
    fn follow_caret(&self, side: usize) {
        let d = self.with_caret(side, |v, c| diffcaret::drawn(v, c));
        let (Ok(row), Ok(col)) = (usize::try_from(d.row), usize::try_from(d.col)) else {
            return;
        };
        let view_h = self.window.view_height();
        if view_h > 0.0 {
            let rows = self.rows.len();
            let y = self.window.scroll_y();
            let h = self.window.row_height();
            self.window
                .set_scroll_y(diffcaret::scroll_to_row(row, h, view_h, rows, y));
        }
        let text_w = self.window.text_width();
        if text_w > 0.0 {
            let max = usize::try_from(self.window.max_cols()).unwrap_or(0);
            let x = self.window.h_offset();
            let cw = self.window.char_width();
            self.window
                .set_h_offset(diffcaret::h_offset_to_col(col, cw, text_w, max, x));
            self.update_columns();
        }
    }

    /// Moves the column window of long lines to the visible columns.
    fn update_columns(&self) {
        self.rows.set_window(column_window(
            self.window.h_offset(),
            self.window.text_width(),
            self.window.char_width(),
        ));
    }

    /// Scrolls the list by `rows` rows (negative: up), within its range.
    fn scroll_rows(&self, rows: f32) {
        let h = self.window.row_height();
        let content = self.rows.len() as f32 * h;
        let min = -(content - self.window.view_height()).max(0.0);
        let y = (self.window.scroll_y() - rows * h).clamp(min, 0.0);
        self.window.set_scroll_y(y);
    }

    /// A key pressed in side `side` (0 left, 1 right); whether the pane took it.
    ///
    /// An empty pane (placeholder, nothing shown) leaves the movement keys
    /// to the window, which may scroll with them, but takes Copy, Select All
    /// and Enter and does nothing: they must not reach a host's own keys
    /// (the Log's Ctrl+C copies commits, its Ctrl+A selects files).
    pub fn pane_key(&self, side: usize, key: &str, shift: bool, ctrl: bool, alt: bool) -> bool {
        if side > 1 {
            return false;
        }
        let page = diffcaret::page_rows(self.window.view_height(), self.window.row_height());
        let Some(action) = pane_key_action(key, shift, ctrl, alt, page) else {
            return false;
        };
        if self.rows.is_empty() {
            return matches!(action, PaneKey::Copy | PaneKey::SelectAll | PaneKey::Enter);
        }
        self.window.set_caret_side(side as i32);
        self.followed.set(None);
        match action {
            PaneKey::Move(m, extend) => {
                self.with_caret(side, |v, c| diffcaret::move_caret(v, c, m, extend));
                match m {
                    Move::PageUp(n) => self.scroll_rows(-(n as f32)),
                    Move::PageDown(n) => self.scroll_rows(n as f32),
                    _ => {}
                }
                self.follow_caret(side);
                self.followed.set(Some(side));
            }
            PaneKey::SelectAll => self.with_caret(side, |v, c| diffcaret::select_all(v, c)),
            PaneKey::Copy => self.copy(),
            PaneKey::Change(d) => {
                if self.change_from_caret(side, d) {
                    self.followed.set(Some(side));
                }
            }
            PaneKey::Enter => self.enter(side),
        }
        self.sync_caret();
        true
    }

    /// A key a side took was released. A long jump the list snapped to a row
    /// boundary after the key was pressed (e.g. Ctrl+End) may have left the
    /// caret's row partly out of view: scroll it in again. Keys that did not
    /// scroll to the caret (Ctrl+A, Ctrl+C, …) leave the view alone.
    pub fn key_released(&self) {
        if let Some(side) = self.followed.take() {
            self.follow_caret(side);
        }
    }

    /// The start of the change after (`dir > 0`) or before (`dir < 0`) side
    /// `side`'s caret. Upstream's `CBaseView::SelectNextBlock` starts from
    /// the caret's line and first skips the rest of the block the caret is
    /// in. Next: the first change starting below the caret's row. Previous:
    /// the last change starting above the change the caret is in, or above
    /// the caret's row when it is on an unchanged row.
    fn change_after_caret(&self, side: usize, dir: i32) -> Option<usize> {
        let diff = self.rows.diff();
        let row = self.carets.borrow()[side].pos.row;
        if dir > 0 {
            return diff::next_block(&diff.blocks, Some(row));
        }
        let start = diff
            .blocks
            .iter()
            .copied()
            .rev()
            .find(|&b| b <= row)
            .filter(|&b| {
                diff.rows
                    .get(b..=row)
                    .is_some_and(|rs| rs.iter().all(|r| r.kind != RowKind::Equal))
            })
            .unwrap_or(row);
        diff::prev_block(&diff.blocks, Some(start))
    }

    /// Makes the change after or before side `side`'s caret (see
    /// `change_after_caret`) the current one, the caret at its start with
    /// nothing selected, in view. With no change in that direction nothing
    /// moves; `false` then.
    fn change_from_caret(&self, side: usize, dir: i32) -> bool {
        let Some(row) = self.change_after_caret(side, dir) else {
            return false;
        };
        self.jump(row);
        self.carets.borrow_mut()[side] = Caret::at(Pos { row, ch: 0 });
        self.follow_caret(side);
        true
    }

    /// Opens the fold bar under side `side`'s caret, the caret staying on
    /// its first row.
    fn enter(&self, side: usize) {
        let fold = self.with_caret(side, |v, c| {
            let i = v.list_row(c.pos.row);
            match v.view.get(i) {
                Some(&ViewRow::Fold { first, .. }) => Some((i, first)),
                _ => None,
            }
        });
        if let Some((i, first)) = fold {
            self.carets.borrow_mut()[side] = Caret::at(Pos { row: first, ch: 0 });
            self.expand_fold(i);
        }
    }

    /// Puts the caret side's selection on the clipboard; tells the user
    /// when that fails.
    fn copy(&self) {
        let Some(text) = self.selection_text() else {
            return;
        };
        #[cfg(windows)]
        let text = text.replace('\n', "\r\n");
        if let Err(e) = crate::clipboard::try_copy(&text) {
            crate::msgbox::ask_async(
                "KoopaGit",
                &format!("Could not copy to the clipboard.\n\n{e}"),
                &["OK"],
                |_| {},
            );
        }
    }

    /// The mouse in side `side`'s text at list row `list_row` (may be out of
    /// range) and display column `col`: `kind` 0 a press, 1 a drag, 2 a
    /// double-click. A press with `shift`, and a drag, keep the anchor. The
    /// view does not scroll.
    pub fn pointer(&self, side: usize, list_row: i32, col: i32, kind: i32, shift: bool) {
        if self.rows.is_empty() || side > 1 {
            return;
        }
        self.window.set_caret_side(side as i32);
        self.with_caret(side, |v, c| {
            let at = diffcaret::pos_at(v, list_row, col);
            match kind {
                2 => diffcaret::select_word(v, c, at),
                1 => c.pos = at,
                _ if shift => c.pos = at,
                _ => *c = Caret::at(at),
            }
            c.goal = None;
        });
        self.sync_caret();
    }

    /// A side gained or lost focus: draw the caret side's caret.
    pub fn side_focus(&self, _side: usize, _gained: bool) {
        self.sync_caret();
    }

    /// Side `side`'s caret and selection.
    pub fn caret(&self, side: usize) -> Caret {
        self.carets.borrow()[side.min(1)]
    }

    /// Puts side `side`'s caret at column 0 of diff row `row`, nothing
    /// selected, and scrolls it into view; that side's caret is drawn.
    pub fn set_caret_row(&self, side: usize, row: usize) {
        let side = side.min(1);
        self.window.set_caret_side(side as i32);
        let last = self.rows.diff().rows.len().saturating_sub(1);
        self.carets.borrow_mut()[side] = Caret::at(Pos {
            row: row.min(last),
            ch: 0,
        });
        self.follow_caret(side);
        self.sync_caret();
    }

    /// The selected text of the caret side; `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.with_caret(self.caret_side(), |v, c| diffcaret::selection_text(v, c))
    }

    /// The next difference (F7 and friends). With a side focused, the
    /// change after its caret, which moves there; otherwise the one after
    /// the current difference. `false` when there is none.
    pub fn key_next_change(&self) -> bool {
        self.key_change(1)
    }

    /// The previous difference: before the focused side's caret, else
    /// before the current difference. `false` when there is none.
    pub fn key_previous_change(&self) -> bool {
        self.key_change(-1)
    }

    fn key_change(&self, dir: i32) -> bool {
        let Ok(side) = usize::try_from(self.window.focus_side()) else {
            return if dir > 0 {
                self.next_change()
            } else {
                self.previous_change()
            };
        };
        let side = side.min(1);
        self.window.set_caret_side(side as i32);
        let moved = self.change_from_caret(side, dir);
        self.sync_caret();
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::highlight::TokenClass;

    #[test]
    fn tab_setting_falls_back_to_four() {
        let mut s = Settings::default();
        assert_eq!(tab_setting(&s, "K"), 4);
        for (v, want) in [
            ("", 4),
            ("  ", 4),
            ("wide", 4),
            ("0", 4),
            ("65", 4),
            ("8", 8),
            ("64", 64),
        ] {
            s.set("K", v);
            assert_eq!(tab_setting(&s, "K"), want, "{v:?}");
        }
    }

    fn spans(v: &ModelRc<TextSpan>) -> Vec<(String, i32, i32)> {
        v.iter()
            .map(|s| (s.text.to_string(), s.col, s.cls))
            .collect()
    }

    #[test]
    fn font_comes_from_the_merge_settings_with_koopagit_defaults() {
        use koopagit_core::settings::Settings;
        let mut s = Settings::default();
        assert_eq!(font_from_settings(&s), ("Cascadia Code".to_owned(), 13.0));
        s.set(r"TortoiseGitMerge\LogFontName", "DejaVu Sans Mono");
        s.set(r"TortoiseGitMerge\LogFontSize", 15);
        assert_eq!(
            font_from_settings(&s),
            ("DejaVu Sans Mono".to_owned(), 15.0)
        );
        // Unusable values fall back to the defaults.
        s.set(r"TortoiseGitMerge\LogFontName", "");
        s.set(r"TortoiseGitMerge\LogFontSize", "big");
        assert_eq!(font_from_settings(&s), ("Cascadia Code".to_owned(), 13.0));
    }

    #[test]
    fn highlight_job_shares_the_diff() {
        use koopagit_core::diffload::{Content, file_diff};
        let old = Content::Text("fn a() {}\n".into());
        let new = Content::Text("fn b() {}\n".into());
        let d = std::sync::Arc::new(file_diff(&old, &new, &Default::default()));
        let job = HighlightJob::of("x.rs", d.clone());
        // The job holds the pane's diff, not a copy of its lines.
        assert_eq!(std::sync::Arc::strong_count(&d), 2);
        let hl = job.run(|| false).expect("Rust is coloured");
        assert_eq!(hl.left.map(|l| l.len()), Some(1));
        assert_eq!(std::sync::Arc::strong_count(&d), 1);
    }

    #[test]
    fn header_path_and_change_text() {
        assert_eq!(
            split_path("crates/core/src/git_cli.rs"),
            ("crates/core/src/", "git_cli.rs")
        );
        assert_eq!(split_path("Cargo.lock"), ("", "Cargo.lock"));
        use koopagit_core::diffload::{Content, file_diff};
        let old = Content::Text("a\nb\nc\nd\ne\n".into());
        let new = Content::Text("a\nB\nc\nd\nE\n".into());
        let d = file_diff(&old, &new, &Default::default());
        assert_eq!(change_text(&d.blocks, &d.rows, None), "2 changes");
        assert_eq!(
            change_text(&d.blocks, &d.rows, Some(d.blocks[1])),
            "change 2 of 2"
        );
        // An unchanged row is no change.
        assert_eq!(change_text(&d.blocks, &d.rows, Some(0)), "2 changes");
        assert_eq!(change_text(&[], &[], None), "");
    }

    #[test]
    fn pane_keys_map_to_caret_actions() {
        use slint::SharedString;
        use slint::platform::Key;
        let k = |key: Key| SharedString::from(key);
        let act = |key: &str, shift, ctrl, alt| pane_key_action(key, shift, ctrl, alt, 7);
        assert_eq!(
            act(&k(Key::LeftArrow), false, true, false),
            Some(PaneKey::Move(Move::WordLeft, false))
        );
        assert_eq!(act(&k(Key::UpArrow), true, true, false), None);
        assert_eq!(
            act(&k(Key::DownArrow), false, true, false),
            Some(PaneKey::Change(1))
        );
        assert_eq!(act("A", false, true, false), Some(PaneKey::SelectAll));
        assert_eq!(
            act(&k(Key::Insert), false, true, false),
            Some(PaneKey::Copy)
        );
        assert_eq!(
            act(&k(Key::PageDown), false, false, false),
            Some(PaneKey::Move(Move::PageDown(7), false))
        );
        assert_eq!(act(&k(Key::DownArrow), false, false, true), None);
        // More of the table.
        assert_eq!(act("c", false, true, false), Some(PaneKey::Copy));
        assert_eq!(
            act(&k(Key::Return), false, false, false),
            Some(PaneKey::Enter)
        );
        assert_eq!(act(&k(Key::Return), true, false, false), None);
        assert_eq!(
            act(&k(Key::End), true, true, false),
            Some(PaneKey::Move(Move::DocEnd, true))
        );
        assert_eq!(
            act(&k(Key::Home), true, false, false),
            Some(PaneKey::Move(Move::Home, true))
        );
        assert_eq!(
            act(&k(Key::UpArrow), false, true, false),
            Some(PaneKey::Change(-1))
        );
        assert_eq!(act("x", false, false, false), None);
        assert_eq!(act(&k(Key::Tab), false, false, false), None);
        // F7 / Shift+F7 step changes, as in KoopaGitMerge; other chords stay.
        assert_eq!(
            act(&k(Key::F7), false, false, false),
            Some(PaneKey::Change(1))
        );
        assert_eq!(
            act(&k(Key::F7), true, false, false),
            Some(PaneKey::Change(-1))
        );
        assert_eq!(act(&k(Key::F7), false, true, false), None);
        assert_eq!(act(&k(Key::F7), true, true, false), None);
        assert_eq!(act(&k(Key::F7), false, false, true), None);
    }

    /// 41 lines "line {i}", line 10 changed to "line ten" on the right.
    /// Folded: Fold(0, 7), rows 7..=13, Fold(14, 27).
    fn one_change() -> Arc<FileDiff> {
        use koopagit_core::diffload::{Content, file_diff};
        let old: String = (0..41).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        Arc::new(file_diff(
            &Content::Text(old),
            &Content::Text(new),
            &Default::default(),
        ))
    }

    /// Left: "line" a keyword; right: the char after "line " a number.
    fn colouring(n: usize) -> Highlight {
        let span = |col, len, class| vec![Span { col, len, class }];
        Highlight {
            left: Some(vec![span(0, 4, TokenClass::Keyword); n]),
            right: Some(vec![span(5, 1, TokenClass::Number); n]),
        }
    }

    type RowFields = (
        String,
        String,
        i32,
        i32,
        Vec<(String, i32, i32)>,
        Vec<(String, i32, i32)>,
        Vec<(i32, i32)>,
        Vec<(i32, i32)>,
    );

    fn fields(r: &DiffRow) -> RowFields {
        let segs = |v: &ModelRc<Seg>| v.iter().map(|s| (s.col, s.len)).collect();
        (
            r.lno.to_string(),
            r.rno.to_string(),
            r.kind,
            r.fold,
            spans(&r.lspans),
            spans(&r.rspans),
            segs(&r.lsegs),
            segs(&r.rsegs),
        )
    }

    fn texts(v: &[(&str, i32, i32)]) -> Vec<(String, i32, i32)> {
        v.iter().map(|&(t, c, k)| (t.to_owned(), c, k)).collect()
    }

    fn folded_rows() -> DiffRows {
        let d = one_change();
        let rows = DiffRows::default();
        let view = fold(&d.rows, false, &BTreeSet::new());
        rows.set_diff(d, view);
        rows
    }

    #[test]
    fn rows_are_built_on_demand_from_the_diff_view_and_colouring() {
        let rows = folded_rows();
        assert!(rows.set_highlight(colouring(41)));
        assert_eq!(rows.row_count(), 9);
        let bar = |n| {
            (
                String::new(),
                String::new(),
                4,
                n,
                vec![],
                vec![],
                vec![],
                vec![],
            )
        };
        assert_eq!(fields(&rows.row_data(0).unwrap()), bar(7));
        assert_eq!(fields(&rows.row_data(8).unwrap()), bar(27));
        for (i, k) in (1..8).zip(7..14) {
            let got = fields(&rows.row_data(i).unwrap());
            let no = format!("{}", k + 1);
            let want: RowFields = if k == 10 {
                (
                    no.clone(),
                    no,
                    3,
                    0,
                    texts(&[("line", 0, 1), (" 10", 4, 0)]),
                    texts(&[("line ", 0, 0), ("t", 5, 4), ("en", 6, 0)]),
                    vec![(5, 2)],
                    vec![(5, 3)],
                )
            } else {
                let rest = format!(" {k}");
                let digits = k.to_string();
                let mut right = vec![("line ".to_owned(), 0, 0), (digits[..1].to_owned(), 5, 4)];
                if k >= 10 {
                    right.push((digits[1..].to_owned(), 6, 0));
                }
                (
                    no.clone(),
                    no,
                    0,
                    0,
                    vec![("line".to_owned(), 0, 1), (rest, 4, 0)],
                    right,
                    vec![],
                    vec![],
                )
            };
            assert_eq!(got, want, "list row {i}");
        }
        assert!(rows.row_data(9).is_none());
        // Without colouring each side is one plain span.
        let plain = folded_rows();
        assert_eq!(
            spans(&plain.row_data(4).unwrap().rspans),
            texts(&[("line ten", 0, 0)])
        );
        // The test helper builds the same rows, nothing folded.
        let all = diff_rows(&one_change());
        assert_eq!(all.len(), 41);
        assert_eq!(fields(&all[10]), fields(&plain.row_data(4).unwrap()));
    }

    #[test]
    fn notifications_cover_only_the_changed_rows() {
        let rows = DiffRows::default();
        let d = one_change();
        rows.set_diff(d.clone(), fold(&d.rows, false, &BTreeSet::new()));
        assert_eq!(rows.notes.take(), [Note::Reset]);
        // Opening the bar of 27 rows at list row 8.
        assert_eq!(rows.open_fold(8), Some(14));
        assert_eq!(rows.notes.take(), [Note::Changed(8), Note::Added(9, 26)]);
        assert_eq!(rows.row_count(), 35);
        rows.with(|_, view| {
            assert_eq!(view, fold(&d.rows, false, &BTreeSet::from([14])));
        });
        // A text row is no bar: nothing happens.
        assert_eq!(rows.open_fold(3), None);
        assert!(rows.notes.take().is_empty());
        // Colouring: one change per text row, and no row built.
        rows.built.set(0);
        assert!(rows.set_highlight(colouring(41)));
        let want: Vec<Note> = (1..35).map(Note::Changed).collect();
        assert_eq!(rows.notes.take(), want);
        assert_eq!(rows.built.get(), 0);
        // Colouring of another diff is dropped.
        assert!(!rows.set_highlight(colouring(40)));
        assert!(rows.notes.take().is_empty());
        // The whole-file toggle resets.
        rows.set_view(fold(&d.rows, true, &BTreeSet::new()));
        assert_eq!(rows.notes.take(), [Note::Reset]);
        assert_eq!(rows.row_count(), 41);
    }

    /// Rows: 0 changed, a 20,000-char line each side (changed chars 1000 to
    /// 1100 on the left); 1 a line of exactly 4096 chars; 2 "short"; 3 an
    /// equal 20,000-char line.
    fn long_diff() -> Arc<FileDiff> {
        use koopagit_core::diff::{AlignedRow, RowKind};
        use koopagit_core::diffload::LongLines;
        let long: String = (0..20_000).map(|i| ['a', 'é', 'b'][i % 3]).collect();
        let long2 = long.replace('b', "c");
        let edge = "e".repeat(LONG_LINE_COLS);
        let left = vec![long.clone(), edge.clone(), "short".into(), long.clone()];
        let right = vec![long2, edge, "short".into(), long];
        let row = |i, kind| AlignedRow {
            left: Some(i),
            right: Some(i),
            kind,
        };
        Arc::new(FileDiff {
            long_lines: LongLines::build(&left, &right, &left, &right, 4),
            raw_left: left.clone(),
            raw_right: right.clone(),
            left,
            right,
            rows: vec![
                row(0, RowKind::Changed),
                row(1, RowKind::Equal),
                row(2, RowKind::Equal),
                row(3, RowKind::Equal),
            ],
            segments: vec![
                Some((vec![1000..1100, 3000..3001], vec![])),
                None,
                None,
                None,
            ],
            blocks: vec![0],
            placeholder: None,
            tab_size: 4,
            ..FileDiff::default()
        })
    }

    #[test]
    fn the_column_window_moves_in_chunks() {
        assert_eq!(column_window(0.0, 0.0, 7.0), (0, 1024));
        // 40 columns visible from column 600, then 650: one chunk each side.
        assert_eq!(column_window(6000.0, 400.0, 10.0), (0, 1536));
        assert_eq!(column_window(6500.0, 400.0, 10.0), (0, 1536));
        assert_eq!(column_window(10_300.0, 400.0, 10.0), (512, 2048));
    }

    #[test]
    fn long_lines_send_only_the_window() {
        let d = long_diff();
        let rows = DiffRows::default();
        rows.set_diff(d.clone(), (0..4).map(ViewRow::Row).collect());
        // Colouring spans every 3 columns: [3j, 3j + 2).
        let every3: Vec<Span> = (0..20_000 / 3 + 1)
            .map(|j| Span {
                col: 3 * j,
                len: 2,
                class: TokenClass::Keyword,
            })
            .collect();
        let short = |n: usize| vec![vec![]; n];
        let mut lhl = short(4);
        lhl[0] = every3.clone();
        lhl[3] = every3;
        assert!(rows.set_highlight(Highlight {
            left: Some(lhl),
            right: Some(short(4)),
        }));
        rows.notes.take();
        let w = column_window(10_300.0, 400.0, 10.0);
        assert_eq!(w, (512, 2048));
        rows.set_window(w);
        // Only the rows of long lines change.
        assert_eq!(rows.notes.take(), [Note::Changed(0), Note::Changed(3)]);
        let r = rows.row_data(0).unwrap();
        let got = spans(&r.lspans);
        let chars: Vec<char> = d.left[0].chars().collect();
        // The spans cover exactly [512, 2048), cut at the ends, absolute
        // columns, alternately coloured and plain.
        // [510, 512) ends at the window's start: a plain char, then [513, 515).
        assert_eq!((got[0].1, got[0].2, got[0].0.chars().count()), (512, 0, 1));
        assert_eq!((got[1].1, got[1].2, got[1].0.chars().count()), (513, 1, 2));
        let mut col = 512;
        for (text, c, _) in &got {
            assert_eq!(*c as usize, col);
            let n = text.chars().count();
            assert_eq!(*text, chars[col..col + n].iter().collect::<String>());
            col += n;
        }
        assert_eq!(col, 2048);
        // The right side is one plain span over the window.
        let right = spans(&r.rspans);
        assert_eq!(right.len(), 1);
        assert_eq!((right[0].1, right[0].0.chars().count()), (512, 1536));
        // Changed chars inside the window only.
        let segs: Vec<(i32, i32)> = r.lsegs.iter().map(|s| (s.col, s.len)).collect();
        assert_eq!(segs, [(1000, 100)]);
        // A window starting inside the changed range cuts it.
        rows.set_window((1024, 2560));
        let r = rows.row_data(0).unwrap();
        let segs: Vec<(i32, i32)> = r.lsegs.iter().map(|s| (s.col, s.len)).collect();
        assert_eq!(segs, [(1024, 76)]);
        // The span [1023, 1025) crosses the start and is cut to one char.
        let got = spans(&r.lspans);
        assert_eq!((got[0].1, got[0].2, got[0].0.chars().count()), (1024, 1, 1));
        assert_eq!(
            got.last().map(|s| s.1 as usize + s.0.chars().count()),
            Some(2560)
        );
        // A line of 4096 columns goes whole, whatever the scroll.
        let edge = spans(&rows.row_data(1).unwrap().lspans);
        assert_eq!(edge.len(), 1);
        assert_eq!((edge[0].1, edge[0].0.len()), (0, LONG_LINE_COLS));
        assert_eq!(spans(&rows.row_data(2).unwrap().lspans).len(), 1);
        // Scrolling within the window's chunk does not move it.
        rows.notes.take();
        rows.set_window(column_window(10_300.0, 400.0, 10.0));
        rows.notes.take();
        rows.set_window(column_window(10_500.0, 400.0, 10.0));
        assert!(rows.notes.take().is_empty());
        // A folded long row is not notified.
        let view = vec![
            ViewRow::Fold { first: 0, count: 1 },
            ViewRow::Row(1),
            ViewRow::Row(2),
            ViewRow::Row(3),
        ];
        rows.set_view(view);
        rows.notes.take();
        rows.set_window((0, 1024));
        assert_eq!(rows.notes.take(), [Note::Changed(3)]);
    }

    #[test]
    fn coloured_spans_cover_the_line_with_plain_gaps() {
        let lines = ["let æ = 1;".to_string()];
        let hl = [vec![
            Span {
                col: 0,
                len: 3,
                class: TokenClass::Keyword,
            },
            Span {
                col: 8,
                len: 1,
                class: TokenClass::Number,
            },
        ]];
        let line = Some(Line::plain(&lines[0], 4));
        let w = column_window(0.0, 0.0, 1.0);
        let got = spans(&line_spans(line, Some(&hl[0]), w));
        assert_eq!(
            got,
            [
                ("let".to_string(), 0, 1),
                (" æ = ".to_string(), 3, 0),
                ("1".to_string(), 8, 4),
                (";".to_string(), 9, 0),
            ]
        );
        // Without colouring: one plain span; padding and empty lines: none.
        assert_eq!(spans(&line_spans(line, None, w)).len(), 1);
        assert!(line_spans(None, None, w).row_count() == 0);
    }
}
