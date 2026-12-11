//! Which commands tell the file managers to re-query their overlays, for which
//! working tree, and which paths Explorer is told about.
//!
//! Pure logic: the OS calls live in [`crate::notify`].

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// The commands whose dialogs can change the working tree or the index. Every
/// other command sends nothing: the viewers, the commands that change only refs or
/// remotes, and the commands that create a new folder.
pub const NOTIFYING: &[&str] = &[
    "add",
    "bisect",
    "branch",
    "cleanup",
    "commit",
    "conflicteditor",
    "dropcopyadd",
    "dropmove",
    "ignore",
    "importpatch",
    "merge",
    "pull",
    "rebase",
    "remove",
    "rename",
    "repocreate",
    "repostatus",
    "resolve",
    "revert",
    "stashapply",
    "stashpop",
    "stashsave",
    "subadd",
    "subupdate",
    "svndcommit",
    "svnignore",
    "svnrebase",
    "switch",
    "sync",
];

/// The working tree the file managers must re-query after `command` ends, if any.
///
/// `workdir` is the opened repository's working tree (the superproject's with
/// `/submodule`). `repocreate` has none when it starts: its root is `first_path`,
/// made absolute against `cwd`, else `cwd`.
pub fn refresh_root(
    command: &str,
    workdir: Option<&Path>,
    first_path: Option<&Path>,
    cwd: &Path,
) -> Option<PathBuf> {
    if !NOTIFYING.contains(&command) {
        return None;
    }
    match (workdir, command) {
        (Some(workdir), _) => Some(shell_path(workdir)),
        (None, "repocreate") => Some(first_path.map_or_else(|| cwd.to_path_buf(), |p| cwd.join(p))),
        (None, _) => None,
    }
}

/// `path` as the file managers name it. The working tree is canonical, which on
/// Windows starts with `\\?\`: Explorer does not take that form, and the command's
/// paths, which lack it, would not count as inside the root.
fn shell_path(path: &Path) -> PathBuf {
    if cfg!(windows) {
        match path.to_str() {
            Some(s) => PathBuf::from(without_verbatim(s)),
            None => path.to_path_buf(),
        }
    } else {
        path.to_path_buf()
    }
}

/// `s` without a `\\?\` prefix; `\\?\UNC\` becomes `\\` (as `git_cli::path_arg`).
fn without_verbatim(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(s).to_owned()
    }
}

/// The paths Explorer is told about: the root, each path of `paths` inside the root,
/// and every folder between such a path and the root. Sorted, without duplicates.
// Only the Windows notice tells Explorer about single paths and folders.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn explorer_items(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut items = BTreeSet::from([root.to_path_buf()]);
    for path in paths.iter().filter(|p| p.starts_with(root)) {
        items.extend(
            path.ancestors()
                .take_while(|a| a.starts_with(root))
                .map(Path::to_path_buf),
        );
    }
    items.into_iter().collect()
}

/// Up to `limit` folders under `root`, breadth-first, sorted by name within one
/// folder, the root not included. Skips `.git`, symbolic links and unreadable folders.
// Only the Windows notice tells Explorer about single paths and folders.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn folders_under(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut queue = VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name() != ".git")
            // `file_type` does not follow a symbolic link.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        children.sort();
        for child in children {
            if found.len() == limit {
                return found;
            }
            found.push(child.clone());
            queue.push_back(child);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn notifying_has_the_29_commands() {
        assert_eq!(NOTIFYING.len(), 29);
        let unique: BTreeSet<_> = NOTIFYING.iter().collect();
        assert_eq!(unique.len(), 29);
    }

    #[test]
    fn changing_commands_give_the_working_tree() {
        let wt = p("/r/repo");
        for cmd in [
            "commit",
            "revert",
            "add",
            "remove",
            "resolve",
            "switch",
            "merge",
            "pull",
            "stashsave",
            "cleanup",
        ] {
            assert_eq!(
                refresh_root(cmd, Some(&wt), Some(&p("/r/repo/a.txt")), &p("/cwd")),
                Some(wt.clone()),
                "{cmd}"
            );
        }
    }

    #[test]
    fn read_only_commands_give_nothing() {
        let wt = p("/r/repo");
        for cmd in ["log", "diff", "blame", "settings", "fetch", "push", "about"] {
            assert_eq!(
                refresh_root(cmd, Some(&wt), None, &p("/cwd")),
                None,
                "{cmd}"
            );
            assert_eq!(refresh_root(cmd, None, None, &p("/cwd")), None, "{cmd}");
        }
    }

    #[test]
    fn repocreate_without_a_repository_gives_its_folder() {
        let cwd = p("/home/me");
        assert_eq!(
            refresh_root("repocreate", None, Some(&p("/new/repo")), &cwd),
            Some(p("/new/repo"))
        );
        assert_eq!(
            refresh_root("repocreate", None, Some(&p("sub")), &cwd),
            Some(p("/home/me/sub"))
        );
        assert_eq!(refresh_root("repocreate", None, None, &cwd), Some(cwd));
    }

    #[test]
    fn other_commands_without_a_repository_give_nothing() {
        assert_eq!(
            refresh_root("importpatch", None, Some(&p("/x.patch")), &p("/cwd")),
            None
        );
    }

    #[test]
    fn verbatim_prefix_is_dropped() {
        assert_eq!(without_verbatim(r"\\?\C:\repo"), r"C:\repo");
        assert_eq!(
            without_verbatim(r"\\?\UNC\server\share\repo"),
            r"\\server\share\repo"
        );
        assert_eq!(without_verbatim(r"C:\repo"), r"C:\repo");
        assert_eq!(without_verbatim("/r/repo"), "/r/repo");
    }

    #[cfg(windows)]
    #[test]
    fn a_canonical_windows_working_tree_holds_the_command_paths() {
        let root = refresh_root("commit", Some(&p(r"\\?\C:\repo")), None, &p(r"C:\")).unwrap();
        assert_eq!(root, p(r"C:\repo"));
        assert_eq!(
            explorer_items(&root, &[p(r"C:\repo\a.txt")]),
            vec![p(r"C:\repo"), p(r"C:\repo\a.txt")]
        );
    }

    #[test]
    fn explorer_items_of_the_root_alone() {
        assert_eq!(explorer_items(&p("/r"), &[]), vec![p("/r")]);
        assert_eq!(explorer_items(&p("/r"), &[p("/r")]), vec![p("/r")]);
    }

    #[test]
    fn explorer_items_hold_the_folders_up_to_the_root() {
        assert_eq!(
            explorer_items(&p("/r"), &[p("/r/a/b/f.txt")]),
            vec![p("/r"), p("/r/a"), p("/r/a/b"), p("/r/a/b/f.txt")]
        );
    }

    #[test]
    fn explorer_items_skip_paths_outside_the_root() {
        assert_eq!(
            explorer_items(&p("/r/repo"), &[p("/r/repo2/f"), p("/elsewhere")]),
            vec![p("/r/repo")]
        );
    }

    #[test]
    fn explorer_items_are_sorted_without_duplicates() {
        assert_eq!(
            explorer_items(&p("/r"), &[p("/r/b/y"), p("/r/a"), p("/r/b/x"), p("/r/a")]),
            vec![p("/r"), p("/r/a"), p("/r/b"), p("/r/b/x"), p("/r/b/y")]
        );
    }

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for d in ["b/x", "a/y/z", ".git/objects", "a/.git", "c"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("file.txt"), "").unwrap();
        dir
    }

    #[test]
    fn folders_under_walk_breadth_first_and_skip_git() {
        let dir = tree();
        let root = dir.path();
        assert_eq!(
            folders_under(root, 1000),
            vec![
                root.join("a"),
                root.join("b"),
                root.join("c"),
                root.join("a/y"),
                root.join("b/x"),
                root.join("a/y/z"),
            ]
        );
    }

    #[test]
    fn folders_under_respect_the_limit() {
        let dir = tree();
        let root = dir.path();
        assert_eq!(folders_under(root, 2), vec![root.join("a"), root.join("b")]);
        assert_eq!(folders_under(root, 0), Vec::<PathBuf>::new());
    }

    #[test]
    fn folders_under_a_missing_root_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(folders_under(&dir.path().join("missing"), 10).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn folders_under_do_not_follow_symbolic_links() {
        let dir = tree();
        let root = dir.path();
        std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
        let found = folders_under(root, 1000);
        assert!(!found.iter().any(|f| f.starts_with(root.join("link"))));
        assert_eq!(found.len(), 6);
    }
}
