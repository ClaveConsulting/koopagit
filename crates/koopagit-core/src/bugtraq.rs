//! Issue tracker integration properties (`bugtraq.*`, `ProjectProperties`):
//! the commit dialog's Bug-ID field.

use std::cell::OnceCell;

use crate::Repo;
use crate::gitconfig::ConfigMap;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BugTraq {
    pub url: String,
    /// Contains `%BUGID%`; the Bug-ID field is shown only when this is set.
    pub message: String,
    /// Field label (`bugtraq.label`, default "Bug-ID / Issue-Nr:").
    pub label: String,
    /// Append (default) or prepend the message line.
    pub append: bool,
    /// Only numbers (optionally separated by commas) are allowed.
    pub number: bool,
    pub warn_if_no_issue: bool,
    pub logregex: String,
}

pub const DEFAULT_LABEL: &str = "Bug-ID / Issue-Nr:";

impl BugTraq {
    pub fn enabled(&self) -> bool {
        !self.message.is_empty()
    }

    /// Whether `id` is acceptable when `bugtraq.number` is set. An empty
    /// Bug-ID is accepted (upstream's `CheckBugID`).
    pub fn valid_id(&self, id: &str) -> bool {
        !self.number
            || id.trim().is_empty()
            || id
                .split(',')
                .all(|p| !p.trim().is_empty() && p.trim().chars().all(|c| c.is_ascii_digit()))
    }

    /// Whether the commit names an issue: a non-blank Bug-ID, or a match of
    /// the first line of `bugtraq.logregex` in `message`. An invalid
    /// expression counts as no match.
    pub fn has_issue(&self, id: &str, message: &str) -> bool {
        if !id.trim().is_empty() {
            return true;
        }
        let first = self.logregex.lines().next().unwrap_or("").trim();
        !first.is_empty() && regex::Regex::new(first).is_ok_and(|re| re.is_match(message))
    }

    /// Adds the `bugtraq.message` line with `%BUGID%` replaced (upstream
    /// `CCommitDlg::OnOK`): appended after a blank line, or prepended.
    pub fn apply(&self, message: &str, id: &str) -> String {
        let id = id.trim();
        if !self.enabled() || id.is_empty() {
            return message.to_owned();
        }
        let line = self.message.replace("%BUGID%", id);
        if message.contains(&line) {
            return message.to_owned();
        }
        if self.append {
            let body = message.trim_end();
            if body.is_empty() {
                line
            } else {
                format!("{body}\n{line}\n")
            }
        } else {
            format!("{line}\n{message}")
        }
    }
}

fn truthy(v: &str, default: bool) -> bool {
    match v.trim().to_ascii_lowercase().as_str() {
        "" => default,
        "true" | "yes" | "on" | "1" => true,
        _ => false,
    }
}

impl Repo {
    /// Reads `bugtraq.*` (effective config, including `.tgitconfig`): one
    /// `git config --list -z`, and one more for `.tgitconfig` the first time
    /// a key is empty in the effective config.
    pub fn bugtraq(&self) -> BugTraq {
        let effective = self.config_list();
        let project_file = self.workdir().join(".tgitconfig");
        let project: OnceCell<ConfigMap> = OnceCell::new();
        let get = |k: &str| {
            if let Some(v) = effective.non_empty(k) {
                return v;
            }
            if !project_file.exists() {
                return String::new();
            }
            project
                .get_or_init(|| {
                    self.git()
                        .run([
                            "config",
                            "--file",
                            &crate::git_cli::path_arg(&project_file),
                            "--list",
                            "-z",
                        ])
                        .map(|out| ConfigMap::parse(&out))
                        .unwrap_or_default()
                })
                .non_empty(k)
                .unwrap_or_default()
        };
        let label = get("bugtraq.label");
        BugTraq {
            url: get("bugtraq.url"),
            message: get("bugtraq.message"),
            label: if label.is_empty() {
                DEFAULT_LABEL.to_owned()
            } else {
                label
            },
            append: truthy(&get("bugtraq.append"), true),
            number: truthy(&get("bugtraq.number"), true),
            warn_if_no_issue: truthy(&get("bugtraq.warnifnoissue"), false),
            logregex: get("bugtraq.logregex"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_line_and_validation() {
        let b = BugTraq {
            message: "Issue: %BUGID%".into(),
            append: true,
            number: true,
            ..Default::default()
        };
        assert_eq!(b.apply("Fix crash\n", "12"), "Fix crash\nIssue: 12\n");
        assert_eq!(
            b.apply("Fix crash\nIssue: 12\n", "12"),
            "Fix crash\nIssue: 12\n"
        );
        assert_eq!(b.apply("x", " "), "x");
        assert!(b.valid_id("1, 23"));
        assert!(!b.valid_id("ABC-1"));
        let pre = BugTraq {
            append: false,
            number: false,
            ..b
        };
        assert_eq!(pre.apply("Fix", "ABC-1"), "Issue: ABC-1\nFix");
        assert!(pre.valid_id("ABC-1"));
    }

    #[test]
    fn reads_config() {
        let (_dir, repo) = crate::repo::tests::fixture();
        assert!(!repo.bugtraq().enabled());
        repo.git()
            .run(["config", "bugtraq.message", "Ref #%BUGID%"])
            .unwrap();
        repo.git()
            .run(["config", "bugtraq.append", "false"])
            .unwrap();
        let b = repo.bugtraq();
        assert!(b.enabled() && !b.append && b.number);
        assert_eq!(b.label, DEFAULT_LABEL);
    }

    #[test]
    fn empty_keys_fall_back_to_the_project_file() {
        let (_dir, repo) = crate::repo::tests::fixture();
        let git = repo.git();
        git.run(["config", "bugtraq.message", "Local #%BUGID%"])
            .unwrap();
        git.run(["config", "bugtraq.url", ""]).unwrap();
        git.run(["config", "bugtraq.label", " Ticket: "]).unwrap();
        let project = crate::git_cli::path_arg(&repo.workdir().join(".tgitconfig"));
        for (k, v) in [
            ("bugtraq.url", "http://x/%BUGID%"),
            ("bugtraq.message", "Project #%BUGID%"),
            ("bugtraq.number", "false"),
        ] {
            git.run(["config", "--file", &project, k, v]).unwrap();
        }
        let b = repo.bugtraq();
        assert_eq!(b.message, "Local #%BUGID%");
        assert_eq!(b.url, "http://x/%BUGID%");
        assert_eq!(b.label, "Ticket:");
        assert!(!b.number && b.append && !b.warn_if_no_issue);
    }

    #[test]
    fn empty_bug_id_is_valid_and_issue_is_found() {
        let b = BugTraq {
            number: true,
            logregex: r"#(\d+)".into(),
            ..Default::default()
        };
        assert!(b.valid_id("") && b.valid_id("  "));
        assert!(!b.valid_id("x") && !b.valid_id("1,,2"));
        assert!(b.has_issue("12", "no ref"));
        assert!(b.has_issue("", "Fix #42 now"));
        assert!(!b.has_issue(" ", "no reference"));
        let second_line = BugTraq {
            logregex: "\\d+\n\\d+".into(),
            ..Default::default()
        };
        assert!(second_line.has_issue("", "issue 7"));
        let bad = BugTraq {
            logregex: "(".into(),
            ..Default::default()
        };
        assert!(!bad.has_issue("", "("));
        assert!(!BugTraq::default().has_issue("", "x"));
    }

    #[test]
    fn warn_if_no_issue_uses_upstreams_key() {
        let (_dir, repo) = crate::repo::tests::fixture();
        assert!(!repo.bugtraq().warn_if_no_issue);
        repo.git()
            .run(["config", "bugtraq.warnifnoissue", "true"])
            .unwrap();
        assert!(repo.bugtraq().warn_if_no_issue);
    }
}
