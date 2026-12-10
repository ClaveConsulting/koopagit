//! TortoiseGit's per-user registry (`HKCU\Software\TortoiseGit`), stored as a
//! plain text file so it works on every OS.
//!
//! Keys keep their TortoiseGit names, with `\` separating sub-keys (e.g.
//! `LogDialog\NumberOfLogs`), so the settings map 1:1 onto upstream docs.
//! Values are typed at the call site with a default, like `CRegDWORD`/`CRegString`.

use std::collections::BTreeMap;
use std::fs::TryLockError;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::{Error, Result};

/// Default values of settings read by more than one crate. Keys are the
/// upstream registry value names.
pub mod keys {
    /// Low/high halves of the "show on first level of the context menu" mask.
    pub const CONTEXT_MENU_ENTRIES: &str = "ContextMenuEntries";
    pub const CONTEXT_MENU_ENTRIES_HIGH: &str = "ContextMenuEntrieshigh";
    /// Low/high halves of the "only show with Shift" mask.
    pub const CONTEXT_MENU_EXT_ENTRIES_LOW: &str = "ContextMenuExtEntriesLow";
    pub const CONTEXT_MENU_EXT_ENTRIES_HIGH: &str = "ContextMenuExtEntriesHigh";
    pub const HIDE_MENUS_FOR_UNVERSIONED: &str = "HideMenusForUnversionedItems";
    pub const NO_CONTEXT_PATHS: &str = "NoContextPaths";
    /// DWORD, default 0: a selected folder gets no status lookup in the menu.
    pub const SIMPLE_CONTEXT: &str = "SimpleContext";
    /// DWORD, default 1: 0 removes the access keys from the top-level entries.
    pub const SHELL_MENU_ACCELERATORS: &str = "ShellMenuAccelerators";
    pub const CACHE_TYPE: &str = "CacheType";
    pub const OVERLAY_EXCLUDE_LIST: &str = "OverlayExcludeList";
    pub const OVERLAY_INCLUDE_LIST: &str = "OverlayIncludeList";
    pub const SHOW_EXCLUDED_AS_NORMAL: &str = "ShowExcludedAsNormal";
    pub const UNVERSIONED_AS_MODIFIED: &str = "UnversionedAsModified";
    pub const GIT_EXE_PATH: &str = "MSysGit";
    pub const NUMBER_OF_LOGS: &str = r"LogDialog\NumberOfLogs";
    pub const NUMBER_OF_LOGS_SCALE: &str = r"LogDialog\NumberOfLogsScale";
    pub const AUTO_CLOSE_GIT_PROGRESS: &str = "AutoCloseGitProgress";
    pub const MAX_HISTORY_ITEMS: &str = "MaxHistoryItems";
    pub const SELECT_FILES_FOR_COMMIT: &str = "SelectFilesForCommit";
    pub const AUTOSELECT_MISSING_FILES: &str = "AutoselectMissingFiles";
    pub const DO_NOT_AUTOSELECT_SUBMODULES: &str = "DoNotAutoselectSubmodules";
    pub const STRIP_COMMENTED_LINES: &str = "StripCommentedLines";
    pub const FETCH_VERBOSE: &str = "FetchVerbose";
    pub const DIFF: &str = "Diff";
    pub const MERGE: &str = "Merge";
    /// DWORD, default 0: 1 shows the launcher's arguments before it starts.
    pub const DEBUG: &str = "Debug";
    /// DWORD, default 0: 1 shows paths in window titles from the repository
    /// folder's name instead of in full.
    pub const DIALOG_TITLES: &str = "DialogTitles";
}

/// The settings store.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    path: Option<PathBuf>,
    values: BTreeMap<String, String>,
    /// The values as last loaded from or written to disk; `save` writes only
    /// the keys that differ from it, so concurrent processes don't undo
    /// each other's changes.
    baseline: BTreeMap<String, String>,
}

impl Settings {
    /// Location of the settings file:
    /// `$KOOPAGIT_SETTINGS`, else `%APPDATA%\koopagit\settings.ini` on Windows,
    /// `$XDG_CONFIG_HOME/koopagit/settings.ini` or `~/.config/koopagit/settings.ini` elsewhere.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("KOOPAGIT_SETTINGS") {
            return Some(PathBuf::from(p));
        }
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        }?;
        Some(base.join("koopagit").join("settings.ini"))
    }

    /// Loads the user's settings; a missing or unreadable file yields defaults.
    pub fn load_default() -> Self {
        match Self::default_path() {
            Some(p) => Self::load(&p).unwrap_or_else(|_| Settings {
                path: Some(p),
                ..Settings::default()
            }),
            None => Settings::default(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let values = read_values(path)?;
        Ok(Settings {
            path: Some(path.to_owned()),
            baseline: values.clone(),
            values,
        })
    }

    /// Writes the keys this copy changed (set or removed) since it was loaded
    /// into the file as it is on disk now, atomically. Keys other processes
    /// changed meanwhile are kept, and this copy then sees them too.
    pub fn save(&mut self) -> Result<()> {
        self.save_where(|_| true)
    }

    /// Like [`Settings::save`], but writes only the changed or removed keys
    /// for which `pick` is true. The other changes stay in this copy, still
    /// unsaved (the Saved Data page's "Clear" writes only what it cleared).
    pub fn save_where(&mut self, pick: impl Fn(&str) -> bool) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Held until the rename is done, so a concurrent save reads the
        // file only after this one replaced it.
        let _lock = lock(path)?;
        let mut merged = read_values(path)?;
        let mut unsaved_set = Vec::new();
        let mut unsaved_removed = Vec::new();
        for (k, v) in &self.values {
            if self.baseline.get(k) != Some(v) {
                if pick(k) {
                    merged.insert(k.clone(), v.clone());
                } else {
                    unsaved_set.push((k.clone(), v.clone()));
                }
            }
        }
        for k in self.baseline.keys() {
            if !self.values.contains_key(k) {
                if pick(k) {
                    merged.remove(k);
                } else {
                    unsaved_removed.push(k.clone());
                }
            }
        }
        let mut out = format!("{HEADER}\n");
        for (k, v) in &merged {
            out.push_str(&format!("{} = {}\n", escape_key(k), escape(v)));
        }
        let tmp = path.with_file_name(format!(
            "{}.tmp-{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        // The file may hold secrets (`http-proxy-password`): the replacement
        // gets the old file's permissions (e.g. 0600) before any content is
        // written. A new file keeps the defaults.
        let perms = std::fs::metadata(path).ok().map(|m| m.permissions());
        let written = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            if let Some(perms) = perms {
                f.set_permissions(perms)?;
            }
            std::io::Write::write_all(&mut f, out.as_bytes())?;
            drop(f);
            std::fs::rename(&tmp, path)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        self.baseline = merged.clone();
        self.values = merged;
        self.values.extend(unsaved_set);
        for k in unsaved_removed {
            self.values.remove(&k);
        }
        Ok(())
    }

    pub fn string(&self, key: &str, default: &str) -> String {
        self.values
            .get(key)
            .cloned()
            .unwrap_or_else(|| default.to_owned())
    }

    pub fn dword(&self, key: &str, default: u32) -> u32 {
        self.values
            .get(key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    pub fn qword(&self, key: &str, default: u64) -> u64 {
        self.values
            .get(key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    pub fn bool(&self, key: &str, default: bool) -> bool {
        self.values
            .get(key)
            .and_then(|v| v.parse::<u32>().ok())
            .map(|v| v != 0)
            .unwrap_or(default)
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        self.values.insert(key.to_owned(), value.to_string());
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.set(key, u32::from(value));
    }

    pub fn remove(&mut self, key: &str) {
        self.values.remove(key);
    }

    /// Removes every key below `prefix\` (Saved Data page "Clear").
    pub fn remove_prefix(&mut self, prefix: &str) {
        let p = format!("{prefix}\\");
        self.values.retain(|k, _| !k.starts_with(&p));
    }

    /// Reads a history list stored like TortoiseGit's `CHistoryCombo`:
    /// `<key>\<name>0`, `<key>\<name>1`, ...
    pub fn history(&self, key: &str, name: &str) -> Vec<String> {
        (0..)
            .map_while(|i| self.values.get(&format!("{key}\\{name}{i}")).cloned())
            .collect()
    }

    /// Puts `item` at the front of a history list, keeping at most `max` items.
    pub fn push_history(&mut self, key: &str, name: &str, item: &str, max: usize) {
        if item.is_empty() {
            return;
        }
        let mut list = self.history(key, name);
        list.retain(|i| i != item);
        list.insert(0, item.to_owned());
        list.truncate(max);
        let old = (0..).take_while(|i| self.values.contains_key(&format!("{key}\\{name}{i}")));
        for i in old.collect::<Vec<_>>() {
            self.values.remove(&format!("{key}\\{name}{i}"));
        }
        for (i, v) in list.into_iter().enumerate() {
            self.values.insert(format!("{key}\\{name}{i}"), v);
        }
    }
}

impl Settings {
    /// The raw stored value, if any.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// All stored keys, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }

    /// Number of stored keys below `prefix\` (Saved Data page counts).
    pub fn count_prefix(&self, prefix: &str) -> usize {
        let p = format!("{prefix}\\");
        self.values.keys().filter(|k| k.starts_with(&p)).count()
    }
}

/// How long `save` waits for another process's save.
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// An exclusive lock on `<settings file name>.lock` next to the file. The
/// lock file is never deleted; the OS releases the lock when the returned
/// file is dropped or the process ends. `None` where the file system has
/// no locks.
fn lock(path: &Path) -> Result<Option<std::fs::File>> {
    let lock_path = path.with_file_name(format!(
        "{}.lock",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_TIMEOUT => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(TryLockError::WouldBlock) => return Err(Error::SettingsLocked(path.to_owned())),
            // A file system without file locks (some network mounts):
            // save as before, without the lock.
            Err(TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Unsupported => {
                return Ok(None);
            }
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// First line of a file whose keys are percent-escaped ([`escape_key`]).
/// Files without it were written before keys were escaped.
const HEADER: &str = "# KoopaGit settings (TortoiseGit registry values), format 2";

fn read_values(path: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse_values(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn parse_values(text: &str) -> BTreeMap<String, String> {
    let format2 = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|l| l == HEADER);
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let k = if format2 {
                unescape_key(k)
            } else {
                k.to_owned()
            };
            values.insert(k, unescape(v.trim()));
        }
    }
    values
}

/// Per-working-tree key component TortoiseGit uses (`C:\src\repo` -> `C_\src\repo`).
pub fn workdir_key(workdir: &Path) -> String {
    workdir.to_string_lossy().replace(':', "_")
}

/// Percent-escapes the characters a key cannot hold as they are: `%`, `=`,
/// control characters, a leading `#` or `;` (a comment) and an edge space
/// (trimmed on reading). Everything else, `\` included, stays readable.
fn escape_key(k: &str) -> String {
    let last = k.chars().count().saturating_sub(1);
    let mut out = String::with_capacity(k.len());
    for (i, c) in k.chars().enumerate() {
        let edge = i == 0 || i == last;
        if c == '%'
            || c == '='
            || u32::from(c) < 0x20
            || (i == 0 && matches!(c, '#' | ';'))
            || (edge && c == ' ')
        {
            out.push_str(&format!("%{:02X}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Decodes `%XX` escapes; a `%` without two hex digits stays as it is.
fn unescape_key(k: &str) -> String {
    let bytes = k.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `\\`, `\n`, `\r`, `\t`, and `\s` for a space at the start or end
/// (the reader trims the value).
fn escape(v: &str) -> String {
    let last = v.chars().count().saturating_sub(1);
    let mut out = String::with_capacity(v.len());
    for (i, c) in v.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' if i == 0 || i == last => out.push_str("\\s"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('s') => out.push(' '),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let mut s = Settings::load(&path).unwrap();
        assert_eq!(s.dword(keys::NUMBER_OF_LOGS, 1), 1);
        assert!(s.bool(keys::SELECT_FILES_FOR_COMMIT, true));
        s.set(keys::NUMBER_OF_LOGS, 100);
        s.set_bool(keys::SELECT_FILES_FOR_COMMIT, false);
        s.set(keys::OVERLAY_EXCLUDE_LIST, "C:\\a*\nC:\\b");
        s.save().unwrap();
        let s = Settings::load(&path).unwrap();
        assert_eq!(s.dword(keys::NUMBER_OF_LOGS, 1), 100);
        assert!(!s.bool(keys::SELECT_FILES_FOR_COMMIT, true));
        assert_eq!(s.string(keys::OVERLAY_EXCLUDE_LIST, ""), "C:\\a*\nC:\\b");
    }

    #[test]
    fn keys_and_values_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let repo_key = format!(
            r"TortoiseProc\Sync\{}\Pull",
            workdir_key(Path::new("/src/a=b"))
        );
        let keys = [
            "a=b",
            "100%",
            "lit%3D",
            "line\nbreak",
            "tab\there",
            "#hash",
            ";semi",
            " lead",
            "trail ",
            "  both  ",
            r"Sub\Key",
            repo_key.as_str(),
        ];
        let values = [
            "  lead and trail  ",
            "\ttabs\t",
            " ",
            "a = b",
            r"C:\dir\",
            r"\s as text",
            "one\ntwo\r\n",
            "",
        ];
        let mut s = Settings::load(&path).unwrap();
        for (i, k) in keys.iter().enumerate() {
            s.set(k, values[i % values.len()]);
        }
        for (i, v) in values.iter().enumerate() {
            s.set(&format!("v{i}"), v);
        }
        s.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&format!("{HEADER}\n")), "{text}");
        assert!(text.contains("Sub\\Key = "), "{text}");
        let t = Settings::load(&path).unwrap();
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(t.get(k), Some(values[i % values.len()]), "key {k:?}");
        }
        for (i, v) in values.iter().enumerate() {
            assert_eq!(t.get(&format!("v{i}")), Some(*v), "value {v:?}");
        }
        assert_eq!(t.keys().count(), keys.len() + values.len());
    }

    #[test]
    fn files_without_the_format_2_header_keep_loading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        std::fs::write(
            &path,
            "# KoopaGit settings (TortoiseGit registry values)\n\
             LogDialog\\NumberOfLogs = 100\n\
             OverlayExcludeList = C:\\\\a*\\nC:\\\\b\n\
             lit%3Dkey = 1\n",
        )
        .unwrap();
        let check = |s: &Settings| {
            assert_eq!(s.dword(keys::NUMBER_OF_LOGS, 1), 100);
            assert_eq!(s.string(keys::OVERLAY_EXCLUDE_LIST, ""), "C:\\a*\nC:\\b");
            assert_eq!(s.get("lit%3Dkey"), Some("1"));
            assert_eq!(s.keys().count(), 3);
        };
        let mut s = Settings::load(&path).unwrap();
        check(&s);
        s.set("Other", 1);
        s.save().unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .starts_with(&format!("{HEADER}\n"))
        );
        let mut s = Settings::load(&path).unwrap();
        s.remove("Other");
        check(&s);
    }

    #[test]
    fn save_waits_for_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let mut s = Settings::load(&path).unwrap();
        s.set("Seed", 1);
        s.save().unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let held = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.path().join("s.ini.lock"))
            .unwrap();
        held.lock().unwrap();
        let p = path.clone();
        let saver = std::thread::spawn(move || {
            let mut s = Settings::load(&p).unwrap();
            s.set("Waited", 1);
            s.save()
        });
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(!saver.is_finished());
        held.unlock().unwrap();
        saver.join().unwrap().unwrap();
        assert_eq!(Settings::load(&path).unwrap().get("Waited"), Some("1"));
    }

    #[test]
    fn concurrent_saves_keep_every_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for i in 0..20 {
                        let mut s = Settings::load(&path).unwrap();
                        s.set(&format!("Thread{t}"), i);
                        s.save().unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let s = Settings::load(&path).unwrap();
        for t in 0..8 {
            assert_eq!(s.get(&format!("Thread{t}")), Some("19"), "Thread{t}");
        }
    }

    #[test]
    fn save_where_writes_only_picked_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let mut s = Settings::load(&path).unwrap();
        s.set("Old", 1);
        s.save().unwrap();
        s.set("A", 1);
        s.set("B", 2);
        s.remove("Old");
        s.save_where(|k| k == "A").unwrap();
        let file = Settings::load(&path).unwrap();
        assert_eq!(file.get("A"), Some("1"));
        assert_eq!(file.get("B"), None);
        assert_eq!(file.get("Old"), Some("1"));
        assert_eq!(
            (s.get("A"), s.get("B"), s.get("Old")),
            (Some("1"), Some("2"), None)
        );
        s.save().unwrap();
        let file = Settings::load(&path).unwrap();
        assert_eq!(
            (file.get("A"), file.get("B"), file.get("Old")),
            (Some("1"), Some("2"), None)
        );
    }

    #[test]
    fn history_lists() {
        let mut s = Settings::default();
        for m in ["one", "two", "one", "three"] {
            s.push_history(r"History\commit", "logmsgs", m, 2);
        }
        assert_eq!(s.history(r"History\commit", "logmsgs"), ["three", "one"]);
        s.remove_prefix("History");
        assert!(s.history(r"History\commit", "logmsgs").is_empty());
        assert_eq!(workdir_key(Path::new(r"C:\src\r")), r"C_\src\r");
    }

    #[test]
    fn two_copies_saving_in_turn_keep_both_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let mut seed = Settings::load(&path).unwrap();
        seed.set("Keep", 1);
        seed.set("Gone", 1);
        seed.save().unwrap();
        let mut a = Settings::load(&path).unwrap();
        let mut b = Settings::load(&path).unwrap();
        a.set(r"TortoiseProc\ResizableState\LogDlg", "1,2,800,600,0");
        a.save().unwrap();
        b.set(r"TortoiseProc\ResizableState\CommitDlg", "3,4,700,500,1");
        b.remove("Gone");
        b.save().unwrap();
        let s = Settings::load(&path).unwrap();
        assert_eq!(
            s.get(r"TortoiseProc\ResizableState\LogDlg"),
            Some("1,2,800,600,0")
        );
        assert_eq!(
            s.get(r"TortoiseProc\ResizableState\CommitDlg"),
            Some("3,4,700,500,1")
        );
        assert_eq!(s.get("Keep"), Some("1"));
        assert_eq!(s.get("Gone"), None);
        // b now sees a's key too.
        assert_eq!(
            b.get(r"TortoiseProc\ResizableState\LogDlg"),
            Some("1,2,800,600,0")
        );
    }

    // No Windows counterpart: Windows has no mode bits. `std::fs::Permissions`
    // there holds only the read-only flag, and access to the file comes from
    // the folder's inherited ACL, which the save keeps without copying anything.
    #[cfg(unix)]
    #[test]
    fn saving_keeps_the_file_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut s = Settings::load(&path).unwrap();
        s.set("http-proxy-password", "secret");
        s.save().unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            Settings::load(&path).unwrap().get("http-proxy-password"),
            Some("secret")
        );
    }

    #[test]
    fn unchanged_keys_do_not_overwrite_newer_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ini");
        let mut a = Settings::load(&path).unwrap();
        let mut b = Settings::load(&path).unwrap();
        a.set("X", 1);
        a.save().unwrap();
        b.set("Y", 2);
        b.save().unwrap(); // b never touched X
        assert_eq!(Settings::load(&path).unwrap().get("X"), Some("1"));
        assert!(
            !dir.path().read_dir().unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-"))
        );
    }
}
