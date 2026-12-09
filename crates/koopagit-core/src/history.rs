//! Pure logic behind the Log, RefLog and Browse References dialogs: the
//! revision graph lanes, log filters and limits, range parameters, reflog and
//! ref listings, and the files changed by a commit.

use std::collections::{HashMap, HashSet};

use crate::log::{LogEntry, RefKind};
use crate::status::{Action, StatusEntry};
use crate::{Repo, Result};

// ---------------------------------------------------------------------------
// Revision graph

/// A line drawn in one graph row, between lane positions. `from`/`to` are lane
/// indices; `upper` lines run from the row top to the node height, lower lines
/// from the node height to the row bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphLine {
    pub from: usize,
    pub to: usize,
    pub upper: bool,
}

/// The graph cell of one log row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphRow {
    /// Lane holding this commit's node.
    pub node: usize,
    pub lines: Vec<GraphLine>,
    /// Number of lanes in use in this row (for the column width).
    pub width: usize,
}

/// Assigns lanes for commits listed child-before-parent (as the log shows
/// them), like TortoiseGit's `lanes.cpp`: a line of history keeps its lane
/// until it reaches the commit it waits for, so lanes never shift sideways.
/// Every lane waiting for a commit converges into its node (the leftmost such
/// lane); the first parent continues in the node's lane, other parents join a
/// lane already waiting for them or open a new one.
pub fn graph<'a>(commits: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Vec<GraphRow> {
    let mut active: Vec<Option<String>> = Vec::new();
    commits
        .into_iter()
        .map(|(id, parents)| {
            let mut lines = Vec::new();
            let (node, width) = place(&mut active, id, parents, Some(&mut lines));
            GraphRow { node, lines, width }
        })
        .collect()
}

/// Each commit's lane and its row's width, as [`graph`] assigns them, without
/// building the lines (the revision graph only needs these two numbers).
pub fn lanes<'a>(
    commits: impl IntoIterator<Item = (&'a str, &'a [String])>,
) -> Vec<(usize, usize)> {
    let mut active: Vec<Option<String>> = Vec::new();
    commits
        .into_iter()
        .map(|(id, parents)| place(&mut active, id, parents, None))
        .collect()
}

/// Places one commit: returns its lane and the row width, and updates the
/// lanes in `active`. Pushes the row's lines when `lines` is given. The one
/// lane-assignment shared by [`graph`] and [`lanes`].
fn place(
    active: &mut Vec<Option<String>>,
    id: &str,
    parents: &[String],
    mut lines: Option<&mut Vec<GraphLine>>,
) -> (usize, usize) {
    let col = match active.iter().position(|l| l.as_deref() == Some(id)) {
        Some(c) => c,
        None => match active.iter().position(Option::is_none) {
            Some(c) => c,
            None => {
                active.push(None);
                active.len() - 1
            }
        },
    };
    // Upper half: lanes waiting for this commit converge into the node,
    // every other lane passes straight through.
    for (i, lane) in active.iter_mut().enumerate() {
        let Some(l) = lane.as_deref() else { continue };
        let waits = l == id;
        if let Some(lines) = lines.as_deref_mut() {
            lines.push(GraphLine {
                from: i,
                to: if waits { col } else { i },
                upper: true,
            });
            if !waits {
                lines.push(GraphLine {
                    from: i,
                    to: i,
                    upper: false,
                });
            }
        }
        if waits {
            *lane = None;
        }
    }
    // Lower half: lines from the node to each parent's lane.
    let mut parent_lanes: Vec<usize> = Vec::new();
    for (n, p) in parents.iter().enumerate() {
        let lane = if n == 0 {
            active[col] = Some(p.clone());
            col
        } else if let Some(waiting) = active.iter().position(|l| l.as_ref() == Some(p)) {
            waiting
        } else if let Some(free) = active.iter().position(Option::is_none) {
            active[free] = Some(p.clone());
            free
        } else {
            active.push(Some(p.clone()));
            active.len() - 1
        };
        if let Some(lines) = lines.as_deref_mut()
            && !parent_lanes.contains(&lane)
        {
            parent_lanes.push(lane);
            lines.push(GraphLine {
                from: col,
                to: lane,
                upper: false,
            });
        }
    }
    let width = active.len().max(col + 1);
    while active.last().is_some_and(Option::is_none) {
        active.pop();
    }
    (col, width)
}

// ---------------------------------------------------------------------------
// Log filter

/// Fields the Log dialog filter searches (`SelectedLogFilters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterFields {
    pub subject: bool,
    pub messages: bool,
    pub authors: bool,
    pub emails: bool,
    pub sha1: bool,
    pub refnames: bool,
    /// Changed paths (needs per-commit path lists, see [`LogMatcher::matches`]).
    pub paths: bool,
    /// Git notes (needs per-commit notes).
    pub notes: bool,
    /// Annotated tag text (`LOGFILTER_ANNOTATEDTAG`).
    pub tag_info: bool,
    /// Bits of `SelectedLogFilters` no field shows (Bug-IDs, unused bits),
    /// kept so saving does not lose them.
    pub other_bits: u32,
}

/// `SelectedLogFilters` bits (`GitLogListBase.h` `LOGFILTER_*`).
const BIT_MESSAGES: u32 = 0x1;
const BIT_PATHS: u32 = 0x2;
const BIT_AUTHORS: u32 = 0x4;
const BIT_SHA1: u32 = 0x8;
const BIT_SUBJECT: u32 = 0x40;
const BIT_REFNAME: u32 = 0x80;
const BIT_EMAILS: u32 = 0x100;
const BIT_NOTES: u32 = 0x200;
const BIT_TAG_INFO: u32 = 0x400;
const SHOWN_BITS: u32 = BIT_MESSAGES
    | BIT_PATHS
    | BIT_AUTHORS
    | BIT_SHA1
    | BIT_SUBJECT
    | BIT_REFNAME
    | BIT_EMAILS
    | BIT_NOTES
    | BIT_TAG_INFO;

impl FilterFields {
    /// Every field: `SelectedLogFilters`' default and the menu's "All".
    pub const ALL_BITS: u32 = 0xFFFF;

    /// The fields of a `SelectedLogFilters` value.
    pub fn from_bits(bits: u32) -> FilterFields {
        let on = |b: u32| bits & b != 0;
        FilterFields {
            subject: on(BIT_SUBJECT),
            messages: on(BIT_MESSAGES),
            authors: on(BIT_AUTHORS),
            emails: on(BIT_EMAILS),
            sha1: on(BIT_SHA1),
            refnames: on(BIT_REFNAME),
            paths: on(BIT_PATHS),
            notes: on(BIT_NOTES),
            tag_info: on(BIT_TAG_INFO),
            other_bits: bits & !SHOWN_BITS,
        }
    }

    /// The `SelectedLogFilters` value of these fields.
    pub fn bits(self) -> u32 {
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        bit(self.subject, BIT_SUBJECT)
            | bit(self.messages, BIT_MESSAGES)
            | bit(self.authors, BIT_AUTHORS)
            | bit(self.emails, BIT_EMAILS)
            | bit(self.sha1, BIT_SHA1)
            | bit(self.refnames, BIT_REFNAME)
            | bit(self.paths, BIT_PATHS)
            | bit(self.notes, BIT_NOTES)
            | bit(self.tag_info, BIT_TAG_INFO)
            | (self.other_bits & !SHOWN_BITS)
    }

    /// "Toggle filters": `!bits & 0xFFFF`.
    pub fn toggled(self) -> FilterFields {
        FilterFields::from_bits(!self.bits() & Self::ALL_BITS)
    }
}

impl Default for FilterFields {
    fn default() -> Self {
        FilterFields {
            subject: true,
            messages: true,
            authors: true,
            emails: false,
            sha1: true,
            refnames: true,
            paths: false,
            notes: false,
            tag_info: false,
            other_bits: 0,
        }
    }
}

/// Text filter of the Log dialog: substring match, or a regular expression
/// with "Use regular expression" (`UseRegexFilter`).
#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    pub text: String,
    pub fields: FilterFields,
    pub case_sensitive: bool,
    pub regex: bool,
}

impl LogFilter {
    /// Compiles the filter once per change: `Ok(None)` for an empty text,
    /// `Err(message)` for an invalid regular expression.
    pub fn matcher(&self) -> std::result::Result<Option<LogMatcher>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let how = if self.regex {
            How::Regex(
                regex::RegexBuilder::new(&self.text)
                    .case_insensitive(!self.case_sensitive)
                    .build()
                    .map_err(|e| e.to_string())?,
            )
        } else if self.case_sensitive {
            How::Plain {
                needle: self.text.clone(),
                case_sensitive: true,
            }
        } else {
            How::Plain {
                needle: self.text.to_lowercase(),
                case_sensitive: false,
            }
        };
        Ok(Some(LogMatcher {
            fields: self.fields,
            how,
        }))
    }
}

/// A compiled Log filter: built once per filter change, then used for every entry.
#[derive(Debug, Clone)]
pub struct LogMatcher {
    fields: FilterFields,
    how: How,
}

#[derive(Debug, Clone)]
enum How {
    Regex(regex::Regex),
    /// `needle` is lowercased already when not `case_sensitive`.
    Plain {
        needle: String,
        case_sensitive: bool,
    },
}

impl LogMatcher {
    /// Whether the Paths or Notes field is ticked.
    pub fn needs_extra(&self) -> bool {
        self.fields.paths || self.fields.notes
    }

    /// Whether the Tag Info field is ticked.
    pub fn needs_tag_info(&self) -> bool {
        self.fields.tag_info
    }

    /// `paths` holds the commit's changed paths, one per line; `notes` its
    /// notes; `tag` the text of its annotated tags ([`parse_tag_infos`]).
    pub fn matches(
        &self,
        e: &LogEntry,
        paths: Option<&str>,
        notes: Option<&str>,
        tag: Option<&str>,
    ) -> bool {
        let f = self.fields;
        (f.subject && self.hit(&e.subject))
            || (f.messages && self.hit(&e.message))
            || (f.authors && (self.hit(&e.author.name) || self.hit(&e.committer.name)))
            || (f.emails && (self.hit(&e.author.email) || self.hit(&e.committer.email)))
            || (f.sha1 && self.hit(&e.id))
            || (f.refnames && e.refs.iter().any(|r| self.hit(&r.name)))
            || (f.paths && paths.is_some_and(|ps| ps.lines().any(|p| self.hit(p))))
            || (f.notes && notes.is_some_and(|n| self.hit(n)))
            || (f.tag_info && tag.is_some_and(|t| self.hit(t)))
    }

    fn hit(&self, s: &str) -> bool {
        match &self.how {
            How::Regex(re) => re.is_match(s),
            How::Plain {
                needle,
                case_sensitive: true,
            } => s.contains(needle.as_str()),
            How::Plain { needle, .. } if s.is_ascii() => contains_ascii_lowercased(s, needle),
            // `str::to_lowercase` keeps context rules such as the final sigma.
            How::Plain { needle, .. } => s.to_lowercase().contains(needle.as_str()),
        }
    }
}

/// Whether `needle` occurs in the ASCII text `hay` with every byte of `hay`
/// ASCII-lowercased; allocates nothing. A needle with non-ASCII bytes never
/// matches.
fn contains_ascii_lowercased(hay: &str, needle: &str) -> bool {
    let (hay, needle) = (hay.as_bytes(), needle.as_bytes());
    if needle.is_empty() {
        return true;
    }
    hay.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle)
            .all(|(h, n)| h.to_ascii_lowercase() == *n)
    })
}

/// `git for-each-ref refs/tags` format consumed by [`parse_tag_infos`]. The
/// message is the last field and the parser splits with a limit.
pub const TAG_INFO_FORMAT: &str = "--format=%(refname:strip=2)%1f%(*objectname)%1f%(taggername)%1f%(taggeremail)%1f%(contents)%1e";

/// The Tag Info text of each commit with an annotated tag, keyed by the
/// commit's id: `tag <name>`, `tagger <name> <email>`, a blank line and the
/// message; several tags on one commit are joined with a blank line.
/// Lightweight tags (no `%(*objectname)`) are skipped.
pub fn parse_tag_infos(out: &str) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for rec in out.split(RS) {
        let rec = rec.trim_start_matches('\n');
        let f: Vec<&str> = rec.splitn(5, US).collect();
        if f.len() < 5 || f[1].is_empty() {
            continue;
        }
        let text = format!(
            "tag {}\ntagger {} {}\n\n{}",
            f[0],
            f[2],
            f[3],
            f[4].trim_end()
        );
        map.entry(f[1].to_owned())
            .and_modify(|t| {
                t.push_str("\n\n");
                t.push_str(&text);
            })
            .or_insert(text);
    }
    map
}

impl Repo {
    /// [`parse_tag_infos`] over every tag of the repository.
    pub fn tag_infos(&self) -> Result<HashMap<String, String>> {
        let out = self
            .git()
            .run(["for-each-ref", TAG_INFO_FORMAT, "refs/tags"])?;
        Ok(parse_tag_infos(&out))
    }
}

// ---------------------------------------------------------------------------
// Walk Behavior list filters

/// Walk Behavior "Compressed Graph" and "Show labeled commits only"
/// (upstream's `m_ShowFilter`): filters of the loaded list, not git options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShowFilter {
    #[default]
    All,
    /// "Compressed Graph": labeled commits, merges and fork points.
    Compressed,
    /// "Show labeled commits only".
    Labeled,
}

/// The entries `filter` keeps, in order, each with the parents its graph
/// row draws: its nearest kept ancestors, first reached first. An entry is
/// kept when it is HEAD, the working-tree row (empty id), or has a ref label
/// of a kind `label_shown` accepts; with `Compressed` also when it lists more
/// than one parent or more than one loaded entry lists it as a parent. An
/// entry's own `parents` stay as loaded; parents outside the loaded list
/// stay in the graph parents as they are.
pub fn show_filter(
    entries: Vec<LogEntry>,
    filter: ShowFilter,
    head: Option<&str>,
    label_shown: &dyn Fn(RefKind) -> bool,
) -> (Vec<LogEntry>, Vec<Vec<String>>) {
    if filter == ShowFilter::All {
        let graph = entries.iter().map(|e| e.parents.clone()).collect();
        return (entries, graph);
    }
    let index: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.id.is_empty())
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut children = vec![0usize; entries.len()];
    for e in &entries {
        let mut seen: HashSet<&str> = HashSet::new();
        for p in &e.parents {
            if seen.insert(p.as_str())
                && let Some(&i) = index.get(p.as_str())
            {
                children[i] += 1;
            }
        }
    }
    let keep: Vec<bool> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            e.id.is_empty()
                || head == Some(e.id.as_str())
                || e.refs.iter().any(|r| label_shown(r.kind))
                || (filter == ShowFilter::Compressed && (e.parents.len() > 1 || children[i] > 1))
        })
        .collect();
    let mut graph = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if !keep[i] {
            continue;
        }
        let mut out: Vec<String> = Vec::new();
        let mut visited: HashSet<usize> = HashSet::new();
        // Depth first, in parent order, through dropped entries.
        let mut stack: Vec<&str> = e.parents.iter().rev().map(String::as_str).collect();
        while let Some(p) = stack.pop() {
            match index.get(p) {
                Some(&pi) if !keep[pi] => {
                    if visited.insert(pi) {
                        stack.extend(entries[pi].parents.iter().rev().map(String::as_str));
                    }
                }
                _ => {
                    if !out.iter().any(|o| o == p) {
                        out.push(p.to_owned());
                    }
                }
            }
        }
        graph.push(out);
    }
    let kept = entries
        .into_iter()
        .zip(keep)
        .filter_map(|(e, k)| k.then_some(e))
        .collect();
    (kept, graph)
}

// ---------------------------------------------------------------------------
// Limits and ranges

/// How many revisions the Log dialog loads (`NumberOfLogsScale` / `/limit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLimit {
    None,
    Commits(usize),
    /// Only commits newer than this Unix time.
    Since(i64),
}

const DAY: i64 = 86_400;

/// Settings scale: 0 no limit, 1 last selected date, 2 commits, 3 years,
/// 4 months, 5 weeks. `now` is the current Unix time; dates count from today 00:00.
pub fn limit_from_scale(scale: u32, n: u32, now: i64) -> LogLimit {
    let today = now - now.rem_euclid(DAY);
    let n = i64::from(n.max(1));
    match scale {
        2 => LogLimit::Commits(n as usize),
        3 => LogLimit::Since(today - n * 365 * DAY),
        4 => LogLimit::Since(today - n * 30 * DAY),
        5 => LogLimit::Since(today - n * 7 * DAY),
        _ => LogLimit::None,
    }
}

/// Parses `/limit:"N SCALE"` (SCALE = commit/year/month/week; bare N = commits;
/// 0 = no limit).
pub fn parse_limit_param(value: &str, now: i64) -> LogLimit {
    let mut parts = value.split_whitespace();
    let n: u32 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    if n == 0 {
        return LogLimit::None;
    }
    let scale = match parts.next().map(str::to_lowercase).as_deref() {
        Some(s) if s.starts_with("year") => 3,
        Some(s) if s.starts_with("month") => 4,
        Some(s) if s.starts_with("week") => 5,
        _ => 2,
    };
    limit_from_scale(scale, n, now)
}

/// The working-tree pseudo revision (`GIT_REV_ZERO`).
pub const WORKING_TREE_REV: &str = "0000000000000000000000000000000000000000";

/// The range for `/range`, `/startrev`+`/endrev` (aliases `/revstart`,
/// `/revend`); the working-tree revision counts as empty.
pub fn range_param(range: Option<&str>, start: Option<&str>, end: Option<&str>) -> Option<String> {
    if let Some(r) = range.filter(|r| !r.is_empty()) {
        return Some(r.to_owned());
    }
    fn clean(r: Option<&str>) -> Option<&str> {
        r.filter(|r| !r.is_empty() && *r != WORKING_TREE_REV)
    }
    match (clean(start), clean(end)) {
        (Some(s), Some(e)) => Some(format!("{s}..{e}")),
        (Some(s), None) => Some(format!("{s}..")),
        (None, Some(e)) => Some(e.to_owned()),
        (None, None) => None,
    }
}

// ---------------------------------------------------------------------------
// Reflog

/// One reflog line (`CRefLogList`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
    pub id: String,
    /// Selector such as `HEAD@{0}` or `refs/stash@{1}`.
    pub selector: String,
    /// The part of the reflog subject before `: ` (e.g. `commit`, `checkout`).
    pub action: String,
    pub message: String,
    pub time: i64,
    /// UTC offset of `time` in seconds.
    pub offset: i32,
}

const US: char = '\u{1f}';
const RS: char = '\u{1e}';

/// `git log -g` format consumed by [`parse_reflog`] (with `--date=raw`).
///
/// The subject comes last and [`parse_reflog`] splits with a limit, so a `\x1f` inside it
/// cannot shift text into the date field.
pub const REFLOG_FORMAT: &str = "--format=%H%x1f%gD%x1f%cd%x1f%gs%x1e";

/// Parses git's raw date `1700000000 +0200` into seconds and offset seconds.
pub fn parse_raw_date(s: &str) -> (i64, i32) {
    let mut parts = s.split_whitespace();
    let time = parts.next().and_then(|t| t.parse().ok()).unwrap_or(0);
    let offset = parts
        .next()
        .filter(|z| z.len() == 5)
        .and_then(|z| {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            // Checked slicing: a non-ASCII token can have a char boundary inside `1..3`.
            let h: i32 = z.get(1..3)?.parse().ok()?;
            let m: i32 = z.get(3..5)?.parse().ok()?;
            Some(sign * (h * 3600 + m * 60))
        })
        .unwrap_or(0);
    (time, offset)
}

pub fn parse_reflog(out: &str) -> Vec<ReflogEntry> {
    out.split(RS)
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            let mut f = rec.splitn(4, US);
            let id = f.next()?.to_owned();
            // A subject holding the record separator leaves a junk record behind.
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let selector = f.next()?.to_owned();
            let (time, offset) = parse_raw_date(f.next().unwrap_or_default());
            let subject = f.next().unwrap_or_default();
            let (action, message) = match subject.split_once(": ") {
                Some((a, m)) => (a.to_owned(), m.to_owned()),
                None => (String::new(), subject.to_owned()),
            };
            Some(ReflogEntry {
                id,
                selector,
                action,
                message,
                time,
                offset,
            })
        })
        .collect()
}

impl Repo {
    /// Entries of the reflog of `refname` (`HEAD`, `refs/stash`, a branch ...).
    pub fn reflog(&self, refname: &str) -> Result<Vec<ReflogEntry>> {
        let out = self.git().output([
            "log",
            "-g",
            "--date=raw",
            REFLOG_FORMAT,
            "--end-of-options",
            refname,
            "--",
        ])?;
        // A ref without reflog makes git fail; that is an empty list.
        Ok(if out.success() {
            let mut entries = parse_reflog(&out.stdout);
            // `--date=raw` turns `%gD` into a date selector (`stash@{1700000000 +0200}`);
            // deleting needs the index form `stash@{n}`.
            for (i, e) in entries.iter_mut().enumerate() {
                if let Some(pos) = e.selector.find("@{") {
                    e.selector = format!("{}@{{{i}}}", &e.selector[..pos]);
                }
            }
            entries
        } else {
            Vec::new()
        })
    }
}

// ---------------------------------------------------------------------------
// References

/// Kind of a ref in Browse References.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefType {
    Branch,
    Remote,
    Tag,
    Other,
}

impl RefType {
    pub fn label(self) -> &'static str {
        match self {
            RefType::Branch => "Branch",
            RefType::Remote => "Remote branch",
            RefType::Tag => "Tag",
            RefType::Other => "Other",
        }
    }
}

/// A row of the Browse References list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefInfo {
    pub full_name: String,
    pub short_name: String,
    pub kind: RefType,
    pub id: String,
    pub subject: String,
    pub time: i64,
    /// UTC offset of `time` in seconds.
    pub offset: i32,
    pub author: String,
    pub upstream: String,
    /// The ref points directly at a commit (an annotated tag does not).
    pub is_commit: bool,
}

/// `git for-each-ref` format consumed by [`parse_for_each_ref`]. The subject is the last field
/// and the parser splits with a limit, so a `\x1f` inside it cannot shift the other fields.
pub const FOR_EACH_REF_FORMAT: &str = "--format=%(refname)%1f%(objectname)%1f%(*objectname)%1f%(creatordate:raw)%1f%(authorname)%(taggername)%1f%(upstream:short)%1f%(contents:subject)%1e";

pub fn parse_for_each_ref(out: &str) -> Vec<RefInfo> {
    out.split(RS)
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            let f: Vec<&str> = rec.splitn(7, US).collect();
            // A subject holding the record separator leaves a junk record behind.
            if f.len() < 7 || !f[0].starts_with("refs/") {
                return None;
            }
            let full = f[0].to_owned();
            let (kind, short) = if let Some(s) = full.strip_prefix("refs/heads/") {
                (RefType::Branch, s.to_owned())
            } else if let Some(s) = full.strip_prefix("refs/remotes/") {
                (RefType::Remote, s.to_owned())
            } else if let Some(s) = full.strip_prefix("refs/tags/") {
                (RefType::Tag, s.to_owned())
            } else {
                (RefType::Other, full.clone())
            };
            if kind == RefType::Remote && short.ends_with("/HEAD") {
                return None;
            }
            // Annotated tags: `*objectname` is the tagged commit.
            let id = if f[2].is_empty() { f[1] } else { f[2] };
            let (time, offset) = parse_raw_date(f[3]);
            Some(RefInfo {
                short_name: short,
                kind,
                id: id.to_owned(),
                subject: f[6].to_owned(),
                time,
                offset,
                author: f[4].to_owned(),
                upstream: f[5].trim().to_owned(),
                is_commit: f[2].is_empty(),
                full_name: full,
            })
        })
        .collect()
}

impl Repo {
    /// Every branch, remote-tracking branch and tag with its last commit.
    pub fn ref_infos(&self) -> Result<Vec<RefInfo>> {
        let out = self.git().run([
            "for-each-ref",
            FOR_EACH_REF_FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        Ok(parse_for_each_ref(&out))
    }

    /// Files changed by `commit` relative to its first parent (or the empty
    /// tree for a root commit), with renames, as shown in the Log dialog.
    pub fn commit_changes(&self, commit: &str) -> Result<Vec<StatusEntry>> {
        let out = self.git().run([
            "diff-tree",
            "-r",
            "--root",
            "--name-status",
            "-M",
            "-z",
            "--no-commit-id",
            "-m",
            "--first-parent",
            "--end-of-options",
            commit,
        ])?;
        Ok(parse_name_status_z(&out))
    }

    /// The commit a submodule at `path` is recorded at in `rev`
    /// (`git rev-parse --verify <rev>:<path>`).
    pub fn submodule_commit(&self, rev: &str, path: &str) -> Result<String> {
        Ok(self
            .git()
            .run([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{rev}:{path}"),
            ])?
            .trim()
            .to_owned())
    }

    /// `--numstat` of `commit` against its first parent.
    pub fn commit_numstat(
        &self,
        commit: &str,
    ) -> Result<std::collections::HashMap<String, (u32, u32)>> {
        let out = self.git().run([
            "diff-tree",
            "-r",
            "--root",
            "--numstat",
            "-M",
            "-z",
            "--no-commit-id",
            "-m",
            "--first-parent",
            "--end-of-options",
            commit,
        ])?;
        Ok(crate::commit::parse_numstat_z(&out))
    }
}

/// Parses `--name-status -z` output (`M\0path\0`, `R100\0old\0new\0`).
pub fn parse_name_status_z(out: &str) -> Vec<StatusEntry> {
    let mut fields = out.split('\0').filter(|f| !f.is_empty());
    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(status) = fields.next() {
        let Some(code) = status.chars().next() else {
            continue;
        };
        let (path, old_path) = if matches!(code, 'R' | 'C') {
            let old = fields.next().unwrap_or_default().to_owned();
            (fields.next().unwrap_or_default().to_owned(), Some(old))
        } else {
            (fields.next().unwrap_or_default().to_owned(), None)
        };
        let action = match code {
            'A' => Action::Added,
            'D' => Action::Deleted,
            'R' => Action::Renamed,
            'C' => Action::Copied,
            'U' => Action::Unmerged,
            _ => Action::Modified,
        };
        // The first record for a path wins.
        if !seen.insert(path.clone()) {
            continue;
        }
        entries.push(StatusEntry {
            path,
            old_path,
            staged: Some(action),
            unstaged: None,
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{LogOptions, Signature};
    use crate::repo::tests::fixture;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn linear_history_stays_in_lane_zero() {
        let c = ids(&["b"]);
        let d = ids(&["a"]);
        let rows = graph([("c", c.as_slice()), ("b", d.as_slice()), ("a", &[][..])]);
        assert!(rows.iter().all(|r| r.node == 0 && r.width == 1));
        assert_eq!(
            rows[2].lines,
            [GraphLine {
                from: 0,
                to: 0,
                upper: true
            }]
        );
    }

    #[test]
    fn merge_opens_and_closes_a_lane() {
        // m = merge(c, s); c -> a; s -> a
        let m = ids(&["c", "s"]);
        let c = ids(&["a"]);
        let s = ids(&["a"]);
        let rows = graph([
            ("m", m.as_slice()),
            ("c", c.as_slice()),
            ("s", s.as_slice()),
            ("a", &[][..]),
        ]);
        assert_coherent(&rows);
        assert_eq!(rows[0].node, 0);
        assert!(rows[0].lines.contains(&GraphLine {
            from: 0,
            to: 1,
            upper: false
        }));
        assert_eq!(rows[1].node, 0);
        // s keeps its own lane down to "a" instead of jumping across.
        assert_eq!(rows[2].node, 1);
        assert!(rows[2].lines.contains(&GraphLine {
            from: 1,
            to: 1,
            upper: false
        }));
        // Both lanes converge into "a".
        assert_eq!(rows[3].node, 0);
        assert!(rows[3].lines.contains(&GraphLine {
            from: 1,
            to: 0,
            upper: true
        }));
        assert_eq!(rows[3].width, 2);
    }

    #[test]
    fn lanes_match_graph() {
        let list: &[(&str, &[&str])] = &[
            ("m5", &["m4"]),
            ("t", &["x2"]),
            ("m4", &["mf"]),
            ("mf", &["m3", "a3"]),
            ("a3", &["a2"]),
            ("a2", &["a1"]),
            ("a1", &["m1"]),
            ("m3", &["m2"]),
            ("c2", &["cm"]),
            ("cm", &["c1", "h1"]),
            ("h1", &["m2"]),
            ("c1", &["m2"]),
            ("b2", &["b1"]),
            ("j", &["b1", "m2"]),
            ("b1", &["m2"]),
            ("m2", &["m1"]),
            ("x2", &["x1"]),
            ("m1", &["init"]),
            ("init", &[]),
            ("x1", &[]),
        ];
        let sideways: &[(&str, &[&str])] = &[
            ("m", &["c", "f2"]),
            ("f2", &["f1"]),
            ("f1", &["a"]),
            ("c", &["a"]),
            ("a", &[]),
        ];
        let merge: &[(&str, &[&str])] =
            &[("m", &["a", "b"]), ("b", &["c"]), ("a", &["c"]), ("c", &[])];
        for list in [list, sideways, merge] {
            let parents: Vec<Vec<String>> = list.iter().map(|(_, p)| ids(p)).collect();
            let input = || {
                list.iter()
                    .zip(&parents)
                    .map(|((id, _), p)| (*id, p.as_slice()))
            };
            let expected: Vec<(usize, usize)> =
                graph(input()).iter().map(|r| (r.node, r.width)).collect();
            assert_eq!(lanes(input()), expected);
        }
        assert!(lanes(std::iter::empty()).is_empty());
    }

    #[test]
    fn lanes_never_shift_sideways() {
        // Topo order m, f2, f1, c, a: the side branch reaches `a` first, yet
        // the first parent stays in the node's lane and both meet at `a`.
        let m = ids(&["c", "f2"]);
        let f2 = ids(&["f1"]);
        let f1 = ids(&["a"]);
        let c = ids(&["a"]);
        let rows = graph([
            ("m", m.as_slice()),
            ("f2", f2.as_slice()),
            ("f1", f1.as_slice()),
            ("c", c.as_slice()),
            ("a", &[][..]),
        ]);
        assert_coherent(&rows);
        assert_eq!(rows[2].node, 1);
        assert_eq!(rows[3].node, 0);
        assert_eq!(rows[4].node, 0);
        assert!(rows[4].lines.contains(&GraphLine {
            from: 1,
            to: 0,
            upper: true
        }));
    }

    #[test]
    fn all_branches_graph_is_coherent() {
        // Unmerged tips forking from main, a merge into a side branch, a merge
        // whose second parent another lane already waits for, and two roots.
        let list: &[(&str, &[&str])] = &[
            ("m5", &["m4"]),
            ("t", &["x2"]),
            ("m4", &["mf"]),
            ("mf", &["m3", "a3"]),
            ("a3", &["a2"]),
            ("a2", &["a1"]),
            ("a1", &["m1"]),
            ("m3", &["m2"]),
            ("c2", &["cm"]),
            ("cm", &["c1", "h1"]),
            ("h1", &["m2"]),
            ("c1", &["m2"]),
            ("b2", &["b1"]),
            ("j", &["b1", "m2"]),
            ("b1", &["m2"]),
            ("m2", &["m1"]),
            ("x2", &["x1"]),
            ("m1", &["init"]),
            ("init", &[]),
            ("x1", &[]),
        ];
        let parents: Vec<Vec<String>> = list.iter().map(|(_, p)| ids(p)).collect();
        let rows = graph(
            list.iter()
                .zip(&parents)
                .map(|((id, _), p)| (*id, p.as_slice())),
        );
        assert_coherent(&rows);
        // The unrelated tip keeps one lane all the way to its root.
        assert_eq!(rows[1].node, 1);
        assert_eq!(rows[16].node, 1);
        assert_eq!(rows[19].node, 1);
        // The lanes of m3, h1, c1 and b1 converge into m2; j's merge line
        // joined one of them rather than opening another.
        let into_m2 = rows[15].lines.iter().filter(|l| l.upper && l.to == 0);
        assert_eq!(into_m2.count(), 4);
    }

    /// Lines are continuous: every lane leaving a row's bottom enters the next
    /// row's top, and inside a row each line ends at the node or carries on.
    fn assert_coherent(rows: &[GraphRow]) {
        use std::collections::BTreeSet;
        let edges = |r: &GraphRow, upper: bool| -> BTreeSet<usize> {
            r.lines
                .iter()
                .filter(|l| l.upper == upper)
                .map(|l| if upper { l.from } else { l.to })
                .collect()
        };
        for (n, r) in rows.iter().enumerate() {
            let (top, bottom) = (edges(r, true), edges(r, false));
            for l in &r.lines {
                assert!(
                    l.from < r.width && l.to < r.width,
                    "row {n}: {l:?} too wide"
                );
                let inner = if l.upper { l.to } else { l.from };
                if inner != r.node {
                    assert_eq!(l.from, l.to, "row {n}: {l:?} shifts sideways");
                    let other = if l.upper { &bottom } else { &top };
                    assert!(other.contains(&l.from), "row {n}: {l:?} stops mid-row");
                }
            }
            if let Some(next) = rows.get(n + 1) {
                assert_eq!(bottom, edges(next, true), "rows {n} and {} differ", n + 1);
            }
        }
    }

    fn entry(subject: &str) -> LogEntry {
        let sig = Signature {
            name: "Ann".into(),
            email: "ann@x".into(),
            time: 0,
            offset: 0,
        };
        LogEntry {
            id: "abcdef1234".into(),
            parents: vec![],
            author: sig.clone(),
            committer: sig,
            subject: subject.into(),
            message: format!("{subject}\n\nbody words"),
            refs: vec![],
        }
    }

    #[test]
    fn topo_order_keeps_branches_together() {
        let mk = |id: &str, parents: &[&str]| LogEntry {
            id: id.into(),
            parents: ids(parents),
            ..entry(id)
        };
        // Date order interleaves the two branches: m, f2, c, f1, a.
        let interleaved = vec![
            mk("m", &["c", "f2"]),
            mk("f2", &["f1"]),
            mk("c", &["a"]),
            mk("f1", &["a"]),
            mk("a", &[]),
        ];
        let order: Vec<String> = crate::log::topo_order(interleaved)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(order, ["m", "f2", "f1", "c", "a"]);
    }

    /// Matches with `f`, compiled once.
    fn hit(f: &LogFilter, e: &LogEntry, paths: Option<&str>, notes: Option<&str>) -> bool {
        match f.matcher() {
            Ok(None) => true,
            Ok(Some(m)) => m.matches(e, paths, notes, None),
            Err(_) => false,
        }
    }

    #[test]
    fn filter_fields_and_case() {
        let e = entry("Fix Crash");
        let mut f = LogFilter {
            text: "crash".into(),
            ..Default::default()
        };
        assert!(hit(&f, &e, None, None));
        f.case_sensitive = true;
        assert!(!hit(&f, &e, None, None));
        f.text = "ABCDEF".into();
        assert!(!hit(&f, &e, None, None));
        f.case_sensitive = false;
        assert!(hit(&f, &e, None, None));
        f.fields.sha1 = false;
        assert!(!hit(&f, &e, None, None));
        f.text = "ann@".into();
        assert!(!hit(&f, &e, None, None));
        f.fields.emails = true;
        assert!(hit(&f, &e, None, None));
        f.text = "^fix c".into();
        assert!(!hit(&f, &e, None, None));
        f.regex = true;
        assert!(hit(&f, &e, None, None));
        f.text = "(".into();
        assert!(f.matcher().is_err());
        f.regex = false;
        f.text = "src/main".into();
        f.fields.paths = true;
        assert!(f.matcher().unwrap().unwrap().needs_extra());
        assert!(hit(&f, &e, Some("doc/readme.md\nsrc/main.rs"), None));
        assert!(!hit(&f, &e, None, None));
        f.text = "reviewed".into();
        f.fields.notes = true;
        assert!(hit(&f, &e, None, Some("Reviewed-by: X")));
        f.fields.paths = false;
        f.fields.notes = false;
        assert!(!f.matcher().unwrap().unwrap().needs_extra());
    }

    #[test]
    fn empty_filter_text_has_no_matcher() {
        let f = LogFilter::default();
        assert!(matches!(f.matcher(), Ok(None)));
        let f = LogFilter {
            regex: true,
            ..Default::default()
        };
        assert!(matches!(f.matcher(), Ok(None)));
    }

    /// The filter logic before `LogMatcher`: the reference for identical results.
    fn reference_matches(
        f: &LogFilter,
        e: &LogEntry,
        paths: Option<&[String]>,
        notes: Option<&str>,
    ) -> bool {
        if f.text.is_empty() {
            return true;
        }
        let re = if f.regex {
            match regex::RegexBuilder::new(&f.text)
                .case_insensitive(!f.case_sensitive)
                .build()
            {
                Ok(re) => Some(re),
                Err(_) => return false,
            }
        } else {
            None
        };
        let needle = if f.case_sensitive {
            f.text.clone()
        } else {
            f.text.to_lowercase()
        };
        let hit = |s: &str| match &re {
            Some(re) => re.is_match(s),
            None if f.case_sensitive => s.contains(&needle),
            None => s.to_lowercase().contains(&needle),
        };
        let ff = f.fields;
        (ff.subject && hit(&e.subject))
            || (ff.messages && hit(&e.message))
            || (ff.authors && (hit(&e.author.name) || hit(&e.committer.name)))
            || (ff.emails && (hit(&e.author.email) || hit(&e.committer.email)))
            || (ff.sha1 && hit(&e.id))
            || (ff.refnames && e.refs.iter().any(|r| hit(&r.name)))
            || (ff.paths && paths.is_some_and(|ps| ps.iter().any(|p| hit(p))))
            || (ff.notes && notes.is_some_and(hit))
    }

    #[test]
    fn matcher_agrees_with_the_old_filter() {
        let texts = [
            "Fix Crash",
            "Straße",
            "STRASSE",
            "İstanbul",
            "i̇stanbul",
            "\u{212a}elvin",
            "ΟΔΟΣ",
            "οδος",
            "odoς",
            "src/Main.rs",
            "Reviewed-by: X",
            "",
        ];
        let needles = [
            "crash", "CRASH", "straße", "STRASSE", "ss", "İ", "i̇", "istanbul", "\u{212a}", "k",
            "K", "ς", "σ", "Σ", "οδος", "ΟΔΟΣ", "main", "^$", "^fix", "x$", "a", "(",
        ];
        let mut cases = Vec::new();
        for (i, t) in texts.iter().enumerate() {
            let mut e = entry(t);
            e.message = (*t).to_owned();
            e.author.name = texts[(i + 1) % texts.len()].to_owned();
            e.refs = vec![crate::log::RefLabel {
                kind: crate::log::RefKind::Tag,
                name: texts[(i + 2) % texts.len()].to_owned(),
            }];
            let paths: Vec<String> = [texts[(i + 3) % texts.len()], "src/main.rs"]
                .iter()
                .map(|p| p.to_string())
                .filter(|p| !p.is_empty())
                .collect();
            cases.push((
                e,
                Some(paths),
                Some(texts[(i + 4) % texts.len()].to_owned()),
            ));
        }
        cases.push((entry("plain"), None, None));
        cases.push((entry("empty notes"), Some(Vec::new()), Some(String::new())));
        let all = FilterFields {
            subject: true,
            messages: true,
            authors: true,
            emails: true,
            sha1: true,
            refnames: true,
            paths: true,
            notes: true,
            tag_info: true,
            other_bits: 0,
        };
        for fields in [FilterFields::default(), all] {
            for needle in needles {
                for regex in [false, true] {
                    for case_sensitive in [false, true] {
                        let f = LogFilter {
                            text: needle.to_owned(),
                            fields,
                            case_sensitive,
                            regex,
                        };
                        let m = f.matcher();
                        for (e, paths, notes) in &cases {
                            let joined = paths.as_ref().map(|p| p.join("\n"));
                            let got = match &m {
                                Ok(None) => true,
                                Ok(Some(m)) => {
                                    m.matches(e, joined.as_deref(), notes.as_deref(), None)
                                }
                                Err(_) => false,
                            };
                            let want = reference_matches(&f, e, paths.as_deref(), notes.as_deref());
                            assert_eq!(
                                got, want,
                                "{needle:?} regex={regex} case={case_sensitive} on {:?}",
                                e.subject
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn limits_and_ranges() {
        let now = 10 * DAY + 500;
        assert_eq!(parse_limit_param("0", now), LogLimit::None);
        assert_eq!(parse_limit_param("25", now), LogLimit::Commits(25));
        assert_eq!(
            parse_limit_param("2 week", now),
            LogLimit::Since(10 * DAY - 14 * DAY)
        );
        assert_eq!(limit_from_scale(0, 5, now), LogLimit::None);
        assert_eq!(
            range_param(Some("a..b"), Some("x"), None).as_deref(),
            Some("a..b")
        );
        assert_eq!(
            range_param(None, Some("v1"), Some("v2")).as_deref(),
            Some("v1..v2")
        );
        assert_eq!(
            range_param(None, Some(WORKING_TREE_REV), Some("HEAD")).as_deref(),
            Some("HEAD")
        );
        assert_eq!(range_param(None, None, None), None);
    }

    #[test]
    fn parsers() {
        let reflog = "aaa\u{1f}HEAD@{0}\u{1f}20\u{1f}commit: second\u{1e}\nbbb\u{1f}HEAD@{1}\u{1f}10\u{1f}commit (initial): first\u{1e}\n";
        let r = parse_reflog(reflog);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].action, "commit");
        assert_eq!(r[0].message, "second");
        assert_eq!(r[1].action, "commit (initial)");
        assert_eq!(r[1].time, 10);
        assert_eq!(parse_raw_date("1700000000 +0130"), (1_700_000_000, 5400));
        assert_eq!(parse_raw_date("5 -0200"), (5, -7200));

        let ns = parse_name_status_z("M\0a.txt\0R090\0old.txt\0new.txt\0A\0b\0");
        assert_eq!(ns.len(), 3);
        assert_eq!(ns[1].old_path.as_deref(), Some("old.txt"));
        assert_eq!(ns[1].action(), Action::Renamed);
        assert_eq!(ns[2].action(), Action::Added);
    }

    #[test]
    fn a_revision_that_looks_like_an_option_is_not_one() {
        let (dir, repo) = fixture();
        let out = dir.path().join("x");
        let rev = format!("--output={}", out.display());
        assert!(repo.commit_changes(&rev).is_err());
        assert!(repo.commit_numstat(&rev).is_err());
        assert!(!out.exists(), "git read the revision as --output");
    }

    #[test]
    fn raw_date_with_a_non_ascii_zone_does_not_panic() {
        assert_eq!(parse_raw_date("1700000000 +0é0"), (1_700_000_000, 0));
        assert_eq!(parse_raw_date("1700000000 é0000"), (1_700_000_000, 0));
    }

    #[test]
    fn reflog_subject_with_separators() {
        let id = "a".repeat(40);
        let rec =
            format!("{id}\u{1f}HEAD@{{0}}\u{1f}1700000000 +0200\u{1f}commit: a\u{1f}b\u{1e}\n");
        let r = parse_reflog(&rec);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].time, r[0].offset), (1_700_000_000, 7200));
        assert_eq!(
            (r[0].action.as_str(), r[0].message.as_str()),
            ("commit", "a\u{1f}b")
        );
        // A subject holding the record separator leaves a junk record that is skipped.
        let rec =
            format!("{id}\u{1f}HEAD@{{0}}\u{1f}5 +0000\u{1f}commit: a\u{1e}rest of it\u{1e}\n");
        assert_eq!(parse_reflog(&rec).len(), 1);
    }

    #[test]
    fn for_each_ref_subject_with_separators() {
        let id = "b".repeat(40);
        let rec = format!(
            "refs/heads/main\u{1f}{id}\u{1f}\u{1f}1700000000 -0130\u{1f}Ann\u{1f}origin/main\u{1f}fix a\u{1f}b\u{1e}\n"
        );
        let r = parse_for_each_ref(&rec);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].time, r[0].offset), (1_700_000_000, -5400));
        assert_eq!(r[0].author, "Ann");
        assert_eq!(r[0].upstream, "origin/main");
        assert_eq!(r[0].subject, "fix a\u{1f}b");
        let rec = format!(
            "refs/heads/main\u{1f}{id}\u{1f}\u{1f}5 +0000\u{1f}Ann\u{1f}\u{1f}x\u{1e}y\u{1f}z\u{1e}\n"
        );
        assert_eq!(parse_for_each_ref(&rec).len(), 1);
    }

    #[test]
    fn name_status_keeps_the_first_record_per_path() {
        let ns = parse_name_status_z("M\0a\0D\0a\0A\0b\0");
        let paths: Vec<_> = ns.iter().map(|e| (e.path.as_str(), e.action())).collect();
        assert_eq!(paths, [("a", Action::Modified), ("b", Action::Added)]);
    }

    #[test]
    fn name_status_handles_a_huge_commit() {
        let out: String = (0..80_000).map(|i| format!("A\0dir/file{i}\0")).collect();
        assert_eq!(parse_name_status_z(&out).len(), 80_000);
    }

    #[test]
    fn repository_queries() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["tag", "-a", "v1", "-m", "release"]).unwrap();
        std::fs::rename(dir.path().join("a.txt"), dir.path().join("b.txt")).unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "rename"]).unwrap();
        git.run(["merge", "-q", "--no-ff", "-m", "noop", "HEAD"])
            .ok();

        let refs = repo.ref_infos().unwrap();
        let main = refs.iter().find(|r| r.short_name == "main").unwrap();
        assert_eq!(main.kind, RefType::Branch);
        assert_eq!(main.subject, "rename");
        let tag = refs.iter().find(|r| r.short_name == "v1").unwrap();
        assert_eq!(tag.kind, RefType::Tag);
        assert_eq!(tag.id, repo.log(&LogOptions::default()).unwrap()[1].id);

        let changes = repo.commit_changes("HEAD").unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "b.txt");
        assert_eq!(changes[0].old_path.as_deref(), Some("a.txt"));
        let root = repo.commit_changes("HEAD~1").unwrap();
        assert_eq!(root[0].action(), Action::Added);

        let reflog = repo.reflog("HEAD").unwrap();
        assert_eq!(reflog[0].action, "commit");
        assert!(repo.reflog("refs/stash").unwrap().is_empty());

        let ranged = repo
            .log(&LogOptions {
                range: Some("HEAD~1..HEAD".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(ranged.len(), 1);
        assert_eq!(ranged[0].subject, "rename");
        let no_merges = repo
            .log(&LogOptions {
                no_merges: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(no_merges.len(), 2);
    }
}

#[cfg(test)]
mod walk_filter_tests {
    use super::*;
    use crate::log::{RefLabel, Signature};

    fn e(id: &str, parents: &[&str], refs: &[(RefKind, &str)]) -> LogEntry {
        let sig = Signature {
            name: "A".into(),
            email: "a@x".into(),
            time: 0,
            offset: 0,
        };
        LogEntry {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: sig.clone(),
            committer: sig,
            subject: id.into(),
            message: id.into(),
            refs: refs
                .iter()
                .map(|(kind, name)| RefLabel {
                    kind: *kind,
                    name: (*name).into(),
                })
                .collect(),
        }
    }

    /// The working tree; HEAD `h` on main; a merge `m` of `a2` and the side
    /// branch `s2..s1`; `a1` is a fork point (`a2` and `s1` start there);
    /// `v1` tags `t`; `o` lists a parent outside the list.
    fn fixture() -> Vec<LogEntry> {
        vec![
            e("", &["h"], &[]),
            e("h", &["x"], &[(RefKind::CurrentBranch, "main")]),
            e("x", &["m"], &[]),
            e("m", &["a2", "s2"], &[]),
            e("s2", &["s1"], &[(RefKind::RemoteBranch, "origin/side")]),
            e("s1", &["a1"], &[]),
            e("a2", &["a1"], &[]),
            e("a1", &["t"], &[]),
            e("t", &["o"], &[(RefKind::Tag, "v1")]),
            e("o", &["outside"], &[]),
        ]
    }

    fn ids(v: &[LogEntry]) -> Vec<&str> {
        v.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn all_changes_nothing() {
        let (kept, graph) = show_filter(fixture(), ShowFilter::All, Some("h"), &|_| true);
        assert_eq!(kept, fixture());
        let want: Vec<Vec<String>> = fixture().into_iter().map(|e| e.parents).collect();
        assert_eq!(graph, want);
    }

    #[test]
    fn labeled_keeps_head_and_shown_labels() {
        let (kept, graph) = show_filter(fixture(), ShowFilter::Labeled, Some("h"), &|_| true);
        assert_eq!(ids(&kept), ["", "h", "s2", "t"]);
        assert_eq!(graph[1], ["t", "s2"], "through m, first parent first");
        assert_eq!(graph[2], ["t"]);
        assert_eq!(graph[3], ["outside"], "outside the list stays");
        assert_eq!(kept[1].parents, ["x"], "own parents unchanged");
        // Remote branches hidden in View > Labels: s2 goes.
        let (kept, graph) = show_filter(fixture(), ShowFilter::Labeled, Some("h"), &|k| {
            k != RefKind::RemoteBranch
        });
        assert_eq!(ids(&kept), ["", "h", "t"]);
        assert_eq!(graph[1], ["t"], "deduplicated");
    }

    #[test]
    fn compressed_also_keeps_merges_and_fork_points() {
        let (kept, graph) = show_filter(fixture(), ShowFilter::Compressed, Some("h"), &|_| true);
        assert_eq!(ids(&kept), ["", "h", "m", "s2", "a1", "t"]);
        assert_eq!(graph[0], ["h"]);
        assert_eq!(graph[1], ["m"]);
        assert_eq!(graph[2], ["a1", "s2"]);
        assert_eq!(graph[3], ["a1"]);
        assert_eq!(graph[4], ["t"]);
        assert_eq!(kept[2].parents, ["a2", "s2"]);
    }

    #[test]
    fn filter_fields_round_trip_their_bits() {
        for b in (0..=0xFFFFu32)
            .step_by(7)
            .chain([0, 0x20, 0x7CF, 0xFFFF, 0x1_0000])
        {
            assert_eq!(FilterFields::from_bits(b).bits(), b, "{b:#x}");
            assert_eq!(FilterFields::from_bits(b).toggled().bits(), !b & 0xFFFF);
        }
        let named = [
            (0x1, "messages"),
            (0x2, "paths"),
            (0x4, "authors"),
            (0x8, "sha1"),
            (0x40, "subject"),
            (0x80, "refnames"),
            (0x100, "emails"),
            (0x200, "notes"),
            (0x400, "tag_info"),
        ];
        for (bit, name) in named {
            let f = FilterFields::from_bits(bit);
            let on = [
                ("messages", f.messages),
                ("paths", f.paths),
                ("authors", f.authors),
                ("sha1", f.sha1),
                ("subject", f.subject),
                ("refnames", f.refnames),
                ("emails", f.emails),
                ("notes", f.notes),
                ("tag_info", f.tag_info),
            ];
            for (n, v) in on {
                assert_eq!(v, n == name, "{bit:#x} {n}");
            }
            assert_eq!(f.other_bits, 0);
        }
        assert_eq!(FilterFields::from_bits(0x20).other_bits, 0x20);
    }

    #[test]
    fn tag_text_parser() {
        let c = "c".repeat(40);
        let d = "d".repeat(40);
        let out = format!(
            "v1\u{1f}{c}\u{1f}Ann\u{1f}<ann@x>\u{1f}Release one\n\nnotes\n\u{1e}\n\
             light\u{1f}\u{1f}\u{1f}\u{1f}\u{1e}\n\
             v1.1\u{1f}{c}\u{1f}Bob\u{1f}<bob@x>\u{1f}Again\n\u{1e}\n\
             v2\u{1f}{d}\u{1f}Ann\u{1f}<ann@x>\u{1f}Two\u{1f}x\n\u{1e}\n"
        );
        let map = parse_tag_infos(&out);
        assert_eq!(map.len(), 2, "the lightweight tag is ignored");
        assert_eq!(
            map[&c],
            "tag v1\ntagger Ann <ann@x>\n\nRelease one\n\nnotes\n\ntag v1.1\ntagger Bob <bob@x>\n\nAgain"
        );
        assert_eq!(map[&d], "tag v2\ntagger Ann <ann@x>\n\nTwo\u{1f}x");
    }

    #[test]
    fn tag_info_matches_only_when_ticked() {
        let entry = e("abc", &[], &[]);
        let mut f = LogFilter {
            text: "release".into(),
            ..Default::default()
        };
        let m = f.matcher().unwrap().unwrap();
        assert!(!m.needs_tag_info());
        assert!(!m.matches(&entry, None, None, Some("tag v1\n\nRelease")));
        f.fields.tag_info = true;
        let m = f.matcher().unwrap().unwrap();
        assert!(m.needs_tag_info());
        assert!(m.matches(&entry, None, None, Some("tag v1\n\nRelease")));
        assert!(!m.matches(&entry, None, None, None));
    }

    #[test]
    fn tag_infos_from_a_repository() {
        let (_dir, repo) = crate::repo::tests::fixture();
        let git = repo.git();
        git.run(["tag", "light"]).unwrap();
        git.run(["tag", "-a", "v1", "-m", "Release one"]).unwrap();
        let head = repo.head_id().unwrap().unwrap();
        let map = repo.tag_infos().unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(
            map[&head],
            "tag v1\ntagger Test <test@example.com>\n\nRelease one"
        );
    }
}

#[cfg(test)]
mod reflog_selector_tests {
    use crate::repo::tests::fixture;

    #[test]
    fn stash_selectors_use_indices() {
        let (dir, repo) = fixture();
        for text in ["one\n", "two\n"] {
            std::fs::write(dir.path().join("a.txt"), text).unwrap();
            repo.git().run(["stash", "-q"]).unwrap();
        }
        let entries = repo.reflog("refs/stash").unwrap();
        let selectors: Vec<&str> = entries.iter().map(|e| e.selector.as_str()).collect();
        assert_eq!(selectors, ["refs/stash@{0}", "refs/stash@{1}"]);
        assert!(entries[0].time > 0);
    }
}
