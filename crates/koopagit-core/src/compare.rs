//! What the built-in diff compares for a selection of Log rows, and reading
//! the changed files and file contents of such a pair in-process with gix.

/// The empty tree's id: the base of a root commit.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Shown above the file list when the selection has gaps.
pub const BETWEEN_NOTE: &str = "Includes the changes of the commits between the selected ones.";

/// One side of a comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Side {
    EmptyTree,
    Commit(String),
    WorkingTree,
}

impl Side {
    /// As a launcher revision: the empty tree's id, the commit id, or `""`
    /// for the working tree.
    pub fn rev(&self) -> String {
        match self {
            Side::EmptyTree => EMPTY_TREE.to_owned(),
            Side::Commit(id) => id.clone(),
            Side::WorkingTree => String::new(),
        }
    }
}

/// What the file list and diff compare: `base` → `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevPair {
    pub base: Side,
    pub target: Side,
    pub note: Option<&'static str>,
}

/// One selected Log row.
#[derive(Debug, Clone)]
pub struct Picked {
    pub id: String,
    /// First parent; `None` for a root commit.
    pub parent: Option<String>,
    /// The working-tree row.
    pub wc: bool,
}

fn parent_side(p: &Picked) -> Side {
    p.parent.clone().map_or(Side::EmptyTree, Side::Commit)
}

/// The pair to show for `picked` (in Log row order, newest first).
/// `toggled`: Ctrl-clicks shaped the selection; `contiguous`: no unselected
/// row lies between the picked ones; `head`: HEAD's id (`None` when unborn).
pub fn revision_pair(
    picked: &[Picked],
    toggled: bool,
    contiguous: bool,
    head: Option<&str>,
) -> Option<RevPair> {
    let pair = |base, target| RevPair {
        base,
        target,
        note: None,
    };
    let commits: Vec<&Picked> = picked.iter().filter(|p| !p.wc).collect();
    let wc = picked.iter().any(|p| p.wc);
    match (wc, commits.as_slice()) {
        (false, []) => None,
        (true, []) => Some(pair(
            head.map_or(Side::EmptyTree, |h| Side::Commit(h.to_owned())),
            Side::WorkingTree,
        )),
        (false, [c]) => Some(pair(parent_side(c), Side::Commit(c.id.clone()))),
        (true, [c]) => Some(pair(Side::Commit(c.id.clone()), Side::WorkingTree)),
        (false, [newer, older]) if toggled => Some(pair(
            Side::Commit(older.id.clone()),
            Side::Commit(newer.id.clone()),
        )),
        (_, [newest, .., oldest]) => Some(RevPair {
            base: parent_side(oldest),
            target: if wc {
                Side::WorkingTree
            } else {
                Side::Commit(newest.id.clone())
            },
            note: (!contiguous).then_some(BETWEEN_NOTE),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, parent: Option<&str>) -> Picked {
        Picked {
            id: id.into(),
            parent: parent.map(Into::into),
            wc: false,
        }
    }

    fn c(id: &str) -> Side {
        Side::Commit(id.into())
    }

    #[test]
    fn spec_table() {
        assert_eq!(revision_pair(&[], false, true, None), None);
        // one commit
        assert_eq!(
            revision_pair(&[p("b", Some("a"))], false, true, None).unwrap(),
            RevPair {
                base: c("a"),
                target: c("b"),
                note: None
            }
        );
        // shift range: oldest's parent -> newest
        assert_eq!(
            revision_pair(
                &[p("d", Some("c")), p("c", Some("b")), p("b", Some("a"))],
                false,
                true,
                None
            )
            .unwrap(),
            RevPair {
                base: c("a"),
                target: c("d"),
                note: None
            }
        );
        // two ctrl-clicked: older -> newer
        assert_eq!(
            revision_pair(&[p("d", Some("c")), p("b", Some("a"))], true, false, None).unwrap(),
            RevPair {
                base: c("b"),
                target: c("d"),
                note: None
            }
        );
        // three ctrl-clicked, gaps: inclusive range + note
        assert_eq!(
            revision_pair(
                &[p("f", Some("e")), p("d", Some("c")), p("b", Some("a"))],
                true,
                false,
                None
            )
            .unwrap(),
            RevPair {
                base: c("a"),
                target: c("f"),
                note: Some(BETWEEN_NOTE)
            }
        );
        // root commit
        assert_eq!(
            revision_pair(&[p("r", None)], false, true, None)
                .unwrap()
                .base,
            Side::EmptyTree
        );
        // working tree alone, and with one commit; unborn HEAD
        let wc = Picked {
            id: String::new(),
            parent: None,
            wc: true,
        };
        assert_eq!(
            revision_pair(std::slice::from_ref(&wc), false, true, Some("h")).unwrap(),
            RevPair {
                base: c("h"),
                target: Side::WorkingTree,
                note: None
            }
        );
        assert_eq!(
            revision_pair(std::slice::from_ref(&wc), false, true, None)
                .unwrap()
                .base,
            Side::EmptyTree
        );
        assert_eq!(
            revision_pair(&[wc, p("b", Some("a"))], true, false, Some("h")).unwrap(),
            RevPair {
                base: c("b"),
                target: Side::WorkingTree,
                note: None
            }
        );
    }

    #[test]
    fn side_revs() {
        assert_eq!(Side::EmptyTree.rev(), EMPTY_TREE);
        assert_eq!(c("abc").rev(), "abc");
        assert_eq!(Side::WorkingTree.rev(), "");
    }
}
