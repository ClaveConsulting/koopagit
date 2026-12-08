//! Caret model of the diff pane: positions, selection and keyboard moves on
//! one side of a diff, independent of any GUI types.

use koopagit_core::diff::{char_at_col, display_col};
use koopagit_core::diffload::{FileDiff, ViewRow, locate};

/// A caret position: `row` a diff row (`FileDiff::rows` index; a fold bar is
/// its `first` row), `ch` a char index into that side's raw line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub ch: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    pub pos: Pos,
    pub anchor: Pos,
    /// Display column kept by Up, Down, PgUp and PgDn.
    pub goal: Option<usize>,
}

impl Caret {
    pub fn at(pos: Pos) -> Caret {
        Caret {
            pos,
            anchor: pos,
            goal: None,
        }
    }

    /// The selected range, normalized; `None` when empty.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        if self.pos == self.anchor {
            None
        } else {
            Some((self.pos.min(self.anchor), self.pos.max(self.anchor)))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

/// One side (0 left, 1 right) of a diff as shown in `view`.
pub struct SideView<'a> {
    pub diff: &'a FileDiff,
    pub view: &'a [ViewRow],
    pub side: usize,
}

impl<'a> SideView<'a> {
    /// Raw line at list row `i`; `None` for padding, a fold bar or past the end.
    pub fn line(&self, i: usize) -> Option<&'a str> {
        let ViewRow::Row(k) = *self.view.get(i)? else {
            return None;
        };
        let row = self.diff.rows.get(k)?;
        if self.side == 0 {
            self.diff.raw_left.get(row.left?)
        } else {
            self.diff.raw_right.get(row.right?)
        }
        .map(String::as_str)
    }

    /// List row showing diff row `row` (its fold bar when hidden).
    pub fn list_row(&self, row: usize) -> usize {
        match locate(self.view, row) {
            Some(Ok(i)) | Some(Err(i)) => i,
            None => self.view.len().saturating_sub(1),
        }
    }

    /// Diff row of list row `i` (a fold bar: its first row).
    pub fn diff_row(&self, i: usize) -> usize {
        match self.view.get(i) {
            Some(ViewRow::Row(k)) => *k,
            Some(ViewRow::Fold { first, .. }) => *first,
            None => 0,
        }
    }

    fn len_at(&self, i: usize) -> usize {
        self.line(i).map_or(0, |l| l.chars().count())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

pub fn move_caret(v: &SideView, c: &mut Caret, m: Move, extend: bool) {
    if v.view.is_empty() {
        return;
    }
    if !extend && let Some((start, end)) = c.selection() {
        match m {
            Move::Left => return *c = Caret::at(start),
            Move::Right => return *c = Caret::at(end),
            _ => {}
        }
    }
    let i = v.list_row(c.pos.row);
    let ch = if v.line(i).is_some() { c.pos.ch } else { 0 };
    let last = v.view.len() - 1;
    let mut goal = None;
    let pos = match m {
        Move::Left | Move::WordLeft => {
            if ch == 0 {
                match (0..i).rev().find(|&j| v.line(j).is_some()) {
                    Some(j) => Pos {
                        row: v.diff_row(j),
                        ch: v.len_at(j),
                    },
                    None => Pos {
                        row: v.diff_row(i),
                        ch: 0,
                    },
                }
            } else {
                let chars: Vec<char> = v.line(i).unwrap_or("").chars().collect();
                let mut to = ch - 1;
                if m == Move::WordLeft {
                    to = ch;
                    while to > 0 && class(chars[to - 1]) == Class::Space {
                        to -= 1;
                    }
                    if to > 0 {
                        let k = class(chars[to - 1]);
                        while to > 0 && class(chars[to - 1]) == k {
                            to -= 1;
                        }
                    }
                }
                Pos {
                    row: v.diff_row(i),
                    ch: to,
                }
            }
        }
        Move::Right | Move::WordRight => {
            let len = v.len_at(i);
            if ch >= len {
                match (i + 1..=last).find(|&j| v.line(j).is_some()) {
                    Some(j) => Pos {
                        row: v.diff_row(j),
                        ch: 0,
                    },
                    None => Pos {
                        row: v.diff_row(i),
                        ch: len,
                    },
                }
            } else {
                let chars: Vec<char> = v.line(i).unwrap_or("").chars().collect();
                let mut to = ch + 1;
                if m == Move::WordRight {
                    to = ch;
                    let k = class(chars[to]);
                    if k != Class::Space {
                        while to < len && class(chars[to]) == k {
                            to += 1;
                        }
                    }
                    while to < len && class(chars[to]) == Class::Space {
                        to += 1;
                    }
                }
                Pos {
                    row: v.diff_row(i),
                    ch: to,
                }
            }
        }
        Move::Home => {
            let line = v.line(i).unwrap_or("");
            let first = line
                .chars()
                .take_while(|&x| class(x) == Class::Space)
                .count();
            Pos {
                row: v.diff_row(i),
                ch: if ch == first { 0 } else { first },
            }
        }
        Move::End => Pos {
            row: v.diff_row(i),
            ch: v.len_at(i),
        },
        Move::DocStart => Pos {
            row: v.diff_row(0),
            ch: 0,
        },
        Move::DocEnd => Pos {
            row: v.diff_row(last),
            ch: v.len_at(last),
        },
        Move::Up | Move::Down | Move::PageUp(_) | Move::PageDown(_) => {
            let col = c
                .goal
                .unwrap_or_else(|| display_col(v.line(i).unwrap_or(""), ch));
            goal = Some(col);
            let j = match m {
                Move::Up => i.saturating_sub(1),
                Move::Down => (i + 1).min(last),
                Move::PageUp(n) => i.saturating_sub(n),
                Move::PageDown(n) => (i + n).min(last),
                _ => unreachable!(),
            };
            Pos {
                row: v.diff_row(j),
                ch: v.line(j).map_or(0, |l| char_at_col(l, col)),
            }
        }
    };
    c.pos = pos;
    c.goal = goal;
    if !extend {
        c.anchor = pos;
    }
}

/// Where the caret and selection are drawn: list rows and display columns.
/// `row` is -1 when the view is empty; `sel_start == sel_end` when nothing is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    pub row: i32,
    pub col: i32,
    pub sel_start: (i32, i32),
    pub sel_end: (i32, i32),
}

fn xy(v: &SideView, p: Pos) -> (i32, i32) {
    let i = v.list_row(p.row);
    let col = v.line(i).map_or(0, |l| display_col(l, p.ch));
    (i as i32, col as i32)
}

pub fn drawn(v: &SideView, c: &Caret) -> Drawn {
    if v.view.is_empty() {
        return Drawn {
            row: -1,
            col: 0,
            sel_start: (-1, 0),
            sel_end: (-1, 0),
        };
    }
    let (row, col) = xy(v, c.pos);
    let (sel_start, sel_end) = match c.selection() {
        Some((a, b)) => (xy(v, a), xy(v, b)),
        None => ((row, col), (row, col)),
    };
    Drawn {
        row,
        col,
        sel_start,
        sel_end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::diffload::{Content, file_diff, fold};
    use std::collections::BTreeSet;

    // rows: 0 Equal "  foo_bar(x, y);" | 1 Removed "gone" | 2 Equal "\tz" | 3 Added "added"
    fn small() -> FileDiff {
        file_diff(
            &Content::Text("  foo_bar(x, y);\ngone\n\tz\n".into()),
            &Content::Text("  foo_bar(x, y);\n\tz\nadded\n".into()),
            &Default::default(),
        )
    }

    // 41 lines, line 10 changed: view = Fold(0,7), rows 7..=13, Fold(14,27)
    fn folded() -> FileDiff {
        let old: String = (0..41).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        file_diff(
            &Content::Text(old),
            &Content::Text(new),
            &Default::default(),
        )
    }

    fn at(row: usize, ch: usize) -> Pos {
        Pos { row, ch }
    }

    fn view_of(d: &FileDiff) -> Vec<ViewRow> {
        fold(&d.rows, false, &BTreeSet::new())
    }

    fn go(v: &SideView, from: Pos, m: Move) -> Pos {
        let mut c = Caret::at(from);
        move_caret(v, &mut c, m, false);
        assert_eq!(c.anchor, c.pos);
        c.pos
    }

    #[test]
    fn left_right_cross_rows_and_skip_padding_and_folds() {
        let d = small();
        let view = view_of(&d);
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        assert_eq!(go(&r, at(0, 16), Move::Right), at(2, 0));
        assert_eq!(go(&r, at(2, 0), Move::Left), at(0, 16));
        assert_eq!(go(&r, at(0, 0), Move::Left), at(0, 0));
        assert_eq!(go(&r, at(1, 0), Move::Right), at(2, 0));
        assert_eq!(go(&r, at(1, 0), Move::Left), at(0, 16));
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        assert_eq!(go(&l, at(0, 16), Move::Right), at(1, 0));
        let fd = folded();
        let fview = view_of(&fd);
        let fl = SideView {
            diff: &fd,
            view: &fview,
            side: 0,
        };
        assert_eq!(go(&fl, at(7, 0), Move::Left), at(7, 0));
        assert_eq!(go(&fl, at(13, 7), Move::Right), at(13, 7));
    }

    #[test]
    fn word_moves_follow_char_classes() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        for (from, to) in [(0, 2), (2, 9), (9, 10), (10, 11), (11, 13), (14, 16)] {
            assert_eq!(
                go(&l, at(0, from), Move::WordRight),
                at(0, to),
                "from {from}"
            );
        }
        assert_eq!(go(&l, at(0, 16), Move::WordRight), at(1, 0));
        for (from, to) in [(16, 14), (14, 13), (13, 11), (2, 0)] {
            assert_eq!(
                go(&l, at(0, from), Move::WordLeft),
                at(0, to),
                "from {from}"
            );
        }
    }

    #[test]
    fn smart_home_and_end() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 9));
        for want in [2, 0, 2] {
            move_caret(&l, &mut c, Move::Home, false);
            assert_eq!(c.pos, at(0, want));
        }
        assert_eq!(go(&l, at(0, 9), Move::End), at(0, 16));
        assert_eq!(go(&l, at(2, 0), Move::Home), at(2, 1));
        assert_eq!(go(&l, at(2, 0), Move::End), at(2, 2));
    }

    #[test]
    fn up_down_keep_the_goal_display_column() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 5));
        for (m, want) in [
            (Move::Down, at(1, 4)),
            (Move::Down, at(2, 2)),
            (Move::Up, at(1, 4)),
            (Move::Up, at(0, 5)),
        ] {
            move_caret(&l, &mut c, m, false);
            assert_eq!(c.pos, want);
        }
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        let mut c = Caret::at(at(0, 5));
        move_caret(&r, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(1, 0));
        move_caret(&r, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(2, 2));
        let mut c = Caret::at(at(3, 0));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(3, 0));
        let mut c = Caret::at(at(0, 5));
        move_caret(&l, &mut c, Move::Down, false);
        assert!(c.goal.is_some());
        move_caret(&l, &mut c, Move::Right, false);
        assert_eq!(c.goal, None);
    }

    #[test]
    fn pages_and_document_ends() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        assert_eq!(go(&l, at(0, 0), Move::PageDown(2)), at(2, 0));
        assert_eq!(go(&l, at(2, 0), Move::PageUp(10)), at(0, 0));
        assert_eq!(go(&l, at(0, 3), Move::DocEnd), at(3, 0));
        assert_eq!(go(&r, at(0, 3), Move::DocEnd), at(3, 5));
        assert_eq!(go(&r, at(2, 1), Move::DocStart), at(0, 0));
    }

    #[test]
    fn fold_bars_hold_the_caret() {
        let d = folded();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(7, 3));
        move_caret(&l, &mut c, Move::Up, false);
        assert_eq!(c.pos, at(0, 0));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(7, 3));
    }

    #[test]
    fn shift_extends_and_plain_moves_collapse() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 2));
        move_caret(&l, &mut c, Move::End, true);
        assert_eq!((c.pos, c.anchor), (at(0, 16), at(0, 2)));
        move_caret(&l, &mut c, Move::Down, true);
        assert_eq!((c.pos, c.anchor), (at(1, 4), at(0, 2)));
        assert_eq!(c.selection(), Some((at(0, 2), at(1, 4))));
        let back = Caret {
            pos: at(0, 2),
            anchor: at(1, 4),
            goal: None,
        };
        assert_eq!(back.selection(), Some((at(0, 2), at(1, 4))));
        move_caret(&l, &mut c, Move::Left, false);
        assert_eq!((c.pos, c.anchor), (at(0, 2), at(0, 2)));
        for _ in 0..3 {
            move_caret(&l, &mut c, Move::Right, true);
        }
        move_caret(&l, &mut c, Move::Right, false);
        assert_eq!((c.pos, c.anchor), (at(0, 5), at(0, 5)));
    }

    #[test]
    fn drawn_uses_list_rows_and_display_columns() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let want = Drawn {
            row: 2,
            col: 4,
            sel_start: (0, 2),
            sel_end: (2, 4),
        };
        let c = Caret {
            pos: at(2, 1),
            anchor: at(0, 2),
            goal: None,
        };
        assert_eq!(drawn(&l, &c), want);
        let swapped = Caret {
            pos: at(0, 2),
            anchor: at(2, 1),
            goal: None,
        };
        assert_eq!(drawn(&l, &swapped).sel_start, want.sel_start);
        assert_eq!(drawn(&l, &swapped).sel_end, want.sel_end);
        let fd = folded();
        let fview = view_of(&fd);
        let fl = SideView {
            diff: &fd,
            view: &fview,
            side: 0,
        };
        let dr = drawn(&fl, &Caret::at(at(3, 0)));
        assert_eq!((dr.row, dr.col), (0, 0));
        let empty = SideView {
            diff: &d,
            view: &[],
            side: 0,
        };
        assert_eq!(drawn(&empty, &Caret::default()).row, -1);
    }
}
