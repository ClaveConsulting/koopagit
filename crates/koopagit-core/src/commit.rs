//! Commit dialog operations (`CCommitDlg`): index preparation without staging
//! support, the `git commit` command line and Signed-off-by handling.

use std::collections::HashMap;

use crate::git_cli::chunk_args;
use crate::status::{Action, StatusEntry};
use crate::{Repo, Result};

/// A row of the commit dialog's file list.
#[derive(Debug, Clone)]
pub struct CommitRow {
    pub entry: StatusEntry,
    pub checked: bool,
    pub is_dir: bool,
}

/// Git command lines to run around `git commit`
/// (`PrepareIndexForCommitWithoutStagingSupport`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexPlan {
    /// Run before the commit, in TortoiseGit's task order: add,
    /// update-index --force-remove, update-index, rm, rm --cached, reset.
    pub before: Vec<Vec<String>>,
    /// Run after a successful commit to restore unselected added/renamed files
    /// (`ReaddUnselectedAddedFilesAfterCommit`).
    pub after: Vec<Vec<String>>,
}

fn s(v: &str) -> String {
    v.to_owned()
}

fn task(prefix: &[&str], paths: &[String]) -> Vec<Vec<String>> {
    let mut prefix: Vec<String> = prefix.iter().map(|a| s(a)).collect();
    prefix.push(s("--"));
    chunk_args(&prefix, paths)
}

/// Builds the index preparation for the checked rows. `has_head` is false in a
/// fresh repository; `amend_base` uses `HEAD~1` for resets (amend without
/// "Show diff to last commit").
pub fn plan_index(rows: &[CommitRow], has_head: bool, amend_base: bool) -> IndexPlan {
    let mut add = Vec::new();
    let mut force_remove = Vec::new();
    let mut update = Vec::new();
    let mut rm = Vec::new();
    let mut rm_cached = Vec::new();
    let mut reset = Vec::new();
    let mut readd = Vec::new();
    let mut redelete = Vec::new();
    for row in rows {
        let e = &row.entry;
        let action = e.action();
        if row.checked {
            match action {
                Action::Unversioned | Action::Ignored => add.push(e.path.clone()),
                _ if row.is_dir && action != Action::Deleted => add.push(e.path.clone()),
                Action::Deleted | Action::Missing => force_remove.push(e.path.clone()),
                _ => update.push(e.path.clone()),
            }
            if let Some(old) = &e.old_path {
                rm.push(old.clone());
            }
        } else {
            match action {
                Action::Unversioned | Action::Ignored => {}
                Action::Added | Action::Renamed | Action::Copied => {
                    rm_cached.push(e.path.clone());
                    readd.push(e.path.clone());
                    if let Some(old) = &e.old_path {
                        if has_head {
                            reset.push(old.clone());
                        }
                        redelete.push(old.clone());
                    }
                }
                _ if !has_head => rm_cached.push(e.path.clone()),
                _ => {
                    reset.push(e.path.clone());
                    if e.staged == Some(Action::Deleted) && e.unstaged.is_some() {
                        redelete.push(e.path.clone());
                    }
                }
            }
        }
    }
    let base = if amend_base { "HEAD~1" } else { "HEAD" };
    let before = [
        task(&["add", "-f"], &add),
        task(&["update-index", "--force-remove"], &force_remove),
        task(&["update-index"], &update),
        task(&["rm", "--ignore-unmatch"], &rm),
        task(&["rm", "-f", "--cached"], &rm_cached),
        task(&["reset", "-q", base], &reset),
    ]
    .into_iter()
    .flatten()
    .collect();
    let after = [
        task(&["add", "--ignore-errors", "-f"], &readd),
        task(&["rm", "--cached", "--ignore-unmatch", "-q"], &redelete),
    ]
    .into_iter()
    .flatten()
    .collect();
    IndexPlan { before, after }
}

/// Author date option of the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorDate {
    /// "Set author date": `YYYY-MM-DDTHH:MM:SS`.
    At(String),
    /// Amend + "Reset": `--date=now`.
    Now,
}

/// The commit dialog's options.
#[derive(Debug, Clone, Default)]
pub struct CommitOptions {
    pub amend: bool,
    /// "Set author": `Name <email>`.
    pub author: Option<String>,
    pub date: Option<AuthorDate>,
    /// "Message only": commit with `--allow-empty`.
    pub message_only: bool,
}

/// `git commit [--author=..] [--date=..] [--amend] [--allow-empty] -F <file>`.
pub fn commit_args(o: &CommitOptions, message_file: &str) -> Vec<String> {
    let mut a = vec![s("commit")];
    if let Some(author) = &o.author {
        a.push(format!("--author={author}"));
    }
    match &o.date {
        Some(AuthorDate::At(d)) => a.push(format!("--date={d}")),
        Some(AuthorDate::Now) => a.push(s("--date=now")),
        None => {}
    }
    if o.amend {
        a.push(s("--amend"));
    }
    if o.message_only {
        a.push(s("--allow-empty"));
    }
    a.extend([s("-F"), s(message_file)]);
    a
}

/// "Add Signed-off-by": appends the trailer unless already present.
pub fn add_sign_off(message: &str, name: &str, email: &str) -> String {
    let clean = |v: &str| v.replace(['\r', '\n'], "");
    let line = format!("Signed-off-by: {} <{}>", clean(name), clean(email));
    let trimmed = message.trim_end();
    if trimmed.lines().any(|l| l.trim_end() == line) {
        return message.to_owned();
    }
    let mut out = trimmed.to_owned();
    if !out.is_empty() {
        let last_is_trailer = out.lines().last().is_some_and(|l| l.contains("-by: "));
        out.push('\n');
        if !last_is_trailer {
            out.push('\n');
        }
    }
    out.push_str(&line);
    out.push('\n');
    out
}

/// Whether the message has a Signed-off-by line for this identity.
pub fn has_sign_off(message: &str, name: &str, email: &str) -> bool {
    let line = format!("Signed-off-by: {name} <{email}>");
    message.lines().any(|l| l.trim_end() == line)
}

/// `StripCommentedLines`: drops lines starting with `#`.
pub fn strip_comments(message: &str) -> String {
    message
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the OK button is enabled (`CCommitDlg::UpdateOKButton`).
pub fn can_commit(
    message: &str,
    min_size: usize,
    message_only: bool,
    any_checked: bool,
    amend_diff_last: bool,
    merge_active: bool,
) -> bool {
    let m = message.trim();
    !m.is_empty()
        && m.chars().count() >= min_size
        && (message_only || any_checked || amend_diff_last || merge_active)
}

impl Repo {
    /// `user.name` / `user.email` as git resolves them (`git var`-like via config).
    pub fn user_identity(&self) -> (String, String) {
        let cfg = self.config_list();
        let get = |k: &str| cfg.get(k).map(str::trim).unwrap_or_default().to_owned();
        (get("user.name"), get("user.email"))
    }

    /// Whether a merge is in progress (`MERGE_HEAD` exists).
    pub fn merge_active(&self) -> bool {
        self.git_dir().join("MERGE_HEAD").exists()
    }

    /// The initial commit message: `commit.template`, then `SQUASH_MSG`, then
    /// `MERGE_MSG` (each later one wins).
    pub fn initial_commit_message(&self) -> String {
        let mut msg = String::new();
        if let Ok(t) = self
            .git()
            .run(["config", "--path", "--get", "commit.template"])
            && let Ok(text) = std::fs::read_to_string(t.trim())
        {
            msg = text;
        }
        for f in ["SQUASH_MSG", "MERGE_MSG"] {
            if let Ok(text) = std::fs::read_to_string(self.git_dir().join(f)) {
                msg = text;
            }
        }
        msg
    }

    /// Subject and body of HEAD (amend loads this into the editor).
    pub fn head_message(&self) -> Result<String> {
        Ok(self
            .git()
            .run(["log", "-1", "--format=%B", "HEAD", "--"])?
            .trim_end()
            .to_owned()
            + "\n")
    }

    /// Lines added/removed per path relative to `base` (`--numstat`), for the
    /// "Lines added" / "Lines removed" columns.
    pub fn numstat(&self, base: &str) -> Result<HashMap<String, (u32, u32)>> {
        let out = self.git().run(["diff", "--numstat", "-z", base, "--"])?;
        Ok(parse_numstat_z(&out))
    }
}

pub(crate) fn parse_numstat_z(out: &str) -> HashMap<String, (u32, u32)> {
    let mut map = HashMap::new();
    let mut fields = out.split('\0');
    while let Some(rec) = fields.next() {
        let mut parts = rec.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = if path.is_empty() {
            // Rename: "add\tdel\t\0old\0new".
            let _old = fields.next();
            fields.next().unwrap_or_default().to_owned()
        } else {
            path.to_owned()
        };
        map.insert(path, (a.parse().unwrap_or(0), d.parse().unwrap_or(0)));
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;
    use crate::status::StatusOptions;

    fn row(
        path: &str,
        staged: Option<Action>,
        unstaged: Option<Action>,
        checked: bool,
    ) -> CommitRow {
        CommitRow {
            entry: StatusEntry {
                path: path.into(),
                old_path: None,
                staged,
                unstaged,
            },
            checked,
            is_dir: false,
        }
    }

    #[test]
    fn user_identity_reads_name_and_email() {
        let (_dir, repo) = fixture();
        assert_eq!(
            repo.user_identity(),
            ("Test".to_owned(), "test@example.com".to_owned())
        );
        repo.git()
            .run(["config", "user.Name", " Other Name "])
            .unwrap();
        assert_eq!(repo.user_identity().0, "Other Name");
    }

    #[test]
    fn plan_orders_tasks_like_tortoisegit() {
        let rows = [
            row("new.txt", None, Some(Action::Unversioned), true),
            row("gone.txt", None, Some(Action::Missing), true),
            row("mod.txt", None, Some(Action::Modified), true),
            row("skip.txt", None, Some(Action::Modified), false),
            row("added.txt", Some(Action::Added), None, false),
            row("untracked.txt", None, Some(Action::Unversioned), false),
        ];
        let plan = plan_index(&rows, true, false);
        let lines: Vec<String> = plan.before.iter().map(|c| c.join(" ")).collect();
        assert_eq!(
            lines,
            [
                "add -f -- new.txt",
                "update-index --force-remove -- gone.txt",
                "update-index -- mod.txt",
                "rm -f --cached -- added.txt",
                "reset -q HEAD -- skip.txt",
            ]
        );
        assert_eq!(
            plan.after[0].join(" "),
            "add --ignore-errors -f -- added.txt"
        );
    }

    #[test]
    fn commit_line_and_sign_off() {
        let o = CommitOptions {
            amend: true,
            author: Some("A <a@b>".into()),
            date: Some(AuthorDate::Now),
            message_only: true,
        };
        assert_eq!(
            commit_args(&o, "/tmp/m").join(" "),
            "commit --author=A <a@b> --date=now --amend --allow-empty -F /tmp/m"
        );
        let m = add_sign_off("Fix bug\n\n", "Ann", "a@x");
        assert_eq!(m, "Fix bug\n\nSigned-off-by: Ann <a@x>\n");
        assert_eq!(add_sign_off(&m, "Ann", "a@x"), m);
        let two = add_sign_off(&m, "Bob", "b@x");
        assert!(two.ends_with("Signed-off-by: Ann <a@x>\nSigned-off-by: Bob <b@x>\n"));
        assert!(has_sign_off(&two, "Bob", "b@x"));
        assert!(can_commit("msg", 0, false, true, false, false));
        assert!(!can_commit("  ", 0, true, true, false, false));
        assert!(!can_commit("ab", 3, false, true, false, false));
        assert_eq!(strip_comments("a\n# c\nb"), "a\nb");
    }

    #[test]
    fn end_to_end_commit_of_selected_files() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        std::fs::write(dir.path().join("c.txt"), "c\n").unwrap();
        let entries = repo.status(StatusOptions::with_unversioned(), &[]).unwrap();
        let rows: Vec<CommitRow> = entries
            .into_iter()
            .map(|e| CommitRow {
                checked: e.path != "c.txt",
                entry: e,
                is_dir: false,
            })
            .collect();
        let plan = plan_index(&rows, true, false);
        let git = repo.git();
        git.run_all(plan.before.iter().cloned()).unwrap();
        let msg = dir.path().join("msg");
        std::fs::write(&msg, "second\n").unwrap();
        git.run(commit_args(
            &CommitOptions::default(),
            &msg.to_string_lossy(),
        ))
        .unwrap();
        let files = git
            .run(["show", "--name-only", "--format=", "HEAD"])
            .unwrap();
        assert_eq!(files.lines().collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        let left = repo.status(StatusOptions::with_unversioned(), &[]).unwrap();
        assert_eq!(left.len(), 2, "{left:?}"); // c.txt and the msg file stay unversioned
        assert_eq!(repo.numstat("HEAD~1").unwrap().get("a.txt"), Some(&(1, 1)));
    }

    /// A path list far above every platform's command-line budget: the index steps, the
    /// commit and a revert all run as several command lines and still cover every file.
    #[test]
    fn commit_and_revert_thousands_of_files() {
        use crate::git_cli::ARGS_BUDGET;
        let (dir, repo) = fixture();
        let mut names: Vec<String> = (0..2500)
            .map(|i| format!("{i:05}-{}.txt", "long-file-name-".repeat(6)))
            .collect();
        names.extend(["a b.txt", "-dash.txt", "it's.txt"].map(String::from));
        if !cfg!(windows) {
            names.push("q\"uote.txt".to_owned());
        }
        assert!(names.iter().map(|n| n.len()).sum::<usize>() > ARGS_BUDGET);
        for n in &names {
            std::fs::write(dir.path().join(n), "one\n").unwrap();
        }
        let git = repo.git();
        let rows: Vec<CommitRow> = repo
            .status(StatusOptions::with_unversioned(), &[])
            .unwrap()
            .into_iter()
            .map(|e| CommitRow {
                entry: e,
                checked: true,
                is_dir: false,
            })
            .collect();
        assert_eq!(rows.len(), names.len());
        let plan = plan_index(&rows, true, false);
        assert!(plan.before.len() > 1, "{}", plan.before.len());
        assert!(plan.before.iter().all(|c| c[..3] == ["add", "-f", "--"]));
        for c in &plan.before {
            git.run(c).unwrap();
        }
        let msg = dir.path().join("msg");
        std::fs::write(&msg, "many\n").unwrap();
        git.run(commit_args(
            &CommitOptions::default(),
            &msg.to_string_lossy(),
        ))
        .unwrap();
        for c in &plan.after {
            git.run(c).unwrap();
        }
        let listed = git.run(["ls-files", "-z"]).unwrap();
        let mut listed: Vec<&str> = listed.split('\0').filter(|p| !p.is_empty()).collect();
        listed.sort_unstable();
        let mut expected: Vec<&str> = names.iter().map(String::as_str).collect();
        expected.push("a.txt");
        expected.sort_unstable();
        assert_eq!(listed, expected);

        // Revert: every modified file gets its committed content back.
        for n in &names {
            std::fs::write(dir.path().join(n), "two\n").unwrap();
        }
        let modified = repo.status(StatusOptions::default(), &[]).unwrap();
        assert_eq!(modified.len(), names.len());
        let cmds = crate::fileops::revert(&modified);
        assert!(cmds.len() > 1);
        git.run_all(cmds).unwrap();
        for n in &names {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(n)).unwrap(),
                "one\n",
                "{n}"
            );
        }
    }

    #[test]
    fn head_message_with_a_file_named_head() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("HEAD"), "x\n").unwrap();
        assert_eq!(repo.head_message().unwrap(), "initial\n");
    }
}
