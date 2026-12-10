//! Git command lines behind the file-list context menu
//! (`CGitStatusListCtrl` actions, spec-menus §1.6).

use std::path::{Path, PathBuf};

use crate::compare::TreeBlob;
use crate::git_cli::{Git, chunk_args};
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

/// Index flags toggled by "Skip worktree" / "Assume Unchanged" / "Unflag ...".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexFlag {
    SkipWorktree,
    AssumeUnchanged,
}

/// `git update-index --[no-]skip-worktree|--[no-]assume-unchanged -- <paths>`.
pub fn set_index_flag(flag: IndexFlag, on: bool, paths: &[String]) -> Vec<Vec<String>> {
    let opt = match (flag, on) {
        (IndexFlag::SkipWorktree, true) => "--skip-worktree",
        (IndexFlag::SkipWorktree, false) => "--no-skip-worktree",
        (IndexFlag::AssumeUnchanged, true) => "--assume-unchanged",
        (IndexFlag::AssumeUnchanged, false) => "--no-assume-unchanged",
    };
    with_paths(&["update-index", opt], paths)
}

/// "Unflag as skip-worktree and assume-unchanged": both flags cleared.
pub fn clear_index_flags(paths: &[String]) -> Vec<Vec<String>> {
    let mut cmds = set_index_flag(IndexFlag::SkipWorktree, false, paths);
    cmds.extend(set_index_flag(IndexFlag::AssumeUnchanged, false, paths));
    cmds
}

/// "Add as Executable (+x)": `git add -f --chmod=+x -- <paths>`.
pub fn add_executable(paths: &[String]) -> Vec<Vec<String>> {
    with_paths(&["add", "-f", "--chmod=+x"], paths)
}

/// "Add as Symlink": stores each file's content as a symlink target (mode
/// 120000). Hashes the files now and returns the index updates to run.
pub fn add_as_symlink(git: &Git, paths: &[String]) -> Result<Vec<Vec<String>>> {
    let mut cmds = Vec::new();
    for p in paths {
        let blob = git.run(["hash-object", "-w", "--", p])?.trim().to_owned();
        cmds.push(vec![
            s("update-index"),
            s("--add"),
            s("--cacheinfo"),
            format!("120000,{blob},{p}"),
        ]);
    }
    Ok(cmds)
}

/// "Revert to this revision": `git checkout <rev> -- <paths>`.
pub fn checkout_from(rev: &str, paths: &[String]) -> Vec<Vec<String>> {
    chunk_args(
        &[s("checkout"), s("--end-of-options"), s(rev), s("--")],
        paths,
    )
}

/// Drops paths from the index if present (an added file reverted to its parent).
pub fn unstage_if_present(paths: &[String]) -> Vec<Vec<String>> {
    with_paths(&["rm", "--cached", "--ignore-unmatch", "-q"], paths)
}

/// "LFS Lock" / "LFS Unlock": one command per path. `force` adds `--force` to
/// an unlock (`git lfs lock` has no such option, so a lock ignores it).
pub fn lfs_lock(lock: bool, force: bool, paths: &[String]) -> Vec<Vec<String>> {
    paths
        .iter()
        .map(|p| {
            let mut cmd = vec![s("lfs"), s(if lock { "lock" } else { "unlock" })];
            if force && !lock {
                cmd.push(s("--force"));
            }
            cmd.push(s("--"));
            cmd.push(p.clone());
            cmd
        })
        .collect()
}

/// Resolve a conflict with one side: `git checkout --theirs|--ours -- <p>`,
/// then `git add -- <p>` (ResolveProgressCommand).
pub fn resolve_side(theirs: bool, paths: &[String]) -> Vec<Vec<String>> {
    let mut cmds = with_paths(
        &["checkout", if theirs { "--theirs" } else { "--ours" }],
        paths,
    );
    cmds.extend(with_paths(&["add"], paths));
    cmds
}

/// Saves `path` at `rev` to `dest` ("Save revision to"): streams `git show
/// <rev>:<path>` into `<dest>.koopagit-tmp`, then renames it over `dest`. On
/// failure the temporary file is removed and `dest` is left as it was.
pub fn save_blob(git: &Git, rev: &str, path: &str, dest: &Path) -> Result<()> {
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".koopagit-tmp");
    let tmp = PathBuf::from(tmp);
    let spec = format!("{rev}:{path}");
    let mut cmd = git.command(["show", "--end-of-options", &spec])?;
    let file = std::fs::File::create(&tmp)?;
    let res = cmd
        .stdout(file)
        .stderr(std::process::Stdio::piped())
        .output();
    let res = match res {
        Ok(out) if out.status.success() => std::fs::rename(&tmp, dest).map_err(Into::into),
        Ok(out) => Err(crate::Error::GitFailed {
            args: format!("show {spec}"),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }),
        Err(e) => Err(e.into()),
    };
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// The most characters of paths one batched command line carries. Windows
/// refuses a command line over 32,767 characters; the rest of the line stays
/// well under the remainder.
pub const PATH_BUDGET: usize = 24_000;

/// Splits `paths` into runs whose lengths (in UTF-16 units, plus one
/// separator each) add up to at most `budget`. A path over the budget gets a
/// run of its own.
pub fn path_chunks(paths: &[String], budget: usize) -> Vec<&[String]> {
    let mut chunks = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, p) in paths.iter().enumerate() {
        let len = p.encode_utf16().count() + 1;
        if i > start && used + len > budget {
            chunks.push(&paths[start..i]);
            (start, used) = (i, 0);
        }
        used += len;
    }
    if start < paths.len() {
        chunks.push(&paths[start..]);
    }
    chunks
}

/// What a batched revert or export did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchReport {
    /// Paths done.
    pub done: usize,
    /// Each failed path with the first line of its error.
    pub failed: Vec<(String, String)>,
}

/// At most this many failed paths are listed in a message.
const MAX_FAILURE_LINES: usize = 20;

impl BatchReport {
    /// Paths tried: done and failed.
    pub fn total(&self) -> usize {
        self.done + self.failed.len()
    }

    /// `<path>: <error>` for the first 20 failures, then `…and {k} more.`
    pub fn failure_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .failed
            .iter()
            .take(MAX_FAILURE_LINES)
            .map(|(path, error)| format!("{path}: {error}"))
            .collect();
        if self.failed.len() > MAX_FAILURE_LINES {
            lines.push(format!(
                "…and {} more.",
                self.failed.len() - MAX_FAILURE_LINES
            ));
        }
        lines
    }

    fn fail(&mut self, path: &str, error: &Error) {
        self.fail_with(path, error_line(error));
    }

    fn fail_with(&mut self, path: &str, error: String) {
        self.failed.push((path.to_owned(), error));
    }
}

/// The line that says why: git's first error line, or the error's own text.
fn error_line(e: &Error) -> String {
    let text = match e {
        Error::GitFailed { stderr, .. } if !stderr.trim().is_empty() => stderr.as_str(),
        _ => &e.to_string(),
    };
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Runs `command` on each chunk of `paths`; a failed chunk of more than one
/// path runs again one path at a time.
fn run_chunked(
    git: &Git,
    paths: &[String],
    command: impl Fn(&[String]) -> Vec<Vec<String>>,
    report: &mut BatchReport,
) {
    for chunk in path_chunks(paths, PATH_BUDGET) {
        match git.run_all(command(chunk)) {
            Ok(_) => report.done += chunk.len(),
            Err(e) if chunk.len() == 1 => report.fail(&chunk[0], &e),
            Err(_) => {
                for path in chunk {
                    match git.run_all(command(std::slice::from_ref(path))) {
                        Ok(_) => report.done += 1,
                        Err(e) => report.fail(path, &e),
                    }
                }
            }
        }
    }
}

/// "Revert to revision": `git checkout <rev> -- <checkout…>` and
/// `git rm --cached --ignore-unmatch -q -- <unstage…>` (paths not in `rev`),
/// one command per chunk of paths.
pub fn revert_batch(git: &Git, rev: &str, checkout: &[String], unstage: &[String]) -> BatchReport {
    let mut report = BatchReport::default();
    run_chunked(git, checkout, |p| checkout_from(rev, p), &mut report);
    run_chunked(git, unstage, unstage_if_present, &mut report);
    report
}

/// Sorts `paths` for [`revert_batch`]: those in `rev`'s tree are checked
/// out, the rest are dropped from the index. When the tree can't be read,
/// every path is checked out, so git names the problem.
pub fn split_by_presence(repo: &Repo, rev: &str, paths: Vec<String>) -> (Vec<String>, Vec<String>) {
    let Ok(tree) = repo.rev_tree(rev) else {
        return (paths, Vec::new());
    };
    paths
        .into_iter()
        .partition(|p| !matches!(tree.blob(p), Ok(TreeBlob::Missing)))
}

/// "Export selection to...": writes each path as of `rev` (the working tree
/// when empty) below `dir`, under its repository path. Submodules and
/// folders are skipped and not counted.
pub fn export_files(repo: &Repo, rev: &str, paths: &[String], dir: &Path) -> BatchReport {
    let mut report = BatchReport::default();
    let write = |path: &str, bytes: &[u8]| -> std::io::Result<()> {
        let target = dir.join(path);
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(target, bytes)?;
        Ok(())
    };
    if rev.is_empty() {
        for path in paths {
            let source = repo.workdir().join(path);
            if source.is_dir() {
                continue;
            }
            match std::fs::read(&source).and_then(|bytes| write(path, &bytes)) {
                Ok(()) => report.done += 1,
                Err(e) => report.fail_with(path, e.to_string()),
            }
        }
        return report;
    }
    let tree = match repo.rev_tree(rev) {
        Ok(t) => t,
        Err(e) => {
            for path in paths {
                report.fail(path, &e);
            }
            return report;
        }
    };
    for path in paths {
        match tree.blob(path) {
            Ok(TreeBlob::Bytes(bytes)) => match write(path, &bytes) {
                Ok(()) => report.done += 1,
                Err(e) => report.fail_with(path, e.to_string()),
            },
            Ok(TreeBlob::Submodule) => {}
            Ok(TreeBlob::Missing) => {
                report.fail_with(path, format!("the file does not exist in {rev}"))
            }
            Err(e) => report.fail(path, &e),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    #[test]
    fn index_flags_round_trip() {
        let (_dir, repo) = fixture();
        let git = repo.git();
        let p = vec![s("a.txt")];
        git.run_all(set_index_flag(IndexFlag::SkipWorktree, true, &p))
            .unwrap();
        git.run_all(set_index_flag(IndexFlag::AssumeUnchanged, true, &p))
            .unwrap();
        let file = repo.workdir().join("a.txt");
        let fresh = crate::Repo::discover(repo.workdir()).unwrap();
        assert_eq!(fresh.index_flags(&file), (true, true));
        for c in clear_index_flags(&p) {
            git.run(c).unwrap();
        }
        let fresh = crate::Repo::discover(repo.workdir()).unwrap();
        assert_eq!(fresh.index_flags(&file), (false, false));
    }

    #[test]
    fn add_exe_symlink_checkout_and_resolve() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("run.sh"), "echo\n").unwrap();
        std::fs::write(dir.path().join("link"), "a.txt").unwrap();
        git.run_all(add_executable(&[s("run.sh")])).unwrap();
        for c in add_as_symlink(&git, &[s("link")]).unwrap() {
            git.run(c).unwrap();
        }
        let ls = git.run(["ls-files", "-s"]).unwrap();
        assert!(
            ls.lines()
                .any(|l| l.starts_with("100755") && l.ends_with("run.sh")),
            "{ls}"
        );
        assert!(
            ls.lines()
                .any(|l| l.starts_with("120000") && l.ends_with("link")),
            "{ls}"
        );

        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        git.run_all(checkout_from("HEAD", &[s("a.txt")])).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "a\n"
        );
        let out = dir.path().join("saved.txt");
        save_blob(&git, "HEAD", "a.txt", &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"a\n");
        git.run_all(unstage_if_present(&[s("nope.txt")])).unwrap();

        // A conflict resolved with "theirs".
        git.run(["checkout", "-qb", "o"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "theirs\n").unwrap();
        git.run(["commit", "-qam", "o"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "ours\n").unwrap();
        git.run(["commit", "-qam", "m"]).unwrap();
        assert!(!git.output(["merge", "o"]).unwrap().success());
        for c in resolve_side(true, &[s("a.txt")]) {
            git.run(c).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "theirs\n"
        );
        assert_eq!(
            lfs_lock(true, false, &[s("x")])[0].join(" "),
            "lfs lock -- x"
        );
        assert_eq!(
            lfs_lock(true, true, &[s("x")])[0].join(" "),
            "lfs lock -- x"
        );
        assert_eq!(
            lfs_lock(false, true, &[s("x")])[0].join(" "),
            "lfs unlock --force -- x"
        );
        assert_eq!(lfs_lock(false, false, &[s("x"), s("y")]).len(), 2);
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|p| s(p)).collect()
    }

    #[test]
    fn path_chunks_split_by_length() {
        assert!(path_chunks(&[], 10).is_empty());
        // Each path counts its length plus one separator.
        let fit = strings(&["abcd", "efgh"]);
        assert_eq!(path_chunks(&fit, 10), [&fit[..]]);
        assert_eq!(path_chunks(&fit, 9), [&fit[..1], &fit[1..]]);
        let long = strings(&["a", "much-too-long-path", "b"]);
        assert_eq!(
            path_chunks(&long, 5),
            [&long[..1], &long[1..2], &long[2..]],
            "a path over the budget gets a chunk of its own"
        );
        // UTF-16 length, as Windows counts its command line.
        let wide = strings(&["åäö", "x"]);
        assert_eq!(path_chunks(&wide, 6), [&wide[..]]);
    }

    #[test]
    fn failure_lines_are_limited() {
        let report = BatchReport {
            done: 1,
            failed: (0..23).map(|i| (format!("f{i}"), s("bad"))).collect(),
        };
        assert_eq!(report.total(), 24);
        let lines = report.failure_lines();
        assert_eq!(lines.len(), 21);
        assert_eq!(lines[0], "f0: bad");
        assert_eq!(lines[19], "f19: bad");
        assert_eq!(lines[20], "…and 3 more.");
        let few = BatchReport {
            done: 0,
            failed: vec![(s("a"), s("x"))],
        };
        assert_eq!(few.failure_lines(), ["a: x"]);
    }

    fn three_files() -> (tempfile::TempDir, crate::Repo, String) {
        let (dir, repo) = fixture();
        let git = repo.git();
        for f in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.path().join(f), format!("{f} one\n")).unwrap();
        }
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        let rev = git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned();
        for f in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.path().join(f), format!("{f} two\n")).unwrap();
        }
        git.run(["commit", "-qam", "two"]).unwrap();
        (dir, repo, rev)
    }

    #[test]
    fn revert_batch_reverts_all_paths() {
        let (dir, repo, rev) = three_files();
        let paths = strings(&["a.txt", "b.txt", "c.txt"]);
        let report = revert_batch(&repo.git(), &rev, &paths, &[]);
        assert_eq!(report.done, 3);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        for f in ["a.txt", "b.txt", "c.txt"] {
            let text = std::fs::read_to_string(dir.path().join(f)).unwrap();
            assert_eq!(text, format!("{f} one\n"));
        }
    }

    #[test]
    fn revert_batch_names_the_bad_path_and_reverts_the_rest() {
        let (dir, repo, rev) = three_files();
        let git = repo.git();
        std::fs::write(dir.path().join("new.txt"), "new\n").unwrap();
        git.run(["add", "new.txt"]).unwrap();
        let paths = strings(&["a.txt", "nope.txt", "c.txt"]);
        let report = revert_batch(&git, &rev, &paths, &strings(&["new.txt"]));
        assert_eq!(report.done, 3);
        assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
        assert_eq!(report.failed[0].0, "nope.txt");
        assert!(
            report.failed[0].1.contains("nope.txt"),
            "{:?}",
            report.failed
        );
        assert!(!report.failed[0].1.contains('\n'));
        for f in ["a.txt", "c.txt"] {
            let text = std::fs::read_to_string(dir.path().join(f)).unwrap();
            assert_eq!(text, format!("{f} one\n"));
        }
        // Unstaged, but the working-tree file stays.
        let ls = git.run(["ls-files", "new.txt"]).unwrap();
        assert!(ls.trim().is_empty(), "{ls}");
        assert!(dir.path().join("new.txt").exists());
    }

    #[test]
    fn export_files_from_a_bare_repository() {
        let (dir, _repo, _rev) = three_files();
        let bare = tempfile::tempdir().unwrap();
        Git::new(bare.path())
            .run(["clone", "-q", "--bare", &dir.path().to_string_lossy(), "."])
            .unwrap();
        let repo = Repo::discover_including_bare(bare.path()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let report = export_files(&repo, "HEAD", &strings(&["a.txt"]), out.path());
        assert_eq!((report.done, report.failed.len()), (1, 0), "{report:?}");
        assert_eq!(
            std::fs::read_to_string(out.path().join("a.txt")).unwrap(),
            "a.txt two\n"
        );
    }

    #[test]
    fn split_by_presence_reads_the_tree() {
        let (_dir, repo, rev) = three_files();
        let (checkout, unstage) =
            split_by_presence(&repo, &rev, strings(&["a.txt", "new.txt", "c.txt"]));
        assert_eq!(checkout, ["a.txt", "c.txt"]);
        assert_eq!(unstage, ["new.txt"]);
        let (checkout, unstage) = split_by_presence(&repo, "no-such-rev", strings(&["x"]));
        assert_eq!((checkout.len(), unstage.len()), (1, 0));
    }

    #[test]
    fn export_files_at_a_revision_and_from_the_working_tree() {
        let (dir, repo, rev) = three_files();
        let git = repo.git();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/d.txt"), "d\n").unwrap();
        git.run(["add", "-A"]).unwrap();
        let head = git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned();
        git.run([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},mod"),
        ])
        .unwrap();
        git.run(["commit", "-qm", "three"]).unwrap();
        let out = tempfile::tempdir().unwrap();
        let paths = strings(&["a.txt", "sub/d.txt", "mod", "gone.txt"]);
        let report = export_files(&repo, "HEAD", &paths, out.path());
        assert_eq!(report.done, 2);
        assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
        assert_eq!(report.failed[0].0, "gone.txt");
        assert_eq!(report.failed[0].1, "the file does not exist in HEAD");
        assert_eq!(
            std::fs::read_to_string(out.path().join("a.txt")).unwrap(),
            "a.txt two\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.path().join("sub/d.txt")).unwrap(),
            "d\n"
        );
        assert!(!out.path().join("mod").exists(), "submodules are skipped");

        let old = tempfile::tempdir().unwrap();
        let report = export_files(&repo, &rev, &strings(&["b.txt"]), old.path());
        assert_eq!((report.done, report.failed.len()), (1, 0));
        assert_eq!(
            std::fs::read_to_string(old.path().join("b.txt")).unwrap(),
            "b.txt one\n"
        );

        std::fs::write(dir.path().join("c.txt"), "edited\n").unwrap();
        let wt = tempfile::tempdir().unwrap();
        let report = export_files(&repo, "", &strings(&["c.txt", "sub"]), wt.path());
        assert_eq!((report.done, report.failed.len()), (1, 0));
        assert_eq!(
            std::fs::read_to_string(wt.path().join("c.txt")).unwrap(),
            "edited\n"
        );
        assert!(!wt.path().join("sub").exists(), "folders are skipped");
    }

    #[test]
    fn failed_save_keeps_the_destination() {
        let (dir, repo) = fixture();
        let dest = dir.path().join("keep.txt");
        std::fs::write(&dest, "old\n").unwrap();
        let err = save_blob(&repo.git(), "no-such-rev", "a.txt", &dest).unwrap_err();
        assert!(matches!(err, crate::Error::GitFailed { .. }), "{err:?}");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "old\n");
        assert!(!dir.path().join("keep.txt.koopagit-tmp").exists());
        save_blob(&repo.git(), "HEAD", "a.txt", &dest).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "a\n");
        assert!(!dir.path().join("keep.txt.koopagit-tmp").exists());
    }
}
