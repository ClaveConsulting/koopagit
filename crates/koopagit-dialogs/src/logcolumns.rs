//! The Log's revision-list columns (`CColumnManager` for the `logloglist`
//! container): which are shown, their order and widths, and the saved
//! `StatusColumns\logloglist*` values.

use std::sync::LazyLock;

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

#[cfg(test)]
mod tests {
    use super::*;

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
