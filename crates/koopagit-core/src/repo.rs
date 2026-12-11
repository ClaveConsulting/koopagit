//! Locating and describing a git working tree.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::git_cli::Git;
use crate::{Error, Result};

/// Whether `path` is a folder of the working tree it lies in, rather than an
/// entry. A symlink whose parent folder is inside a working tree is an entry
/// (git stores it as a blob); a symlink elsewhere is followed, so a link to a
/// repository still opens it.
pub fn is_tree_dir(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            let in_tree = path.parent().is_some_and(|p| {
                let p = if p.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    p
                };
                gix::discover(p).is_ok_and(|r| r.workdir().is_some())
            });
            !in_tree && path.is_dir()
        }
        Ok(m) => m.is_dir(),
        Err(_) => false,
    }
}

/// An opened git working tree.
pub struct Repo {
    gix: gix::Repository,
    workdir: PathBuf,
}

impl std::fmt::Debug for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repo")
            .field("workdir", &self.workdir)
            .finish()
    }
}

/// Paths grouped by the work tree that contains them ([`Repo::discover_grouped`]).
#[derive(Debug, Default)]
pub struct Grouped {
    /// Each repository with the indices of its input paths, in input order.
    pub repos: Vec<(Repo, Vec<usize>)>,
    /// Indices of the input paths that lie in no work tree, in input order.
    pub outside: Vec<usize>,
}

/// The folder the search for `path`'s repository starts at: the path itself
/// for a folder, its parent for anything else.
fn search_start(path: &Path, is_dir: bool) -> &Path {
    if is_dir {
        path
    } else {
        path.parent().unwrap_or(path)
    }
}

impl Repo {
    /// Finds the working tree containing `path` (a file or directory), like
    /// TortoiseGit's `GitAdminDir::HasAdminDir`.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        Repo::discover_with(path, is_tree_dir(path))
    }

    /// Like [`Repo::discover`], but treats `path` as a file even when it is a
    /// folder, so the search starts at its parent. For a submodule folder this
    /// finds the superproject (`CGit::SetCurrentDir(path, submodule = true)`,
    /// Git.h:446, used for the launcher's `/submodule`).
    pub fn discover_as_file(path: impl AsRef<Path>) -> Result<Self> {
        Repo::discover_with(path.as_ref(), false)
    }

    fn discover_with(path: &Path, is_dir: bool) -> Result<Self> {
        let start = search_start(path, is_dir);
        let gix = gix::discover(start).map_err(|_| Error::NotAWorkingTree(path.to_owned()))?;
        let workdir = gix
            .workdir()
            .ok_or_else(|| Error::NotAWorkingTree(path.to_owned()))?
            .to_owned();
        let workdir = workdir.canonicalize().unwrap_or(workdir);
        Ok(Repo { gix, workdir })
    }

    /// The canonical work tree that a search upwards from the folder `dir`
    /// finds, without opening the repository. `None` when there is no
    /// repository, or only a bare one.
    pub fn locate_work_tree(dir: &Path) -> Option<PathBuf> {
        let (location, _trust) = gix::discover::upwards(dir).ok()?;
        let (_, work_tree) = location.into_repository_and_work_tree_directories();
        let work_tree = work_tree?;
        Some(work_tree.canonicalize().unwrap_or(work_tree))
    }

    /// The git directory that a search upwards from the folder `dir` finds,
    /// without opening the repository, so a config file that does not parse
    /// does not stop it. `None` when there is no repository.
    pub fn git_dir_upwards(dir: &Path) -> Option<PathBuf> {
        let (location, _trust) = gix::discover::upwards(dir).ok()?;
        let (git_dir, _) = location.into_repository_and_work_tree_directories();
        Some(git_dir)
    }

    /// Groups `paths` by the work tree that contains them. Each path gets the
    /// work tree [`Repo::discover`] gives it, but the search runs once per
    /// distinct start folder and each repository is opened once.
    pub fn discover_grouped(paths: &[PathBuf]) -> Grouped {
        let mut grouped = Grouped::default();
        // Start folder, then work tree, to the index of its group in `repos`.
        let mut by_start: HashMap<PathBuf, Option<usize>> = HashMap::new();
        let mut by_work_tree: HashMap<PathBuf, Option<usize>> = HashMap::new();
        for (i, path) in paths.iter().enumerate() {
            let start = search_start(path, is_tree_dir(path));
            let group = match by_start.get(start) {
                Some(group) => *group,
                None => {
                    let group = Repo::locate_work_tree(start).and_then(|work_tree| {
                        *by_work_tree
                            .entry(work_tree)
                            .or_insert_with_key(|work_tree| {
                                let repo = Repo::discover_with(work_tree, true).ok()?;
                                grouped.repos.push((repo, Vec::new()));
                                Some(grouped.repos.len() - 1)
                            })
                    });
                    by_start.insert(start.to_owned(), group);
                    group
                }
            };
            match group {
                Some(g) => grouped.repos[g].1.push(i),
                None => grouped.outside.push(i),
            }
        }
        grouped
    }

    /// Like [`Repo::discover`], but also accepts a bare repository (used by
    /// commands with TortoiseGit's `WorkingTreeOrBareRepoRequired`, e.g. `log`).
    /// For a bare repository [`Repo::workdir`] is the git directory itself, so
    /// git commands run there.
    pub fn discover_including_bare(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Ok(repo) = Repo::discover(path) {
            return Ok(repo);
        }
        let start = search_start(path, is_tree_dir(path));
        let gix = gix::discover(start).map_err(|_| Error::NotAWorkingTree(path.to_owned()))?;
        if !gix.is_bare() {
            return Err(Error::NotAWorkingTree(path.to_owned()));
        }
        let dir = gix.git_dir().to_owned();
        let workdir = dir.canonicalize().unwrap_or(dir);
        Ok(Repo { gix, workdir })
    }

    /// Whether this is a bare repository (no working tree).
    pub fn is_bare(&self) -> bool {
        self.gix.is_bare()
    }

    /// Returns `true` if `path` lies inside a git working tree.
    pub fn is_in_working_tree(path: impl AsRef<Path>) -> bool {
        Repo::discover(path).is_ok()
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn git_dir(&self) -> &Path {
        self.gix.git_dir()
    }

    /// The directory shared by all worktrees (holds refs, objects, `refs/stash`).
    pub fn common_dir(&self) -> &Path {
        self.gix.common_dir()
    }

    /// Whether `path` itself is a bare repository (TortoiseGit's `IsBareRepo`).
    pub fn is_bare_repo(path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        path.is_dir()
            && path.join("HEAD").is_file()
            && path.join("objects").is_dir()
            && gix::open(path).is_ok_and(|r| r.is_bare())
    }

    /// `(assume_valid, skip_worktree)` index flags of a tracked path.
    pub fn index_flags(&self, path: impl AsRef<Path>) -> (bool, bool) {
        let Ok(rel) = self.relative_path(path) else {
            return (false, false);
        };
        let Ok(index) = self.gix.index_or_empty() else {
            return (false, false);
        };
        match index.entry_by_path(rel.as_str().into()) {
            Some(e) => (
                e.flags.contains(gix::index::entry::Flags::ASSUME_VALID),
                e.flags.contains(gix::index::entry::Flags::SKIP_WORKTREE),
            ),
            None => (false, false),
        }
    }

    pub fn gix(&self) -> &gix::Repository {
        &self.gix
    }

    /// A git CLI runner rooted at the working tree.
    pub fn git(&self) -> Git {
        Git::new(&self.workdir)
    }

    /// TortoiseGit's project properties of this repository: the local
    /// config, then `.tgitconfig` (`HEAD:.tgitconfig` when bare), then the rest.
    pub fn project_config(&self) -> crate::gitconfig::ProjectConfig {
        use crate::gitconfig::{ProjectConfig, ProjectSource};
        let source = if self.is_bare() {
            ProjectSource::HeadBlob
        } else {
            ProjectSource::File(self.workdir.join(".tgitconfig"))
        };
        ProjectConfig::read(self.git(), source)
    }

    /// The path of `path` relative to the working tree root, with `/` separators,
    /// as git expects in pathspecs. Only the parent folder is resolved, so a
    /// symlink stays itself. Fails with [`Error::PathOutsideWorkTree`] when
    /// `path` is outside the tree, and with [`Error::NonUtf8Path`] when a
    /// component is not valid UTF-8.
    pub fn relative_path(&self, path: impl AsRef<Path>) -> Result<String> {
        let path = path.as_ref();
        let full = || path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let abs = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => match Path::new(".").join(parent).canonicalize() {
                Ok(parent) => parent.join(name),
                Err(_) => full(),
            },
            _ => full(),
        };
        // A link from outside the tree is followed, e.g. `~/proj -> ~/src/proj`.
        let followed;
        let rel = match abs.strip_prefix(&self.workdir) {
            Ok(rel) => rel,
            Err(_) => {
                followed = full();
                followed.strip_prefix(&self.workdir).map_err(|_| {
                    Error::PathOutsideWorkTree(path.to_owned(), self.workdir.clone())
                })?
            }
        };
        let parts = rel
            .components()
            .map(|c| {
                c.as_os_str()
                    .to_str()
                    .ok_or_else(|| Error::NonUtf8Path(path.to_owned()))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(parts.join("/"))
    }

    /// The short name of the checked-out branch, or `None` when HEAD is detached.
    /// An unborn branch (fresh repository) still reports its name.
    pub fn current_branch(&self) -> Result<Option<String>> {
        let name = self.gix.head_name().map_err(Error::gix)?;
        Ok(name.map(|n| n.shorten().to_string()))
    }

    /// The commit id HEAD points to, or `None` for an unborn branch.
    pub fn head_id(&self) -> Result<Option<String>> {
        let mut head = self.gix.head().map_err(Error::gix)?;
        if head.is_unborn() {
            return Ok(None);
        }
        let commit = head.peel_to_commit().map_err(Error::gix)?;
        Ok(Some(commit.id.to_string()))
    }

    /// Local branch names (`refs/heads/*`), sorted.
    pub fn local_branches(&self) -> Result<Vec<String>> {
        self.ref_names("refs/heads/")
    }

    /// Remote-tracking branch names (`refs/remotes/*`, e.g. `origin/main`), sorted.
    pub fn remote_branches(&self) -> Result<Vec<String>> {
        let mut names = self.ref_names("refs/remotes/")?;
        names.retain(|n| !n.ends_with("/HEAD"));
        Ok(names)
    }

    /// Tag names (`refs/tags/*`), sorted.
    pub fn tags(&self) -> Result<Vec<String>> {
        self.ref_names("refs/tags/")
    }

    /// Configured remote names, sorted.
    pub fn remotes(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .gix
            .remote_names()
            .into_iter()
            .map(|n| n.to_string())
            .collect();
        names.sort();
        names
    }

    /// Whether `refs/stash` exists (drives the stash entries of the context menu).
    pub fn has_stash(&self) -> bool {
        self.gix
            .try_find_reference("refs/stash")
            .ok()
            .flatten()
            .is_some()
    }

    fn ref_names(&self, prefix: &str) -> Result<Vec<String>> {
        let platform = self.gix.references().map_err(Error::gix)?;
        let iter = platform.prefixed(prefix).map_err(Error::gix)?;
        let mut names: Vec<String> = iter
            .filter_map(|r| r.ok())
            .filter_map(|r| {
                r.name()
                    .as_bstr()
                    .to_string()
                    .strip_prefix(prefix)
                    .map(str::to_owned)
            })
            .collect();
        names.sort();
        Ok(names)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn git_dir_upwards_finds_the_git_dir_of_a_broken_config() {
        let dir = tempfile::tempdir().unwrap();
        Git::new(dir.path()).run(["init", "-q"]).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join(".git/config"), "[core\nbroken").unwrap();
        let found = Repo::git_dir_upwards(&dir.path().join("sub")).unwrap();
        assert_eq!(
            found.canonicalize().unwrap(),
            dir.path().join(".git").canonicalize().unwrap()
        );
        let none = tempfile::tempdir().unwrap();
        assert_eq!(Repo::git_dir_upwards(none.path()), None);
    }

    /// Creates a repository with one commit containing `a.txt`.
    pub(crate) fn fixture() -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "Test"]).unwrap();
        git.run(["config", "user.email", "test@example.com"])
            .unwrap();
        git.run(["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "a.txt"]).unwrap();
        git.run(["commit", "-q", "-m", "initial"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn discovers_from_file_and_subdir() {
        let (dir, repo) = fixture();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let from_sub = Repo::discover(dir.path().join("sub")).unwrap();
        assert_eq!(from_sub.workdir(), repo.workdir());
        let from_file = Repo::discover(dir.path().join("a.txt")).unwrap();
        assert_eq!(from_file.workdir(), repo.workdir());
        assert_eq!(repo.relative_path(dir.path().join("sub")).unwrap(), "sub");
    }

    #[test]
    fn discover_as_file_finds_the_superproject() {
        let (dir, repo) = fixture();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        Git::new(&sub).run(["init", "-q"]).unwrap();
        let inner = Repo::discover(&sub).unwrap();
        assert_ne!(inner.workdir(), repo.workdir());
        let outer = Repo::discover_as_file(&sub).unwrap();
        assert_eq!(outer.workdir(), repo.workdir());
        assert_eq!(outer.relative_path(&sub).unwrap(), "sub");
    }

    #[test]
    fn discover_grouped_by_work_tree() {
        let (one, repo_one) = fixture();
        let (two, repo_two) = fixture();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(one.path().join("sub")).unwrap();
        std::fs::write(one.path().join("sub/b.txt"), "b").unwrap();
        let nested = one.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        Git::new(&nested).run(["init", "-q"]).unwrap();
        std::fs::write(nested.join("n.txt"), "n").unwrap();
        std::fs::write(outside.path().join("o.txt"), "o").unwrap();

        let paths = vec![
            two.path().join("a.txt"),     // 0: two
            one.path().join("a.txt"),     // 1: one
            outside.path().join("o.txt"), // 2: outside
            one.path().join("sub"),       // 3: one
            nested.join("n.txt"),         // 4: nested
            two.path().to_owned(),        // 5: two
            one.path().join("sub/b.txt"), // 6: one
            nested.clone(),               // 7: nested
            outside.path().to_owned(),    // 8: outside
        ];
        let grouped = Repo::discover_grouped(&paths);
        assert_eq!(grouped.outside, [2, 8]);
        let groups: Vec<(&Path, &[usize])> = grouped
            .repos
            .iter()
            .map(|(r, i)| (r.workdir(), i.as_slice()))
            .collect();
        let nested_root = nested.canonicalize().unwrap();
        assert_eq!(
            groups,
            [
                (repo_two.workdir(), &[0, 5][..]),
                (repo_one.workdir(), &[1, 3, 6][..]),
                (nested_root.as_path(), &[4, 7][..]),
            ]
        );
    }

    /// A symlink in one work tree that points into another belongs to the
    /// tree it lies in, as with [`Repo::discover`]. A link from outside any
    /// tree is followed.
    #[cfg(unix)]
    #[test]
    fn discover_grouped_keeps_a_symlink_in_its_own_tree() {
        use std::os::unix::fs::symlink;
        let (one, repo_one) = fixture();
        let (two, repo_two) = fixture();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(two.path().join("sub")).unwrap();
        let link = one.path().join("link");
        symlink(two.path().join("sub"), &link).unwrap();
        let followed = outside.path().join("proj");
        symlink(two.path(), &followed).unwrap();
        assert_eq!(Repo::discover(&link).unwrap().workdir(), repo_one.workdir());

        let grouped = Repo::discover_grouped(&[link, followed]);
        let groups: Vec<(&Path, &[usize])> = grouped
            .repos
            .iter()
            .map(|(r, i)| (r.workdir(), i.as_slice()))
            .collect();
        assert_eq!(
            groups,
            [
                (repo_one.workdir(), &[0][..]),
                (repo_two.workdir(), &[1][..]),
            ]
        );
    }

    #[test]
    fn bare_repositories() {
        let (dir, repo) = fixture();
        assert!(!repo.is_bare());
        let bare = dir.path().join("bare.git");
        repo.git()
            .run(["clone", "-q", "--bare", ".", &bare.to_string_lossy()])
            .unwrap();
        assert!(Repo::discover(&bare).is_err());
        let b = Repo::discover_including_bare(&bare).unwrap();
        assert!(b.is_bare());
        assert_eq!(b.current_branch().unwrap().as_deref(), Some("main"));
    }

    #[test]
    fn not_a_repo() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Repo::discover(dir.path()),
            Err(Error::NotAWorkingTree(_))
        ));
    }

    #[test]
    fn branches_tags_and_stash() {
        let (dir, repo) = fixture();
        assert_eq!(repo.current_branch().unwrap().as_deref(), Some("main"));
        assert!(repo.head_id().unwrap().is_some());
        let git = repo.git();
        git.run(["branch", "feature"]).unwrap();
        git.run(["tag", "v1"]).unwrap();
        assert_eq!(repo.local_branches().unwrap(), ["feature", "main"]);
        assert_eq!(repo.tags().unwrap(), ["v1"]);
        assert!(!repo.has_stash());
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        git.run(["stash", "-q"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        assert!(repo.has_stash());
    }

    #[cfg(unix)]
    #[test]
    fn a_tracked_symlink_is_itself() {
        use crate::status::WcStatus;
        use std::os::unix::fs::symlink;
        let (dir, repo) = fixture();
        let v2 = dir.path().join("releases/v2");
        std::fs::create_dir_all(&v2).unwrap();
        std::fs::write(v2.join("f.txt"), "f\n").unwrap();
        let link = dir.path().join("current");
        symlink("releases/v2", &link).unwrap();
        let git = repo.git();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "link"]).unwrap();

        assert_eq!(repo.relative_path(&link).unwrap(), "current");
        assert!(!is_tree_dir(&link));
        assert!(is_tree_dir(&v2));
        assert_eq!(Repo::discover(&link).unwrap().workdir(), repo.workdir());
        assert_eq!(repo.path_status(&link).unwrap(), WcStatus::Normal);
        std::fs::remove_file(&link).unwrap();
        symlink("releases", &link).unwrap();
        assert_eq!(repo.path_status(&link).unwrap(), WcStatus::Modified);
        // The target folder keeps its own status.
        assert_eq!(repo.path_status(&v2).unwrap(), WcStatus::Normal);

        // A link from outside any tree is followed: it maps to the root.
        let outside = tempfile::tempdir().unwrap();
        let proj = outside.path().join("proj");
        symlink(dir.path(), &proj).unwrap();
        assert!(is_tree_dir(&proj));
        assert_eq!(repo.relative_path(&proj).unwrap(), "");
        assert_eq!(Repo::discover(&proj).unwrap().workdir(), repo.workdir());
        let sub = outside.path().join("sub");
        symlink(&v2, &sub).unwrap();
        assert_eq!(repo.relative_path(&sub).unwrap(), "releases/v2");

        let err = repo.relative_path(outside.path()).unwrap_err();
        assert!(matches!(err, Error::PathOutsideWorkTree(..)), "{err}");
        assert!(err.to_string().ends_with(&format!(
            "is not inside the working tree '{}'.",
            repo.workdir().display()
        )));
    }
}
