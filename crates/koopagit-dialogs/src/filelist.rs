//! Model helpers for the GitStatusListCtrl-like [`crate::FileRow`] list.

use std::collections::HashMap;
use std::path::Path;

use koopagit_core::status::{Action, StatusEntry};

use crate::FileRow;

/// One list row with its backing status entry.
#[derive(Debug, Clone)]
pub struct Item {
    pub entry: StatusEntry,
    pub checked: bool,
    pub is_dir: bool,
    /// Last Modified, Size and LFS Lock Owner, read only when shown.
    pub meta: FileMeta,
    /// The parent this row was diffed against (`filelist_menu::PARENT_MASK`),
    /// with `filelist_menu::MERGE_MASK` for a merge-combined row.
    pub parent_no: u32,
    /// The row's staging state in the Commit dialog's staging mode; `None`
    /// outside it.
    pub staging: Option<koopagit_core::staging::Staging>,
}

/// The cells read from the file system or from `git lfs locks`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMeta {
    /// Seconds since the epoch.
    pub mtime: Option<i64>,
    pub size: Option<u64>,
    pub lfs_owner: Option<String>,
}

/// The load step for the optional columns: times and sizes when
/// `time_size`, and `git lfs locks` when `lfs`. Returns the message to show
/// when `git lfs locks` failed; the column then stays empty.
pub fn read_meta(
    repo: &koopagit_core::Repo,
    items: &mut [Item],
    time_size: bool,
    lfs: bool,
) -> Option<String> {
    let (locks, error) = if lfs {
        match repo.lfs_lock_owners() {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(koopagit_core::lfs::lfs_locks_failure(&e))),
        }
    } else {
        (None, None)
    };
    if time_size || locks.is_some() {
        fill_meta(repo.workdir(), items, time_size, locks.as_ref());
    }
    error
}

/// Shows a failed `git lfs locks` without blocking the dialog.
pub fn show_lfs_error(error: Option<String>) {
    if let Some(text) = error {
        crate::msgbox::ask_async("KoopaGit", &text, &["OK"], |_| {});
    }
}

/// Fills [`FileMeta`]: with `want_time_size` the time (not for a deleted or
/// missing row) and the size (not for a folder) of each working-tree file;
/// with `lfs` the lock owner of each listed path.
pub fn fill_meta(
    workdir: &Path,
    items: &mut [Item],
    want_time_size: bool,
    lfs: Option<&HashMap<String, String>>,
) {
    for item in items {
        if want_time_size {
            let deleted = matches!(item.entry.action(), Action::Deleted | Action::Missing);
            let md = std::fs::symlink_metadata(workdir.join(&item.entry.path)).ok();
            item.meta.mtime = md
                .as_ref()
                .filter(|_| !deleted)
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            item.meta.size = md
                .as_ref()
                .filter(|m| !item.is_dir && !m.is_dir())
                .map(std::fs::Metadata::len);
        }
        if let Some(lfs) = lfs {
            item.meta.lfs_owner = lfs.get(&item.entry.path).cloned();
        }
    }
}

/// The "Check:" links of the commit dialog, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckLink {
    All,
    None,
    Unversioned,
    Versioned,
    Added,
    Deleted,
    Modified,
    Files,
    Submodules,
}

impl CheckLink {
    pub const ALL: [CheckLink; 9] = [
        CheckLink::All,
        CheckLink::None,
        CheckLink::Unversioned,
        CheckLink::Versioned,
        CheckLink::Added,
        CheckLink::Deleted,
        CheckLink::Modified,
        CheckLink::Files,
        CheckLink::Submodules,
    ];

    pub fn matches(self, item: &Item) -> bool {
        let a = item.entry.action();
        match self {
            CheckLink::All | CheckLink::None => true,
            CheckLink::Unversioned => a == Action::Unversioned,
            CheckLink::Versioned => !matches!(a, Action::Unversioned | Action::Ignored),
            CheckLink::Added => matches!(a, Action::Added | Action::Copied),
            CheckLink::Deleted => matches!(a, Action::Deleted | Action::Missing),
            CheckLink::Modified => {
                matches!(a, Action::Modified | Action::Renamed | Action::Merged)
            }
            CheckLink::Files => !item.is_dir,
            CheckLink::Submodules => item.is_dir,
        }
    }

    /// Clicking checks the matching rows ("None" unchecks all); Shift+click unchecks them.
    pub fn apply(self, items: &mut [Item], shift: bool) {
        for item in items.iter_mut().filter(|i| self.matches(i)) {
            item.checked = match self {
                CheckLink::None => false,
                _ => !shift,
            };
        }
    }
}

/// Colour class used by the Slint list (see `common.slint`). Merged uses the
/// Added colour; the index-flag statuses are unchanged files.
pub(crate) fn kind(a: Action) -> i32 {
    match a {
        Action::Added | Action::Copied | Action::Merged => 1,
        Action::AssumeValid | Action::SkipWorktree => 0,
        Action::Deleted | Action::Missing => 2,
        Action::Modified => 3,
        Action::Unmerged => 4,
        Action::Renamed => 5,
        Action::Unversioned | Action::Ignored => 6,
    }
}

/// Path column text: renames show `new (from old)`, or the short form
/// with `AbbreviateRenamings`.
pub fn path_text(e: &StatusEntry) -> String {
    path_text_with(e, abbreviate_renamings())
}

fn path_text_with(e: &StatusEntry, abbreviate: bool) -> String {
    match &e.old_path {
        Some(old) if abbreviate => abbreviated_rename(old, &e.path),
        Some(old) => format!("{} (from {old})", e.path),
        None => e.path.clone(),
    }
}

/// `AbbreviateRenamings`, read once per process as upstream's
/// `GitStatusListCtrl` reads it.
fn abbreviate_renamings() -> bool {
    static ABBREVIATE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ABBREVIATE.get_or_init(|| {
        koopagit_core::settings::Settings::load_default().bool("AbbreviateRenamings", false)
    })
}

/// A rename in upstream's short form (`CTGitPath::GetAbbreviatedRename`):
/// the common leading part that ends in `/`, then `{old => new}`, then the
/// common trailing part that starts with `/`; `old => new` with neither.
pub fn abbreviated_rename(old: &str, new: &str) -> String {
    let (o, n) = (old.as_bytes(), new.as_bytes());
    let mut prefix = 0;
    for (i, (a, b)) in o.iter().zip(n).enumerate() {
        if a != b {
            break;
        }
        if *a == b'/' {
            prefix = i + 1;
        }
    }
    let mut suffix = 0;
    let (mut i, mut j) = (o.len(), n.len());
    while i > prefix && j > prefix {
        i -= 1;
        j -= 1;
        if o[i] != n[j] {
            break;
        }
        if o[i] == b'/' {
            suffix = o.len() - i;
        }
    }
    if prefix == 0 && suffix == 0 {
        return format!("{old} => {new}");
    }
    format!(
        "{}{{{} => {}}}{}",
        &new[..prefix],
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
        &new[new.len() - suffix..]
    )
}

pub fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_owned(),
        _ => String::new(),
    }
}

pub fn to_row(item: &Item, numstat: &HashMap<String, (u32, u32)>) -> FileRow {
    to_row_styled(item, numstat, None)
}

/// Last Modified as a short local date and time, or with `relative_now`
/// (the `RelativeTimes` setting on) as "3 days ago".
fn modified_text(mtime: Option<i64>, relative_now: Option<i64>) -> String {
    let Some(t) = mtime else {
        return String::new();
    };
    if let Some(now) = relative_now {
        return crate::format::relative_time(t, now);
    }
    let offset = jiff::Timestamp::from_second(t)
        .map(|ts| ts.to_zoned(jiff::tz::TimeZone::system()).offset().seconds())
        .unwrap_or(0);
    crate::format::short_datetime(t, offset)
}

/// [`to_row`], with Last Modified relative to `relative_now` when set.
pub fn to_row_styled(
    item: &Item,
    numstat: &HashMap<String, (u32, u32)>,
    relative_now: Option<i64>,
) -> FileRow {
    let a = item.entry.action();
    let (add, del) = numstat
        .get(&item.entry.path)
        .map(|(a, d)| (a.to_string(), d.to_string()))
        .unwrap_or_default();
    FileRow {
        checked: item.checked,
        partial: item.staging == Some(koopagit_core::staging::Staging::Partial),
        path: path_text(&item.entry).into(),
        extension: extension(&item.entry.path).into(),
        status: a.name().into(),
        added: add.into(),
        removed: del.into(),
        kind: kind(a),
        filename: item
            .entry
            .path
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .into(),
        modified: modified_text(item.meta.mtime, relative_now).into(),
        size: item
            .meta
            .size
            .map(koopagit_core::extras::format_size)
            .unwrap_or_default()
            .into(),
        lfs_owner: item.meta.lfs_owner.clone().unwrap_or_default().into(),
        // Set by `FileListMenu::after_rebuild` from the list's selection.
        selected: false,
    }
}

/// `%1!d! files selected, %2!d! files total`.
pub fn stats_text(items: &[Item]) -> String {
    let selected = items.iter().filter(|i| i.checked).count();
    format!("{selected} files selected, {} files total", items.len())
}

/// Working Tree's info line (`GetStatisticsString`, as `CChangedDlg`
/// shows it): line totals of the listed rows and the file counts. "normal"
/// is always 0, as upstream, and index-flagged rows count nowhere.
pub fn statistics_line(items: &[Item], numstat: &HashMap<String, (u32, u32)>) -> String {
    let (mut plus, mut minus) = (0u64, 0u64);
    let mut n = [0usize; 5];
    for item in items {
        if let Some((a, d)) = numstat.get(&item.entry.path) {
            plus += u64::from(*a);
            minus += u64::from(*d);
        }
        let slot = match item.entry.action() {
            Action::Unversioned | Action::Ignored => 0,
            Action::Modified | Action::Renamed | Action::Merged => 1,
            Action::Added | Action::Copied => 2,
            Action::Deleted | Action::Missing => 3,
            Action::Unmerged => 4,
            Action::AssumeValid | Action::SkipWorktree => continue,
        };
        n[slot] += 1;
    }
    format!(
        "line: {plus}(+) {minus}(-) files: normal=0, non-versioned={}, modified={}, added={}, deleted={}, conflicted={}",
        n[0], n[1], n[2], n[3], n[4]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviated_renames() {
        assert_eq!(
            abbreviated_rename("long/path/to/file.txt", "long/path/for/file.txt"),
            "long/path/{to => for}/file.txt"
        );
        assert_eq!(
            abbreviated_rename("dir/a.txt", "dir/b.txt"),
            "dir/{a.txt => b.txt}"
        );
        assert_eq!(abbreviated_rename("a/x.txt", "b/x.txt"), "{a => b}/x.txt");
        assert_eq!(abbreviated_rename("a.txt", "b.txt"), "a.txt => b.txt");
        assert_eq!(
            abbreviated_rename("src/a/mod.rs", "src/b/c/mod.rs"),
            "src/{a => b/c}/mod.rs"
        );
        // A shared name start that does not end in `/` is not a prefix.
        assert_eq!(abbreviated_rename("foo1/x", "foo2/x"), "{foo1 => foo2}/x");
    }

    #[test]
    fn rename_path_text() {
        let e = StatusEntry {
            path: "dir/b.txt".into(),
            old_path: Some("dir/a.txt".into()),
            staged: Some(koopagit_core::status::Action::Renamed),
            unstaged: None,
        };
        assert_eq!(path_text_with(&e, false), "dir/b.txt (from dir/a.txt)");
        assert_eq!(path_text_with(&e, true), "dir/{a.txt => b.txt}");
    }

    fn item(path: &str, unstaged: Action, is_dir: bool) -> Item {
        Item {
            entry: StatusEntry {
                path: path.into(),
                old_path: None,
                staged: None,
                unstaged: Some(unstaged),
            },
            checked: false,
            is_dir,
            meta: FileMeta::default(),
            parent_no: 0,
            staging: None,
        }
    }

    #[test]
    fn fill_meta_skips_missing_times_and_folder_sizes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f.txt"), "hello").unwrap();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        let mut items = vec![
            item("f.txt", Action::Modified, false),
            item("gone.txt", Action::Missing, false),
            item("d", Action::Modified, true),
            item("f.txt", Action::Deleted, false),
        ];
        fill_meta(dir.path(), &mut items, false, None);
        assert!(items.iter().all(|i| i.meta == FileMeta::default()));
        let locks: HashMap<String, String> = [
            ("f.txt".to_owned(), "Ada".to_owned()),
            ("other.bin".to_owned(), "Bob".to_owned()),
        ]
        .into();
        fill_meta(dir.path(), &mut items, true, Some(&locks));
        assert!(items[0].meta.mtime.is_some());
        assert_eq!(items[0].meta.size, Some(5));
        assert_eq!(items[0].meta.lfs_owner.as_deref(), Some("Ada"));
        assert_eq!(items[1].meta, FileMeta::default());
        assert!(items[2].meta.mtime.is_some());
        assert_eq!(items[2].meta.size, None);
        assert_eq!(items[3].meta.mtime, None);
        assert_eq!(items[3].meta.size, Some(5));
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn to_row_fills_new_cells() {
        let mut it = item("dir/name.rs", Action::Modified, false);
        let empty = to_row(&it, &HashMap::new());
        assert_eq!(empty.filename.as_str(), "name.rs");
        assert_eq!(empty.modified.as_str(), "");
        assert_eq!(empty.size.as_str(), "");
        assert_eq!(empty.lfs_owner.as_str(), "");
        it.meta = FileMeta {
            mtime: Some(1_000),
            size: Some(2048),
            lfs_owner: Some("Ada".into()),
        };
        let row = to_row_styled(&it, &HashMap::new(), Some(1_000 + 3 * 86_400));
        assert_eq!(
            row.modified.as_str(),
            crate::format::relative_time(1_000, 1_000 + 3 * 86_400)
        );
        assert_eq!(row.size.as_str(), koopagit_core::extras::format_size(2048));
        assert_eq!(row.lfs_owner.as_str(), "Ada");
        assert!(!to_row(&it, &HashMap::new()).modified.is_empty());
    }

    #[test]
    fn statistics_counts_every_kind() {
        let items = vec![
            item("m", Action::Modified, false),
            item("r", Action::Renamed, false),
            item("g", Action::Merged, false),
            item("a", Action::Added, false),
            item("c", Action::Copied, false),
            item("d", Action::Deleted, false),
            item("x", Action::Missing, false),
            item("u", Action::Unmerged, false),
            item("n", Action::Unversioned, false),
            item("i", Action::Ignored, false),
            item("s", Action::SkipWorktree, false),
            item("v", Action::AssumeValid, false),
        ];
        let numstat: HashMap<String, (u32, u32)> = [
            ("m".to_owned(), (10, 2)),
            ("a".to_owned(), (2, 1)),
            ("s".to_owned(), (0, 0)),
        ]
        .into();
        assert_eq!(
            statistics_line(&items, &numstat),
            "line: 12(+) 3(-) files: normal=0, non-versioned=2, modified=3, added=2, deleted=2, conflicted=1"
        );
    }

    #[test]
    fn links_and_texts() {
        let mut items = vec![
            item("a.rs", Action::Modified, false),
            item("n.txt", Action::Unversioned, false),
            item("sub", Action::Modified, true),
        ];
        CheckLink::Versioned.apply(&mut items, false);
        assert_eq!(
            items.iter().map(|i| i.checked).collect::<Vec<_>>(),
            [true, false, true]
        );
        CheckLink::Submodules.apply(&mut items, true);
        assert!(!items[2].checked);
        assert_eq!(stats_text(&items), "1 files selected, 3 files total");
        CheckLink::None.apply(&mut items, false);
        assert!(items.iter().all(|i| !i.checked));
        assert_eq!(extension("dir.x/file.tar.gz"), ".gz");
        assert_eq!(extension(".gitignore"), "");
        let row = to_row(&items[1], &HashMap::new());
        assert_eq!(row.status.as_str(), "Unknown");
    }

    #[test]
    fn new_statuses_follow_their_kin() {
        let merged = item("m.rs", Action::Merged, false);
        let skip = item("s.rs", Action::SkipWorktree, false);
        let assume = item("a.rs", Action::AssumeValid, false);
        assert!(CheckLink::Modified.matches(&merged));
        assert!(CheckLink::Versioned.matches(&skip));
        assert!(CheckLink::Versioned.matches(&assume));
        assert!(!CheckLink::Modified.matches(&skip));
        assert_eq!(kind(Action::Merged), kind(Action::Added));
        assert_eq!(kind(Action::SkipWorktree), 0);
        assert_eq!(to_row(&merged, &HashMap::new()).status.as_str(), "Merged");
        assert_eq!(
            to_row(&assume, &HashMap::new()).status.as_str(),
            "Assume valid/unchanged"
        );
    }
}
