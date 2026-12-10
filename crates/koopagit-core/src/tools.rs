//! Diff/merge tool selection (`CAppUtils::PickDiffTool`, `StartExtDiff`,
//! `StartExtMerge`) and revision blob extraction for the viewers.

use std::path::{Path, PathBuf};

use crate::settings::Settings;
use crate::{Error, Repo, Result};

/// Which program shows a diff or merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tool {
    /// KoopaGit's built-in viewer (TortoiseGitMerge).
    Internal,
    /// An external command line template with `%base`-style placeholders.
    External(String),
}

fn file_name_lower(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn ext_lower(p: &Path) -> Option<String> {
    p.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
}

/// Applies the `#` "commented out" convention and the `/alternative` switch.
fn resolve(value: String, alternative: bool) -> Tool {
    let commented = value.starts_with('#');
    let cmd = if alternative {
        if commented {
            value[1..].to_owned()
        } else {
            String::new()
        }
    } else if commented {
        String::new()
    } else {
        value
    };
    if cmd.trim().is_empty() {
        Tool::Internal
    } else {
        Tool::External(cmd)
    }
}

/// `PickDiffTool`: `DiffTools\<filename>` of either file, then
/// `DiffTools\<.ext>`, then `Diff`.
pub fn pick_diff_tool(s: &Settings, file1: &Path, file2: &Path, alternative: bool) -> Tool {
    let key = |k: &str| s.string(&format!(r"DiffTools\{k}"), "");
    let mut value = key(&file_name_lower(file2));
    if value.is_empty() {
        value = key(&file_name_lower(file1));
    }
    if value.is_empty()
        && let Some(ext) = ext_lower(file2)
    {
        value = key(&ext);
    }
    if value.is_empty() {
        value = s.string("Diff", "");
    }
    resolve(value, alternative)
}

/// Merge tool for a conflicted file: `MergeTools\<.ext>`, `MergeTools\.<filename>`, then `Merge`.
pub fn pick_merge_tool(s: &Settings, merged: &Path, alternative: bool) -> Tool {
    let mut value = s.string("Merge", "");
    if let Some(ext) = ext_lower(merged) {
        let v = s.string(&format!(r"MergeTools\{ext}"), "");
        if !v.is_empty() {
            value = v;
        }
    }
    let v = s.string(&format!(r"MergeTools\.{}", file_name_lower(merged)), "");
    if !v.is_empty() {
        value = v;
    }
    resolve(value, alternative)
}

/// Splits a command template into arguments (double quotes group, as on Windows)
/// and replaces `%name` placeholders. Without any of `required` placeholders the
/// listed defaults are appended (upstream appends `%base %mine` / `%base %theirs %mine %merged`).
pub fn expand_command(template: &str, vars: &[(&str, &str)], required: &[&str]) -> Vec<String> {
    let mut template = template.to_owned();
    if !required.iter().any(|r| template.contains(&format!("%{r}"))) {
        for r in required {
            template.push_str(&format!(" %{r}"));
        }
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has = false;
    for c in template.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        args.push(cur);
    }
    // Longest names first so `%base` does not eat `%basename`-like names.
    let mut vars: Vec<&(&str, &str)> = vars.iter().collect();
    vars.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    args.into_iter()
        .map(|a| {
            let mut a = a;
            for (k, v) in &vars {
                a = a.replace(&format!("%{k}"), v);
            }
            a
        })
        .collect()
}

/// `GetMergeTempFile`: `<merged>.<KIND><ext>` next to the conflicted file
/// (`a.txt` gives `a.txt.BASE.txt`, `Makefile` gives `Makefile.BASE`).
pub fn merge_temp_path(merged_abs: &Path, kind: &str) -> PathBuf {
    let ext = merged_abs
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    PathBuf::from(format!("{}.{kind}{ext}", merged_abs.to_string_lossy()))
}

/// `RemoveTempMergeFile`: deletes the BASE, LOCAL and REMOTE files of
/// [`merge_temp_path`]; missing files are not an error.
pub fn remove_merge_temp_files(merged_abs: &Path) {
    for kind in ["BASE", "LOCAL", "REMOTE"] {
        let _ = std::fs::remove_file(merge_temp_path(merged_abs, kind));
    }
}

/// Which index stages a conflicted path has: 1 base, 2 mine, 3 theirs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConflictStages {
    pub base: bool,
    pub mine: bool,
    pub theirs: bool,
}

impl ConflictStages {
    /// A delete/modify conflict: one side has no stage (`ConflictEdit`).
    pub fn is_delete_conflict(&self) -> bool {
        !self.mine || !self.theirs
    }
}

/// Reads the stages from `git ls-files -u -z -- <path>`: `\0`-separated
/// entries of `<mode> <object> <stage>\t<path>`.
pub fn parse_conflict_stages(ls_files_u_output: &str) -> ConflictStages {
    let mut stages = ConflictStages::default();
    for entry in ls_files_u_output.split('\0') {
        let stage = entry
            .split('\t')
            .next()
            .and_then(|meta| meta.split(' ').nth(2));
        match stage {
            Some("1") => stages.base = true,
            Some("2") => stages.mine = true,
            Some("3") => stages.theirs = true,
            _ => {}
        }
    }
    stages
}

/// What happens after an external merge tool exits (`StartExtMerge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterMerge {
    /// Mark the file resolved (`git add -f`) without asking.
    Resolve,
    /// Ask "Was the merge of <file> successful?".
    Ask,
    /// Do nothing.
    Leave,
}

/// `MergeBlockTrustBehavior`: 2 with a successful exit resolves, 1 asks,
/// anything else leaves the file as it is. `exit_ok` is false for a non-zero
/// exit code, a tool killed by a signal, or a failed wait.
pub fn after_merge(block_trust: u32, exit_ok: bool) -> AfterMerge {
    match block_trust {
        2 if exit_ok => AfterMerge::Resolve,
        1 => AfterMerge::Ask,
        _ => AfterMerge::Leave,
    }
}

/// `DescribeConflictFile`: the state of one side of a delete/modify conflict.
pub fn conflict_side_state(present: bool, base: bool) -> &'static str {
    match (present, base) {
        (false, _) => "Deleted",
        (true, true) => "Modified",
        (true, false) => "Created",
    }
}

/// `StartUnifiedDiffViewer`: the `DiffViewer` setting, with the `#` rule and
/// the alternative switch. `Internal` means KoopaGitUDiff.
pub fn pick_udiff_viewer(s: &Settings, alternative: bool) -> Tool {
    resolve(s.string("DiffViewer", ""), alternative)
}

/// An external unified-diff viewer's command line: `%1` is the patch file,
/// `%title` the title; ` %1` is appended when the template has no `%1`.
pub fn expand_udiff_command(template: &str, patch: &str, title: &str) -> Vec<String> {
    expand_command(template, &[("1", patch), ("title", title)], &["1"])
}

/// Temporary directory for extracted revisions.
pub fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("koopagit");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

impl Repo {
    /// Abbreviated id of a revision.
    pub fn short_id(&self, rev: &str) -> Result<String> {
        Ok(self
            .git()
            .run([
                "rev-parse",
                "--short",
                "--end-of-options",
                &format!("{rev}^{{}}"),
            ])?
            .trim()
            .to_owned())
    }

    /// Writes `<rev>:<rel_path>` to a new file `<stem>-<rev>.<nnn><.ext>` in this
    /// process's temp session (`GetOneFile`, `GetTempFilePath`) and returns it.
    /// A path missing at that revision yields an empty file (`DiffNull`); any
    /// other failure removes the file and returns [`Error::Extract`].
    pub fn extract_blob(&self, rev: &str, rel_path: &str) -> Result<PathBuf> {
        let p = Path::new(rel_path);
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        let ext = p
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let stem = format!("{stem}-{}", crate::tempfiles::rev_for_name(rev));
        let (out, file) = crate::tempfiles::new_file(&stem, &ext)?;
        let spec = format!("{rev}:{rel_path}");
        let missing = || {
            // `ls-tree` succeeds with no entry when the path is not in `rev`.
            self.git()
                .output(["ls-tree", "-z", "--full-tree", rev, "--", rel_path])
                .is_ok_and(|o| o.success() && o.stdout.is_empty())
        };
        self.stream_show(&spec, file, &out, missing)
            .map_err(|stderr| Error::Extract {
                path: rel_path.to_owned(),
                rev: rev.to_owned(),
                dest: out.clone(),
                stderr,
            })?;
        Ok(out)
    }

    /// Index stage of a conflicted path (1 base, 2 ours, 3 theirs) into
    /// `<path>.<TYPE><ext>` next to the file, like `GetMergeTempFile`. A stage
    /// the conflict does not have (no base in an add/add conflict) gives an
    /// empty file; any other failure removes it and returns [`Error::Extract`].
    pub fn extract_stage(&self, stage: u8, rel_path: &str, kind: &str) -> Result<PathBuf> {
        let out = merge_temp_path(&self.workdir().join(rel_path), kind);
        let file = std::fs::File::create(&out)?;
        let rev = format!(":{stage}");
        let missing = || {
            // `<mode> <object> <stage>\t<path>` per entry.
            self.git()
                .output(["ls-files", "-s", "-z", "--", rel_path])
                .is_ok_and(|o| {
                    o.success()
                        && !o.stdout.split('\0').any(|e| {
                            e.split('\t').next().and_then(|meta| meta.split(' ').nth(2))
                                == Some(&stage.to_string())
                        })
                })
        };
        self.stream_show(&format!("{rev}:{rel_path}"), file, &out, missing)
            .map_err(|stderr| Error::Extract {
                path: rel_path.to_owned(),
                rev,
                dest: out.clone(),
                stderr,
            })?;
        Ok(out)
    }

    /// The BASE, LOCAL and REMOTE stages of a conflicted path, as the conflict
    /// editor needs them ([`Repo::extract_stage`] for stages 1, 2 and 3). When
    /// one fails, the stages already written are removed again.
    pub fn extract_stages(&self, rel_path: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
        let mut done = Vec::new();
        for (stage, kind) in [(1, "BASE"), (2, "LOCAL"), (3, "REMOTE")] {
            match self.extract_stage(stage, rel_path, kind) {
                Ok(p) => done.push(p),
                Err(e) => {
                    for p in &done {
                        let _ = std::fs::remove_file(p);
                    }
                    return Err(e);
                }
            }
        }
        let mut it = done.into_iter();
        match (it.next(), it.next(), it.next()) {
            (Some(b), Some(m), Some(t)) => Ok((b, m, t)),
            _ => unreachable!("three stages were extracted"),
        }
    }

    /// Runs `git show <spec>` with its output going straight into `file` (at
    /// `out`). On failure, `missing` decides: true truncates the file to zero
    /// bytes; false removes it and returns git's message.
    fn stream_show(
        &self,
        spec: &str,
        file: std::fs::File,
        out: &Path,
        missing: impl FnOnce() -> bool,
    ) -> std::result::Result<(), String> {
        let res = self
            .git()
            .command(["show", "--end-of-options", spec])
            .map(|mut cmd| {
                cmd.stdout(file)
                    .stderr(std::process::Stdio::piped())
                    .output()
            });
        let output = match res {
            Err(e) => {
                // Refused before git ran: nothing was written.
                let _ = std::fs::remove_file(out);
                return Err(e.to_string());
            }
            Ok(output) => output,
        };
        let stderr = match output {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) => String::from_utf8_lossy(&o.stderr).trim_end().to_owned(),
            Err(e) => e.to_string(),
        };
        if missing() && std::fs::File::create(out).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(out);
        Err(stderr)
    }

    /// For a file added in the index, the path it was renamed/copied from at HEAD
    /// (`git diff-index --raw HEAD -M -C -z`).
    pub fn rename_source(&self, rel_path: &str) -> Option<String> {
        let out = self
            .git()
            .run(["diff-index", "--raw", "HEAD", "-M50%", "-C50%", "-z", "--"])
            .ok()?;
        let mut it = out.split('\0');
        while let Some(meta) = it.next() {
            if meta.is_empty() {
                continue;
            }
            let status = meta.rsplit(' ').next().unwrap_or_default();
            let first = it.next()?;
            if status.starts_with('R') || status.starts_with('C') {
                let second = it.next()?;
                if second == rel_path {
                    return Some(first.to_owned());
                }
            }
        }
        None
    }

    /// The two most recent commits touching a path (`PrevDiff`), newest first.
    pub fn last_two_revisions(&self, rel_path: &str) -> Result<Vec<String>> {
        let out = self
            .git()
            .run(["log", "-2", "--format=%H", "--", rel_path])?;
        Ok(out.lines().map(str::to_owned).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    #[test]
    fn tool_selection() {
        let mut s = Settings::default();
        let (a, b) = (Path::new("/x/a.rs"), Path::new("/y/b.RS"));
        assert_eq!(pick_diff_tool(&s, a, b, false), Tool::Internal);
        s.set("Diff", "#meld");
        assert_eq!(pick_diff_tool(&s, a, b, false), Tool::Internal);
        assert_eq!(
            pick_diff_tool(&s, a, b, true),
            Tool::External("meld".into())
        );
        s.set(r"DiffTools\.rs", "kdiff3 %base %mine");
        assert_eq!(
            pick_diff_tool(&s, a, b, false),
            Tool::External("kdiff3 %base %mine".into())
        );
        assert_eq!(pick_diff_tool(&s, a, b, true), Tool::Internal);
        s.set("Merge", "bc");
        s.set(r"MergeTools\.txt", "p4merge");
        assert_eq!(
            pick_merge_tool(&s, Path::new("m.txt"), false),
            Tool::External("p4merge".into())
        );
    }

    #[test]
    fn expands_placeholders() {
        let args = expand_command(
            r#""C:\Program Files\x.exe" /t1=%bname %base"#,
            &[("base", "/tmp/a"), ("bname", "A name"), ("mine", "/b")],
            &["base", "mine"],
        );
        assert_eq!(args, [r"C:\Program Files\x.exe", "/t1=A name", "/tmp/a"]);
        let appended = expand_command("meld", &[("base", "1"), ("mine", "2")], &["base", "mine"]);
        assert_eq!(appended, ["meld", "1", "2"]);
    }

    #[test]
    fn extracts_blobs_and_history() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("a.txt"), "v2\n").unwrap();
        repo.git().run(["commit", "-qam", "two"]).unwrap();
        let revs = repo.last_two_revisions("a.txt").unwrap();
        assert_eq!(revs.len(), 2);
        let old = repo.extract_blob(&revs[1], "a.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "a\n");
        assert!(old.file_name().unwrap().to_string_lossy().starts_with("a-"));
        let missing = repo.extract_blob("HEAD", "nope.txt").unwrap();
        assert_eq!(std::fs::read(&missing).unwrap(), b"");

        repo.git().run(["mv", "a.txt", "moved.txt"]).unwrap();
        assert_eq!(repo.rename_source("moved.txt").as_deref(), Some("a.txt"));
    }

    #[test]
    fn same_named_files_get_their_own_temp_paths() {
        let (dir, repo) = fixture();
        for (sub, text) in [("a", "first\n"), ("b", "second\n")] {
            std::fs::create_dir_all(dir.path().join("src").join(sub)).unwrap();
            std::fs::write(dir.path().join("src").join(sub).join("mod.rs"), text).unwrap();
        }
        repo.git().run(["add", "src"]).unwrap();
        repo.git().run(["commit", "-qm", "mods"]).unwrap();
        let a = repo.extract_blob("HEAD", "src/a/mod.rs").unwrap();
        let b = repo.extract_blob("HEAD", "src/b/mod.rs").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "first\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "second\n");
        for p in [&a, &b] {
            assert_eq!(p.extension().unwrap(), "rs", "{}", p.display());
            assert_eq!(
                p.parent(),
                Some(crate::tempfiles::session_dir().unwrap().as_path())
            );
        }
        let again = repo.extract_blob("HEAD", "src/a/mod.rs").unwrap();
        assert_ne!(again, a);
        assert_eq!(std::fs::read_to_string(&again).unwrap(), "first\n");
    }

    #[test]
    fn extract_reports_failures_other_than_a_missing_path() {
        let (_dir, repo) = fixture();
        let missing = repo.extract_blob("HEAD", "src/gone/absent.txt").unwrap();
        assert_eq!(std::fs::read(&missing).unwrap(), b"");

        let err = repo
            .extract_blob("no-such-rev", "lost-blob.txt")
            .unwrap_err();
        let Error::Extract {
            path,
            rev,
            dest,
            stderr,
        } = &err
        else {
            panic!("{err:?}");
        };
        assert_eq!(
            (path.as_str(), rev.as_str()),
            ("lost-blob.txt", "no-such-rev")
        );
        assert!(!stderr.is_empty());
        assert!(!dest.exists());
        let text = err.to_string();
        assert!(
            text.starts_with(&format!(
                "Failed to checkout file \"lost-blob.txt\" of revision no-such-rev to \"{}\".\n",
                dest.display()
            )),
            "{text}"
        );
        let left: Vec<_> = std::fs::read_dir(crate::tempfiles::session_dir().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("lost-blob-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn missing_conflict_stage_gives_an_empty_file() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "side"]).unwrap();
        std::fs::write(dir.path().join("new.txt"), "theirs\n").unwrap();
        git.run(["add", "new.txt"]).unwrap();
        git.run(["commit", "-qm", "side"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("new.txt"), "ours\n").unwrap();
        git.run(["add", "new.txt"]).unwrap();
        git.run(["commit", "-qm", "main"]).unwrap();
        assert!(!git.output(["merge", "side"]).unwrap().success());
        let base = repo.extract_stage(1, "new.txt", "BASE").unwrap();
        let mine = repo.extract_stage(2, "new.txt", "LOCAL").unwrap();
        let theirs = repo.extract_stage(3, "new.txt", "REMOTE").unwrap();
        assert_eq!(base, repo.workdir().join("new.txt.BASE.txt"));
        assert_eq!(std::fs::read(&base).unwrap(), b"");
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "ours\n");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs\n");
    }

    #[test]
    fn failed_stage_extraction_leaves_no_files() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "side"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "theirs\n").unwrap();
        git.run(["commit", "-qam", "side"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "ours\n").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(!git.output(["merge", "side"]).unwrap().success());
        let (b, m, t) = repo.extract_stages("a.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "theirs\n");
        for f in [&b, &m, &t] {
            std::fs::remove_file(f).unwrap();
        }
        // Lose the object of stage 3, so `git show :3:a.txt` fails.
        let ls = git.run(["ls-files", "-s", "--", "a.txt"]).unwrap();
        let id = ls
            .lines()
            .find(|l| l.split(' ').nth(2).is_some_and(|s| s.starts_with('3')))
            .and_then(|l| l.split(' ').nth(1))
            .unwrap()
            .to_owned();
        let obj = repo
            .workdir()
            .join(".git/objects")
            .join(&id[..2])
            .join(&id[2..]);
        std::fs::remove_file(obj).unwrap();
        let err = repo.extract_stages("a.txt").unwrap_err();
        assert!(matches!(err, Error::Extract { .. }), "{err:?}");
        for f in [&b, &m, &t] {
            assert!(!f.exists(), "{}", f.display());
        }
    }

    #[test]
    fn merge_temp_paths_keep_the_extension() {
        assert_eq!(
            merge_temp_path(Path::new("/w/a.txt"), "BASE"),
            Path::new("/w/a.txt.BASE.txt")
        );
        assert_eq!(
            merge_temp_path(Path::new("/w/Makefile"), "LOCAL"),
            Path::new("/w/Makefile.LOCAL")
        );
    }

    #[test]
    fn removes_the_three_merge_temp_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let merged = dir.path().join("a.txt");
        std::fs::write(&merged, "x").unwrap();
        for kind in ["BASE", "LOCAL", "REMOTE"] {
            std::fs::write(merge_temp_path(&merged, kind), "").unwrap();
        }
        remove_merge_temp_files(&merged);
        for kind in ["BASE", "LOCAL", "REMOTE"] {
            assert!(!merge_temp_path(&merged, kind).exists(), "{kind}");
        }
        assert!(merged.exists());
        // Missing files are no error.
        remove_merge_temp_files(&merged);
    }

    #[test]
    fn parses_conflict_stages() {
        let entries = |stages: &[u8]| {
            stages
                .iter()
                .map(|s| format!("100644 0123456789abcdef0123456789abcdef01234567 {s}\ta b.txt\0"))
                .collect::<String>()
        };
        let all = parse_conflict_stages(&entries(&[1, 2, 3]));
        assert_eq!(
            all,
            ConflictStages {
                base: true,
                mine: true,
                theirs: true
            }
        );
        assert!(!all.is_delete_conflict());
        let add_add = parse_conflict_stages(&entries(&[2, 3]));
        assert!(!add_add.base && add_add.mine && add_add.theirs);
        assert!(!add_add.is_delete_conflict());
        let deleted_by_them = parse_conflict_stages(&entries(&[1, 2]));
        assert!(deleted_by_them.base && deleted_by_them.mine && !deleted_by_them.theirs);
        assert!(deleted_by_them.is_delete_conflict());
        let deleted_by_us = parse_conflict_stages(&entries(&[1, 3]));
        assert!(deleted_by_us.base && !deleted_by_us.mine && deleted_by_us.theirs);
        assert!(deleted_by_us.is_delete_conflict());
        assert_eq!(parse_conflict_stages(""), ConflictStages::default());
    }

    #[test]
    fn a_real_delete_modify_conflict_lacks_a_side() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "side"]).unwrap();
        git.run(["rm", "-q", "a.txt"]).unwrap();
        git.run(["commit", "-qm", "delete"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        git.run(["commit", "-qam", "change"]).unwrap();
        assert!(!git.output(["merge", "side"]).unwrap().success());
        let out = git.run(["ls-files", "-u", "-z", "--", "a.txt"]).unwrap();
        let stages = parse_conflict_stages(&out);
        assert_eq!(
            stages,
            ConflictStages {
                base: true,
                mine: true,
                theirs: false
            }
        );
        assert!(stages.is_delete_conflict());
    }

    #[test]
    fn decides_after_the_merge_tool() {
        use AfterMerge::*;
        let cases = [
            (0, true, Leave),
            (0, false, Leave),
            (1, true, Ask),
            (1, false, Ask),
            (2, true, Resolve),
            (2, false, Leave),
            (3, true, Leave),
            (3, false, Leave),
        ];
        for (value, ok, want) in cases {
            assert_eq!(after_merge(value, ok), want, "{value} {ok}");
        }
    }

    #[test]
    fn describes_conflict_sides() {
        assert_eq!(conflict_side_state(false, true), "Deleted");
        assert_eq!(conflict_side_state(false, false), "Deleted");
        assert_eq!(conflict_side_state(true, true), "Modified");
        assert_eq!(conflict_side_state(true, false), "Created");
    }

    #[test]
    fn picks_the_unified_diff_viewer() {
        let mut s = Settings::default();
        assert_eq!(pick_udiff_viewer(&s, false), Tool::Internal);
        assert_eq!(pick_udiff_viewer(&s, true), Tool::Internal);
        s.set("DiffViewer", "#less");
        assert_eq!(pick_udiff_viewer(&s, false), Tool::Internal);
        assert_eq!(pick_udiff_viewer(&s, true), Tool::External("less".into()));
        s.set("DiffViewer", "less");
        assert_eq!(pick_udiff_viewer(&s, false), Tool::External("less".into()));
        assert_eq!(pick_udiff_viewer(&s, true), Tool::Internal);
    }

    #[test]
    fn expands_unified_viewer_commands() {
        assert_eq!(
            expand_udiff_command(r#"viewer --title "%title" %1"#, "/t/p.diff", "a.txt: abc"),
            ["viewer", "--title", "a.txt: abc", "/t/p.diff"]
        );
        assert_eq!(
            expand_udiff_command("viewer", "/t/p.diff", "x"),
            ["viewer", "/t/p.diff"]
        );
    }

    #[test]
    fn revisions_are_made_safe_for_file_names() {
        use crate::tempfiles::rev_for_name;
        assert_eq!(rev_for_name("0123456789abcdef0123"), "01234567");
        assert_eq!(rev_for_name("0123456789a"), "0123456789a");
        assert_eq!(rev_for_name("origin/main~2"), "origin_main_2");
        assert_eq!(rev_for_name(&"x".repeat(40)), "x".repeat(32));
    }
}
