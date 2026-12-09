//! What the built-in diff compares for a selection of Log rows, and reading
//! the changed files and file contents of such a pair in-process with gix.

use std::path::Path;

use crate::extras::ChangedFile;
use crate::status::Action;
use crate::{Error, Repo, Result};

/// Larger files show a placeholder in the built-in diff.
pub const MAX_DIFF_BYTES: usize = 1_048_576;
/// Files with more lines show a placeholder in the built-in diff.
pub const MAX_DIFF_LINES: usize = 20_000;

/// One file at one side of a comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Text, lossily decoded as UTF-8.
    Text(String),
    Binary,
    TooLarge,
    /// The file doesn't exist at this side (added or deleted).
    Missing,
    Submodule,
}

/// How many leading bytes git looks at to decide that a file is binary.
pub const BINARY_HEAD_BYTES: usize = 8000;

/// Git's binary check: a NUL byte in the first 8000 bytes of `head`.
pub fn is_binary(head: &[u8]) -> bool {
    head[..head.len().min(BINARY_HEAD_BYTES)].contains(&0)
}

fn classify(bytes: Vec<u8>) -> Content {
    if bytes.len() > MAX_DIFF_BYTES {
        return Content::TooLarge;
    }
    if is_binary(&bytes) {
        return Content::Binary;
    }
    Content::Text(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

impl Repo {
    fn side_tree(&self, side: &Side) -> Result<Option<gix::Tree<'_>>> {
        match side {
            Side::EmptyTree | Side::WorkingTree => Ok(None),
            Side::Commit(id) => {
                let tree = self
                    .gix()
                    .rev_parse_single(id.as_str())
                    .map_err(Error::gix)?
                    .object()
                    .map_err(Error::gix)?
                    .peel_to_tree()
                    .map_err(Error::gix)?;
                Ok(Some(tree))
            }
        }
    }

    /// Files changed between the sides. Tree to tree runs in-process with
    /// rename tracking (no line counts); a working-tree side uses
    /// [`Repo::changed_files`].
    pub fn pair_changes(&self, pair: &RevPair) -> Result<Vec<ChangedFile>> {
        if pair.base == Side::WorkingTree || pair.target == Side::WorkingTree {
            return self.changed_files(
                &pair.base.rev(),
                &pair.target.rev(),
                &crate::extras::DiffOptions::default(),
                false,
            );
        }
        use gix::object::tree::diff::ChangeDetached as C;
        let old = self.side_tree(&pair.base)?;
        let new = self.side_tree(&pair.target)?;
        let options = gix::diff::Options::default().with_rewrites(Some(Default::default()));
        let changes = self
            .gix()
            .diff_tree_to_tree(old.as_ref(), new.as_ref(), options)
            .map_err(Error::gix)?;
        let file =
            |path: &gix::bstr::BStr, old_path: Option<&gix::bstr::BStr>, action, sub| ChangedFile {
                path: path.to_string(),
                old_path: old_path.map(|p| p.to_string()),
                action,
                added: None,
                removed: None,
                is_submodule: sub,
                has_stat: false,
            };
        let mut files: Vec<ChangedFile> = changes
            .iter()
            .filter_map(|c| match c {
                C::Addition {
                    location,
                    entry_mode,
                    ..
                } => (!entry_mode.is_tree()).then(|| {
                    file(
                        location.as_ref(),
                        None,
                        Action::Added,
                        entry_mode.is_commit(),
                    )
                }),
                C::Deletion {
                    location,
                    entry_mode,
                    ..
                } => (!entry_mode.is_tree()).then(|| {
                    file(
                        location.as_ref(),
                        None,
                        Action::Deleted,
                        entry_mode.is_commit(),
                    )
                }),
                C::Modification {
                    location,
                    entry_mode,
                    previous_entry_mode,
                    ..
                } => (!entry_mode.is_tree()).then(|| {
                    file(
                        location.as_ref(),
                        None,
                        Action::Modified,
                        entry_mode.is_commit() || previous_entry_mode.is_commit(),
                    )
                }),
                C::Rewrite {
                    source_location,
                    source_entry_mode,
                    location,
                    entry_mode,
                    copy,
                    ..
                } => (!entry_mode.is_tree()).then(|| {
                    file(
                        location.as_ref(),
                        Some(source_location.as_ref()),
                        if *copy {
                            Action::Copied
                        } else {
                            Action::Renamed
                        },
                        entry_mode.is_commit() || source_entry_mode.is_commit(),
                    )
                }),
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// The pane title of `path` at `side`: `path: <short id>` like the
    /// KoopaGitMerge titles, resolved in-process.
    pub fn side_title(&self, side: &Side, path: &str) -> String {
        format!("{path}: {}", self.side_label(side))
    }

    /// The revision part of [`Repo::side_title`]: a short hash, "Working
    /// Tree" or "(none)".
    pub fn side_label(&self, side: &Side) -> String {
        match side {
            Side::EmptyTree => "(none)".to_owned(),
            Side::WorkingTree => "Working Tree".to_owned(),
            Side::Commit(rev) => self
                .gix()
                .rev_parse_single(rev.as_str())
                .ok()
                .and_then(|id| id.shorten().ok())
                .map_or_else(|| rev.clone(), |p| p.to_string()),
        }
    }

    /// One file at one side.
    pub fn read_side(&self, side: &Side, path: &str) -> Result<Content> {
        match side {
            Side::EmptyTree => Ok(Content::Missing),
            Side::WorkingTree => read_worktree(&self.workdir().join(path)),
            Side::Commit(_) => {
                let Some(tree) = self.side_tree(side)? else {
                    return Ok(Content::Missing);
                };
                let Some(entry) = tree.lookup_entry_by_path(path).map_err(Error::gix)? else {
                    return Ok(Content::Missing);
                };
                let mode = entry.mode();
                if mode.is_commit() {
                    return Ok(Content::Submodule);
                }
                if mode.is_tree() {
                    return Ok(Content::Missing);
                }
                let header = self
                    .gix()
                    .find_header(entry.object_id())
                    .map_err(Error::gix)?;
                if header.size() as usize > MAX_DIFF_BYTES {
                    return Ok(Content::TooLarge);
                }
                let object = entry.object().map_err(Error::gix)?;
                Ok(classify(object.detach().data))
            }
        }
    }
}

/// One path of a [`RevTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeBlob {
    /// The raw blob, as `git show <rev>:<path>` writes it.
    Bytes(Vec<u8>),
    /// No file at this path (nothing there, or a folder).
    Missing,
    Submodule,
}

/// The tree of one revision, resolved once to read many paths.
pub struct RevTree<'r> {
    tree: gix::Tree<'r>,
}

impl Repo {
    /// The tree of `rev` (a commit, tag or tree).
    pub fn rev_tree(&self, rev: &str) -> Result<RevTree<'_>> {
        let tree = self
            .gix()
            .rev_parse_single(rev)
            .map_err(Error::gix)?
            .object()
            .map_err(Error::gix)?
            .peel_to_tree()
            .map_err(Error::gix)?;
        Ok(RevTree { tree })
    }
}

impl RevTree<'_> {
    /// The file at `path` (with `/` separators).
    pub fn blob(&self, path: &str) -> Result<TreeBlob> {
        let Some(entry) = self.tree.lookup_entry_by_path(path).map_err(Error::gix)? else {
            return Ok(TreeBlob::Missing);
        };
        let mode = entry.mode();
        if mode.is_commit() {
            return Ok(TreeBlob::Submodule);
        }
        if mode.is_tree() {
            return Ok(TreeBlob::Missing);
        }
        let object = entry.object().map_err(Error::gix)?;
        Ok(TreeBlob::Bytes(object.detach().data))
    }
}

fn read_worktree(path: &Path) -> Result<Content> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Content::Missing),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        // Git stores a symlink as its target path.
        let target = std::fs::read_link(path)?;
        return Ok(Content::Text(target.to_string_lossy().into_owned()));
    }
    if meta.is_dir() {
        return Ok(if path.join(".git").exists() {
            Content::Submodule
        } else {
            Content::Missing
        });
    }
    if meta.len() as usize > MAX_DIFF_BYTES {
        return Ok(Content::TooLarge);
    }
    Ok(classify(std::fs::read(path)?))
}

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
    use crate::repo::tests::fixture;
    use crate::status::Action;

    #[test]
    fn binary_is_a_nul_in_the_first_8000_bytes() {
        assert!(!is_binary(b""));
        assert!(!is_binary(b"plain text\n"));
        assert!(is_binary(b"\0"));
        let mut head = vec![b'a'; 8000];
        head[7999] = 0;
        assert!(is_binary(&head));
        // Only the head counts: a NUL at byte 8000 is not looked at.
        head[7999] = b'a';
        head.push(0);
        assert!(!is_binary(&head));
        assert_eq!(
            classify(head),
            Content::Text(format!("{}\0", "a".repeat(8000)))
        );
        assert_eq!(classify(b"a\0b".to_vec()), Content::Binary);
    }

    fn head(git: &crate::git_cli::Git) -> String {
        git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned()
    }

    fn commit_pair(base: &str, target: &str) -> RevPair {
        RevPair {
            base: Side::Commit(base.into()),
            target: Side::Commit(target.into()),
            note: None,
        }
    }

    #[test]
    fn pair_changes_cover_add_modify_delete_rename_and_root() {
        let (dir, repo) = fixture(); // commit 1: a.txt
        let git = repo.git();
        let c1 = head(&git);
        std::fs::write(dir.path().join("a.txt"), "a\nmore\n").unwrap();
        std::fs::write(dir.path().join("b.txt"), "some content\nthat moves\n").unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-q", "-m", "two"]).unwrap();
        let c2 = head(&git);
        git.run(["mv", "b.txt", "c.txt"]).unwrap();
        git.run(["rm", "-q", "a.txt"]).unwrap();
        git.run(["commit", "-q", "-m", "three"]).unwrap();
        let c3 = head(&git);

        let two = repo.pair_changes(&commit_pair(&c1, &c2)).unwrap();
        let got: Vec<_> = two.iter().map(|f| (f.path.as_str(), f.action)).collect();
        assert!(got.contains(&("a.txt", Action::Modified)), "{got:?}");
        assert!(got.contains(&("b.txt", Action::Added)), "{got:?}");

        let files = repo.pair_changes(&commit_pair(&c2, &c3)).unwrap();
        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.old_path.as_deref(), f.action))
            .collect();
        assert!(
            got.contains(&("c.txt", Some("b.txt"), Action::Renamed)),
            "{got:?}"
        );
        assert!(got.contains(&("a.txt", None, Action::Deleted)), "{got:?}");
        assert_eq!(got.len(), 2);

        let root = repo
            .pair_changes(&RevPair {
                base: Side::EmptyTree,
                target: Side::Commit(c1),
                note: None,
            })
            .unwrap();
        assert_eq!(
            root.iter()
                .map(|f| (&*f.path, f.action))
                .collect::<Vec<_>>(),
            [("a.txt", Action::Added)]
        );
    }

    #[test]
    fn merge_commits_compare_against_the_first_parent() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["switch", "-q", "-c", "side"]).unwrap();
        std::fs::write(dir.path().join("side.txt"), "side\n").unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-q", "-m", "side"]).unwrap();
        git.run(["switch", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("main.txt"), "main\n").unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-q", "-m", "main"]).unwrap();
        let p1 = head(&git);
        git.run(["merge", "-q", "--no-ff", "-m", "merge", "side"])
            .unwrap();
        let m = head(&git);
        // `diff-tree -m --first-parent` ignores `--first-parent` before git
        // 2.36, so compare with a plain diff against the first parent.
        let expected = git.run(["diff", "--name-only", &p1, &m]).unwrap();
        let expected: Vec<&str> = expected.lines().collect();
        let got = repo.pair_changes(&commit_pair(&p1, &m)).unwrap();
        assert_eq!(
            got.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn rev_tree_reads_raw_blobs() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("d/e.bin"), b"x\0y").unwrap();
        git.run(["add", "-A"]).unwrap();
        let c1 = head(&git);
        git.run([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{c1},sub"),
        ])
        .unwrap();
        git.run(["commit", "-q", "-m", "two"]).unwrap();
        let tree = repo.rev_tree("HEAD").unwrap();
        assert_eq!(
            tree.blob("a.txt").unwrap(),
            TreeBlob::Bytes(b"a\n".to_vec())
        );
        assert_eq!(
            tree.blob("d/e.bin").unwrap(),
            TreeBlob::Bytes(b"x\0y".to_vec())
        );
        assert_eq!(tree.blob("nope.txt").unwrap(), TreeBlob::Missing);
        assert_eq!(tree.blob("d").unwrap(), TreeBlob::Missing);
        assert_eq!(tree.blob("sub").unwrap(), TreeBlob::Submodule);
        assert!(repo.rev_tree("no-such-rev").is_err());
    }

    #[test]
    fn submodule_entries_and_working_tree_targets() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let c1 = head(&git);
        git.run([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{c1},sub"),
        ])
        .unwrap();
        git.run(["commit", "-q", "-m", "gitlink"]).unwrap();
        let c2 = head(&git);
        let files = repo.pair_changes(&commit_pair(&c1, &c2)).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].is_submodule);
        assert_eq!(
            repo.read_side(&Side::Commit(c2.clone()), "sub").unwrap(),
            Content::Submodule
        );

        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        let wt = repo
            .pair_changes(&RevPair {
                base: Side::Commit(c2),
                target: Side::WorkingTree,
                note: None,
            })
            .unwrap();
        assert!(
            wt.iter()
                .any(|f| f.path == "a.txt" && f.action == Action::Modified)
        );
    }

    #[test]
    fn side_titles() {
        let (_dir, repo) = fixture();
        let id = head(&repo.git());
        let t = repo.side_title(&Side::Commit(id.clone()), "a.txt");
        assert!(
            t.starts_with("a.txt: ") && id.starts_with(&t["a.txt: ".len()..]),
            "{t}"
        );
        assert!(t.len() < "a.txt: ".len() + 12, "{t}");
        assert_eq!(
            repo.side_title(&Side::WorkingTree, "a.txt"),
            "a.txt: Working Tree"
        );
        assert_eq!(repo.side_title(&Side::EmptyTree, "a.txt"), "a.txt: (none)");
    }

    #[test]
    fn changed_file_as_status_entry() {
        let f = crate::extras::ChangedFile {
            path: "n".into(),
            old_path: Some("o".into()),
            action: Action::Renamed,
            added: None,
            removed: None,
            is_submodule: false,
            has_stat: false,
        };
        let e = crate::status::StatusEntry::from(&f);
        assert_eq!(
            (e.path.as_str(), e.old_path.as_deref(), e.staged, e.unstaged),
            ("n", Some("o"), Some(Action::Renamed), None)
        );
    }

    #[test]
    fn read_side_classifies_content() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("binary.bin"), b"ab\0cd").unwrap();
        std::fs::write(dir.path().join("big.txt"), "x".repeat(MAX_DIFF_BYTES + 1)).unwrap();
        std::fs::write(dir.path().join("crlf.txt"), "a\r\nb\r\n").unwrap();
        std::fs::write(dir.path().join("latin1.txt"), b"bl\xe6\n").unwrap();
        git.run(["-c", "core.autocrlf=false", "add", "-A"]).unwrap();
        git.run(["commit", "-q", "-m", "kinds"]).unwrap();
        let id = head(&git);
        let c = |id: &str| Side::Commit(id.into());
        assert_eq!(
            repo.read_side(&c(&id), "binary.bin").unwrap(),
            Content::Binary
        );
        assert_eq!(
            repo.read_side(&c(&id), "big.txt").unwrap(),
            Content::TooLarge
        );
        assert_eq!(repo.read_side(&c(&id), "nope").unwrap(), Content::Missing);
        assert_eq!(
            repo.read_side(&c(&id), "crlf.txt").unwrap(),
            Content::Text("a\r\nb\r\n".into())
        );
        assert!(
            matches!(repo.read_side(&c(&id), "latin1.txt").unwrap(), Content::Text(t) if t.contains('\u{FFFD}'))
        );
        assert_eq!(
            repo.read_side(&Side::EmptyTree, "a.txt").unwrap(),
            Content::Missing
        );
        std::fs::write(dir.path().join("a.txt"), "wt\n").unwrap();
        assert_eq!(
            repo.read_side(&Side::WorkingTree, "a.txt").unwrap(),
            Content::Text("wt\n".into())
        );
        assert_eq!(
            repo.read_side(&Side::WorkingTree, "gone.txt").unwrap(),
            Content::Missing
        );
    }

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
