//! The Log's revision-list columns (`CColumnManager` for the `logloglist`
//! container): which are shown, their order and widths, and the saved
//! `StatusColumns\logloglist*` values.

use std::collections::HashMap;
use std::sync::LazyLock;

use koopagit_core::log::{LogEntry, RefKind, RefLabel};

use koopagit_core::settings::Settings;

/// The revision list's columns, at upstream's indexes (GLLB:321-335).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogColumn {
    Graph,
    Rebase,
    Id,
    Hash,
    Actions,
    Message,
    Author,
    Date,
    Email,
    CommitName,
    CommitEmail,
    CommitDate,
    BugId,
    SvnRev,
}

/// The number of columns.
const COUNT: usize = 14;

impl LogColumn {
    pub const ALL: [LogColumn; COUNT] = [
        LogColumn::Graph,
        LogColumn::Rebase,
        LogColumn::Id,
        LogColumn::Hash,
        LogColumn::Actions,
        LogColumn::Message,
        LogColumn::Author,
        LogColumn::Date,
        LogColumn::Email,
        LogColumn::CommitName,
        LogColumn::CommitEmail,
        LogColumn::CommitDate,
        LogColumn::BugId,
        LogColumn::SvnRev,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(i: usize) -> Option<LogColumn> {
        Self::ALL.get(i).copied()
    }

    pub fn title(self) -> &'static str {
        match self {
            LogColumn::Graph => "Graph",
            LogColumn::Rebase => "REBASE",
            LogColumn::Id => "ID",
            LogColumn::Hash => "SHA-1",
            LogColumn::Actions => "Actions",
            LogColumn::Message => "Message",
            LogColumn::Author => "Author",
            LogColumn::Date => "Date",
            LogColumn::Email => "Email",
            LogColumn::CommitName => "Commit Name",
            LogColumn::CommitEmail => "Commit Email",
            LogColumn::CommitDate => "Commit Date",
            LogColumn::BugId => "Bug-ID",
            LogColumn::SvnRev => "SVN Rev",
        }
    }

    /// KoopaGit's width when none is saved, in px. Graph's comes from its
    /// lanes and Message takes what the others leave; their values here are
    /// only placeholders.
    pub fn default_width(self) -> u32 {
        match self {
            LogColumn::Graph => 64,
            LogColumn::Rebase | LogColumn::Id | LogColumn::Hash | LogColumn::BugId => 80,
            LogColumn::Actions => 90,
            LogColumn::Message => 100,
            LogColumn::Author | LogColumn::CommitName => 140,
            LogColumn::Date | LogColumn::CommitDate => 130,
            LogColumn::Email | LogColumn::CommitEmail => 180,
            LogColumn::SvnRev => 70,
        }
    }

    /// Graph and Message never have a saved width.
    fn sized(self) -> bool {
        !matches!(self, LogColumn::Graph | LogColumn::Message)
    }
}

/// Which columns can be shown in this Log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Availability {
    /// `bugtraq.url` or `bugtraq.logregex` is set.
    pub bug_id: bool,
    /// `<git dir>/svn/.metadata` exists.
    pub svn_rev: bool,
}

/// The saved value meaning "the default width".
const DEFAULT_WIDTH: u32 = 0x7FFF_FFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnState {
    /// All 14 indexes, in display order.
    order: Vec<usize>,
    /// Bit i set: the person wants column i shown.
    visible: u32,
    /// Saved width per index; `None` means the default width.
    widths: [Option<u32>; COUNT],
    available: Availability,
}

/// The settings key of `name` under `StatusColumns`.
fn key(name: &str) -> String {
    format!(r"StatusColumns\{name}")
}

impl ColumnState {
    pub const VERSION: u32 = 6;
    pub const DEFAULT_VISIBLE: u32 = 0x30F1;
    pub const MIN_WIDTH: u32 = 20;
    pub const MAX_WIDTH: u32 = 2000;

    pub fn defaults(available: Availability) -> ColumnState {
        ColumnState {
            order: (0..COUNT).collect(),
            visible: Self::DEFAULT_VISIBLE,
            widths: [None; COUNT],
            available,
        }
    }

    /// From the four values; any missing or malformed value, or a version
    /// other than 6, gives the defaults.
    pub fn parse(
        version: Option<u32>,
        visible: Option<u32>,
        widths: Option<&str>,
        order: Option<&str>,
        available: Availability,
    ) -> ColumnState {
        let parsed = (|| {
            if version != Some(Self::VERSION) {
                return None;
            }
            let visible = visible?;
            let widths = parse_widths(widths?)?;
            let order = parse_order(order?)?;
            Some(ColumnState {
                order,
                visible,
                widths,
                available,
            })
        })();
        parsed.unwrap_or_else(|| Self::defaults(available))
    }

    /// `(visible, widths, order)` as saved.
    pub fn serialize(&self) -> (u32, String, String) {
        let widths = LogColumn::ALL
            .iter()
            .map(|c| {
                let w = self.widths[c.index()]
                    .filter(|_| c.sized())
                    .unwrap_or(DEFAULT_WIDTH);
                format!("{w:08X}")
            })
            .collect();
        let order = self.order.iter().map(|i| format!("{i:02X}")).collect();
        (self.visible, widths, order)
    }

    pub fn read(settings: &Settings, available: Availability) -> ColumnState {
        let number = |name: &str| {
            settings
                .get(&key(name))
                .and_then(|v| v.trim().parse::<u32>().ok())
        };
        // Both versions must be 6.
        let version = match (number("Version"), number("logloglistVersion")) {
            (Some(a), Some(b)) if a == b => Some(a),
            _ => None,
        };
        Self::parse(
            version,
            number("logloglist"),
            settings.get(&key("logloglist_Width")),
            settings.get(&key("logloglist_Order")),
            available,
        )
    }

    pub fn write(&self, settings: &mut Settings) {
        let (visible, widths, order) = self.serialize();
        settings.set(&key("Version"), Self::VERSION);
        settings.set(&key("logloglistVersion"), Self::VERSION);
        settings.set(&key("logloglist"), visible);
        settings.set(&key("logloglist_Width"), widths);
        settings.set(&key("logloglist_Order"), order);
    }

    pub fn available(&self) -> Availability {
        self.available
    }

    /// A new availability (bugtraq read); the saved bits stay.
    pub fn set_available(&mut self, available: Availability) {
        self.available = available;
    }

    fn can_show(&self, column: LogColumn) -> bool {
        match column {
            LogColumn::Rebase | LogColumn::Id => false,
            LogColumn::BugId => self.available.bug_id,
            LogColumn::SvnRev => self.available.svn_rev,
            _ => true,
        }
    }

    pub fn is_shown(&self, column: LogColumn) -> bool {
        self.visible & (1 << column.index()) != 0 && self.can_show(column)
    }

    /// The width of `column`: saved, or its default.
    pub fn width(&self, column: LogColumn) -> u32 {
        self.widths[column.index()]
            .filter(|_| column.sized())
            .unwrap_or_else(|| column.default_width())
    }

    /// The columns drawn, in display order, with their widths.
    pub fn shown(&self) -> Vec<(LogColumn, u32)> {
        self.order
            .iter()
            .filter_map(|&i| LogColumn::from_index(i))
            .filter(|&c| self.is_shown(c))
            .map(|c| (c, self.width(c)))
            .collect()
    }

    /// The chooser's entries: every available column but Graph, in index order.
    pub fn choices(&self) -> Vec<(LogColumn, bool)> {
        LogColumn::ALL
            .iter()
            .filter(|&&c| c != LogColumn::Graph && self.can_show(c))
            .map(|&c| (c, self.is_shown(c)))
            .collect()
    }

    pub fn set_shown(&mut self, column: LogColumn, shown: bool) {
        if column == LogColumn::Graph {
            return;
        }
        let bit = 1 << column.index();
        if shown {
            self.visible |= bit;
        } else {
            self.visible &= !bit;
        }
    }

    /// Moves the shown column at display position `from` to `to`. Hidden
    /// columns keep their places.
    pub fn move_shown(&mut self, from: usize, to: usize) {
        let shown: Vec<usize> = self.shown().iter().map(|(c, _)| c.index()).collect();
        let Some(&moving) = shown.get(from) else {
            return;
        };
        if from == to {
            return;
        }
        self.order.retain(|&i| i != moving);
        let rest: Vec<usize> = shown.into_iter().filter(|&i| i != moving).collect();
        let at = match rest.get(to) {
            // Before the column that is at `to` once this one is gone.
            Some(&before) => self.order.iter().position(|&i| i == before),
            // At the end: after the last shown column.
            None => rest
                .last()
                .and_then(|&last| self.order.iter().position(|&i| i == last))
                .map(|p| p + 1),
        }
        .unwrap_or(self.order.len());
        self.order.insert(at, moving);
    }

    pub fn set_width(&mut self, column: LogColumn, width: u32) {
        if column.sized() {
            self.widths[column.index()] = Some(width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH));
        }
    }
}

/// 8 hex digits per index, in index order; `7FFFFFFF` is the default.
fn parse_widths(s: &str) -> Option<[Option<u32>; COUNT]> {
    let s = s.trim();
    if s.len() != 8 * COUNT || !s.is_ascii() {
        return None;
    }
    let mut widths = [None; COUNT];
    for (i, w) in widths.iter_mut().enumerate() {
        let v = u32::from_str_radix(&s[8 * i..8 * i + 8], 16).ok()?;
        let c = LogColumn::ALL[i];
        if v != DEFAULT_WIDTH && c.sized() {
            *w = Some(v.clamp(ColumnState::MIN_WIDTH, ColumnState::MAX_WIDTH));
        }
    }
    Some(widths)
}

/// 2 hex digits per index, in display order; missing indexes are appended
/// in index order.
fn parse_order(s: &str) -> Option<Vec<usize>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    let mut order: Vec<usize> = Vec::with_capacity(COUNT);
    for k in (0..s.len()).step_by(2) {
        let i = usize::from_str_radix(&s[k..k + 2], 16).ok()?;
        if i >= COUNT || order.contains(&i) {
            return None;
        }
        order.push(i);
    }
    for i in 0..COUNT {
        if !order.contains(&i) {
            order.push(i);
        }
    }
    Some(order)
}

/// The SVN Rev cell: the revision of the first `git-svn-id:` line of
/// `message`.
pub fn svn_rev(message: &str) -> String {
    static LONG: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*git-svn-id:\s+(.*)@(\d+)\s([a-f\d\-]+)$").expect("valid")
    });
    static SHORT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*git-svn-id:\s(\d+)@([a-f\d\-]+)$").expect("valid")
    });
    let lines = || message.lines().map(|l| l.trim_end_matches('\r'));
    lines()
        .find_map(|l| LONG.captures(l).map(|c| c[2].to_owned()))
        .or_else(|| lines().find_map(|l| SHORT.captures(l).map(|c| c[1].to_owned())))
        .unwrap_or_default()
}

/// The Message cell's text (GLLB `MessageDisplayStr`): the subject, or with
/// `full` (`FullCommitMessageOnLogLine`) the subject, a space and the rest of
/// the message with every line break as a space.
pub fn message_cell(e: &LogEntry, full: bool) -> String {
    let rest = e.message.split_once('\n').map_or("", |(_, rest)| rest);
    if !full || rest.trim().is_empty() {
        return e.subject.clone();
    }
    let rest = rest.replace(['\r', '\n'], " ");
    format!("{} {}", e.subject, rest.trim_end())
}

/// A local branch's upstream: the remote and its branch name.
pub type Upstreams = HashMap<String, (String, String)>;

/// The upstreams in `git for-each-ref --format=%(refname)%00%(upstream)
/// refs/heads` output: local branch name to remote and branch, for upstreams
/// under `refs/remotes/<one of remotes>/`.
pub fn parse_upstreams(out: &str, remotes: &[String]) -> Upstreams {
    let mut map = Upstreams::new();
    for line in out.lines() {
        let Some((local, upstream)) = line.split_once('\0') else {
            continue;
        };
        let (Some(local), Some(rest)) = (
            local.strip_prefix("refs/heads/"),
            upstream.strip_prefix("refs/remotes/"),
        ) else {
            continue;
        };
        // The longest remote name that prefixes the upstream.
        let found = remotes
            .iter()
            .filter_map(|r| {
                let branch = rest.strip_prefix(r.as_str())?.strip_prefix('/')?;
                Some((r, branch))
            })
            .max_by_key(|(r, _)| r.len());
        if let Some((remote, branch)) = found {
            map.insert(local.to_owned(), (remote.clone(), branch.to_owned()));
        }
    }
    map
}

/// One label chip of the Message cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipText {
    pub name: String,
    pub kind: RefKind,
    /// Drawn right after the chip before it, with no gap: a local branch's
    /// upstream.
    pub attached: bool,
}

/// The chips of one row: labels hidden by View > Labels dropped, and with
/// `symbolize` (`SymbolizeRefNames`, GLLB:1206-1283), each local branch
/// followed by its upstream when that points at the same commit.
pub fn ref_chips(
    refs: &[RefLabel],
    labels: crate::log::LabelFilter,
    symbolize: bool,
    upstreams: &Upstreams,
    single_remote: Option<&str>,
) -> Vec<ChipText> {
    let chip = |r: &RefLabel| ChipText {
        name: r.name.clone(),
        kind: r.kind,
        attached: false,
    };
    let shown = refs.iter().filter(|r| labels.shows(r.kind));
    if !symbolize {
        return shown.map(chip).collect();
    }
    let is_local = |k: RefKind| matches!(k, RefKind::CurrentBranch | RefKind::LocalBranch);
    // The remote labels a local branch of this row tracks.
    let mut attached: HashMap<&str, (&str, &str, &str)> = HashMap::new();
    if labels.shows(RefKind::RemoteBranch) {
        // Only a shown local label takes its upstream along.
        for r in refs
            .iter()
            .filter(|r| is_local(r.kind) && labels.shows(r.kind))
        {
            if let Some((remote, branch)) = upstreams.get(&r.name) {
                let full = format!("{remote}/{branch}");
                if let Some(t) = refs
                    .iter()
                    .find(|t| t.kind == RefKind::RemoteBranch && t.name == full)
                {
                    attached.insert(&t.name, (&r.name, remote, branch));
                }
            }
        }
    }
    let mut out = Vec::new();
    for r in shown {
        match r.kind {
            RefKind::RemoteBranch if attached.contains_key(r.name.as_str()) => {}
            RefKind::RemoteBranch => {
                let name = match single_remote
                    .and_then(|s| r.name.strip_prefix(s))
                    .and_then(|rest| rest.strip_prefix('/'))
                {
                    Some(branch) => format!("↑/{branch}"),
                    None => r.name.clone(),
                };
                out.push(ChipText {
                    name,
                    kind: r.kind,
                    attached: false,
                });
            }
            k if is_local(k) => {
                out.push(chip(r));
                if let Some((_, remote, branch)) = attached.values().find(|(l, _, _)| *l == r.name)
                {
                    let only = single_remote == Some(*remote);
                    let left = if only { "↑" } else { remote };
                    let right = if *branch == r.name { "≡" } else { branch };
                    out.push(ChipText {
                        name: format!("{left}/{right}"),
                        kind: RefKind::RemoteBranch,
                        attached: true,
                    });
                }
            }
            _ => out.push(chip(r)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::LabelFilter;
    use koopagit_core::log::Signature;

    fn entry(message: &str) -> LogEntry {
        let sig = Signature {
            name: "A".into(),
            email: "a@x".into(),
            time: 0,
            offset: 0,
        };
        LogEntry {
            id: "1".into(),
            parents: Vec::new(),
            author: sig.clone(),
            committer: sig,
            subject: message.lines().next().unwrap_or("").into(),
            message: message.into(),
            refs: Vec::new(),
        }
    }

    #[test]
    fn message_cells() {
        let e = entry("Subject\n");
        assert_eq!(message_cell(&e, false), "Subject");
        assert_eq!(message_cell(&e, true), "Subject");
        let e = entry("Subject\n\n  \n");
        assert_eq!(message_cell(&e, true), "Subject");
        let e = entry("Subject\r\n\r\nBody\r\n");
        assert_eq!(message_cell(&e, true), "Subject   Body");
        let e = entry("Subject\n\nBody one\r\nBody two\n\n");
        assert_eq!(message_cell(&e, false), "Subject");
        assert_eq!(message_cell(&e, true), "Subject  Body one  Body two");
    }

    fn label(kind: RefKind, name: &str) -> RefLabel {
        RefLabel {
            kind,
            name: name.into(),
        }
    }

    fn names(chips: &[ChipText]) -> Vec<(String, bool)> {
        chips.iter().map(|c| (c.name.clone(), c.attached)).collect()
    }

    fn up(pairs: &[(&str, &str, &str)]) -> Upstreams {
        pairs
            .iter()
            .map(|(l, r, b)| (l.to_string(), (r.to_string(), b.to_string())))
            .collect()
    }

    #[test]
    fn upstreams_parse() {
        let out = "refs/heads/main\0refs/remotes/origin/main\n\
                   refs/heads/x\0\n\
                   refs/heads/y\0refs/heads/main\n\
                   refs/heads/z\0refs/remotes/my/fork/dev\n";
        let remotes = vec!["my".to_owned(), "my/fork".to_owned(), "origin".to_owned()];
        assert_eq!(
            parse_upstreams(out, &remotes),
            up(&[("main", "origin", "main"), ("z", "my/fork", "dev")])
        );
    }

    #[test]
    fn chips_symbolized() {
        use RefKind::*;
        let refs = vec![
            label(CurrentBranch, "main"),
            label(Tag, "v1"),
            label(RemoteBranch, "origin/main"),
            label(LocalBranch, "topic"),
            label(RemoteBranch, "origin/feature"),
            label(RemoteBranch, "origin/other"),
        ];
        let ups = up(&[("main", "origin", "main"), ("topic", "origin", "feature")]);
        let all = LabelFilter::ALL;
        // Off: today's chips.
        assert_eq!(
            names(&ref_chips(&refs, all, false, &ups, Some("origin"))),
            [
                ("main", false),
                ("v1", false),
                ("origin/main", false),
                ("topic", false),
                ("origin/feature", false),
                ("origin/other", false)
            ]
            .map(|(n, a)| (n.to_owned(), a))
        );
        // One remote: the same name and another branch name.
        assert_eq!(
            names(&ref_chips(&refs, all, true, &ups, Some("origin"))),
            [
                ("main", false),
                ("↑/≡", true),
                ("v1", false),
                ("topic", false),
                ("↑/feature", true),
                ("↑/other", false)
            ]
            .map(|(n, a)| (n.to_owned(), a))
        );
        // Two remotes.
        assert_eq!(
            names(&ref_chips(&refs, all, true, &ups, None)),
            [
                ("main", false),
                ("origin/≡", true),
                ("v1", false),
                ("topic", false),
                ("origin/feature", true),
                ("origin/other", false)
            ]
            .map(|(n, a)| (n.to_owned(), a))
        );
        // The upstream at another commit: not a label of this row.
        let refs2 = vec![label(LocalBranch, "main"), label(RemoteBranch, "origin/x")];
        assert_eq!(
            names(&ref_chips(&refs2, all, true, &ups, Some("origin"))),
            [("main", false), ("↑/x", false)].map(|(n, a)| (n.to_owned(), a))
        );
        // Remote labels hidden.
        let no_remote = LabelFilter {
            remote: false,
            ..all
        };
        assert_eq!(
            names(&ref_chips(&refs, no_remote, true, &ups, Some("origin"))),
            [("main", false), ("v1", false), ("topic", false)].map(|(n, a)| (n.to_owned(), a))
        );
        // Local labels hidden: their upstreams are shown on their own.
        let no_local = LabelFilter {
            local: false,
            ..all
        };
        assert_eq!(
            names(&ref_chips(&refs, no_local, true, &ups, Some("origin"))),
            [
                ("v1", false),
                ("↑/main", false),
                ("↑/feature", false),
                ("↑/other", false)
            ]
            .map(|(n, a)| (n.to_owned(), a))
        );
        // The attached chip is a remote branch.
        let chips = ref_chips(&refs, all, true, &ups, Some("origin"));
        assert_eq!(chips[1].kind, RemoteBranch);
    }

    const NONE: Availability = Availability {
        bug_id: false,
        svn_rev: false,
    };
    const ALL: Availability = Availability {
        bug_id: true,
        svn_rev: true,
    };

    fn ids(cs: &ColumnState) -> Vec<usize> {
        cs.shown().iter().map(|(c, _)| c.index()).collect()
    }

    #[test]
    fn defaults_with_and_without_bug_id_and_svn_rev() {
        assert_eq!(ids(&ColumnState::defaults(NONE)), [0, 4, 5, 6, 7]);
        assert_eq!(ids(&ColumnState::defaults(ALL)), [0, 4, 5, 6, 7, 12, 13]);
        let svn = Availability {
            bug_id: false,
            svn_rev: true,
        };
        assert_eq!(ids(&ColumnState::defaults(svn)), [0, 4, 5, 6, 7, 13]);
        let d = ColumnState::defaults(NONE);
        assert_eq!(d.width(LogColumn::Date), 130);
        assert_eq!(d.width(LogColumn::Hash), 80);
    }

    const WIDTHS: &str = "7FFFFFFF7FFFFFFF7FFFFFFF000000507FFFFFFF7FFFFFFF0000009600000082\
                          7FFFFFFF7FFFFFFF7FFFFFFF7FFFFFFF7FFFFFFF7FFFFFFF";
    const ORDER: &str = "0001020307040506080A090B0C0D";

    #[test]
    fn parses_upstreams_strings_and_writes_them_back() {
        let cs = ColumnState::parse(Some(6), Some(0x30F9), Some(WIDTHS), Some(ORDER), NONE);
        assert_eq!(ids(&cs), [0, 3, 7, 4, 5, 6]);
        assert_eq!(cs.width(LogColumn::Hash), 0x50);
        assert_eq!(cs.width(LogColumn::Author), 150);
        assert_eq!(
            cs.serialize(),
            (0x30F9, WIDTHS.to_owned(), ORDER.to_owned())
        );
        // Graph and Message are written as the default.
        let mut cs = cs;
        cs.set_width(LogColumn::Message, 500);
        cs.set_width(LogColumn::Graph, 500);
        assert_eq!(cs.serialize().1, WIDTHS);
    }

    #[test]
    fn wrong_or_malformed_values_give_the_defaults() {
        let d = ColumnState::defaults(NONE);
        let p = |v, vis, w, o| ColumnState::parse(v, vis, w, o, NONE);
        assert_eq!(p(Some(5), Some(1), Some(WIDTHS), Some(ORDER)), d);
        assert_eq!(p(None, Some(1), Some(WIDTHS), Some(ORDER)), d);
        assert_eq!(p(Some(6), None, Some(WIDTHS), Some(ORDER)), d);
        assert_eq!(p(Some(6), Some(1), Some(&WIDTHS[..100]), Some(ORDER)), d);
        let bad_hex = WIDTHS.replacen('7', "Z", 1);
        assert_eq!(p(Some(6), Some(1), Some(&bad_hex), Some(ORDER)), d);
        assert_eq!(p(Some(6), Some(1), Some(WIDTHS), Some("000")), d);
        assert_eq!(p(Some(6), Some(1), Some(WIDTHS), Some("0000")), d);
        assert_eq!(p(Some(6), Some(1), Some(WIDTHS), Some("0E")), d);
        assert_eq!(p(Some(6), Some(1), Some(WIDTHS), Some("0G")), d);
        assert_eq!(p(Some(6), Some(1), Some(WIDTHS), None), d);
    }

    #[test]
    fn an_order_missing_indexes_gets_them_appended() {
        let cs = ColumnState::parse(Some(6), Some(0x30F1), Some(WIDTHS), Some("0705"), NONE);
        assert_eq!(ids(&cs), [7, 5, 0, 4, 6]);
        assert_eq!(
            cs.serialize().2,
            "07050001020304060809 0A0B0C0D".replace(' ', "")
        );
    }

    #[test]
    fn move_shown_keeps_hidden_columns_in_place() {
        let mut cs = ColumnState::defaults(NONE);
        // Shown: Graph, Actions, Message, Author, Date; Rebase, ID and SHA-1
        // are hidden between Graph and Actions.
        cs.move_shown(4, 1);
        assert_eq!(ids(&cs), [0, 7, 4, 5, 6]);
        assert_eq!(cs.serialize().2, "000102030704050608090A0B0C0D");
        cs.move_shown(1, 4);
        assert_eq!(ids(&cs), [0, 4, 5, 6, 7]);
        assert_eq!(cs.serialize().2, "000102030405060708090A0B0C0D");
        cs.move_shown(0, 2);
        assert_eq!(ids(&cs), [4, 5, 0, 6, 7]);
        // Out of range does nothing.
        let before = cs.clone();
        cs.move_shown(9, 0);
        assert_eq!(cs, before);
    }

    #[test]
    fn graph_cannot_be_hidden_and_unavailable_columns_keep_their_bit() {
        let mut cs = ColumnState::defaults(NONE);
        cs.set_shown(LogColumn::Graph, false);
        assert!(cs.is_shown(LogColumn::Graph));
        cs.set_shown(LogColumn::Message, false);
        assert!(!cs.is_shown(LogColumn::Message));
        // Bug-ID is wanted but not available, so not shown; its bit stays.
        assert!(!cs.is_shown(LogColumn::BugId));
        assert_eq!(cs.serialize().0 & (1 << 12), 1 << 12);
        cs.set_available(ALL);
        assert!(cs.is_shown(LogColumn::BugId));
        // Rebase and ID are never shown.
        cs.set_shown(LogColumn::Rebase, true);
        assert!(!cs.is_shown(LogColumn::Rebase));
    }

    #[test]
    fn choices_list_available_columns_without_graph() {
        let cs = ColumnState::defaults(NONE);
        let choices: Vec<(usize, bool)> =
            cs.choices().iter().map(|(c, s)| (c.index(), *s)).collect();
        assert_eq!(
            choices,
            [
                (3, false),
                (4, true),
                (5, true),
                (6, true),
                (7, true),
                (8, false),
                (9, false),
                (10, false),
                (11, false)
            ]
        );
        let all = ColumnState::defaults(ALL).choices();
        assert_eq!(
            all.last().map(|(c, s)| (*c, *s)),
            Some((LogColumn::SvnRev, true))
        );
    }

    #[test]
    fn set_width_clamps() {
        let mut cs = ColumnState::defaults(NONE);
        cs.set_width(LogColumn::Date, 5);
        assert_eq!(cs.width(LogColumn::Date), 20);
        cs.set_width(LogColumn::Date, 5000);
        assert_eq!(cs.width(LogColumn::Date), 2000);
        cs.set_width(LogColumn::Date, 222);
        assert_eq!(cs.width(LogColumn::Date), 222);
    }

    #[test]
    fn reads_and_writes_settings() {
        let mut s = Settings::default();
        assert_eq!(ColumnState::read(&s, NONE), ColumnState::defaults(NONE));
        let mut cs = ColumnState::defaults(NONE);
        cs.set_shown(LogColumn::Author, false);
        cs.set_width(LogColumn::Date, 200);
        cs.write(&mut s);
        assert_eq!(s.get(r"StatusColumns\Version"), Some("6"));
        assert_eq!(s.get(r"StatusColumns\logloglistVersion"), Some("6"));
        assert_eq!(s.get(r"StatusColumns\logloglist"), Some("12465"));
        assert_eq!(ColumnState::read(&s, NONE), cs);
        s.set(r"StatusColumns\logloglistVersion", 5);
        assert_eq!(ColumnState::read(&s, NONE), ColumnState::defaults(NONE));
    }

    #[test]
    fn svn_revision_of_a_message() {
        assert_eq!(
            svn_rev(
                "Fix\n\ngit-svn-id: https://svn.example.com/repo/trunk@1234 \
                 6a3b2c1d-0000-1111-2222-333344445555\n"
            ),
            "1234"
        );
        assert_eq!(
            svn_rev("Fix\r\n git-svn-id: 42@6a3b2c1d-0000-1111-2222-333344445555\r\n"),
            "42"
        );
        assert_eq!(svn_rev("Fix\n\nno id here"), "");
    }
}
