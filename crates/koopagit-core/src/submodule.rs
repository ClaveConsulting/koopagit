//! Submodule Update and Submodule Sync (`SubmoduleUpdateDlg.cpp`,
//! `SubmoduleCommand.cpp`): the superproject lookup, the path rules, the
//! submodule list and the command lines. Nothing here needs a window.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::git_cli::chunk_args;
use crate::settings::{Settings, workdir_key};
use crate::{Repo, Result};

/// `GetSuperProjectRoot`: walking up from `start`, the first folder with a
/// `.git` entry (folder or file) is the candidate. It is the superproject root
/// only when it also holds `.gitmodules`.
pub fn superproject_root(start: &Path) -> Option<PathBuf> {
    let dir = start
        .ancestors()
        .find(|d| d.join(".git").symlink_metadata().is_ok())?;
    dir.join(".gitmodules").is_file().then(|| dir.to_owned())
}

/// The folder the lookup starts from: `/bkpath:`, else the parent of the first
/// `/path:` (upstream cuts at the last separator even for a folder), else
/// `fallback` (the working tree the launcher found).
pub fn start_folder(bkpath: Option<&Path>, first_path: Option<&Path>, fallback: &Path) -> PathBuf {
    if let Some(b) = bkpath {
        return b.to_owned();
    }
    first_path
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

/// `path` relative to `root` with `/` separators; `None` outside `root` or for
/// a name that is not valid UTF-8. The root itself gives an empty string.
fn relative_to(root: &Path, path: &Path) -> Option<String> {
    if let Ok(rel) = path.strip_prefix(root) {
        return join_components(rel);
    }
    let (root, path) = (root.canonicalize().ok()?, path.canonicalize().ok()?);
    join_components(path.strip_prefix(&root).ok()?)
}

fn join_components(rel: &Path) -> Option<String> {
    let parts = rel
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

/// Every `/path:` that is a folder, relative to `root`; the root itself is an
/// empty string. Files and folders outside the root are dropped.
pub fn sync_targets(root: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| p.is_dir())
        .filter_map(|p| relative_to(root, p))
        .collect()
}

/// The path filter of the dialog: [`sync_targets`] without the root.
pub fn path_filter(root: &Path, paths: &[PathBuf]) -> Vec<String> {
    sync_targets(root, paths)
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect()
}

/// The submodule paths of the superproject at `repo`: every gitlink in the
/// index and every `submodule.<name>.path` of the working tree's `.gitmodules`,
/// each once, in natural order. A non-empty `filter` keeps the paths below one
/// of its folders (a folder does not match its own path).
pub fn list(repo: &Repo, filter: &[String]) -> Result<Vec<String>> {
    let mut found = BTreeSet::new();
    let index = repo.gix().index_or_empty().map_err(crate::Error::gix)?;
    for e in index.entries() {
        if e.mode == gix::index::entry::Mode::COMMIT {
            found.insert(e.path(&index).to_string());
        }
    }
    let modules = repo.workdir().join(".gitmodules");
    if modules.is_file() {
        let file = gix::config::File::from_path_no_includes(modules, gix::config::Source::Worktree)
            .map_err(crate::Error::gix)?;
        if let Some(sections) = file.sections_by_name("submodule") {
            for s in sections {
                if let Some(p) = s.value("path") {
                    let p = p.to_string();
                    let p = p.trim_end_matches('/');
                    if !p.is_empty() {
                        found.insert(p.to_owned());
                    }
                }
            }
        }
    }
    let mut paths: Vec<String> = found
        .into_iter()
        .filter(|p| {
            filter.is_empty()
                || filter.iter().any(|f| {
                    p.strip_prefix(f.as_str())
                        .is_some_and(|r| r.starts_with('/'))
                })
        })
        .collect();
    paths.sort_by(|a, b| natural_cmp(a, b).then_with(|| a.cmp(b)));
    Ok(paths)
}

/// `StrCmpLogicalW`: case-insensitive, and a run of digits compares by its number.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_owned()
                };
                let (da, db) = (run(&mut a), run(&mut b));
                let ord = da.len().cmp(&db.len()).then_with(|| da.cmp(&db));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// The paths to check when the list fills: `/selectedpath:` (with `\` as `/`),
/// else the stored selection split at `|` without empty parts.
pub fn wanted_paths(selected_path: Option<&str>, stored: &str) -> Vec<String> {
    match selected_path.filter(|s| !s.is_empty()) {
        Some(s) => vec![s.replace('\\', "/")],
        None => stored
            .split('|')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect(),
    }
}

/// Which rows start checked: all of them with no wanted path, else the rows
/// that equal a wanted path.
pub fn initially_checked(list: &[String], wanted: &[String]) -> Vec<bool> {
    list.iter()
        .map(|p| wanted.is_empty() || wanted.contains(p))
        .collect()
}

/// The options of the Submodule Update dialog, each a plain check box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateOptions {
    pub init: bool,
    pub recursive: bool,
    pub force: bool,
    pub no_fetch: bool,
    pub merge: bool,
    pub rebase: bool,
    pub remote: bool,
}

impl Default for UpdateOptions {
    /// Upstream's defaults: only `--init` is on.
    fn default() -> Self {
        UpdateOptions {
            init: true,
            recursive: false,
            force: false,
            no_fetch: false,
            merge: false,
            rebase: false,
            remote: false,
        }
    }
}

impl UpdateOptions {
    fn fields(&mut self) -> [(&'static str, &mut bool); 7] {
        [
            ("init", &mut self.init),
            ("recursive", &mut self.recursive),
            ("force", &mut self.force),
            ("nofetch", &mut self.no_fetch),
            ("merge", &mut self.merge),
            ("rebase", &mut self.rebase),
            ("remote", &mut self.remote),
        ]
    }

    /// The remembered options of this working tree, else the defaults.
    pub fn load(settings: &Settings, workdir: &Path) -> Self {
        let mut o = UpdateOptions::default();
        for (name, field) in o.fields() {
            *field = settings.bool(&option_key(workdir, name), *field);
        }
        o
    }

    /// Writes all seven option keys.
    pub fn store(mut self, settings: &mut Settings, workdir: &Path) {
        for (name, field) in self.fields() {
            settings.set_bool(&option_key(workdir, name), *field);
        }
    }
}

/// `TortoiseProc\SubmoduleUpdate\<WD>\<name>`.
pub fn option_key(workdir: &Path, name: &str) -> String {
    format!(
        r"TortoiseProc\SubmoduleUpdate\{}\{name}",
        workdir_key(workdir)
    )
}

/// `History\SubmoduleUpdatePath\<WD>`: the checked paths joined with `|`.
pub fn selection_key(workdir: &Path) -> String {
    format!(r"History\SubmoduleUpdatePath\{}", workdir_key(workdir))
}

/// `TortoiseProc\ShowWholeProject\<WD>`, shared with the Commit dialog.
pub fn whole_project_key(workdir: &Path) -> String {
    format!(r"TortoiseProc\ShowWholeProject\{}", workdir_key(workdir))
}

/// The command lines of OK. `--progress` is always there, then each checked
/// option in the fixed order. With every row checked there are no paths;
/// otherwise `--` and the checked paths follow, split over several commands
/// when they do not fit one command line. Nothing checked gives no command.
pub fn update_commands(
    options: &UpdateOptions,
    checked: &[String],
    all_checked: bool,
) -> Vec<Vec<String>> {
    let mut prefix: Vec<String> = ["submodule", "update", "--progress"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let flags = [
        (options.init, "--init"),
        (options.recursive, "--recursive"),
        (options.force, "--force"),
        (options.no_fetch, "--no-fetch"),
        (options.merge, "--merge"),
        (options.rebase, "--rebase"),
        (options.remote, "--remote"),
    ];
    prefix.extend(
        flags
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, f)| f.to_owned()),
    );
    if all_checked {
        return vec![prefix];
    }
    prefix.push("--".to_owned());
    chunk_args(&prefix, checked)
}

/// The Submodule Sync command lines for the folders of [`sync_targets`]: an
/// empty string is the root. With no folder at all, one `git submodule sync`
/// for the whole superproject (upstream runs nothing; see docs/divergences.md).
pub fn sync_commands(targets: &[String]) -> Vec<Vec<String>> {
    let sync = || vec!["submodule".to_owned(), "sync".to_owned()];
    if targets.is_empty() {
        return vec![sync()];
    }
    targets
        .iter()
        .map(|t| {
            let mut c = sync();
            if !t.is_empty() {
                c.extend(["--".to_owned(), t.clone()]);
            }
            c
        })
        .collect()
}

/// Whether a bisect is in progress (the git folder holds `BISECT_START`).
pub fn bisect_in_progress(repo: &Repo) -> bool {
    repo.git_dir().join("BISECT_START").exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_cli::Git;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn defaults_alone() {
        assert_eq!(
            update_commands(&UpdateOptions::default(), &[], true),
            vec![s(&["submodule", "update", "--progress", "--init"])]
        );
    }

    #[test]
    fn each_option_alone() {
        let none = UpdateOptions {
            init: false,
            ..Default::default()
        };
        let cases: [(UpdateOptions, &str); 7] = [
            (UpdateOptions { init: true, ..none }, "--init"),
            (
                UpdateOptions {
                    recursive: true,
                    ..none
                },
                "--recursive",
            ),
            (
                UpdateOptions {
                    force: true,
                    ..none
                },
                "--force",
            ),
            (
                UpdateOptions {
                    no_fetch: true,
                    ..none
                },
                "--no-fetch",
            ),
            (
                UpdateOptions {
                    merge: true,
                    ..none
                },
                "--merge",
            ),
            (
                UpdateOptions {
                    rebase: true,
                    ..none
                },
                "--rebase",
            ),
            (
                UpdateOptions {
                    remote: true,
                    ..none
                },
                "--remote",
            ),
        ];
        for (opts, flag) in cases {
            assert_eq!(
                update_commands(&opts, &[], true),
                vec![s(&["submodule", "update", "--progress", flag])],
                "{flag}"
            );
        }
        assert_eq!(
            update_commands(&none, &[], true),
            vec![s(&["submodule", "update", "--progress"])]
        );
    }

    #[test]
    fn all_options_in_the_fixed_order() {
        let all = UpdateOptions {
            init: true,
            recursive: true,
            force: true,
            no_fetch: true,
            merge: true,
            rebase: true,
            remote: true,
        };
        assert_eq!(
            update_commands(&all, &[], true),
            vec![s(&[
                "submodule",
                "update",
                "--progress",
                "--init",
                "--recursive",
                "--force",
                "--no-fetch",
                "--merge",
                "--rebase",
                "--remote",
            ])]
        );
    }

    #[test]
    fn every_row_checked_has_no_paths() {
        let cmds = update_commands(&UpdateOptions::default(), &s(&["a", "b"]), true);
        assert_eq!(
            cmds,
            vec![s(&["submodule", "update", "--progress", "--init"])]
        );
    }

    #[test]
    fn some_rows_checked_pass_the_paths_in_order() {
        let cmds = update_commands(&UpdateOptions::default(), &s(&["b", "a"]), false);
        assert_eq!(
            cmds,
            vec![s(&[
                "submodule",
                "update",
                "--progress",
                "--init",
                "--",
                "b",
                "a"
            ])]
        );
        assert!(update_commands(&UpdateOptions::default(), &[], false).is_empty());
    }

    #[test]
    fn a_long_path_list_is_split_and_each_command_has_the_prefix() {
        let paths: Vec<String> = (0..8000)
            .map(|i| format!("modules/some/long/path/{i}"))
            .collect();
        let cmds = update_commands(&UpdateOptions::default(), &paths, false);
        assert!(cmds.len() > 1);
        for c in &cmds {
            assert_eq!(
                &c[..5],
                &s(&["submodule", "update", "--progress", "--init", "--"])[..]
            );
        }
        let joined: Vec<String> = cmds.iter().flat_map(|c| c[5..].iter().cloned()).collect();
        assert_eq!(joined, paths);
    }

    #[test]
    fn sync_lines() {
        let sync = s(&["submodule", "sync"]);
        assert_eq!(sync_commands(&s(&[""])), vec![sync.clone()]);
        assert_eq!(
            sync_commands(&s(&["libs/a"])),
            vec![s(&["submodule", "sync", "--", "libs/a"])]
        );
        assert_eq!(
            sync_commands(&s(&["", "libs/a"])),
            vec![sync.clone(), s(&["submodule", "sync", "--", "libs/a"])]
        );
        // Decision 6: no folder runs one sync for the whole superproject.
        assert_eq!(sync_commands(&[]), vec![sync]);
    }

    fn make_dir(root: &Path, rel: &str) -> PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn superproject_root_needs_git_and_gitmodules() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();

        // A repository with .gitmodules: found from a folder inside it.
        let a = make_dir(&root, "a");
        make_dir(&a, ".git");
        std::fs::write(a.join(".gitmodules"), "").unwrap();
        let inside = make_dir(&a, "x/y");
        assert_eq!(superproject_root(&inside), Some(a.clone()));
        assert_eq!(superproject_root(&a), Some(a.clone()));

        // A repository without .gitmodules is not a superproject.
        let b = make_dir(&root, "b");
        make_dir(&b, ".git");
        assert_eq!(superproject_root(&make_dir(&b, "x")), None);

        // A `.git` file (a submodule or linked worktree) stops the walk.
        let sub = make_dir(&a, "sub");
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub").unwrap();
        assert_eq!(superproject_root(&sub), None);
        std::fs::write(sub.join(".gitmodules"), "").unwrap();
        assert_eq!(superproject_root(&sub), Some(sub.clone()));
    }

    #[test]
    fn no_repository_at_all_has_no_root() {
        let t = tempfile::tempdir().unwrap();
        // A temp dir under a repository would find that one; the test only
        // asserts that a folder with neither entry never reports itself.
        let d = make_dir(t.path(), "plain");
        assert_ne!(superproject_root(&d), Some(d));
    }

    #[test]
    fn the_start_folder() {
        let fb = Path::new("/wt");
        assert_eq!(
            start_folder(Some(Path::new("/bk")), Some(Path::new("/p/q")), fb),
            PathBuf::from("/bk")
        );
        assert_eq!(
            start_folder(None, Some(Path::new("/p/q")), fb),
            PathBuf::from("/p")
        );
        assert_eq!(start_folder(None, None, fb), PathBuf::from("/wt"));
        assert_eq!(
            start_folder(None, Some(Path::new("q")), fb),
            PathBuf::from("/wt")
        );
    }

    #[test]
    fn the_path_filter_keeps_inner_folders_only() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let libs = make_dir(&root, "libs/a");
        std::fs::write(root.join("file.txt"), "").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let paths = vec![
            root.clone(),
            root.join("file.txt"),
            outside.path().to_owned(),
            libs.clone(),
            root.join("missing"),
        ];
        assert_eq!(path_filter(&root, &paths), s(&["libs/a"]));
        // Sync keeps the root as an empty string.
        assert_eq!(sync_targets(&root, &paths), s(&["", "libs/a"]));
    }

    #[test]
    fn components_join_with_a_forward_slash() {
        let rel: PathBuf = ["libs", "a"].iter().collect();
        assert_eq!(join_components(&rel).as_deref(), Some("libs/a"));
    }

    /// A repository with gitlinks in the index and paths in `.gitmodules`: `both` in
    /// both, `only-index` in the index, `only-file` and `dir/nested` in the file.
    fn repo_with_submodules() -> (tempfile::TempDir, Repo) {
        let t = tempfile::tempdir().unwrap();
        let git = Git::new(t.path());
        git.run(["init", "-q"]).unwrap();
        let sha = "1".repeat(40);
        for p in ["both", "only-index", "dir/in-dir"] {
            git.run([
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{sha},{p}"),
            ])
            .unwrap();
        }
        std::fs::write(
            t.path().join(".gitmodules"),
            "[submodule \"both\"]\n\tpath = both\n\turl = x\n\
             [submodule \"f\"]\n\tpath = only-file\n\turl = x\n\
             [submodule \"n\"]\n\tpath = dir/nested\n\turl = x\n",
        )
        .unwrap();
        let repo = Repo::discover(t.path()).unwrap();
        (t, repo)
    }

    #[test]
    fn list_reads_index_and_gitmodules_once_each() {
        let (_t, repo) = repo_with_submodules();
        assert_eq!(
            list(&repo, &[]).unwrap(),
            s(&[
                "both",
                "dir/in-dir",
                "dir/nested",
                "only-file",
                "only-index"
            ])
        );
    }

    #[test]
    fn list_filter_matches_below_a_folder_only() {
        let (_t, repo) = repo_with_submodules();
        assert_eq!(
            list(&repo, &s(&["dir"])).unwrap(),
            s(&["dir/in-dir", "dir/nested"])
        );
        // A filter equal to a submodule's own path does not list it.
        assert!(list(&repo, &s(&["both"])).unwrap().is_empty());
        // Two filters that both contain a path list it once.
        assert_eq!(
            list(&repo, &s(&["dir", "dir/in-dir", "dir"])).unwrap(),
            s(&["dir/in-dir", "dir/nested"])
        );
    }

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("lib2", "lib10"), Ordering::Less);
        assert_eq!(natural_cmp("lib10", "lib2"), Ordering::Greater);
        assert_eq!(natural_cmp("Lib", "lib"), Ordering::Equal);
        assert_eq!(natural_cmp("a01", "a1"), Ordering::Equal);
        assert_eq!(natural_cmp("a", "ab"), Ordering::Less);
        let mut v = s(&["lib10", "Lib2", "lib1"]);
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, s(&["lib1", "Lib2", "lib10"]));
    }

    #[test]
    fn wanted_paths_and_preselection() {
        assert_eq!(wanted_paths(Some(r"libs\a"), "x|y"), s(&["libs/a"]));
        assert_eq!(wanted_paths(None, "|a||b|"), s(&["a", "b"]));
        assert!(wanted_paths(None, "").is_empty());
        assert!(wanted_paths(Some(""), "").is_empty());
        let list = s(&["a", "b", "c"]);
        assert_eq!(initially_checked(&list, &[]), [true, true, true]);
        assert_eq!(initially_checked(&list, &s(&["b"])), [false, true, false]);
        // A stored selection that matches nothing checks nothing.
        assert_eq!(initially_checked(&list, &s(&["zz"])), [false, false, false]);
    }

    #[test]
    fn options_round_trip_through_the_settings() {
        let t = tempfile::tempdir().unwrap();
        let mut settings = Settings::load(&t.path().join("s.ini")).unwrap();
        let wd = Path::new("/home/me/repo");
        assert_eq!(UpdateOptions::load(&settings, wd), UpdateOptions::default());
        let o = UpdateOptions {
            init: false,
            rebase: true,
            remote: true,
            ..Default::default()
        };
        o.store(&mut settings, wd);
        assert_eq!(UpdateOptions::load(&settings, wd), o);
        assert_eq!(
            option_key(Path::new("C:/r"), "nofetch"),
            r"TortoiseProc\SubmoduleUpdate\C_/r\nofetch"
        );
        assert_eq!(
            selection_key(Path::new("C:/r")),
            r"History\SubmoduleUpdatePath\C_/r"
        );
        assert_eq!(
            whole_project_key(Path::new("C:/r")),
            r"TortoiseProc\ShowWholeProject\C_/r"
        );
    }
}
