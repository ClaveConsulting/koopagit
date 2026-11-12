//! Rust side of the shared side-by-side diff pane (`DiffPane` global in
//! diffpane.slint): the row model, the current difference and navigation.

use std::cell::RefCell;
use std::rc::Rc;

use koopagit_core::diff::{self, RowKind};
use koopagit_core::diffload::FileDiff;
use koopagit_core::highlight::{Span, highlight_until};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{DiffPane, DiffRow, Seg, TextSpan, ViewerStyle};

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

/// The pane's rows for `diff`.
pub fn diff_rows(diff: &FileDiff) -> Vec<DiffRow> {
    rows_with(diff, &Highlight::default())
}

fn rows_with(diff: &FileDiff, hl: &Highlight) -> Vec<DiffRow> {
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
    diff.rows
        .iter()
        .enumerate()
        .map(|(k, r)| DiffRow {
            lno: number(r.left),
            rno: number(r.right),
            kind: match r.kind {
                RowKind::Equal => 0,
                RowKind::Removed => 1,
                RowKind::Added => 2,
                RowKind::Changed => 3,
            },
            lspans: line_spans(&diff.left, r.left, hl.left.as_ref()),
            rspans: line_spans(&diff.right, r.right, hl.right.as_ref()),
            lsegs: segs(diff.segments.get(k).and_then(|s| s.as_ref()).map(|s| &s.0)),
            rsegs: segs(diff.segments.get(k).and_then(|s| s.as_ref()).map(|s| &s.1)),
            fold: 0,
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

/// What the model needs from the window that holds the pane.
trait Access {
    fn current(&self) -> i32;
    fn set_current(&self, row: i32);
    fn set_scroll_y(&self, y: f32);
    fn set_titles(&self, left: &str, right: &str);
    fn set_placeholder(&self, text: &str);
    fn row_height(&self) -> f32;
    fn set_max_cols(&self, cols: i32);
    fn reset_h_offset(&self);
}

struct Window<C: ComponentHandle>(slint::Weak<C>);

impl<C> Access for Window<C>
where
    C: ComponentHandle,
    for<'a> DiffPane<'a>: slint::Global<'a, C>,
    for<'a> ViewerStyle<'a>: slint::Global<'a, C>,
{
    fn current(&self) -> i32 {
        self.0
            .upgrade()
            .map_or(-1, |c| c.global::<DiffPane>().get_current())
    }
    fn set_current(&self, row: i32) {
        if let Some(c) = self.0.upgrade() {
            c.global::<DiffPane>().set_current(row);
        }
    }
    fn set_scroll_y(&self, y: f32) {
        if let Some(c) = self.0.upgrade() {
            c.global::<DiffPane>().set_scroll_y(y);
        }
    }
    fn set_titles(&self, left: &str, right: &str) {
        if let Some(c) = self.0.upgrade() {
            let g = c.global::<DiffPane>();
            g.set_left_title(left.into());
            g.set_right_title(right.into());
        }
    }
    fn set_placeholder(&self, text: &str) {
        if let Some(c) = self.0.upgrade() {
            c.global::<DiffPane>().set_placeholder(text.into());
        }
    }
    fn row_height(&self) -> f32 {
        self.0
            .upgrade()
            .map_or(18.0, |c| c.global::<ViewerStyle>().get_row_height())
    }
    fn set_max_cols(&self, cols: i32) {
        if let Some(c) = self.0.upgrade() {
            c.global::<DiffPane>().set_max_cols(cols);
        }
    }
    fn reset_h_offset(&self) {
        if let Some(c) = self.0.upgrade() {
            c.global::<DiffPane>().set_h_offset(0.0);
        }
    }
}

/// The pane of one window.
pub struct DiffPaneModel {
    model: Rc<VecModel<DiffRow>>,
    diff: RefCell<Rc<FileDiff>>,
    window: Box<dyn Access>,
}

impl DiffPaneModel {
    /// Gives `c`'s pane its row model.
    pub fn attach<C>(c: &C) -> Rc<Self>
    where
        C: ComponentHandle + 'static,
        for<'a> DiffPane<'a>: slint::Global<'a, C>,
        for<'a> ViewerStyle<'a>: slint::Global<'a, C>,
    {
        let model = Rc::new(VecModel::<DiffRow>::default());
        c.global::<DiffPane>()
            .set_rows(ModelRc::from(model.clone()));
        Rc::new(DiffPaneModel {
            model,
            diff: RefCell::default(),
            window: Box::new(Window(c.as_weak())),
        })
    }

    /// Shows `diff` and jumps to its first change.
    pub fn set(&self, diff: Rc<FileDiff>, left_title: &str, right_title: &str) {
        self.window.set_titles(left_title, right_title);
        let first = diff.blocks.first().copied();
        self.show(diff);
        self.window.reset_h_offset();
        self.window.set_current(-1);
        match first {
            Some(row) => self.jump(row),
            None => self.window.set_scroll_y(0.0),
        }
    }

    /// Shows `diff` in place of the current one, keeping the scroll position
    /// and the current difference (after an edit in KoopaGitMerge).
    pub fn replace(&self, diff: Rc<FileDiff>) {
        let rows = diff.rows.len() as i32;
        self.show(diff);
        if self.window.current() >= rows {
            self.window.set_current(-1);
        }
    }

    fn show(&self, diff: Rc<FileDiff>) {
        self.window
            .set_placeholder(diff.placeholder.unwrap_or_default());
        self.window.set_max_cols(max_cols(&diff));
        self.model.set_vec(diff_rows(&diff));
        *self.diff.borrow_mut() = diff;
    }

    /// Colours the rows of the current diff in place (only the spans change,
    /// so scroll position and selection stay). Ignored when `hl` was computed
    /// for a different diff.
    pub fn set_highlight(&self, hl: &Highlight) {
        let diff = self.diff.borrow().clone();
        let fits = |h: &Option<Vec<Vec<Span>>>, lines: &[String]| {
            h.as_ref().is_none_or(|h| h.len() == lines.len())
        };
        if !fits(&hl.left, &diff.left) || !fits(&hl.right, &diff.right) {
            return;
        }
        for (k, r) in diff.rows.iter().enumerate() {
            let Some(mut row) = self.model.row_data(k) else {
                break;
            };
            row.lspans = line_spans(&diff.left, r.left, hl.left.as_ref());
            row.rspans = line_spans(&diff.right, r.right, hl.right.as_ref());
            self.model.set_row_data(k, row);
        }
    }

    /// An empty pane.
    pub fn clear(&self) {
        self.window.set_titles("", "");
        self.show(Rc::default());
        self.window.set_current(-1);
        self.window.set_scroll_y(0.0);
    }

    /// Makes `row` the current difference and scrolls it into view with a
    /// little context above.
    pub fn jump(&self, row: usize) {
        self.window.set_current(row as i32);
        let y = row.saturating_sub(3) as f32 * self.window.row_height();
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
