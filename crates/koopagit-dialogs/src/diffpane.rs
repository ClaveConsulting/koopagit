//! Rust side of the shared side-by-side diff pane (`DiffPane` global in
//! diffpane.slint): the row model with its folds, the overview ruler, the
//! current difference and navigation.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::compare::RevPair;
use koopagit_core::diff::{self, RowKind};
use koopagit_core::diffload::{FileDiff, ViewRow, fold, ruler_marks};
use koopagit_core::highlight::{Span, highlight_until};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{DiffPane, DiffRow, RulerMark, Seg, TextSpan};

/// TortoiseGitMerge's font settings, which the pane uses.
const FONT_NAME: &str = r"TortoiseGitMerge\LogFontName";
const FONT_SIZE: &str = r"TortoiseGitMerge\LogFontSize";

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

/// Gives `c`'s pane the font from `s`.
pub fn apply_font<C>(c: &C, s: &Settings)
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
{
    let (name, size) = font_from_settings(s);
    let g = c.global::<DiffPane>();
    g.set_font_family(name.into());
    g.set_font_size(size);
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
/// top of `base` (whose whitespace choice applies when it ignores more).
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

/// One side's spans: coloured runs when `hl` has them for this line, else a
/// single plain span; none for padding and empty lines.
fn line_spans(
    lines: &[String],
    i: Option<usize>,
    hl: Option<&Vec<Vec<Span>>>,
) -> ModelRc<TextSpan> {
    let Some((i, line)) = i.and_then(|i| lines.get(i).map(|l| (i, l))) else {
        return ModelRc::new(VecModel::default());
    };
    if line.is_empty() {
        return ModelRc::new(VecModel::default());
    }
    let mut out = Vec::new();
    match hl.and_then(|h| h.get(i)).filter(|s| !s.is_empty()) {
        None => out.push(TextSpan {
            text: line.as_str().into(),
            col: 0,
            cls: 0,
        }),
        Some(spans) => {
            // Byte offset of every char column, plus the end.
            let mut at: Vec<usize> = line.char_indices().map(|(b, _)| b).collect();
            let chars = at.len();
            at.push(line.len());
            let mut push = |col: usize, len: usize, cls: i32| {
                let end = (col + len).min(chars);
                if col >= end {
                    return;
                }
                out.push(TextSpan {
                    text: line[at[col]..at[end]].into(),
                    col: col as i32,
                    cls,
                });
            };
            let mut col = 0;
            for s in spans {
                if s.col > col {
                    push(col, s.col - col, 0);
                }
                push(s.col, s.len, s.class as i32);
                col = col.max(s.col + s.len);
            }
            if col < chars {
                push(col, chars - col, 0);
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

/// What the worker needs to colour a diff after it has been sent.
pub struct HighlightJob {
    path: String,
    left: Vec<String>,
    right: Vec<String>,
}

impl HighlightJob {
    pub fn of(path: &str, diff: &FileDiff) -> Self {
        HighlightJob {
            path: path.to_owned(),
            left: diff.left.clone(),
            right: diff.right.clone(),
        }
    }

    /// Colours both sides (slow for big files: worker thread only). `None`
    /// when the file type is unknown or `cancelled` fired.
    pub fn run(self, cancelled: impl Fn() -> bool) -> Option<Highlight> {
        let left = highlight_until(&self.path, &self.left, &cancelled);
        let right = highlight_until(&self.path, &self.right, &cancelled);
        (left.is_some() || right.is_some()).then_some(Highlight { left, right })
    }
}

/// Every row of `diff`, nothing folded.
pub fn diff_rows(diff: &FileDiff) -> Vec<DiffRow> {
    let hl = Highlight::default();
    (0..diff.rows.len())
        .map(|k| data_row(diff, &hl, k))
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

/// Row `k` of `diff`, coloured from `hl`.
fn data_row(diff: &FileDiff, hl: &Highlight, k: usize) -> DiffRow {
    let number = |i: Option<usize>| i.map(|i| (i + 1).to_string()).unwrap_or_default().into();
    let segs = |v: Option<&Vec<std::ops::Range<usize>>>| {
        let v: Vec<Seg> = v
            .into_iter()
            .flatten()
            .map(|r| Seg {
                col: r.start as i32,
                len: (r.end - r.start) as i32,
            })
            .collect();
        ModelRc::new(VecModel::from(v))
    };
    let r = &diff.rows[k];
    let seg = diff.segments.get(k).and_then(|s| s.as_ref());
    DiffRow {
        lno: number(r.left),
        rno: number(r.right),
        kind: kind_code(r.kind),
        lspans: line_spans(&diff.left, r.left, hl.left.as_ref()),
        rspans: line_spans(&diff.right, r.right, hl.right.as_ref()),
        lsegs: segs(seg.map(|s| &s.0)),
        rsegs: segs(seg.map(|s| &s.1)),
        fold: 0,
    }
}

/// The pane row for `v`: a diff row or a fold bar.
fn view_row(diff: &FileDiff, hl: &Highlight, v: ViewRow) -> DiffRow {
    match v {
        ViewRow::Row(k) => data_row(diff, hl, k),
        ViewRow::Fold { count, .. } => DiffRow {
            kind: 4,
            fold: count as i32,
            ..DiffRow::default()
        },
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

/// Where diff row `row` is in `view`: `Ok` with its index, or `Err` with the
/// index of the fold hiding it. `None` past the end.
fn locate(view: &[ViewRow], row: usize) -> Option<Result<usize, usize>> {
    let i = view
        .binary_search_by(|v| match *v {
            ViewRow::Row(k) => k.cmp(&row),
            ViewRow::Fold { first, count } => {
                if row < first {
                    std::cmp::Ordering::Greater
                } else if row >= first + count {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }
        })
        .ok()?;
    Some(match view[i] {
        ViewRow::Row(_) => Ok(i),
        ViewRow::Fold { .. } => Err(i),
    })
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
    fn reset_h_offset(&self);
    fn whole_file(&self) -> bool;
    fn set_whole_file(&self, on: bool);
    fn set_marks(&self, marks: Vec<RulerMark>);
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
    fn reset_h_offset(&self) {
        self.pane(|g| g.set_h_offset(0.0));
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
}

/// The pane of one window. The list shows `view`: the diff's rows with long
/// unchanged runs folded into bars. Callers speak in diff rows (`FileDiff::rows`
/// indices: `jump`, `DiffPane.current`); the model maps them to list rows.
pub struct DiffPaneModel {
    model: Rc<VecModel<DiffRow>>,
    diff: RefCell<Rc<FileDiff>>,
    /// The colouring of `diff`, kept to colour rows a fold bar reveals.
    hl: RefCell<Highlight>,
    view: RefCell<Vec<ViewRow>>,
    /// `Fold::first` of the folds the user opened in this diff.
    expanded: RefCell<BTreeSet<usize>>,
    /// The `whole-file` setting `view` was built with.
    whole_file: Cell<bool>,
    /// The comparison and path `show_file` last showed (none after `set`
    /// or `clear`).
    file: RefCell<Option<(RevPair, String)>>,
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
        let model = Rc::new(VecModel::<DiffRow>::default());
        let g = c.global::<DiffPane>();
        g.set_rows(ModelRc::from(model.clone()));
        let pane = Rc::new(DiffPaneModel {
            model,
            diff: RefCell::default(),
            hl: RefCell::default(),
            view: RefCell::default(),
            expanded: RefCell::default(),
            whole_file: Cell::new(g.get_whole_file()),
            file: RefCell::default(),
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
        diff: Rc<FileDiff>,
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
    pub fn set(&self, diff: Rc<FileDiff>, left_title: &str, right_title: &str) {
        self.file.borrow_mut().take();
        self.window.set_titles(left_title, right_title);
        let first = diff.blocks.first().copied();
        self.expanded.borrow_mut().clear();
        self.window.set_current(-1);
        self.show(diff);
        self.window.reset_h_offset();
        match first {
            Some(row) => self.jump(row),
            None => self.window.set_scroll_y(0.0),
        }
    }

    /// Shows `diff` in place of the current one, keeping the scroll position,
    /// the current difference and the opened folds that still start at the
    /// same row (after an edit in KoopaGitMerge).
    pub fn replace(&self, diff: Rc<FileDiff>) {
        let rows = diff.rows.len() as i32;
        let folds: BTreeSet<usize> = fold(&diff.rows, false, &BTreeSet::new())
            .into_iter()
            .filter_map(|v| match v {
                ViewRow::Fold { first, .. } => Some(first),
                ViewRow::Row(_) => None,
            })
            .collect();
        self.expanded.borrow_mut().retain(|f| folds.contains(f));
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

    fn show(&self, diff: Rc<FileDiff>) {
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
        *self.diff.borrow_mut() = diff;
        *self.hl.borrow_mut() = Highlight::default();
        self.rebuild();
    }

    /// Recomputes the view and the list from the diff, folds and colouring.
    fn rebuild(&self) {
        let diff = self.diff.borrow().clone();
        self.whole_file.set(self.window.whole_file());
        let view = fold(&diff.rows, self.whole_file.get(), &self.expanded.borrow());
        let hl = self.hl.borrow();
        let rows: Vec<DiffRow> = view.iter().map(|&v| view_row(&diff, &hl, v)).collect();
        drop(hl);
        *self.view.borrow_mut() = view;
        self.model.set_vec(rows);
        self.update_current_range();
    }

    /// Highlights the list rows of the current block.
    fn update_current_range(&self) {
        let diff = self.diff.borrow();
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
        locate(&self.view.borrow(), row)?.ok()
    }

    /// The diff row list row `i` shows; `None` for a fold bar.
    pub fn file_row(&self, i: usize) -> Option<usize> {
        match self.view.borrow().get(i)? {
            ViewRow::Row(k) => Some(*k),
            ViewRow::Fold { .. } => None,
        }
    }

    /// Opens the fold bar at list row `i`, leaving the rows above in place.
    pub fn expand_fold(&self, i: usize) {
        let Some(&ViewRow::Fold { first, .. }) = self.view.borrow().get(i) else {
            return;
        };
        self.expanded.borrow_mut().insert(first);
        let y = self.window.scroll_y();
        self.rebuild();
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
        let anchor = match self.view.borrow().get(top) {
            Some(&ViewRow::Row(k)) => Some(k),
            Some(&ViewRow::Fold { first, .. }) => Some(first),
            None => None,
        };
        self.rebuild();
        if let Some(k) = anchor {
            let i = locate(&self.view.borrow(), k).map_or(0, |r| r.unwrap_or_else(|f| f));
            self.window.set_scroll_y(-(i as f32) * h);
        }
    }

    /// The list row nearest to `fraction` of the whole diff (a fold bar when
    /// that part is folded).
    fn ruler_row(&self, fraction: f32) -> i32 {
        let n = self.diff.borrow().rows.len();
        if n == 0 {
            return 0;
        }
        let row = ((fraction.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
        locate(&self.view.borrow(), row).map_or(0, |r| r.unwrap_or_else(|f| f) as i32)
    }

    /// Where list row `i` (clamped to the list) starts, or ends with `end`,
    /// as a fraction of the whole diff; a fold bar spans the rows it hides.
    fn ruler_fraction(&self, i: i32, end: bool) -> f32 {
        let n = self.diff.borrow().rows.len();
        let view = self.view.borrow();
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
    }

    /// Colours the rows of the current diff in place (only the spans change,
    /// so scroll position and selection stay); folded rows get it when shown.
    /// Ignored when `hl` was computed for a different diff.
    pub fn set_highlight(&self, hl: &Highlight) {
        let diff = self.diff.borrow().clone();
        let fits = |h: &Option<Vec<Vec<Span>>>, lines: &[String]| {
            h.as_ref().is_none_or(|h| h.len() == lines.len())
        };
        if !fits(&hl.left, &diff.left) || !fits(&hl.right, &diff.right) {
            return;
        }
        *self.hl.borrow_mut() = hl.clone();
        for (i, v) in self.view.borrow().iter().enumerate() {
            let ViewRow::Row(k) = *v else { continue };
            let Some(mut row) = self.model.row_data(i) else {
                break;
            };
            let r = &diff.rows[k];
            row.lspans = line_spans(&diff.left, r.left, hl.left.as_ref());
            row.rspans = line_spans(&diff.right, r.right, hl.right.as_ref());
            self.model.set_row_data(i, row);
        }
    }

    /// An empty pane.
    pub fn clear(&self) {
        self.file.borrow_mut().take();
        self.window.set_titles("", "");
        self.window.set_path("");
        self.expanded.borrow_mut().clear();
        self.window.set_current(-1);
        self.show(Rc::default());
        self.window.set_scroll_y(0.0);
    }

    /// Makes diff row `row` the current difference and scrolls it into view
    /// with a little context above, opening the fold that hides it.
    pub fn jump(&self, row: usize) {
        let hidden = locate(&self.view.borrow(), row).and_then(Result::err);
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
        let next = diff::next_block(&self.diff.borrow().blocks, self.current());
        next.map(|row| self.jump(row)).is_some()
    }

    /// Moves to the previous difference; `false` at the first one.
    pub fn previous_change(&self) -> bool {
        let prev = diff::prev_block(&self.diff.borrow().blocks, self.current());
        prev.map(|row| self.jump(row)).is_some()
    }

    pub fn current_diff(&self) -> Rc<FileDiff> {
        self.diff.borrow().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::highlight::TokenClass;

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
    fn coloured_spans_cover_the_line_with_plain_gaps() {
        let lines = vec!["let æ = 1;".to_string()];
        let hl = vec![vec![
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
        let got = spans(&line_spans(&lines, Some(0), Some(&hl)));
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
        assert_eq!(spans(&line_spans(&lines, Some(0), None)).len(), 1);
        assert!(line_spans(&lines, None, None).row_count() == 0);
    }
}
