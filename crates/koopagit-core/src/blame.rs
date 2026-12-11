//! `git blame --porcelain` for TortoiseGitBlame.

use std::collections::HashMap;

use crate::git_cli::unquote_path;
use crate::settings::Settings;
use crate::{Error, Repo, Result};

/// Commit metadata shared by blamed lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlameCommit {
    pub id: String,
    pub author: String,
    pub author_mail: String,
    pub author_time: i64,
    /// Offset in seconds, parsed from `author-tz` (`+0130`).
    pub author_offset: i32,
    /// `committer-time`, the order `git log` lists commits in.
    pub committer_time: i64,
    pub summary: String,
    /// Path of the file in that commit (differs after renames).
    pub filename: String,
    pub boundary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub commit: String,
    pub orig_line: usize,
    pub final_line: usize,
    pub content: String,
    /// The line's path in its commit (differs after renames, or for a line
    /// copied from another file).
    pub filename: String,
}

#[derive(Debug, Clone, Default)]
pub struct Blame {
    pub lines: Vec<BlameLine>,
    pub commits: HashMap<String, BlameCommit>,
}

fn parse_tz(tz: &str) -> i32 {
    let (sign, digits) = match tz.as_bytes().first() {
        Some(b'-') => (-1, &tz[1..]),
        Some(b'+') => (1, &tz[1..]),
        _ => (1, tz),
    };
    let v: i32 = digits.parse().unwrap_or(0);
    sign * ((v / 100) * 3600 + (v % 100) * 60)
}

/// Parses `git blame --porcelain` output.
pub fn parse_porcelain(out: &str) -> Blame {
    let mut blame = Blame::default();
    let mut current: Option<(String, usize, usize)> = None;
    // The `filename` header of the current group, if it has one: git repeats
    // it for a commit only when its lines come from more than one path.
    let mut group_file: Option<String> = None;
    for line in out.lines() {
        if let Some(content) = line.strip_prefix('\t') {
            if let Some((id, orig, fin)) = current.take() {
                let filename = group_file.take().unwrap_or_else(|| {
                    blame
                        .commits
                        .get(&id)
                        .map(|c| c.filename.clone())
                        .unwrap_or_default()
                });
                blame.lines.push(BlameLine {
                    commit: id,
                    orig_line: orig,
                    final_line: fin,
                    content: content.to_owned(),
                    filename,
                });
            }
            continue;
        }
        let mut parts = line.splitn(2, ' ');
        let key = parts.next().unwrap_or_default();
        let value = parts.next().unwrap_or_default();
        if key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut nums = value.split(' ').filter_map(|n| n.parse::<usize>().ok());
            let orig = nums.next().unwrap_or(0);
            let fin = nums.next().unwrap_or(0);
            blame
                .commits
                .entry(key.to_owned())
                .or_insert_with(|| BlameCommit {
                    id: key.to_owned(),
                    ..Default::default()
                });
            current = Some((key.to_owned(), orig, fin));
            group_file = None;
            continue;
        }
        let Some((id, _, _)) = &current else { continue };
        let Some(c) = blame.commits.get_mut(id) else {
            continue;
        };
        match key {
            "author" => c.author = value.to_owned(),
            "author-mail" => c.author_mail = value.trim_matches(['<', '>']).to_owned(),
            "author-time" => c.author_time = value.parse().unwrap_or(0),
            "author-tz" => c.author_offset = parse_tz(value),
            "committer-time" => c.committer_time = value.parse().unwrap_or(0),
            "summary" => c.summary = value.to_owned(),
            "filename" => {
                let f = unquote_path(value);
                if c.filename.is_empty() {
                    c.filename = f.clone();
                }
                group_file = Some(f);
            }
            "boundary" => c.boundary = true,
            _ => {}
        }
    }
    blame
}

/// The settings keys of the KoopaGitBlame page that `git blame` follows
/// (`TortoiseGitBlame\Workspace\<Name>`, as upstream's `theApp.GetInt`).
pub const KEY_DETECT: &str = r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLines";
pub const KEY_WITHIN_CHARS: &str =
    r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersWithinFile";
pub const KEY_FROM_CHARS: &str =
    r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersFromFiles";
pub const KEY_IGNORE_WS: &str = r"TortoiseGitBlame\Workspace\IgnoreWhitespace";
pub const KEY_FIRST_PARENT: &str = r"TortoiseGitBlame\Workspace\OnlyFirstParent";

/// Default of `...NumCharactersWithinFile` (`-M`).
pub const DEFAULT_WITHIN_CHARS: u32 = 20;
/// Default of `...NumCharactersFromFiles` (`-C`).
pub const DEFAULT_FROM_CHARS: u32 = 40;

/// "Detect moved or copied lines" (`BlameDetectMovedOrCopiedLines.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetectMoved {
    #[default]
    Disabled,
    /// `-M<within>`.
    WithinFile,
    /// `-C<from>`.
    FromModifiedFiles,
    /// `-C -C<from>`.
    AtFileCreation,
    /// `-C -C -C<from>`.
    FromExistingFiles,
}

impl DetectMoved {
    /// The setting's value 0 to 4; any other value is `Disabled`.
    pub fn from_index(i: u32) -> Self {
        match i {
            1 => Self::WithinFile,
            2 => Self::FromModifiedFiles,
            3 => Self::AtFileCreation,
            4 => Self::FromExistingFiles,
            _ => Self::Disabled,
        }
    }

    /// The setting's value.
    pub fn index(self) -> u32 {
        match self {
            Self::Disabled => 0,
            Self::WithinFile => 1,
            Self::FromModifiedFiles => 2,
            Self::AtFileCreation => 3,
            Self::FromExistingFiles => 4,
        }
    }
}

impl Blame {
    /// The rank of each commit in the blame, 0 the newest: by committer time
    /// descending, then by id. The all-zero id ("Not Committed Yet") has none.
    pub fn age_order(&self) -> HashMap<String, usize> {
        let mut commits: Vec<&BlameCommit> = self
            .commits
            .values()
            .filter(|c| !is_uncommitted(&c.id))
            .collect();
        commits.sort_by(|a, b| {
            b.committer_time
                .cmp(&a.committer_time)
                .then_with(|| a.id.cmp(&b.id))
        });
        commits
            .into_iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i))
            .collect()
    }
}

/// The all-zero id git gives lines that are "Not Committed Yet".
pub fn is_uncommitted(id: &str) -> bool {
    id.bytes().all(|b| b == b'0')
}

/// Blame options matching the TortoiseGitBlame settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameOptions {
    /// Revision to blame (`None` = working tree).
    pub rev: Option<String>,
    pub detect: DetectMoved,
    /// Characters for `-M` (`...NumCharactersWithinFile`, default 20).
    pub within_file_chars: u32,
    /// Characters for `-C` (`...NumCharactersFromFiles`, default 40).
    pub from_files_chars: u32,
    pub ignore_whitespace: bool,
    pub first_parent: bool,
}

impl Default for BlameOptions {
    fn default() -> Self {
        BlameOptions {
            rev: None,
            detect: DetectMoved::Disabled,
            within_file_chars: DEFAULT_WITHIN_CHARS,
            from_files_chars: DEFAULT_FROM_CHARS,
            ignore_whitespace: false,
            first_parent: false,
        }
    }
}

impl BlameOptions {
    /// The options the KoopaGitBlame settings page stores, with no revision.
    pub fn from_settings(s: &Settings) -> Self {
        BlameOptions {
            rev: None,
            detect: DetectMoved::from_index(s.dword(KEY_DETECT, 0)),
            within_file_chars: s.dword(KEY_WITHIN_CHARS, DEFAULT_WITHIN_CHARS),
            from_files_chars: s.dword(KEY_FROM_CHARS, DEFAULT_FROM_CHARS),
            ignore_whitespace: s.bool(KEY_IGNORE_WS, false),
            first_parent: s.bool(KEY_FIRST_PARENT, false),
        }
    }

    /// The arguments `Repo::blame` gives git for `rel_path`
    /// (`TortoiseGitBlameDoc::OnOpenDocument`, with `--first-parent` for
    /// upstream's `-S` file).
    pub fn args(&self, rel_path: &str) -> Result<Vec<String>> {
        // `core.quotepath=false` keeps non-ASCII names readable; names with `"` or `\` are
        // still quoted and `parse_porcelain` unquotes them.
        let mut args: Vec<String> = ["-c", "core.quotepath=false", "blame", "--porcelain"]
            .map(str::to_owned)
            .into();
        let from = self.from_files_chars;
        let c_count = match self.detect {
            DetectMoved::Disabled => 0,
            DetectMoved::WithinFile => {
                args.push(format!("-M{}", self.within_file_chars));
                0
            }
            DetectMoved::FromModifiedFiles => 1,
            DetectMoved::AtFileCreation => 2,
            DetectMoved::FromExistingFiles => 3,
        };
        if c_count > 0 {
            args.extend(std::iter::repeat_n("-C".to_owned(), c_count - 1));
            args.push(format!("-C{from}"));
        }
        if self.ignore_whitespace {
            args.push("-w".to_owned());
        }
        if self.first_parent {
            args.push("--first-parent".to_owned());
        }
        if let Some(r) = &self.rev {
            // `git blame` cannot take `--end-of-options <rev> -- <path>`: git 2.34 to 2.56 all
            // reject that form. So a revision that looks like an option is refused here.
            if r.starts_with('-') {
                return Err(Error::InvalidCommandLine(format!(
                    "'{r}' is not a valid revision"
                )));
            }
            args.push(r.clone());
        }
        args.push("--".to_owned());
        args.push(rel_path.to_owned());
        Ok(args)
    }
}

/// The arguments of [`Repo::commit_bodies`]; the commit ids go on stdin.
pub const BODIES_ARGS: [&str; 4] = [
    "log",
    "--no-walk=unsorted",
    "--stdin",
    "--format=%H%x00%b%x1e",
];

/// Parses the output of [`BODIES_ARGS`]: each commit's body (the message
/// after the subject line and the blank line after it), trailing line breaks
/// dropped.
pub fn parse_bodies(out: &str) -> HashMap<String, String> {
    out.split('\x1e')
        .filter_map(|rec| {
            let (id, body) = rec.trim_start_matches(['\n', '\r']).split_once('\0')?;
            Some((
                id.to_owned(),
                body.trim_end_matches(['\n', '\r']).to_owned(),
            ))
        })
        .collect()
}

impl Repo {
    /// Runs `git blame --porcelain` on a repository-relative path.
    pub fn blame(&self, rel_path: &str, o: &BlameOptions) -> Result<Blame> {
        Ok(parse_porcelain(&self.git().run(o.args(rel_path)?)?))
    }

    /// The message bodies of `ids`, from one `git log` run. The all-zero id
    /// is not sent.
    pub fn commit_bodies(&self, ids: &[String]) -> Result<HashMap<String, String>> {
        let input: String = ids
            .iter()
            .filter(|id| !is_uncommitted(id))
            .map(|id| format!("{id}\n"))
            .collect();
        if input.is_empty() {
            return Ok(HashMap::new());
        }
        let out = self
            .git()
            .output_with_input(BODIES_ARGS, input.as_bytes())?;
        if !out.success() {
            return Err(Error::GitFailed {
                args: BODIES_ARGS.join(" "),
                code: out.code,
                stderr: out.stderr,
            });
        }
        Ok(parse_bodies(&out.stdout))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    #[test]
    fn parses_porcelain() {
        let sha = "a".repeat(40);
        let out = format!(
            "{sha} 1 1 2\nauthor Ann\nauthor-mail <ann@x>\nauthor-time 100\nauthor-tz -0130\nsummary first\nboundary\nfilename f.txt\n\tline one\n{sha} 2 2\n\tline two\n"
        );
        let b = parse_porcelain(&out);
        assert_eq!(b.lines.len(), 2);
        assert_eq!(b.lines[1].content, "line two");
        assert_eq!(b.lines[1].final_line, 2);
        let c = &b.commits[&sha];
        assert_eq!(
            (c.author.as_str(), c.author_mail.as_str()),
            ("Ann", "ann@x")
        );
        assert_eq!(c.author_offset, -5400);
        assert!(c.boundary);
        assert_eq!(c.summary, "first");
    }

    #[test]
    fn lines_take_their_group_file_name() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let out = format!(
            "{a} 1 1 1\nauthor A\ncommitter-time 50\nsummary s\nfilename one.txt\n\tx\n\
             {b} 1 2 1\nauthor B\ncommitter-time 60\nsummary t\nfilename new.txt\n\ty\n\
             {a} 7 3 1\nfilename two.txt\n\tz\n\
             {b} 2 4\n\tw\n"
        );
        let bl = parse_porcelain(&out);
        let files: Vec<&str> = bl.lines.iter().map(|l| l.filename.as_str()).collect();
        assert_eq!(files, ["one.txt", "new.txt", "two.txt", "new.txt"]);
        assert_eq!(bl.commits[&a].filename, "one.txt");
        assert_eq!(bl.commits[&a].committer_time, 50);
        assert_eq!(bl.commits[&b].committer_time, 60);
    }

    #[test]
    fn age_order_is_newest_first() {
        let commit = |id: String, t: i64| BlameCommit {
            id,
            committer_time: t,
            ..Default::default()
        };
        let mut bl = Blame::default();
        for c in [
            commit("c".repeat(40), 10),
            commit("b".repeat(40), 30),
            commit("a".repeat(40), 10),
            commit("0".repeat(40), 99),
        ] {
            bl.commits.insert(c.id.clone(), c);
        }
        let order = bl.age_order();
        assert_eq!(order.len(), 3);
        assert_eq!(order[&"b".repeat(40)], 0);
        assert_eq!(order[&"a".repeat(40)], 1);
        assert_eq!(order[&"c".repeat(40)], 2);
        assert!(!order.contains_key(&"0".repeat(40)));
    }

    #[test]
    fn unquotes_the_filename() {
        let sha = "a".repeat(40);
        let out = format!("{sha} 1 1 1\nauthor Ann\nfilename \"a\\\"b.txt\"\n\tx\n");
        let b = parse_porcelain(&out);
        assert_eq!(b.commits[&sha].filename, "a\"b.txt");
    }

    #[test]
    fn blames_a_non_ascii_file_name() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("ü.txt"), "x\n").unwrap();
        repo.git().run(["add", "ü.txt"]).unwrap();
        repo.git().run(["commit", "-qm", "umlaut"]).unwrap();
        let b = repo.blame("ü.txt", &BlameOptions::default()).unwrap();
        assert_eq!(b.commits[&b.lines[0].commit].filename, "ü.txt");
        assert_eq!(b.lines[0].filename, "ü.txt");
    }

    #[test]
    fn a_revision_that_looks_like_an_option_is_not_one() {
        let (dir, repo) = fixture();
        let out = dir.path().join("x");
        let o = BlameOptions {
            rev: Some(format!("--output={}", out.display())),
            ..Default::default()
        };
        assert!(repo.blame("a.txt", &o).is_err());
        assert!(!out.exists(), "git read the revision as --output");
    }

    fn opts() -> BlameOptions {
        BlameOptions {
            within_file_chars: 7,
            from_files_chars: 9,
            ..Default::default()
        }
    }

    fn middle(o: &BlameOptions) -> Vec<String> {
        let a = o.args("p").unwrap();
        a[4..a.len() - 2].to_vec()
    }

    #[test]
    fn detect_levels_give_upstreams_arguments() {
        let cases: [(u32, &[&str]); 5] = [
            (0, &[]),
            (1, &["-M7"]),
            (2, &["-C9"]),
            (3, &["-C", "-C9"]),
            (4, &["-C", "-C", "-C9"]),
        ];
        for (i, want) in cases {
            let o = BlameOptions {
                detect: DetectMoved::from_index(i),
                ..opts()
            };
            assert_eq!(o.detect.index(), i);
            assert_eq!(middle(&o), want, "level {i}");
        }
        assert_eq!(DetectMoved::from_index(5), DetectMoved::Disabled);
    }

    #[test]
    fn blame_arguments_in_order() {
        let o = BlameOptions {
            rev: Some("HEAD~1".into()),
            detect: DetectMoved::AtFileCreation,
            ignore_whitespace: true,
            first_parent: true,
            ..opts()
        };
        assert_eq!(
            o.args("a b.txt").unwrap(),
            [
                "-c",
                "core.quotepath=false",
                "blame",
                "--porcelain",
                "-C",
                "-C9",
                "-w",
                "--first-parent",
                "HEAD~1",
                "--",
                "a b.txt"
            ]
        );
        let ws = BlameOptions {
            ignore_whitespace: true,
            ..opts()
        };
        assert_eq!(middle(&ws), ["-w"]);
        let fp = BlameOptions {
            first_parent: true,
            ..opts()
        };
        assert_eq!(middle(&fp), ["--first-parent"]);
        let bad = BlameOptions {
            rev: Some("-x".into()),
            ..opts()
        };
        assert!(bad.args("p").is_err());
    }

    #[test]
    fn options_from_the_settings_page() {
        let none = BlameOptions::from_settings(&Settings::default());
        assert_eq!(none, BlameOptions::default());
        assert_eq!((none.within_file_chars, none.from_files_chars), (20, 40));
        let mut s = Settings::default();
        s.set(r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLines", 3);
        s.set(
            r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersWithinFile",
            11,
        );
        s.set(
            r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersFromFiles",
            12,
        );
        s.set(r"TortoiseGitBlame\Workspace\IgnoreWhitespace", 1);
        s.set(r"TortoiseGitBlame\Workspace\OnlyFirstParent", 1);
        assert_eq!(
            BlameOptions::from_settings(&s),
            BlameOptions {
                rev: None,
                detect: DetectMoved::AtFileCreation,
                within_file_chars: 11,
                from_files_chars: 12,
                ignore_whitespace: true,
                first_parent: true,
            }
        );
        s.set(r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLines", 9);
        assert_eq!(
            BlameOptions::from_settings(&s).detect,
            DetectMoved::Disabled
        );
    }

    #[test]
    fn blames_with_moves_and_first_parent() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("a.txt"), "a\nb\n").unwrap();
        repo.git().run(["commit", "-qam", "second"]).unwrap();
        for o in [
            BlameOptions {
                detect: DetectMoved::WithinFile,
                ..Default::default()
            },
            BlameOptions {
                detect: DetectMoved::FromExistingFiles,
                first_parent: true,
                ignore_whitespace: true,
                ..Default::default()
            },
        ] {
            let b = repo.blame("a.txt", &o).unwrap();
            assert_eq!(b.lines.len(), 2);
        }
    }

    #[test]
    fn commit_bodies_of_the_blamed_commits() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("a.txt"), "a\nb\n").unwrap();
        repo.git()
            .run(["commit", "-qam", "second\n\nline one\nline two\n"])
            .unwrap();
        let b = repo.blame("a.txt", &BlameOptions::default()).unwrap();
        let mut ids: Vec<String> = b.commits.keys().cloned().collect();
        ids.push("0".repeat(40));
        let bodies = repo.commit_bodies(&ids).unwrap();
        assert_eq!(bodies.len(), 2);
        let second = b.lines[1].commit.clone();
        assert_eq!(bodies[&second], "line one\nline two");
        assert_eq!(bodies[&b.lines[0].commit], "");
        assert!(repo.commit_bodies(&["0".repeat(40)]).unwrap().is_empty());
        assert_eq!(
            parse_bodies("x\0a\n\nb\n\x1e\ny\0\x1e\n"),
            HashMap::from([
                ("x".to_owned(), "a\n\nb".to_owned()),
                ("y".to_owned(), String::new())
            ])
        );
    }

    #[test]
    fn blames_real_file() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join("a.txt"), "a\nb\n").unwrap();
        repo.git().run(["commit", "-qam", "second"]).unwrap();
        let b = repo.blame("a.txt", &BlameOptions::default()).unwrap();
        assert_eq!(b.lines.len(), 2);
        let summaries: Vec<&str> = b
            .lines
            .iter()
            .map(|l| b.commits[&l.commit].summary.as_str())
            .collect();
        assert_eq!(summaries, ["initial", "second"]);
    }
}

/// One parent a blamed commit can be compared with ("Blame previous revision").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousFile {
    pub parent: String,
    /// The file's path in that parent (the old name after a rename).
    pub path: String,
}

impl Repo {
    /// The parents of `commit` in which `path` was modified or renamed
    /// (`TortoiseGitBlameView` "parentHashWithFile"); empty if the file was
    /// added by `commit`.
    pub fn previous_files(&self, commit: &str, path: &str) -> Result<Vec<PreviousFile>> {
        let parents = self.git().run([
            "rev-list",
            "--parents",
            "-n",
            "1",
            "--end-of-options",
            commit,
        ])?;
        let mut out = Vec::new();
        for parent in parents.split_whitespace().skip(1) {
            let diff = self.git().run([
                "diff-tree",
                "-r",
                "-M",
                "--name-status",
                "-z",
                parent,
                commit,
                "--",
            ])?;
            let mut fields = diff.split('\0').filter(|f| !f.is_empty());
            while let Some(status) = fields.next() {
                let renamed = status.starts_with('R') || status.starts_with('C');
                let (old, new) = if renamed {
                    (
                        fields.next().unwrap_or_default(),
                        fields.next().unwrap_or_default(),
                    )
                } else {
                    let p = fields.next().unwrap_or_default();
                    (p, p)
                };
                if new == path && (status.starts_with('M') || status.starts_with('R')) {
                    out.push(PreviousFile {
                        parent: parent.to_owned(),
                        path: old.to_owned(),
                    });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod previous_tests {
    use crate::repo::tests::fixture;

    #[test]
    fn previous_file_follows_renames() {
        let (dir, repo) = fixture();
        let g = repo.git();
        let added = g.run(["rev-parse", "HEAD"]).unwrap();
        assert!(
            repo.previous_files(added.trim(), "a.txt")
                .unwrap()
                .is_empty()
        );
        std::fs::write(dir.path().join("a.txt"), "a\nmore\n").unwrap();
        g.run(["commit", "-qam", "modify"]).unwrap();
        let p = repo.previous_files("HEAD", "a.txt").unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].path, "a.txt");
        g.run(["mv", "a.txt", "b.txt"]).unwrap();
        g.run(["commit", "-qm", "rename"]).unwrap();
        let p = repo.previous_files("HEAD", "b.txt").unwrap();
        assert_eq!(p[0].path, "a.txt");
    }
}
