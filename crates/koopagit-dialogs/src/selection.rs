//! Multi-row selection for list views (Explorer/ListView semantics).

use std::ops::Range;

/// Modifier state of a click.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// Ctrl on Windows/Linux, Cmd on macOS: toggle one row.
    pub toggle: bool,
    /// Shift: extend from the anchor.
    pub range: bool,
}

/// Selected rows plus the anchor/current row. The rows are kept as sorted,
/// disjoint, non-adjacent runs, so a Shift range or Select All costs one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    runs: Vec<Range<usize>>,
    /// The number of selected rows.
    len: usize,
    anchor: Option<usize>,
    current: Option<usize>,
    /// A toggle (Ctrl/Cmd) click shaped the current selection.
    toggled: bool,
}

impl Selection {
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.runs.iter().flat_map(Clone::clone)
    }

    pub fn to_vec(&self) -> Vec<usize> {
        self.rows().collect()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn contains(&self, row: usize) -> bool {
        let i = self.runs.partition_point(|r| r.end <= row);
        self.runs.get(i).is_some_and(|r| r.start <= row)
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Whether a toggle (Ctrl/Cmd) click shaped the current selection, as
    /// opposed to a plain click or a Shift range.
    pub fn toggled(&self) -> bool {
        self.toggled
    }

    /// The sorted rows selected in exactly one of `self` and `other`. Costs the
    /// number of runs plus the number of rows returned.
    pub fn changed_rows(&self, other: &Selection) -> Vec<usize> {
        let bounds = |s: &Selection| -> Vec<usize> {
            s.runs.iter().flat_map(|r| [r.start, r.end]).collect()
        };
        let (a, b) = (bounds(self), bounds(other));
        let (mut i, mut j) = (0, 0);
        let (mut in_a, mut in_b) = (false, false);
        let mut at = 0;
        let mut out = Vec::new();
        while i < a.len() || j < b.len() {
            let x = a
                .get(i)
                .copied()
                .unwrap_or(usize::MAX)
                .min(b.get(j).copied().unwrap_or(usize::MAX));
            if in_a != in_b {
                out.extend(at..x);
            }
            // Each list's bounds strictly increase: at most one toggle each.
            if a.get(i) == Some(&x) {
                in_a = !in_a;
                i += 1;
            }
            if b.get(j) == Some(&x) {
                in_b = !in_b;
                j += 1;
            }
            at = x;
        }
        out
    }

    /// Adds `rows`, merging it with the runs it overlaps or touches.
    fn insert(&mut self, rows: Range<usize>) {
        if rows.is_empty() {
            return;
        }
        let lo = self.runs.partition_point(|r| r.end < rows.start);
        let hi = self.runs.partition_point(|r| r.start <= rows.end);
        let mut merged = rows;
        for r in &self.runs[lo..hi] {
            merged.start = merged.start.min(r.start);
            merged.end = merged.end.max(r.end);
            self.len -= r.len();
        }
        self.len += merged.len();
        self.runs.splice(lo..hi, [merged]);
    }

    /// Removes `row`, splitting its run; false when it was not selected.
    fn remove(&mut self, row: usize) -> bool {
        let i = self.runs.partition_point(|r| r.end <= row);
        let Some(r) = self.runs.get(i).cloned().filter(|r| r.start <= row) else {
            return false;
        };
        let parts = [r.start..row, row + 1..r.end];
        self.runs
            .splice(i..=i, parts.into_iter().filter(|p| !p.is_empty()));
        self.len -= 1;
        true
    }

    fn set_rows(&mut self, rows: Range<usize>) {
        self.len = rows.len();
        self.runs.clear();
        if !rows.is_empty() {
            self.runs.push(rows);
        }
    }

    /// Left click with modifiers.
    pub fn click(&mut self, row: usize, mods: Mods) {
        self.toggled = mods.toggle;
        if mods.range {
            let anchor = self.anchor.unwrap_or(row);
            let (a, b) = if anchor <= row {
                (anchor, row)
            } else {
                (row, anchor)
            };
            if mods.toggle {
                self.insert(a..b + 1);
            } else {
                self.set_rows(a..b + 1);
            }
        } else if mods.toggle {
            if !self.remove(row) {
                self.insert(row..row + 1);
            }
            self.anchor = Some(row);
        } else {
            self.select_only(row);
        }
        self.current = Some(row);
    }

    /// Right press: an unselected row becomes the only selection; a selected
    /// row keeps the selection (so the menu acts on all selected rows).
    pub fn right_click(&mut self, row: usize) {
        if !self.contains(row) {
            self.select_only(row);
        }
        self.current = Some(row);
    }

    pub fn select_only(&mut self, row: usize) {
        self.set_rows(row..row + 1);
        self.anchor = Some(row);
        self.current = Some(row);
        self.toggled = false;
    }

    /// Replaces the selection, e.g. after the rows moved (a header sort).
    /// The anchor follows the current row.
    pub fn set(&mut self, rows: impl IntoIterator<Item = usize>, current: Option<usize>) {
        self.set_rows(0..0);
        for row in rows {
            self.insert(row..row + 1);
        }
        self.current = current;
        self.anchor = current;
    }

    /// Ctrl/Cmd+A.
    pub fn select_all(&mut self, len: usize) {
        self.set_rows(0..len);
        self.toggled = false;
        self.clamp(len);
    }

    /// Arrow keys: move the current row by `delta`; Shift extends.
    pub fn step(&mut self, delta: isize, len: usize, extend: bool) {
        if len == 0 {
            return;
        }
        // Like a list view: an arrow key with no focused row focuses the first one.
        let next = match self.current {
            None if delta.abs() == 1 => 0,
            cur => (cur.unwrap_or(0) as isize + delta).clamp(0, len as isize - 1) as usize,
        };
        self.click(
            next,
            Mods {
                toggle: false,
                range: extend,
            },
        );
        if !extend {
            self.anchor = Some(next);
        }
    }

    /// Drops rows beyond `len` (after a refresh shrank the list).
    pub fn clamp(&mut self, len: usize) {
        while let Some(last) = self.runs.last_mut() {
            if last.start >= len {
                self.len -= last.len();
                self.runs.pop();
            } else {
                if last.end > len {
                    self.len -= last.end - len;
                    last.end = len;
                }
                break;
            }
        }
        if self.current.is_some_and(|c| c >= len) {
            self.current = None;
        }
        if self.anchor.is_some_and(|a| a >= len) {
            self.anchor = None;
        }
    }

    /// Whether the selected rows form one contiguous run.
    pub fn is_contiguous(&self) -> bool {
        self.runs.len() == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const PLAIN: Mods = Mods {
        toggle: false,
        range: false,
    };
    const CTRL: Mods = Mods {
        toggle: true,
        range: false,
    };
    const SHIFT: Mods = Mods {
        toggle: false,
        range: true,
    };

    #[test]
    fn click_semantics() {
        let mut s = Selection::default();
        s.click(2, PLAIN);
        s.click(5, SHIFT);
        assert_eq!(s.to_vec(), [2, 3, 4, 5]);
        assert!(s.is_contiguous());
        s.click(3, CTRL);
        assert_eq!(s.to_vec(), [2, 4, 5]);
        assert!(!s.is_contiguous());
        s.right_click(4);
        assert_eq!(s.len(), 3, "right-click inside the selection keeps it");
        s.right_click(9);
        assert_eq!(s.to_vec(), [9]);
        s.click(7, SHIFT);
        assert_eq!(s.to_vec(), [7, 8, 9]);
        s.select_all(4);
        assert_eq!(s.len(), 4);
        s.click(0, PLAIN);
        s.step(1, 4, false);
        s.step(1, 4, true);
        assert_eq!(s.current(), Some(2));
        s.clamp(2);
        assert!(s.rows().all(|r| r < 2));
    }

    #[test]
    fn toggled_tracks_ctrl_clicks() {
        let mut s = Selection::default();
        s.click(1, PLAIN);
        s.click(3, CTRL);
        assert!(s.toggled());
        s.click(5, SHIFT);
        assert!(!s.toggled());
        s.click(
            2,
            Mods {
                toggle: true,
                range: true,
            },
        );
        assert!(s.toggled());
        s.step(1, 10, false);
        assert!(!s.toggled());
        s.click(4, CTRL);
        s.select_all(10);
        assert!(!s.toggled());
    }

    /// Today's `BTreeSet` selection, the reference for the runs.
    #[derive(Default, Clone)]
    struct Model {
        rows: BTreeSet<usize>,
        anchor: Option<usize>,
        current: Option<usize>,
        toggled: bool,
    }

    impl Model {
        fn click(&mut self, row: usize, mods: Mods) {
            self.toggled = mods.toggle;
            if mods.range {
                let anchor = self.anchor.unwrap_or(row);
                if !mods.toggle {
                    self.rows.clear();
                }
                let (a, b) = if anchor <= row {
                    (anchor, row)
                } else {
                    (row, anchor)
                };
                self.rows.extend(a..=b);
            } else if mods.toggle {
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = Some(row);
            } else {
                self.select_only(row);
            }
            self.current = Some(row);
        }
        fn right_click(&mut self, row: usize) {
            if !self.rows.contains(&row) {
                self.select_only(row);
            }
            self.current = Some(row);
        }
        fn select_only(&mut self, row: usize) {
            self.rows.clear();
            self.rows.insert(row);
            self.anchor = Some(row);
            self.current = Some(row);
            self.toggled = false;
        }
        fn select_all(&mut self, len: usize) {
            self.rows = (0..len).collect();
            self.toggled = false;
            self.clamp(len);
        }
        fn step(&mut self, delta: isize, len: usize, extend: bool) {
            if len == 0 {
                return;
            }
            let next = match self.current {
                None if delta.abs() == 1 => 0,
                cur => (cur.unwrap_or(0) as isize + delta).clamp(0, len as isize - 1) as usize,
            };
            self.click(
                next,
                Mods {
                    toggle: false,
                    range: extend,
                },
            );
            if !extend {
                self.anchor = Some(next);
            }
        }
        fn clamp(&mut self, len: usize) {
            self.rows.retain(|r| *r < len);
            if self.current.is_some_and(|c| c >= len) {
                self.current = None;
            }
            if self.anchor.is_some_and(|a| a >= len) {
                self.anchor = None;
            }
        }
        fn is_contiguous(&self) -> bool {
            match (self.rows.first(), self.rows.last()) {
                (Some(a), Some(b)) => b - a + 1 == self.rows.len(),
                _ => false,
            }
        }
    }

    #[test]
    fn runs_behave_as_a_set() {
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % n
        };
        let (mut s, mut m) = (Selection::default(), Model::default());
        let mut len = 10;
        for step in 0..2000 {
            let before = s.clone();
            let before_rows: BTreeSet<usize> = m.rows.clone();
            let row = next(len);
            match next(9) {
                0..=3 => {
                    let mods = Mods {
                        toggle: next(2) == 1,
                        range: next(2) == 1,
                    };
                    s.click(row, mods);
                    m.click(row, mods);
                }
                4 => {
                    s.right_click(row);
                    m.right_click(row);
                }
                5 => {
                    s.select_only(row);
                    m.select_only(row);
                }
                6 => {
                    s.select_all(len);
                    m.select_all(len);
                }
                7 => {
                    let delta = [-3, -1, 1, 3][next(4)];
                    let extend = next(2) == 1;
                    s.step(delta, len, extend);
                    m.step(delta, len, extend);
                }
                _ => {
                    len = 1 + next(40);
                    s.clamp(len);
                    m.clamp(len);
                }
            }
            let rows: Vec<usize> = m.rows.iter().copied().collect();
            assert_eq!(s.to_vec(), rows, "step {step}");
            assert_eq!(
                s.rows().rev().collect::<Vec<_>>(),
                rows.iter().rev().copied().collect::<Vec<_>>()
            );
            assert_eq!(s.len(), m.rows.len(), "step {step}");
            assert_eq!(s.is_empty(), m.rows.is_empty());
            for r in 0..45 {
                assert_eq!(s.contains(r), m.rows.contains(&r), "step {step} row {r}");
            }
            assert_eq!(s.current(), m.current, "step {step}");
            assert_eq!(s.toggled(), m.toggled, "step {step}");
            assert_eq!(s.is_contiguous(), m.is_contiguous(), "step {step}");
            let changed: Vec<usize> = before_rows.symmetric_difference(&m.rows).copied().collect();
            assert_eq!(before.changed_rows(&s), changed, "step {step}");
            assert_eq!(s.changed_rows(&before), changed, "step {step}");
        }
    }

    #[test]
    fn changed_rows_is_the_symmetric_difference() {
        let sel = |rows: &[usize]| {
            let mut s = Selection::default();
            for &r in rows {
                s.click(r, CTRL);
            }
            s
        };
        assert_eq!(sel(&[1, 2, 3]).changed_rows(&sel(&[2, 3, 4])), [1, 4]);
        assert!(sel(&[5]).changed_rows(&sel(&[5])).is_empty());
    }

    #[test]
    fn a_long_shift_extension_is_one_run() {
        let mut s = Selection::default();
        s.click(0, PLAIN);
        s.click(99_999, SHIFT);
        assert_eq!(s.runs.len(), 1);
        assert_eq!(s.len(), 100_000);
        for _ in 0..10 {
            s.step(-1, 100_000, true);
        }
        assert_eq!((s.runs.len(), s.len()), (1, 99_990));
        assert!(s.contains(0) && !s.contains(99_990));
        assert!(
            Selection::default()
                .changed_rows(&Selection::default())
                .is_empty()
        );
    }
}
