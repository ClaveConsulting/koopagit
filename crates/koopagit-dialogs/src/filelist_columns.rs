//! The file list's columns, their saved layout and the header-click sort
//! (`CGitStatusListCtrl`'s `ColumnManager` and `OnHdnItemclick`,
//! spec-dialogs §3.1 and §3.6). Pure logic: no Slint, no git.

use std::cmp::Ordering;
use std::collections::HashMap;

use koopagit_core::settings::Settings;

use crate::filelist::{Item, path_text};

/// The columns, numbered as upstream's column indexes and mask bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Path = 0,
    Filename = 1,
    Extension = 2,
    Status = 3,
    LinesAdded = 4,
    LinesRemoved = 5,
    LastModified = 6,
    Size = 7,
    LfsLockOwner = 8,
}

/// Number of columns.
pub const COUNT: usize = 9;

impl Column {
    pub const ALL: [Column; COUNT] = [
        Column::Path,
        Column::Filename,
        Column::Extension,
        Column::Status,
        Column::LinesAdded,
        Column::LinesRemoved,
        Column::LastModified,
        Column::Size,
        Column::LfsLockOwner,
    ];

    pub fn from_id(id: i32) -> Option<Column> {
        usize::try_from(id)
            .ok()
            .and_then(|i| Column::ALL.get(i).copied())
    }

    pub fn id(self) -> i32 {
        self as i32
    }

    pub fn bit(self) -> u32 {
        1 << (self as u32)
    }

    /// §3.1's label.
    pub fn title(self) -> &'static str {
        match self {
            Column::Path => "Path",
            Column::Filename => "Filename",
            Column::Extension => "Extension",
            Column::Status => "Status",
            Column::LinesAdded => "Lines added",
            Column::LinesRemoved => "Lines removed",
            Column::LastModified => "Last Modified",
            Column::Size => "Size",
            Column::LfsLockOwner => "LFS Lock Owner",
        }
    }

    /// Right-aligned cells (numbers).
    pub fn right(self) -> bool {
        matches!(
            self,
            Column::LinesAdded | Column::LinesRemoved | Column::Size
        )
    }

    /// Default width in logical pixels; Path has none (it fills the rest).
    pub fn default_width(self) -> u32 {
        match self {
            Column::Path => 0,
            Column::Filename => 140,
            Column::Extension => 70,
            Column::Status => 90,
            Column::LinesAdded => 80,
            Column::LinesRemoved => 90,
            Column::LastModified => 120,
            Column::Size => 80,
            Column::LfsLockOwner => 120,
        }
    }
}

/// Bits of every column.
pub const ALL_COLUMNS: u32 = (1 << COUNT) - 1;
const STD: u32 = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5);

/// One dialog's `Init` arguments: the settings container, the default and
/// the allowed columns (Path is added to both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnConfig {
    /// `None`: no column chooser and nothing saved (Changed Files).
    pub key: Option<&'static str>,
    pub default: u32,
    pub allowed: u32,
}

impl ColumnConfig {
    pub const COMMIT: ColumnConfig = ColumnConfig {
        key: Some("CommitDlg"),
        default: STD,
        allowed: ALL_COLUMNS,
    };
    pub const ADD: ColumnConfig = ColumnConfig {
        key: Some("AddDlg"),
        default: 1 << 2,
        allowed: (1 << 2) | (1 << 6) | (1 << 7),
    };
    pub const REVERT: ColumnConfig = ColumnConfig {
        key: Some("RevertDlg"),
        default: STD,
        allowed: ALL_COLUMNS,
    };
    pub const RESOLVE: ColumnConfig = ColumnConfig {
        key: Some("ResolveDlg"),
        default: 1 << 2,
        allowed: ALL_COLUMNS,
    };
    pub const CHANGED: ColumnConfig = ColumnConfig {
        key: Some("ChangedDlg"),
        default: STD | (1 << 6),
        allowed: ALL_COLUMNS,
    };
    pub const LOG: ColumnConfig = ColumnConfig {
        key: Some("LogDlg"),
        default: STD,
        allowed: STD,
    };
    pub const IN_SYNC: ColumnConfig = ColumnConfig {
        key: Some("InSyncDlg"),
        default: STD,
        allowed: STD,
    };
    pub const OUT_SYNC: ColumnConfig = ColumnConfig {
        key: Some("OutSyncDlg"),
        default: STD,
        allowed: STD,
    };
    /// Changed Files: File, Extension, Action and the line counts, fixed.
    pub const FILE_DIFF: ColumnConfig = ColumnConfig {
        key: None,
        default: STD,
        allowed: STD,
    };
}

/// `ColumnManager`'s settings version.
const VERSION: u32 = 7;
/// A width the user never set (`%08X` of `0x7FFFFFFF`).
const UNSET: u32 = 0x7FFF_FFFF;
pub const MIN_WIDTH: u32 = 30;
pub const MAX_WIDTH: u32 = 1000;

/// The visible columns and their widths for one list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnLayout {
    config: ColumnConfig,
    allowed: u32,
    visible: u32,
    /// `None`: the default width.
    widths: [Option<u32>; COUNT],
}

impl ColumnLayout {
    /// The defaults of `config`; LFS Lock Owner is allowed only with `uses_lfs`.
    pub fn new(config: ColumnConfig, uses_lfs: bool) -> Self {
        let mut allowed = config.allowed | Column::Path.bit();
        if !uses_lfs {
            allowed &= !Column::LfsLockOwner.bit();
        }
        let mut l = ColumnLayout {
            config,
            allowed,
            visible: 0,
            widths: [None; COUNT],
        };
        l.reset();
        l
    }

    /// Reads `StatusColumns\<key>` and `_Width` when `<key>Version` is 7.
    pub fn load(settings: &Settings, config: ColumnConfig, uses_lfs: bool) -> Self {
        let mut l = ColumnLayout::new(config, uses_lfs);
        let Some(key) = config.key else { return l };
        let base = format!(r"StatusColumns\{key}");
        if settings.dword(&format!("{base}Version"), 0) != VERSION {
            return l;
        }
        if let Some(mask) = settings
            .get(&base)
            .and_then(|v| v.trim().parse::<u32>().ok())
        {
            l.visible = l.limit(mask);
        }
        if let Some(w) = settings.get(&format!("{base}_Width")) {
            l.widths = parse_widths(w).unwrap_or([None; COUNT]);
        }
        l
    }

    /// Writes the mask, the widths and the version (no `_Order`: KoopaGit
    /// keeps the upstream column order).
    pub fn save(&self, settings: &mut Settings) {
        let Some(key) = self.config.key else { return };
        let base = format!(r"StatusColumns\{key}");
        settings.set(&base, self.visible);
        let widths: String = self
            .widths
            .iter()
            .map(|w| format!("{:08X}", w.unwrap_or(UNSET)))
            .collect();
        settings.set(&format!("{base}_Width"), widths);
        settings.set(&format!("{base}Version"), VERSION);
    }

    fn limit(&self, mask: u32) -> u32 {
        (mask & self.allowed) | Column::Path.bit()
    }

    pub fn config(&self) -> ColumnConfig {
        self.config
    }

    pub fn visible_mask(&self) -> u32 {
        self.visible
    }

    pub fn is_visible(&self, c: Column) -> bool {
        self.visible & c.bit() != 0
    }

    /// Whether the chooser lists `c` (never Path).
    pub fn is_allowed(&self, c: Column) -> bool {
        c != Column::Path && self.allowed & c.bit() != 0
    }

    pub fn width(&self, c: Column) -> u32 {
        self.widths[c as usize].unwrap_or_else(|| c.default_width())
    }

    /// Shows or hides `c`; Path and columns not allowed do not change.
    pub fn toggle(&mut self, c: Column) {
        if self.is_allowed(c) {
            self.visible ^= c.bit();
        }
    }

    /// Back to the default columns and widths.
    pub fn reset(&mut self) {
        self.visible = self.limit(self.config.default);
        self.widths = [None; COUNT];
    }

    pub fn set_width(&mut self, c: Column, px: u32) {
        if c != Column::Path {
            self.widths[c as usize] = Some(px.clamp(MIN_WIDTH, MAX_WIDTH));
        }
    }
}

/// Nine `%08X` widths; anything else is ignored as a whole.
fn parse_widths(s: &str) -> Option<[Option<u32>; COUNT]> {
    let s = s.trim();
    if s.len() != COUNT * 8 || !s.is_ascii() {
        return None;
    }
    let mut out = [None; COUNT];
    for (i, w) in out.iter_mut().enumerate() {
        let v = u32::from_str_radix(&s[i * 8..i * 8 + 8], 16).ok()?;
        *w = (v != UNSET).then(|| v.clamp(MIN_WIDTH, MAX_WIDTH));
    }
    Some(out)
}

/// The list's sort: which column, and which direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortKey {
    pub column: Column,
    pub ascending: bool,
}

/// The sort of a plain list (Repository Browser, Worktree List): the
/// clicked column's index in the header and the direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListSort {
    pub column: i32,
    pub ascending: bool,
}

impl ListSort {
    /// A header click, as `click`.
    pub fn click(current: Option<ListSort>, column: i32) -> ListSort {
        match current {
            Some(k) if k.column == column => ListSort {
                column,
                ascending: !k.ascending,
            },
            _ => ListSort {
                column,
                ascending: true,
            },
        }
    }
}

/// A header click: the same column flips, another column starts ascending.
pub fn click(current: Option<SortKey>, column: Column) -> SortKey {
    match current {
        Some(k) if k.column == column => SortKey {
            column,
            ascending: !k.ascending,
        },
        _ => SortKey {
            column,
            ascending: true,
        },
    }
}

/// `StrCmpLogicalW`-like: case does not matter, and runs of digits compare
/// by their number ("file2" before "file10").
pub fn logical_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (mt, nt) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let o = mt.len().cmp(&nt.len()).then_with(|| mt.cmp(nt));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// One cell's sort value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Text(String),
    Num(i64),
}

impl Value {
    fn cmp(&self, other: &Value) -> Ordering {
        match (self, other) {
            (Value::Text(a), Value::Text(b)) => logical_cmp(a, b),
            (Value::Num(a), Value::Num(b)) => a.cmp(b),
            (Value::Text(_), Value::Num(_)) => Ordering::Less,
            (Value::Num(_), Value::Text(_)) => Ordering::Greater,
        }
    }
}

/// `CSorter::A2L`: no value is -2, below every count. KoopaGit's status
/// list reads a binary file's "-" as 0, the text its cell shows.
fn line_value(numstat: &HashMap<String, (u32, u32)>, path: &str, added: bool) -> i64 {
    match numstat.get(path) {
        Some(&(a, d)) => i64::from(if added { a } else { d }),
        None => -2,
    }
}

fn value(item: &Item, numstat: &HashMap<String, (u32, u32)>, c: Column) -> Value {
    let path = &item.entry.path;
    match c {
        Column::Path => Value::Text(path_text(&item.entry)),
        Column::Filename => Value::Text(path.rsplit('/').next().unwrap_or(path).to_owned()),
        Column::Extension => Value::Text(crate::filelist::extension(path)),
        Column::Status => Value::Text(item.entry.action().name().to_owned()),
        Column::LinesAdded => Value::Num(line_value(numstat, path, true)),
        Column::LinesRemoved => Value::Num(line_value(numstat, path, false)),
        Column::LastModified => Value::Num(item.meta.mtime.unwrap_or(i64::MIN)),
        Column::Size => Value::Num(item.meta.size.map_or(-1, |s| s.min(i64::MAX as u64) as i64)),
        Column::LfsLockOwner => Value::Text(item.meta.lfs_owner.clone().unwrap_or_default()),
    }
}

/// The order of `items` under `key`, as old indexes. One key per item, one
/// stable sort: ties on any column but Path compare the path, the direction
/// reverses the whole comparison, and a full tie keeps the load order.
pub fn sort_order(
    items: &[Item],
    numstat: &HashMap<String, (u32, u32)>,
    key: SortKey,
) -> Vec<usize> {
    let keys: Vec<(Value, String)> = items
        .iter()
        .map(|i| (value(i, numstat, key.column), path_text(&i.entry)))
        .collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        let (va, pa) = &keys[a];
        let (vb, pb) = &keys[b];
        let o = va.cmp(vb).then_with(|| {
            if key.column == Column::Path {
                Ordering::Equal
            } else {
                logical_cmp(pa, pb)
            }
        });
        if key.ascending { o } else { o.reverse() }
    });
    order
}

/// Reorders `v` so that its element `i` is the old `v[order[i]]`.
pub fn apply_order<T>(v: &mut Vec<T>, order: &[usize]) {
    if order.len() != v.len() {
        return;
    }
    let mut old: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    v.extend(order.iter().filter_map(|&i| old[i].take()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filelist::FileMeta;
    use koopagit_core::status::{Action, StatusEntry};

    fn item(path: &str, a: Action) -> Item {
        Item {
            entry: StatusEntry {
                path: path.into(),
                old_path: None,
                staged: None,
                unstaged: Some(a),
            },
            checked: false,
            is_dir: false,
            parent_no: 0,
            staging: None,
            meta: FileMeta::default(),
        }
    }

    #[test]
    fn layout_round_trips_through_settings() {
        let mut s = Settings::default();
        let mut l = ColumnLayout::load(&s, ColumnConfig::CHANGED, true);
        assert_eq!(l.visible_mask(), 0b0111_1101);
        l.toggle(Column::Size);
        l.toggle(Column::Extension);
        l.set_width(Column::Status, 5);
        l.set_width(Column::Size, 2000);
        l.save(&mut s);
        assert_eq!(s.get(r"StatusColumns\ChangedDlgVersion"), Some("7"));
        assert_eq!(s.get(r"StatusColumns\ChangedDlg"), Some("249"));
        assert_eq!(
            s.get(r"StatusColumns\ChangedDlg_Width"),
            Some("7FFFFFFF7FFFFFFF7FFFFFFF0000001E7FFFFFFF7FFFFFFF7FFFFFFF000003E87FFFFFFF")
        );
        assert_eq!(s.get(r"StatusColumns\ChangedDlg_Order"), None);
        let back = ColumnLayout::load(&s, ColumnConfig::CHANGED, true);
        assert_eq!(back, l);
        assert_eq!(back.width(Column::Status), 30);
        assert_eq!(back.width(Column::Size), 1000);
        assert_eq!(back.width(Column::Filename), 140);
    }

    #[test]
    fn bad_version_or_widths_give_defaults() {
        let mut s = Settings::default();
        s.set(r"StatusColumns\CommitDlg", 0x1FF);
        s.set(r"StatusColumns\CommitDlgVersion", 6);
        let l = ColumnLayout::load(&s, ColumnConfig::COMMIT, true);
        assert_eq!(l, ColumnLayout::new(ColumnConfig::COMMIT, true));
        s.set(r"StatusColumns\CommitDlgVersion", 7);
        s.set(r"StatusColumns\CommitDlg_Width", "00000050");
        let l = ColumnLayout::load(&s, ColumnConfig::COMMIT, true);
        assert_eq!(l.visible_mask(), 0x1FF);
        assert_eq!(l.width(Column::Extension), 70);
    }

    #[test]
    fn allowed_mask_limits_visible() {
        let mut s = Settings::default();
        s.set(r"StatusColumns\LogDlgVersion", 7);
        s.set(r"StatusColumns\LogDlg", 0x1FE);
        let l = ColumnLayout::load(&s, ColumnConfig::LOG, true);
        assert_eq!(l.visible_mask(), STD | 1);
        assert!(l.is_visible(Column::Path));
        let mut l = ColumnLayout::new(ColumnConfig::COMMIT, false);
        assert!(!l.is_allowed(Column::LfsLockOwner));
        l.toggle(Column::LfsLockOwner);
        l.toggle(Column::Path);
        assert!(!l.is_visible(Column::LfsLockOwner));
        assert!(l.is_visible(Column::Path));
        assert!(!l.is_allowed(Column::Path));
        assert!(ColumnLayout::new(ColumnConfig::COMMIT, true).is_allowed(Column::LfsLockOwner));
        let add = ColumnLayout::new(ColumnConfig::ADD, true);
        assert_eq!(add.visible_mask(), 0b101);
        assert!(!add.is_allowed(Column::Status));
        l.toggle(Column::Size);
        l.set_width(Column::Size, 200);
        l.reset();
        assert_eq!(l, ColumnLayout::new(ColumnConfig::COMMIT, false));
    }

    #[test]
    fn click_flips_same_column() {
        let k = click(None, Column::Size);
        assert!(k.ascending);
        let k = click(Some(k), Column::Size);
        assert!(!k.ascending);
        let k = click(Some(k), Column::Path);
        assert_eq!(
            k,
            SortKey {
                column: Column::Path,
                ascending: true
            }
        );
    }

    #[test]
    fn logical_compare() {
        assert_eq!(logical_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(logical_cmp("File", "file"), Ordering::Equal);
        assert_eq!(logical_cmp("a", "B"), Ordering::Less);
        assert_eq!(logical_cmp("x01", "x1"), Ordering::Equal);
        assert_eq!(logical_cmp("ab", "a"), Ordering::Greater);
    }

    fn paths(items: &[Item], order: &[usize]) -> Vec<String> {
        order.iter().map(|&i| items[i].entry.path.clone()).collect()
    }

    #[test]
    fn sort_order_per_column() {
        let mut items = vec![
            item("b/file10.rs", Action::Modified),
            item("a/file2.txt", Action::Added),
            item("c/bin.dat", Action::Modified),
            item("d/new.rs", Action::Unversioned),
        ];
        items[0].meta.mtime = Some(200);
        items[1].meta.mtime = Some(100);
        items[0].meta.size = Some(9 * 1024);
        items[1].meta.size = Some(10 * 1024);
        items[2].meta.size = Some(0);
        let numstat: HashMap<String, (u32, u32)> = [
            ("b/file10.rs".to_owned(), (5, 1)),
            ("a/file2.txt".to_owned(), (5, 0)),
        ]
        .into_iter()
        .collect();
        let up = |c| SortKey {
            column: c,
            ascending: true,
        };
        let down = |c| SortKey {
            column: c,
            ascending: false,
        };
        let by = |k| paths(&items, &sort_order(&items, &numstat, k));
        assert_eq!(
            by(up(Column::Filename)),
            ["c/bin.dat", "a/file2.txt", "b/file10.rs", "d/new.rs"]
        );
        // Ties on the count break by path; no numstat (-2) is lowest.
        assert_eq!(
            by(up(Column::LinesAdded)),
            ["c/bin.dat", "d/new.rs", "a/file2.txt", "b/file10.rs"]
        );
        assert_eq!(
            by(down(Column::LinesAdded)),
            ["b/file10.rs", "a/file2.txt", "d/new.rs", "c/bin.dat"]
        );
        assert_eq!(
            by(up(Column::Size)),
            ["d/new.rs", "c/bin.dat", "b/file10.rs", "a/file2.txt"]
        );
        assert_eq!(
            by(up(Column::LastModified)),
            ["c/bin.dat", "d/new.rs", "a/file2.txt", "b/file10.rs"]
        );
        assert_eq!(
            by(up(Column::Status)),
            ["a/file2.txt", "b/file10.rs", "c/bin.dat", "d/new.rs"]
        );
        assert_eq!(
            by(down(Column::Path)),
            ["d/new.rs", "c/bin.dat", "b/file10.rs", "a/file2.txt"]
        );
    }

    #[test]
    fn binary_above_empty_and_stable_ties() {
        let items = vec![
            item("x", Action::Modified),
            item("y", Action::Modified),
            item("x", Action::Added),
        ];
        // The status list's numstat map holds a binary file as (0, 0), the
        // text its cell shows, so it sorts above a row with no numstat.
        let numstat: HashMap<String, (u32, u32)> = [("y".to_owned(), (0, 0))].into();
        let added = sort_order(
            &items,
            &numstat,
            SortKey {
                column: Column::LinesAdded,
                ascending: true,
            },
        );
        assert_eq!(added, [0, 2, 1]);
        let order = sort_order(
            &items,
            &HashMap::new(),
            SortKey {
                column: Column::Path,
                ascending: true,
            },
        );
        assert_eq!(order, [0, 2, 1]);
    }

    #[test]
    fn apply_order_moves_elements() {
        let mut v = vec!["a", "b", "c"];
        apply_order(&mut v, &[2, 0, 1]);
        assert_eq!(v, ["c", "a", "b"]);
        apply_order(&mut v, &[0]);
        assert_eq!(v, ["c", "a", "b"]);
    }
}
