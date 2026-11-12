//! Rust side of the shared side-by-side diff pane (`DiffPane` global in
//! diffpane.slint): the row model, the current difference and navigation.

use std::cell::RefCell;
use std::rc::Rc;

use koopagit_core::diff::{self, RowKind};
use koopagit_core::diffload::FileDiff;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{DiffPane, DiffRow, ViewerStyle};

/// The pane's rows for `diff`.
pub fn diff_rows(diff: &FileDiff) -> Vec<DiffRow> {
    let text = |lines: &[String], i: Option<usize>| {
        i.and_then(|i| lines.get(i))
            .map(|l| l.as_str().into())
            .unwrap_or_default()
    };
    let number = |i: Option<usize>| i.map(|i| (i + 1).to_string()).unwrap_or_default().into();
    diff.rows
        .iter()
        .map(|r| DiffRow {
            lno: number(r.left),
            ltext: text(&diff.left, r.left),
            rno: number(r.right),
            rtext: text(&diff.right, r.right),
            kind: match r.kind {
                RowKind::Equal => 0,
                RowKind::Removed => 1,
                RowKind::Added => 2,
                RowKind::Changed => 3,
            },
        })
        .collect()
}

/// What the model needs from the window that holds the pane.
trait Access {
    fn current(&self) -> i32;
    fn set_current(&self, row: i32);
    fn set_scroll_y(&self, y: f32);
    fn set_titles(&self, left: &str, right: &str);
    fn set_placeholder(&self, text: &str);
    fn row_height(&self) -> f32;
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
        self.model.set_vec(diff_rows(&diff));
        *self.diff.borrow_mut() = diff;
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
