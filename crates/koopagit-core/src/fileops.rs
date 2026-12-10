//! Command lines and helpers for TortoiseGit's file operations: Add, Revert,
//! Remove, Resolve, Clean up, Ignore, Rename, Create repository and Rebase.

use std::path::{Path, PathBuf};

use crate::git_cli::chunk_args;
use crate::status::{Action, StatusEntry};
use crate::{Error, Repo, Result};

fn s(v: &str) -> String {
    v.to_owned()
}

/// `<prefix> -- <paths>`, split into command lines that fit the platform's limit.
fn with_paths(prefix: &[&str], paths: &[String]) -> Vec<Vec<String>> {
    let mut prefix: Vec<String> = prefix.iter().map(|a| s(a)).collect();
    prefix.push(s("--"));
    chunk_args(&prefix, paths)
}

/// One git command line and the paths whose row it completes when it succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedStep {
    pub args: Vec<String>,
    pub done: Vec<String>,
}

/// `<prefix> -- <paths>` in chunks, as [`with_paths`]; each item is the path
/// on the command line and the path it reports done, if any.
fn reported(prefix: &[&str], items: &[(String, Option<String>)]) -> Vec<ReportedStep> {
    let paths: Vec<String> = items.iter().map(|(p, _)| p.clone()).collect();
    let fixed = prefix.len() + 1;
    let mut rest = items.iter();
    with_paths(prefix, &paths)
        .into_iter()
        .map(|args| {
            let done = rest
                .by_ref()
                .take(args.len() - fixed)
                .filter_map(|(_, d)| d.clone())
                .collect();
            ReportedStep { args, done }
        })
        .collect()
}

/// Each path reports itself.
fn each_done(paths: &[String]) -> Vec<(String, Option<String>)> {
    paths.iter().map(|p| (p.clone(), Some(p.clone()))).collect()
}

fn just_args(steps: Vec<ReportedStep>) -> Vec<Vec<String>> {
    steps.into_iter().map(|st| st.args).collect()
}

/// Add (`AddProgressCommand`, CLI path): `git add -f -- <paths>`.
pub fn add(paths: &[String]) -> Vec<Vec<String>> {
    just_args(add_steps(paths))
}

/// [`add`], with each chunk reporting its paths as added.
pub fn add_steps(paths: &[String]) -> Vec<ReportedStep> {
    reported(&["add", "-f"], &each_done(paths))
}

/// Remove: one call per path, `git rm -r -f [--cached] -- <p>`.
pub fn remove(path: &str, keep_local: bool) -> Vec<String> {
    let mut a = vec![s("rm"), s("-r"), s("-f")];
    if keep_local {
        a.push(s("--cached"));
    }
    a.extend([s("--"), s(path)]);
    a
}

/// Resolve (mark as resolved): `git add -f -- <paths>`.
pub fn resolve(paths: &[String]) -> Vec<Vec<String>> {
    just_args(resolve_steps(paths))
}

/// [`resolve`], with each chunk reporting its paths as resolved.
pub fn resolve_steps(paths: &[String]) -> Vec<ReportedStep> {
    reported(&["add", "-f"], &each_done(paths))
}

/// Resolve a conflict using one side: `git checkout-index -f --stage=2|3`.
pub fn resolve_using(path: &str, theirs: bool) -> Vec<Vec<String>> {
    let stage = if theirs { "--stage=3" } else { "--stage=2" };
    let mut cmds = vec![vec![
        s("checkout-index"),
        s("-f"),
        s(stage),
        s("--"),
        s(path),
    ]];
    cmds.extend(add(&[s(path)]));
    cmds
}

/// Rename: `git mv -- <old> <new>`.
pub fn rename(old: &str, new: &str) -> Vec<String> {
    vec![s("mv"), s("--"), s(old), s(new)]
}

/// Create repository: `git init [--bare] -- <folder>`.
pub fn init(folder: &str, bare: bool) -> Vec<String> {
    let mut a = vec![s("init")];
    if bare {
        a.push(s("--bare"));
    }
    a.extend([s("--"), s(folder)]);
    a
}

/// One path to revert, with what the working tree holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertTarget {
    pub entry: StatusEntry,
    /// The path (the new path of a rename) is a folder now.
    pub is_dir: bool,
    /// The old path of a rename is a folder now.
    pub old_is_dir: bool,
}

/// The command lines of a revert, and the submodules to diff afterwards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevertPlan {
    /// The command lines, each with the listed paths it completes: an entry
    /// is reported once under its listed path, by the last command line that
    /// touches it. Unversioned and ignored entries have no command and no row.
    pub steps: Vec<ReportedStep>,
    /// The submodule paths ("Handle submodules"): the old path of a rename,
    /// the path otherwise.
    pub submodules: Vec<String>,
}

impl RevertPlan {
    /// The git command lines, in order.
    pub fn commands(&self) -> Vec<Vec<String>> {
        self.steps.iter().map(|st| st.args.clone()).collect()
    }
}

/// The command lines of `RevertProgressCommand` (`CGit::Revert`) to restore
/// `targets` from `rev`, in its order: unstage added files, drop renamed
/// paths, check out from `rev`, re-add deleted files; renamed submodules are
/// moved back with `git mv` last. A rename whose old name is now a folder
/// stops the whole revert with TortoiseGit's message.
pub fn revert(rev: &str, targets: &[RevertTarget]) -> std::result::Result<RevertPlan, String> {
    let mut unstage = Vec::new();
    let mut delete = Vec::new();
    let mut checkout = Vec::new();
    let mut readd = Vec::new();
    let mut moves = Vec::new();
    let mut submodules = Vec::new();
    let me = |e: &StatusEntry| Some(e.path.clone());
    for t in targets {
        let e = &t.entry;
        let renamed = e.action() == Action::Renamed;
        if let (true, Some(old)) = (renamed, &e.old_path) {
            if t.old_is_dir {
                return Err(format!(
                    "Revert failed:\nCannot revert renaming of \"{}\". A directory with the old name \"{old}\" exists.",
                    e.path
                ));
            }
            if t.is_dir {
                // A renamed submodule.
                let mut mv = vec![s("mv")];
                if e.path.to_lowercase() == old.to_lowercase() {
                    mv.push(s("-f"));
                }
                mv.extend([s("--"), e.path.clone(), old.clone()]);
                moves.push(ReportedStep {
                    args: mv,
                    done: Vec::new(),
                });
                moves.extend(reported(
                    &["checkout", "-f", "--end-of-options", rev],
                    &[(old.clone(), me(e))],
                ));
                submodules.push(old.clone());
                continue;
            }
        } else if t.is_dir {
            submodules.push(e.path.clone());
        }
        match e.action() {
            Action::Added | Action::Copied => unstage.push((e.path.clone(), me(e))),
            Action::Renamed => match &e.old_path {
                Some(old) => {
                    delete.push((e.path.clone(), None));
                    checkout.push((old.clone(), me(e)));
                }
                None => delete.push((e.path.clone(), me(e))),
            },
            Action::Unversioned | Action::Ignored => {}
            Action::Deleted | Action::Missing => {
                checkout.push((e.path.clone(), None));
                readd.push((e.path.clone(), me(e)));
            }
            _ => checkout.push((e.path.clone(), me(e))),
        }
    }
    let mut steps = Vec::new();
    steps.extend(reported(&["rm", "-f", "--cached"], &unstage));
    steps.extend(reported(&["rm", "-f", "--ignore-unmatch"], &delete));
    steps.extend(reported(
        &["checkout", "-f", "--end-of-options", rev],
        &checkout,
    ));
    steps.extend(reported(&["add", "-f"], &readd));
    steps.extend(moves);
    Ok(RevertPlan { steps, submodules })
}

/// Clean dialog "Clean Type" radios.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CleanType {
    /// `-fx`: all untracked files.
    #[default]
    All,
    /// `-f`: non-ignored untracked files.
    NonIgnored,
    /// `-fX`: ignored files only.
    Ignored,
}

impl CleanType {
    pub fn from_index(i: u32) -> Self {
        match i {
            1 => CleanType::NonIgnored,
            2 => CleanType::Ignored,
            _ => CleanType::All,
        }
    }

    pub fn index(self) -> u32 {
        match self {
            CleanType::All => 0,
            CleanType::NonIgnored => 1,
            CleanType::Ignored => 2,
        }
    }
}

/// Clean dialog options.
#[derive(Debug, Clone, Default)]
pub struct CleanOptions {
    pub kind: CleanType,
    /// `-d`: remove untracked directories.
    pub directories: bool,
    /// Extra `-f`: also directories containing a `.git`.
    pub nested_repos: bool,
    /// `-n`.
    pub dry_run: bool,
    /// Pathspec (repository-relative directory); `None` for the root.
    pub path: Option<String>,
}

/// `git clean [-n] [-d] (-fx|-f|-fX) [-f] [-- <dir>]`.
pub fn clean(o: &CleanOptions) -> Vec<String> {
    let mut a = vec![s("clean")];
    if o.dry_run {
        a.push(s("-n"));
    }
    if o.directories {
        a.push(s("-d"));
    }
    a.push(s(match o.kind {
        CleanType::All => "-fx",
        CleanType::NonIgnored => "-f",
        CleanType::Ignored => "-fX",
    }));
    if o.directories && o.nested_repos {
        a.push(s("-f"));
    }
    if let Some(p) = o.path.as_deref().filter(|p| !p.is_empty()) {
        a.extend([s("--"), s(p)]);
    }
    a
}

/// The folders Clean up runs in, one per selected path
/// (`CleanupCommand.cpp`, loop over `pathList`): a folder stays, a file
/// becomes its parent folder. Later duplicates are dropped and the order is kept.
pub fn clean_dirs(paths: &[PathBuf], is_dir: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for p in paths {
        let dir = if is_dir(p) {
            p.clone()
        } else {
            p.parent().map(Path::to_owned).unwrap_or_default()
        };
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Ignore dialog "Ignore Type".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IgnoreType {
    /// Only in the containing folder (anchored pattern).
    #[default]
    InFolder,
    Recursive,
}

/// Ignore dialog "Ignore File".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IgnoreFile {
    /// `.gitignore` in the repository root (the effective upstream default).
    #[default]
    Root,
    /// `.gitignore` in the containing directory of each item.
    Containing,
    /// `.git/info/exclude`.
    InfoExclude,
}

/// One pattern to append to one ignore file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreEntry {
    /// The ignore file, relative to the work tree root (`.git/info/exclude`
    /// is relative to the git dir and returned as such).
    pub file: String,
    pub pattern: String,
}

/// Builds the pattern for `rel` (repository-relative, `/`-separated) like
/// `CAppUtils::IgnoreFile`. Returns `None` for `only_mask` on a name without
/// an extension.
pub fn ignore_entry(
    rel: &str,
    is_dir: bool,
    kind: IgnoreType,
    file: IgnoreFile,
    only_mask: bool,
) -> Option<IgnoreEntry> {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (d, n),
        None => ("", rel),
    };
    let body = if only_mask {
        if is_dir {
            return None;
        }
        match name.rfind('.') {
            Some(i) if i > 0 => format!("*{}", &name[i..]),
            _ => return None,
        }
    } else {
        name.to_owned()
    };
    let body = body.replace('[', "\\[").replace(']', "\\]");
    let prefix = match (kind, file) {
        (IgnoreType::Recursive, _) => String::new(),
        (IgnoreType::InFolder, IgnoreFile::Containing) => "/".to_owned(),
        (IgnoreType::InFolder, _) if dir.is_empty() => "/".to_owned(),
        (IgnoreType::InFolder, _) => format!("/{dir}/"),
    };
    let target = match file {
        IgnoreFile::Root => ".gitignore".to_owned(),
        IgnoreFile::Containing if dir.is_empty() => ".gitignore".to_owned(),
        IgnoreFile::Containing => format!("{dir}/.gitignore"),
        IgnoreFile::InfoExclude => "info/exclude".to_owned(),
    };
    Some(IgnoreEntry {
        file: target,
        pattern: format!("{prefix}{body}"),
    })
}

/// Appends `pattern` to the ignore file unless already present, keeping the
/// file's line endings and adding a newline first if the file lacks one.
pub fn append_ignore(file: &Path, pattern: &str) -> std::io::Result<bool> {
    let existing = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if existing.lines().any(|l| l.trim_end() == pattern) {
        return Ok(false);
    }
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = existing.clone();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(pattern);
    out.push_str(eol);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, out)?;
    Ok(true)
}

impl Repo {
    /// Appends an [`IgnoreEntry`] to its file (resolving `info/exclude` in the git dir).
    pub fn apply_ignore(&self, entry: &IgnoreEntry) -> std::io::Result<bool> {
        let path = if entry.file == "info/exclude" {
            self.common_dir().join("info").join("exclude")
        } else {
            self.workdir().join(&entry.file)
        };
        append_ignore(&path, &entry.pattern)
    }

    /// Commits of `upstream..branch` oldest first, as `(id, subject)`
    /// (the Rebase dialog's commit list; merges excluded).
    pub fn rebase_commits(&self, upstream: &str, branch: &str) -> Result<Vec<(String, String)>> {
        let out = self.git().run([
            "rev-list",
            "--reverse",
            "--topo-order",
            "--no-merges",
            "--format=%H%x00%s",
            "--end-of-options",
            &format!("{upstream}..{branch}"),
            "--",
        ])?;
        Ok(out
            .lines()
            .filter(|l| !l.starts_with("commit "))
            .filter_map(|l| l.split_once('\0'))
            .map(|(id, subj)| (id.to_owned(), subj.to_owned()))
            .collect())
    }

    /// Whether `ancestor` is an ancestor of `descendant`. Exit code 1 is `Ok(false)`; a bad
    /// ref or a failure to start git is an error.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool> {
        let args = [
            "merge-base",
            "--is-ancestor",
            "--end-of-options",
            ancestor,
            descendant,
        ];
        let out = self.git().output(args)?;
        match out.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            code => Err(Error::GitFailed {
                args: args.join(" "),
                code,
                stderr: out.stderr,
            }),
        }
    }

    /// Resolves a revision to a full commit id.
    pub fn rev_parse(&self, rev: &str) -> Result<String> {
        Ok(self
            .git()
            .run([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ])?
            .trim()
            .to_owned())
    }
}

/// One row of the Rebase dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Squash,
    Edit,
    Skip,
}

/// Plans the cherry-pick sequence of TortoiseGit's rebase (`DoRebase`): picks
/// become `cherry-pick --ff <id>`, squash/edit use `--no-commit`; a squash is
/// folded into the previous commit with `commit --amend`.
pub fn rebase_steps(rows: &[(String, RebaseAction)]) -> Vec<Vec<String>> {
    let mut cmds = Vec::new();
    for (id, action) in rows {
        match action {
            RebaseAction::Skip => {}
            RebaseAction::Pick | RebaseAction::Edit => {
                cmds.push(vec![
                    s("cherry-pick"),
                    s("--ff"),
                    s("--allow-empty"),
                    id.clone(),
                ]);
            }
            RebaseAction::Squash => {
                cmds.push(vec![s("cherry-pick"), s("--no-commit"), id.clone()]);
                cmds.push(vec![
                    s("commit"),
                    s("--amend"),
                    s("--no-edit"),
                    s("--allow-empty"),
                ]);
            }
        }
    }
    cmds
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    fn entry(path: &str, staged: Option<Action>, unstaged: Option<Action>) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            old_path: None,
            staged,
            unstaged,
        }
    }

    #[test]
    fn clean_dirs_keeps_folders_maps_files_and_drops_repeats() {
        let is_dir = |p: &Path| p.extension().is_none();
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(clean_dirs(&[p("/w/src")], is_dir), [p("/w/src")]);
        assert_eq!(
            clean_dirs(&[p("/w/src/a.rs"), p("/w/src/b.rs")], is_dir),
            [p("/w/src")]
        );
        assert_eq!(
            clean_dirs(
                &[p("/w/src/a.rs"), p("/w/doc/c.md"), p("/w/src"), p("/w/doc")],
                is_dir
            ),
            [p("/w/src"), p("/w/doc")]
        );
        assert!(clean_dirs(&[], is_dir).is_empty());
    }

    #[test]
    fn simple_builders() {
        assert_eq!(remove("a b", true).join(" "), "rm -r -f --cached -- a b");
        assert_eq!(add(&[s("x")]), [["add", "-f", "--", "x"]]);
        assert_eq!(rename("a", "b").join(" "), "mv -- a b");
        assert_eq!(init("/x.git", true).join(" "), "init --bare -- /x.git");
        let c = CleanOptions {
            kind: CleanType::All,
            directories: true,
            nested_repos: true,
            dry_run: true,
            path: Some(s("sub")),
        };
        assert_eq!(clean(&c).join(" "), "clean -n -d -fx -f -- sub");
        let c = CleanOptions {
            kind: CleanType::Ignored,
            ..Default::default()
        };
        assert_eq!(clean(&c).join(" "), "clean -fX");
    }

    fn target(e: StatusEntry) -> RevertTarget {
        RevertTarget {
            entry: e,
            is_dir: false,
            old_is_dir: false,
        }
    }

    fn renamed(new: &str, old: &str) -> StatusEntry {
        StatusEntry {
            path: new.into(),
            old_path: Some(old.into()),
            staged: Some(Action::Renamed),
            unstaged: None,
        }
    }

    fn lines(plan: &RevertPlan) -> Vec<String> {
        plan.commands().iter().map(|c| c.join(" ")).collect()
    }

    #[test]
    fn revert_order() {
        let targets = [
            target(entry("new.txt", Some(Action::Added), None)),
            target(entry("mod.txt", None, Some(Action::Modified))),
            target(entry("gone.txt", Some(Action::Deleted), None)),
        ];
        let plan = revert("HEAD", &targets).unwrap();
        assert_eq!(
            lines(&plan),
            [
                "rm -f --cached -- new.txt",
                "checkout -f --end-of-options HEAD -- mod.txt gone.txt",
                "add -f -- gone.txt",
            ]
        );
        assert!(plan.submodules.is_empty());
        // Amending reverts to the amended commit's parent.
        let plan = revert("HEAD~1", &targets[1..2]).unwrap();
        assert_eq!(
            lines(&plan),
            ["checkout -f --end-of-options HEAD~1 -- mod.txt"]
        );
    }

    #[test]
    fn revert_moves_a_renamed_submodule_back_last() {
        let targets = [
            RevertTarget {
                entry: renamed("lib/sub2", "lib/sub"),
                is_dir: true,
                old_is_dir: false,
            },
            target(renamed("b.txt", "a.txt")),
            target(entry("mod.txt", None, Some(Action::Modified))),
        ];
        let plan = revert("HEAD", &targets).unwrap();
        assert_eq!(
            lines(&plan),
            [
                "rm -f --ignore-unmatch -- b.txt",
                "checkout -f --end-of-options HEAD -- a.txt mod.txt",
                "mv -- lib/sub2 lib/sub",
                "checkout -f --end-of-options HEAD -- lib/sub",
            ]
        );
        assert_eq!(plan.submodules, ["lib/sub"]);
    }

    #[test]
    fn revert_of_a_case_only_rename_forces_the_move() {
        let targets = [RevertTarget {
            entry: renamed("Sub", "sub"),
            is_dir: true,
            old_is_dir: false,
        }];
        let plan = revert("HEAD", &targets).unwrap();
        assert_eq!(
            lines(&plan),
            [
                "mv -f -- Sub sub",
                "checkout -f --end-of-options HEAD -- sub"
            ]
        );
    }

    #[test]
    fn revert_refuses_a_rename_whose_old_name_is_a_folder() {
        let targets = [
            target(entry("mod.txt", None, Some(Action::Modified))),
            RevertTarget {
                entry: renamed("new", "old"),
                is_dir: false,
                old_is_dir: true,
            },
        ];
        assert_eq!(
            revert("HEAD", &targets).unwrap_err(),
            "Revert failed:\nCannot revert renaming of \"new\". A directory with the old name \"old\" exists."
        );
    }

    #[test]
    fn revert_lists_submodules_to_diff_afterwards() {
        let targets = [
            RevertTarget {
                entry: entry("vendor", None, Some(Action::Modified)),
                is_dir: true,
                old_is_dir: false,
            },
            target(entry("a.txt", None, Some(Action::Modified))),
            RevertTarget {
                entry: renamed("lib2", "lib"),
                is_dir: true,
                old_is_dir: false,
            },
        ];
        let plan = revert("HEAD", &targets).unwrap();
        assert_eq!(plan.submodules, ["vendor", "lib"]);
        assert_eq!(
            lines(&plan),
            [
                "checkout -f --end-of-options HEAD -- vendor a.txt",
                "mv -- lib2 lib",
                "checkout -f --end-of-options HEAD -- lib",
            ]
        );
    }

    #[test]
    fn live_revert_of_a_renamed_submodule() {
        let root = tempfile::tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| crate::git_cli::Git::new(dir).run(args).unwrap();
        let init = |dir: &Path| {
            std::fs::create_dir_all(dir).unwrap();
            git(dir, &["init", "-q", "-b", "main"]);
            git(dir, &["config", "user.name", "Test"]);
            git(dir, &["config", "user.email", "test@example.com"]);
            git(dir, &["config", "commit.gpgsign", "false"]);
        };
        let upstream = root.path().join("upstream");
        init(&upstream);
        std::fs::write(upstream.join("f.txt"), "1\n").unwrap();
        git(&upstream, &["add", "-A"]);
        git(&upstream, &["commit", "-q", "-m", "first"]);
        let sup = root.path().join("super");
        init(&sup);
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
        git(&sup, &["commit", "-q", "-m", "add sub"]);
        git(&sup, &["mv", "sub", "moved"]);

        let repo = Repo::discover(&sup).unwrap();
        let status = repo
            .status(crate::status::StatusOptions::default(), &[])
            .unwrap();
        let targets: Vec<RevertTarget> = status
            .into_iter()
            .map(|e| RevertTarget {
                is_dir: sup.join(&e.path).is_dir(),
                old_is_dir: e.old_path.as_ref().is_some_and(|o| sup.join(o).is_dir()),
                entry: e,
            })
            .collect();
        let plan = revert("HEAD", &targets).unwrap();
        assert_eq!(plan.submodules, ["sub"], "{:?}", lines(&plan));
        repo.git().run_all(plan.commands()).unwrap();
        assert!(sup.join("sub/f.txt").is_file());
        assert!(!sup.join("moved").exists());
        assert_eq!(git(&sup, &["status", "--porcelain"]), "");
    }

    fn args(steps: &[ReportedStep]) -> Vec<Vec<String>> {
        steps.iter().map(|st| st.args.clone()).collect()
    }

    fn done(steps: &[ReportedStep]) -> Vec<Vec<String>> {
        steps.iter().map(|st| st.done.clone()).collect()
    }

    #[test]
    fn add_and_resolve_steps_report_each_path_once_in_chunk_order() {
        // Long enough names to need several command lines.
        let paths: Vec<String> = (0..400)
            .map(|i| format!("{i:03}{}", "x".repeat(500)))
            .collect();
        for (steps, cmds) in [
            (add_steps(&paths), add(&paths)),
            (resolve_steps(&paths), resolve(&paths)),
        ] {
            assert!(steps.len() > 1);
            assert_eq!(args(&steps), cmds);
            assert_eq!(done(&steps).concat(), paths);
        }
    }

    #[test]
    fn revert_steps_report_each_entry_after_its_last_command() {
        let targets = [
            target(entry("new.txt", Some(Action::Added), None)),
            target(renamed("new-name.txt", "old-name.txt")),
            target(entry("gone.txt", Some(Action::Deleted), None)),
            target(entry("mod.txt", None, Some(Action::Modified))),
            RevertTarget {
                entry: renamed("lib2", "lib"),
                is_dir: true,
                old_is_dir: false,
            },
        ];
        let plan = revert("HEAD", &targets).unwrap();
        let by_cmd: Vec<(String, Vec<String>)> = plan
            .steps
            .iter()
            .map(|st| (st.args[..2].join(" "), st.done.clone()))
            .collect();
        assert_eq!(
            by_cmd,
            [
                (s("rm -f"), vec![s("new.txt")]),
                (s("rm -f"), vec![]),
                (s("checkout -f"), vec![s("new-name.txt"), s("mod.txt")]),
                (s("add -f"), vec![s("gone.txt")]),
                (s("mv --"), vec![]),
                (s("checkout -f"), vec![s("lib2")]),
            ]
        );
        // A renamed entry without an old path is done by its `rm`.
        let lone = [target(entry("moved.txt", Some(Action::Renamed), None))];
        let plan = revert("HEAD", &lone).unwrap();
        assert_eq!(done(&plan.steps), [vec![s("moved.txt")]]);
    }

    #[test]
    fn ignore_patterns() {
        let e = |rel, kind, file, mask| ignore_entry(rel, false, kind, file, mask);
        assert_eq!(
            e("src/a.log", IgnoreType::InFolder, IgnoreFile::Root, false),
            Some(IgnoreEntry {
                file: s(".gitignore"),
                pattern: s("/src/a.log")
            })
        );
        assert_eq!(
            e(
                "src/a.log",
                IgnoreType::InFolder,
                IgnoreFile::Containing,
                true
            ),
            Some(IgnoreEntry {
                file: s("src/.gitignore"),
                pattern: s("/*.log")
            })
        );
        assert_eq!(
            e(
                "x[1].txt",
                IgnoreType::Recursive,
                IgnoreFile::InfoExclude,
                false
            )
            .unwrap()
            .pattern,
            "x\\[1\\].txt"
        );
        assert_eq!(
            e("Makefile", IgnoreType::Recursive, IgnoreFile::Root, true),
            None
        );
    }

    #[test]
    fn append_keeps_eol_and_dedups() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(".gitignore");
        std::fs::write(&f, "a\r\nb").unwrap();
        assert!(append_ignore(&f, "c").unwrap());
        assert!(!append_ignore(&f, "a").unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "a\r\nb\r\nc\r\n");
    }

    #[test]
    fn rebase_engine_replays_commits() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "topic"]).unwrap();
        for (f, m) in [("t1", "one"), ("t2", "two"), ("t3", "three")] {
            std::fs::write(dir.path().join(f), m).unwrap();
            git.run(["add", f]).unwrap();
            git.run(["commit", "-qm", m]).unwrap();
        }
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("m"), "m").unwrap();
        git.run(["add", "m"]).unwrap();
        git.run(["commit", "-qm", "main work"]).unwrap();

        let commits = repo.rebase_commits("main", "topic").unwrap();
        assert_eq!(
            commits.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        assert!(!repo.is_ancestor("topic", "main").unwrap());
        assert!(repo.is_ancestor("main", "nope").is_err());
        git.run(["checkout", "-q", "--orphan", "unrelated"])
            .unwrap();
        git.run(["commit", "-qm", "unrelated"]).unwrap();
        assert!(!repo.is_ancestor("main", "unrelated").unwrap());
        git.run(["checkout", "-qf", "topic"]).unwrap();
        let rows = vec![
            (commits[0].0.clone(), RebaseAction::Pick),
            (commits[1].0.clone(), RebaseAction::Squash),
            (commits[2].0.clone(), RebaseAction::Skip),
        ];
        git.run(["checkout", "-qf", "main"]).unwrap();
        git.run(["checkout", "-q", "--detach"]).unwrap();
        for c in rebase_steps(&rows) {
            git.run(c).unwrap();
        }
        let log = git.run(["log", "--format=%s", "-3"]).unwrap();
        assert_eq!(
            log.lines().collect::<Vec<_>>(),
            ["one", "main work", "initial"]
        );
        assert!(dir.path().join("t2").exists());
        assert!(!dir.path().join("t3").exists());
    }
}
