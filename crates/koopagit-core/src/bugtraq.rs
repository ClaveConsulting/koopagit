//! Issue tracker integration properties (`bugtraq.*`, `ProjectProperties`):
//! the commit dialog's Bug-ID field.

use crate::Repo;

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

    /// Whether the Log shows the Bug-ID column: `url` or `logregex` is set.
    pub fn has_bug_id_column(&self) -> bool {
        !self.url.is_empty() || !self.logregex.is_empty()
    }

    /// The issue ids in `message` (`ProjectProperties::FindBugID`): sorted in
    /// natural order (`v2` before `v10`), without duplicates.
    pub fn bug_ids(&self, message: &str) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        let lines: Vec<&str> = self
            .logregex
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        match lines.as_slice() {
            [first, second, ..] => {
                let (Ok(outer), Ok(inner)) = (regex::Regex::new(first), regex::Regex::new(second))
                else {
                    return Vec::new();
                };
                for m in outer.find_iter(message) {
                    ids.extend(inner.find_iter(m.as_str()).map(|i| i.as_str().to_owned()));
                }
            }
            [only] => {
                let Ok(re) = regex::Regex::new(only) else {
                    return Vec::new();
                };
                for caps in re.captures_iter(message) {
                    if caps.len() == 1 {
                        ids.push(caps[0].to_owned());
                    } else {
                        ids.extend(
                            caps.iter()
                                .skip(1)
                                .flatten()
                                .map(|g| g.as_str())
                                .filter(|g| !g.is_empty())
                                .map(str::to_owned),
                        );
                    }
                }
            }
            [] => {
                let Some((before, after)) = self.message.split_once("%BUGID%") else {
                    return Vec::new();
                };
                let Ok(re) = regex::Regex::new(&format!(
                    "^{}([^\\n]*){}$",
                    regex::escape(before),
                    regex::escape(after)
                )) else {
                    return Vec::new();
                };
                for line in message.lines() {
                    if let Some(c) = re.captures(line.trim_end_matches('\r')) {
                        ids.extend(
                            c[1].split(',')
                                .map(str::trim)
                                .filter(|p| !p.is_empty())
                                .map(str::to_owned),
                        );
                    }
                }
            }
        }
        ids.sort_by(|a, b| natural_cmp(a, b));
        ids.dedup();
        ids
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

/// Natural order: runs of digits compare by their value (`v2` before `v10`),
/// everything else by character.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a, b);
    loop {
        match (a.chars().next(), b.chars().next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na = a.len() - a.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                let nb = b.len() - b.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                let (da, db) = (&a[..na], &b[..nb]);
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a = &a[x.len_utf8()..];
                b = &b[y.len_utf8()..];
            }
        }
    }
}

impl BugTraq {
    /// The Bug-IDs `logregex` finds in `text` (`ProjectProperties::FindBugID`).
    /// Two lines: the first finds the message parts, the second the IDs in
    /// each part (group 1 when it has groups). One line: the IDs are every
    /// group of every match, or the whole match without groups.
    pub fn find_ids(logregex: &str, text: &str) -> Result<Vec<String>, String> {
        let lines: Vec<&str> = logregex
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let compile = |re: &str| regex::Regex::new(re).map_err(|e| e.to_string());
        let mut ids = Vec::new();
        match lines.as_slice() {
            [] => {}
            [one] => {
                let re = compile(one)?;
                for caps in re.captures_iter(text) {
                    if caps.len() > 1 {
                        ids.extend(caps.iter().skip(1).flatten().map(|m| m.as_str().to_owned()));
                    } else {
                        ids.push(caps[0].to_owned());
                    }
                }
            }
            [part, id, ..] => {
                let (part, id) = (compile(part)?, compile(id)?);
                for p in part.find_iter(text) {
                    for caps in id.captures_iter(p.as_str()) {
                        let m = caps.get(1).unwrap_or_else(|| caps.get(0).expect("match"));
                        ids.push(m.as_str().to_owned());
                    }
                }
            }
        }
        ids.retain(|i| !i.is_empty());
        Ok(ids)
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
    /// Reads `bugtraq.*` through [`Repo::project_config`]: the local config,
    /// then `.tgitconfig`, then global and system.
    pub fn bugtraq(&self) -> BugTraq {
        let pc = self.project_config();
        let get = |k: &str| pc.non_empty(k).unwrap_or_default();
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
    fn find_ids_one_and_two_expressions() {
        let text = "Fixed issue #12 and issues #34, #56.\nSee also #78.";
        let ids = |re: &str| BugTraq::find_ids(re, text);
        assert_eq!(ids("#\\d+").unwrap(), ["#12", "#34", "#56", "#78"]);
        assert_eq!(ids("#(\\d+)").unwrap(), ["12", "34", "56", "78"]);
        assert_eq!(
            ids("[Ii]ssues? #\\d+(,? #\\d+)*\n(\\d+)").unwrap(),
            ["12", "34", "56"]
        );
        assert_eq!(
            ids("[Ii]ssues? #\\d+(,? #\\d+)*\n#\\d+").unwrap(),
            ["#12", "#34", "#56"]
        );
        assert!(ids("(unclosed").unwrap_err().contains("unclosed"));
        assert!(ids("ok\n(").is_err());
        assert_eq!(ids("").unwrap(), Vec::<String>::new());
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

    fn with_regex(logregex: &str) -> BugTraq {
        BugTraq {
            logregex: logregex.into(),
            ..Default::default()
        }
    }

    #[test]
    fn bug_ids_from_one_line_expressions() {
        // Each group that matched gives an id.
        let b = with_regex(r"(?:#(\d+))|(?:PROJ-(\d+))");
        assert_eq!(b.bug_ids("Fix #12 and PROJ-7, see #3"), ["3", "7", "12"]);
        // Without groups, the whole match.
        let b = with_regex(r"[A-Z]+-\d+");
        assert_eq!(b.bug_ids("ABC-10 ABC-2 ABC-10"), ["ABC-2", "ABC-10"]);
        assert!(b.has_bug_id_column());
        assert!(b.bug_ids("nothing").is_empty());
    }

    #[test]
    fn bug_ids_from_two_line_expressions() {
        let b = with_regex("[Ii]ssues?:?(\\s*(,|and)?\\s*#\\d+)+\n(\\d+)");
        assert_eq!(
            b.bug_ids("This is a test for Issue #33, #44 and #5\nnot #9"),
            ["5", "33", "44"]
        );
    }

    #[test]
    fn bug_ids_from_the_message_template() {
        let b = BugTraq {
            message: "Issue: %BUGID%".into(),
            url: "http://x/%BUGID%".into(),
            ..Default::default()
        };
        assert!(b.has_bug_id_column());
        assert_eq!(
            b.bug_ids("Fix\r\n\r\nIssue: v10, v2 ,v2\r\nIssue: 1"),
            ["1", "v2", "v10"]
        );
        assert!(b.bug_ids("Fix (Issue: 4)").is_empty());
        assert!(!BugTraq::default().has_bug_id_column());
        assert!(BugTraq::default().bug_ids("Issue: 1").is_empty());
    }

    #[test]
    fn bug_ids_of_an_invalid_expression() {
        assert!(with_regex("(").bug_ids("( #1").is_empty());
        assert!(with_regex("#\\d+\n(").bug_ids("#1").is_empty());
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["v10", "v2", "a", "v02x", "10", "9"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["9", "10", "a", "v2", "v02x", "v10"]);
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
