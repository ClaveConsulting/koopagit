//! The two commits of a submodule diff (`GitDiff::SubmoduleDiff`,
//! `SubmoduleDiffNull`, `GetSubmoduleChangeType`), for the Submodule Diff
//! window. The parsers and the classification are pure.

use std::path::Path;

use crate::Repo;
use crate::git_cli::Git;

/// `CGitDiff::ChangeType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeType {
    Unknown,
    Identical,
    NewSubmodule,
    DeleteSubmodule,
    FastForward,
    Rewind,
    NewerTime,
    OlderTime,
    SameTime,
}

/// One side ("From" or "To") of a submodule diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubmoduleSide {
    /// `None`: the submodule does not exist at this side.
    pub hash: Option<String>,
    /// The commit's subject, or git's error text when `ok` is false.
    pub subject: String,
    /// The commit could be read in the submodule's repository.
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleDiff {
    pub path: String,
    pub to_is_working_tree: bool,
    pub from: SubmoduleSide,
    pub to: SubmoduleSide,
    /// The working tree side has local changes (`-dirty`).
    pub dirty: bool,
    pub change: ChangeType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmoduleDiffError {
    /// "No differences found!"
    NoDifference,
    /// The index and the working tree differ: the submodule may not be updated.
    NoDifferenceMaybeNotUpdated,
    Git(String),
}

impl From<crate::Error> for SubmoduleDiffError {
    fn from(e: crate::Error) -> Self {
        SubmoduleDiffError::Git(e.to_string())
    }
}

fn hash_or_none(h: &str) -> Option<String> {
    (!h.is_empty() && !h.bytes().all(|b| b == b'0')).then(|| h.to_owned())
}

/// The old and new object of the first `git diff-tree -r -z` raw record
/// (`:<mode> <mode> <old> <new> <status>\0<path>\0`). An all-zero hash is
/// `None`. `None` overall when there is no record.
pub fn parse_diff_tree_z(out: &str) -> Option<(Option<String>, Option<String>)> {
    let record = out.split('\0').find(|r| r.starts_with(':'))?;
    let fields: Vec<&str> = record[1..].split(' ').collect();
    let (old, new) = (fields.get(2)?, fields.get(3)?);
    Some((hash_or_none(old), hash_or_none(new)))
}

/// What `git diff --submodule=short` says about one submodule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortDiff {
    pub from: Option<String>,
    pub to: Option<String>,
    pub dirty: bool,
}

impl ShortDiff {
    pub fn is_empty(&self) -> bool {
        self.from.is_none() && self.to.is_none()
    }
}

/// Reads the `-Subproject commit <hash>` and `+Subproject commit <hash>[-dirty]`
/// lines of `git diff --submodule=short`.
pub fn parse_submodule_short(out: &str) -> ShortDiff {
    let mut d = ShortDiff::default();
    for line in out.lines() {
        if let Some(h) = line.strip_prefix("-Subproject commit ") {
            d.from = hash_or_none(h.trim());
        } else if let Some(h) = line.strip_prefix("+Subproject commit ") {
            let h = h.trim();
            match h.strip_suffix("-dirty") {
                Some(h) => {
                    d.dirty = true;
                    d.to = hash_or_none(h);
                }
                None => d.to = hash_or_none(h),
            }
        }
    }
    d
}

/// What [`classify`] knows about the two commits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts<'a> {
    pub from: Option<&'a str>,
    pub to: Option<&'a str>,
    pub from_ok: bool,
    pub to_ok: bool,
    /// "from" is an ancestor of "to".
    pub from_is_ancestor: bool,
    /// "to" is an ancestor of "from".
    pub to_is_ancestor: bool,
    pub from_time: i64,
    pub to_time: i64,
}

/// `GetSubmoduleChangeType`.
pub fn classify(f: &Facts<'_>) -> ChangeType {
    let (Some(from), Some(to)) = (f.from, f.to) else {
        return if f.from.is_none() {
            ChangeType::NewSubmodule
        } else {
            ChangeType::DeleteSubmodule
        };
    };
    if from == to {
        ChangeType::Identical
    } else if !f.from_ok || !f.to_ok {
        ChangeType::Unknown
    } else if f.from_is_ancestor {
        ChangeType::FastForward
    } else if f.to_is_ancestor {
        ChangeType::Rewind
    } else if f.to_time > f.from_time {
        ChangeType::NewerTime
    } else if f.to_time < f.from_time {
        ChangeType::OlderTime
    } else {
        ChangeType::SameTime
    }
}

/// Time and subject of `hash` in the submodule at `dir`; git's error text
/// when it cannot be read.
fn read_commit(git: &Git, hash: &str) -> std::result::Result<(i64, String), String> {
    let out = git
        .run([
            "log",
            "-n1",
            "--format=%ct%x00%s",
            "--end-of-options",
            hash,
            "--",
        ])
        .map_err(|e| e.to_string())?;
    let (time, subject) = out
        .trim_end_matches('\n')
        .split_once('\0')
        .unwrap_or(("0", ""));
    Ok((time.trim().parse().unwrap_or(0), subject.to_owned()))
}

fn is_ancestor(git: &Git, a: &str, b: &str) -> bool {
    git.output(["merge-base", "--is-ancestor", "--end-of-options", a, b])
        .is_ok_and(|o| o.success())
}

/// The folder holds a checked-out repository of its own.
fn checked_out(dir: &Path) -> bool {
    dir.join(".git").exists()
}

/// Whether a `git ls-files -s -z` or `git ls-tree -z` listing holds `rel`
/// as a gitlink (mode `160000`).
pub fn gitlink_in(listing: &str, rel: &str) -> bool {
    listing.split('\0').any(|rec| {
        rec.split_once('\t')
            .is_some_and(|(meta, path)| path == rel && meta.starts_with("160000 "))
    })
}

/// Whether `rel` is a submodule (a gitlink) in the index, or at `rev` when given.
pub fn is_gitlink(repo: &Repo, rel: &str, rev: Option<&str>) -> bool {
    let git = repo.git();
    let listing = match rev {
        Some(rev) => git.run(["ls-tree", "-z", "--end-of-options", rev, "--", rel]),
        None => git.run(["ls-files", "-s", "-z", "--", rel]),
    };
    listing.is_ok_and(|l| gitlink_in(&l, rel))
}

/// Reads the two commits of submodule `rel` and classifies the change.
///
/// - `start` and `end`: `git diff-tree` between the two revisions;
/// - `end` alone: from `<end>~1` to `end`;
/// - `start` alone, or neither (`HEAD`): that revision against the working
///   tree, with `git diff --submodule=short`.
pub fn submodule_diff(
    repo: &Repo,
    rel: &str,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<SubmoduleDiff, SubmoduleDiffError> {
    let git = repo.git();
    let resolves = |rev: &str| {
        git.output([
            "rev-parse",
            "--verify",
            "-q",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ])
        .is_ok_and(|o| o.success())
    };
    let recorded = |rev: &str| -> Result<String, SubmoduleDiffError> {
        Ok(git
            .run([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{rev}:{rel}"),
            ])?
            .trim()
            .to_owned())
    };
    let (from, to, dirty, to_is_working_tree) = match (start, end) {
        (start, Some(end)) => {
            let start = start.map_or_else(|| format!("{end}~1"), str::to_owned);
            if !resolves(&start) {
                (None, Some(recorded(end)?), false, false)
            } else {
                let out = git.run([
                    "diff-tree",
                    "-r",
                    "-z",
                    "--end-of-options",
                    &start,
                    end,
                    "--",
                    rel,
                ])?;
                match parse_diff_tree_z(&out) {
                    Some((from, to)) => (from, to, false, false),
                    None => {
                        let same = recorded(end)?;
                        (Some(same.clone()), Some(same), false, false)
                    }
                }
            }
        }
        (start, None) => {
            let start = start.unwrap_or("HEAD");
            let out = git.run([
                "diff",
                "--submodule=short",
                "--end-of-options",
                start,
                "--",
                rel,
            ])?;
            let d = parse_submodule_short(&out);
            if d.is_empty() {
                let index = git.run(["diff", "--submodule=short", "--", rel])?;
                return Err(if parse_submodule_short(&index).is_empty() {
                    SubmoduleDiffError::NoDifference
                } else {
                    SubmoduleDiffError::NoDifferenceMaybeNotUpdated
                });
            }
            (d.from, d.to, d.dirty, true)
        }
    };

    let dir = repo.workdir().join(rel);
    let sub = checked_out(&dir).then(|| Git::new(&dir));
    let side = |hash: &Option<String>| -> (SubmoduleSide, i64) {
        let Some(h) = hash else {
            return (SubmoduleSide::default(), 0);
        };
        let read = match &sub {
            Some(g) => read_commit(g, h),
            None => Err(format!("The submodule \"{rel}\" is not checked out.")),
        };
        match read {
            Ok((time, subject)) => (
                SubmoduleSide {
                    hash: Some(h.clone()),
                    subject,
                    ok: true,
                },
                time,
            ),
            Err(e) => (
                SubmoduleSide {
                    hash: Some(h.clone()),
                    subject: e,
                    ok: false,
                },
                0,
            ),
        }
    };
    let (from_side, from_time) = side(&from);
    let (to_side, to_time) = side(&to);
    let change = match (&sub, &from, &to) {
        (None, Some(_), Some(_)) => ChangeType::Unknown,
        _ => {
            let both_ok = from_side.ok && to_side.ok;
            let (f, t) = (from.as_deref(), to.as_deref());
            let ancestor = |a: Option<&str>, b: Option<&str>| match (&sub, a, b) {
                (Some(g), Some(a), Some(b)) if both_ok && a != b => is_ancestor(g, a, b),
                _ => false,
            };
            classify(&Facts {
                from: f,
                to: t,
                from_ok: from_side.ok,
                to_ok: to_side.ok,
                from_is_ancestor: ancestor(f, t),
                to_is_ancestor: ancestor(t, f),
                from_time,
                to_time,
            })
        }
    };
    Ok(SubmoduleDiff {
        path: rel.to_owned(),
        to_is_working_tree,
        from: from_side,
        to: to_side,
        dirty,
        change,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const Z: &str = "0000000000000000000000000000000000000000";

    #[test]
    fn parses_diff_tree_records() {
        let out = format!(":160000 160000 {A} {B} M\0sub\0");
        assert_eq!(
            parse_diff_tree_z(&out),
            Some((Some(A.into()), Some(B.into())))
        );
        let added = format!(":000000 160000 {Z} {B} A\0sub\0");
        assert_eq!(parse_diff_tree_z(&added), Some((None, Some(B.into()))));
        assert_eq!(parse_diff_tree_z(""), None);
    }

    #[test]
    fn parses_short_submodule_diffs() {
        let both = format!(
            "diff --git a/sub b/sub\nindex 1..2 160000\n--- a/sub\n+++ b/sub\n@@ -1 +1 @@\n-Subproject commit {A}\n+Subproject commit {B}\n"
        );
        assert_eq!(
            parse_submodule_short(&both),
            ShortDiff {
                from: Some(A.into()),
                to: Some(B.into()),
                dirty: false
            }
        );
        let only_plus = format!("+Subproject commit {B}\n");
        let d = parse_submodule_short(&only_plus);
        assert_eq!((d.from, d.to), (None, Some(B.into())));
        let only_minus = format!("-Subproject commit {A}\n");
        let d = parse_submodule_short(&only_minus);
        assert_eq!((d.from, d.to), (Some(A.into()), None));
        let dirty = format!("-Subproject commit {A}\n+Subproject commit {A}-dirty\n");
        let d = parse_submodule_short(&dirty);
        assert_eq!(
            (d.from.as_deref(), d.to.as_deref(), d.dirty),
            (Some(A), Some(A), true)
        );
        assert!(parse_submodule_short("").is_empty());
    }

    #[test]
    fn classifies_changes() {
        let ok = Facts {
            from: Some(A),
            to: Some(B),
            from_ok: true,
            to_ok: true,
            ..Default::default()
        };
        assert_eq!(
            classify(&Facts {
                from: None,
                ..ok.clone()
            }),
            ChangeType::NewSubmodule
        );
        assert_eq!(
            classify(&Facts {
                to: None,
                ..ok.clone()
            }),
            ChangeType::DeleteSubmodule
        );
        assert_eq!(
            classify(&Facts {
                to: Some(A),
                ..ok.clone()
            }),
            ChangeType::Identical
        );
        assert_eq!(
            classify(&Facts {
                to_ok: false,
                ..ok.clone()
            }),
            ChangeType::Unknown
        );
        assert_eq!(
            classify(&Facts {
                from_is_ancestor: true,
                ..ok.clone()
            }),
            ChangeType::FastForward
        );
        assert_eq!(
            classify(&Facts {
                to_is_ancestor: true,
                ..ok.clone()
            }),
            ChangeType::Rewind
        );
        assert_eq!(
            classify(&Facts {
                to_time: 5,
                ..ok.clone()
            }),
            ChangeType::NewerTime
        );
        assert_eq!(
            classify(&Facts {
                from_time: 5,
                ..ok.clone()
            }),
            ChangeType::OlderTime
        );
        assert_eq!(classify(&ok), ChangeType::SameTime);
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        Git::new(dir).run(args).unwrap()
    }

    fn commit_all(dir: &Path, msg: &str) {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", msg]);
    }

    fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    }

    /// A superproject with commits: "base" (a file), "add sub" (the
    /// submodule at its first commit), "advance sub" (at its second commit).
    fn fixture() -> (tempfile::TempDir, Repo, String, String) {
        let root = tempfile::tempdir().unwrap();
        let upstream = root.path().join("upstream");
        init(&upstream);
        std::fs::write(upstream.join("f.txt"), "1\n").unwrap();
        commit_all(&upstream, "first");
        let c1 = git(&upstream, &["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::write(upstream.join("f.txt"), "2\n").unwrap();
        commit_all(&upstream, "second");
        let c2 = git(&upstream, &["rev-parse", "HEAD"]).trim().to_owned();

        let sup = root.path().join("super");
        init(&sup);
        std::fs::write(sup.join("a.txt"), "a\n").unwrap();
        commit_all(&sup, "base");
        git(
            &sup,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                upstream.to_str().unwrap(),
                "sub",
            ],
        );
        let sub = sup.join("sub");
        git(&sub, &["checkout", "-q", &c1]);
        commit_all(&sup, "add sub");
        git(&sub, &["checkout", "-q", &c2]);
        commit_all(&sup, "advance sub");
        let repo = Repo::discover(&sup).unwrap();
        (root, repo, c1, c2)
    }

    #[test]
    fn live_submodule_diffs() {
        let (root, repo, c1, c2) = fixture();
        // Fast-forward between two commits.
        let d = submodule_diff(&repo, "sub", Some("HEAD~1"), Some("HEAD")).unwrap();
        assert_eq!(d.change, ChangeType::FastForward);
        assert_eq!(d.from.hash.as_deref(), Some(c1.as_str()));
        assert_eq!(d.to.hash.as_deref(), Some(c2.as_str()));
        assert_eq!(
            (d.from.subject.as_str(), d.to.subject.as_str()),
            ("first", "second")
        );
        assert!(!d.to_is_working_tree);
        // Rewind.
        let d = submodule_diff(&repo, "sub", Some("HEAD"), Some("HEAD~1")).unwrap();
        assert_eq!(d.change, ChangeType::Rewind);
        // A new submodule in a commit.
        let d = submodule_diff(&repo, "sub", Some("HEAD~2"), Some("HEAD~1")).unwrap();
        assert_eq!(d.change, ChangeType::NewSubmodule);
        assert_eq!(d.from.hash, None);
        // Nothing changed against the working tree.
        assert_eq!(
            submodule_diff(&repo, "sub", None, None),
            Err(SubmoduleDiffError::NoDifference)
        );
        // A dirty working tree.
        std::fs::write(repo.workdir().join("sub/f.txt"), "dirty\n").unwrap();
        let d = submodule_diff(&repo, "sub", None, None).unwrap();
        assert!(d.dirty && d.to_is_working_tree);
        assert_eq!(d.change, ChangeType::Identical);
        // A deleted submodule against the working tree.
        git(repo.workdir(), &["rm", "-q", "-f", "sub"]);
        let d = submodule_diff(&repo, "sub", Some("HEAD"), None).unwrap();
        assert_eq!(d.change, ChangeType::DeleteSubmodule);
        assert_eq!(d.to.hash, None);
        // An uninitialised submodule: its folder is empty.
        let clone = root.path().join("clone");
        git(
            root.path(),
            &[
                "clone",
                "-q",
                root.path().join("super").to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        let cloned = Repo::discover(&clone).unwrap();
        let d = submodule_diff(&cloned, "sub", Some("HEAD~1"), Some("HEAD")).unwrap();
        assert_eq!(d.change, ChangeType::Unknown);
        assert!(!d.from.ok && !d.to.ok);
    }

    #[test]
    fn gitlinks_in_the_index_and_in_a_revision() {
        let (_root, repo, _, _) = fixture();
        assert!(is_gitlink(&repo, "sub", None));
        assert!(is_gitlink(&repo, "sub", Some("HEAD~1")));
        assert!(!is_gitlink(&repo, "sub", Some("HEAD~2")));
        assert!(!is_gitlink(&repo, "a.txt", None));
        assert!(!is_gitlink(&repo, "a.txt", Some("HEAD")));
        assert!(!is_gitlink(&repo, "missing", None));
        // A deleted submodule is still a gitlink in HEAD.
        git(repo.workdir(), &["rm", "-q", "-f", "sub"]);
        assert!(!is_gitlink(&repo, "sub", None));
        assert!(is_gitlink(&repo, "sub", Some("HEAD")));
    }

    #[test]
    fn parses_gitlink_records() {
        let rec = format!("160000 commit {A}\tsub\0100644 blob {B}\ta.txt\0");
        assert!(gitlink_in(&rec, "sub"));
        assert!(!gitlink_in(&rec, "a.txt"));
        assert!(!gitlink_in(&rec, "su"));
        let staged = format!("160000 {A} 0\tsub\0");
        assert!(gitlink_in(&staged, "sub"));
        assert!(!gitlink_in("", "sub"));
    }
}
