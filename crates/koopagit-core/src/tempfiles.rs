//! KoopaGit's temp directory (`CTempFiles`).
//!
//! The root is `<system temp>/koopagit` ([`crate::tools::temp_dir`]). Each process
//! that writes temp files gets its own session directory `s<pid>-<nanoseconds>`
//! below it, created on first use. The session holds a `.lock` file on which the
//! owner keeps a shared lock until it exits; a session is in use while anybody
//! holds a lock on it, which the cleaners test with an exclusive `try_lock`.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Name of the lock file inside a session directory.
pub const LOCK_FILE: &str = ".lock";

struct Session {
    dir: PathBuf,
    _lock: File,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// Creates a new session directory below `root` and takes a shared lock on its `.lock`.
fn create_session(root: &Path) -> io::Result<Session> {
    std::fs::create_dir_all(root)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let pid = std::process::id();
    let mut n = nanos;
    let dir = loop {
        let dir = root.join(format!("s{pid}-{n}"));
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    lock.lock_shared()?;
    Ok(Session { dir, _lock: lock })
}

/// This process's session directory, created and locked on first use. A session
/// directory that has disappeared (removed by hand) is replaced by a new one.
pub fn session_dir() -> io::Result<PathBuf> {
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = guard.as_ref()
        && s.dir.is_dir()
    {
        return Ok(s.dir.clone());
    }
    let session = create_session(&crate::tools::temp_dir())?;
    let dir = session.dir.clone();
    *guard = Some(session);
    Ok(dir)
}

/// Creates a new file `<stem>.<nnn><ext>` in `dir` (`GetTempFilePath`): `nnn` is a
/// 3-digit lower-case hex counter from `000`, raised while the name exists. `ext`
/// includes its dot, or is empty. After `fff` the last error is returned.
pub fn create_unique(dir: &Path, stem: &str, ext: &str) -> io::Result<(PathBuf, File)> {
    let mut last = None;
    for n in 0..=0xfff_u32 {
        let path = dir.join(format!("{stem}.{n:03x}{ext}"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
}

/// A new, unique file `<stem>.<nnn><ext>` in this process's session directory.
/// A Clear in another process that ran while this session was being created
/// can remove its directory; the file then goes into a new session.
pub fn new_file(stem: &str, ext: &str) -> io::Result<(PathBuf, File)> {
    match create_unique(&session_dir()?, stem, ext) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_unique(&session_dir()?, stem, ext),
        r => r,
    }
}

/// A revision as part of a file name: characters outside `A-Z a-z 0-9 . _ -`
/// become `_`; 12 or more hex digits are cut to 8, anything else to 32 characters.
pub fn rev_for_name(rev: &str) -> String {
    if rev.len() >= 12 && rev.chars().all(|c| c.is_ascii_hexdigit()) {
        return rev[..8].to_owned();
    }
    rev.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect()
}

/// The session directory below `root` that holds `path`, both canonical; `None`
/// when `path` does not exist or is not strictly inside `root`.
fn top_entry(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    let first = path.strip_prefix(&root).ok()?.components().next()?;
    Some(root.join(first))
}

/// Whether the existing file `path` lies inside `root` (not `root` itself).
/// Both are resolved first, so `..` and symbolic links cannot lead outside.
pub fn is_inside(root: &Path, path: &Path) -> bool {
    top_entry(root, path).is_some()
}

/// A shared lock on a session's `.lock`, held until dropped: the session counts
/// as in use, so Clear and the purge keep it.
#[derive(Debug)]
pub struct SessionClaim {
    lock: File,
}

impl Drop for SessionClaim {
    fn drop(&mut self) {
        // Unlock explicitly: a child process forked meanwhile holds a copy of
        // the handle until it execs, and closing alone would not release it.
        let _ = self.lock.unlock();
    }
}

/// Claims the session directory below `root` that holds `path`, so its files
/// stay while the caller reads them. `None` when `path` is in no session.
pub fn claim(root: &Path, path: &Path) -> Option<SessionClaim> {
    let dir = top_entry(root, path)?;
    if !dir.is_dir() || !is_session(&dir) {
        return None;
    }
    let lock = File::open(dir.join(LOCK_FILE)).ok()?;
    lock.lock_shared().ok()?;
    Some(SessionClaim { lock })
}

/// How old an entry must be before the launcher purges it (`DeleteOldTempFiles`).
pub const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether `dir` is a session directory: its name starts with `s` and it holds `.lock`.
fn is_session(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('s'))
        && dir.join(LOCK_FILE).is_file()
}

/// Whether a process holds a lock on the session directory `dir`: an exclusive
/// `try_lock` on its `.lock` would block. The probe's lock is released on return.
pub fn in_use(dir: &Path) -> bool {
    let Ok(f) = File::open(dir.join(LOCK_FILE)) else {
        return false;
    };
    match f.try_lock() {
        Ok(()) => {
            // Released explicitly, see `SessionClaim`'s `Drop`.
            let _ = f.unlock();
            false
        }
        Err(e) => matches!(e, std::fs::TryLockError::WouldBlock),
    }
}

/// The entries directly inside `root` that a cleaner may remove: every entry but
/// the sessions in use, and with `older_than` only those last modified before it.
fn removable(root: &Path, older_than: Option<SystemTime>) -> Vec<(PathBuf, bool)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if let Some(limit) = older_than
                && meta.modified().map_or(true, |m| m >= limit)
            {
                return None;
            }
            let dir = meta.is_dir();
            if dir && is_session(&path) && in_use(&path) {
                return None;
            }
            Some((path, dir))
        })
        .collect()
}

fn remove_all(entries: Vec<(PathBuf, bool)>) -> usize {
    entries
        .into_iter()
        .filter(|(path, dir)| {
            if *dir {
                std::fs::remove_dir_all(path).is_ok()
            } else {
                std::fs::remove_file(path).is_ok()
            }
        })
        .count()
}

/// The launcher's purge (`DeleteOldTempFiles`): removes each entry of `root`
/// last modified more than [`MAX_AGE`] before `now`, except sessions in use.
/// Directories go with their contents.
pub fn purge(root: &Path, now: SystemTime) -> io::Result<()> {
    std::fs::metadata(root)?;
    let limit = now.checked_sub(MAX_AGE).unwrap_or(UNIX_EPOCH);
    remove_all(removable(root, Some(limit)));
    Ok(())
}

/// Settings > Saved Data > "Temp files" > Clear: removes every entry of `root`
/// except the sessions in use, and returns how many went.
pub fn clear(root: &Path) -> usize {
    remove_all(removable(root, None))
}

/// The number of entries [`clear`] would remove.
pub fn clear_count(root: &Path) -> usize {
    removable(root, None).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names_count_up_in_hex() {
        let dir = tempfile::tempdir().unwrap();
        let (a, _) = create_unique(dir.path(), "mod-HEAD", ".rs").unwrap();
        let (b, _) = create_unique(dir.path(), "mod-HEAD", ".rs").unwrap();
        let (c, _) = create_unique(dir.path(), "empty", "").unwrap();
        assert_eq!(a.file_name().unwrap(), "mod-HEAD.000.rs");
        assert_eq!(b.file_name().unwrap(), "mod-HEAD.001.rs");
        assert_eq!(c.file_name().unwrap(), "empty.000");
        for n in 2..=0xfff {
            std::fs::write(dir.path().join(format!("x.{n:03x}")), "").unwrap();
        }
        std::fs::write(dir.path().join("x.000"), "").unwrap();
        std::fs::write(dir.path().join("x.001"), "").unwrap();
        let err = create_unique(dir.path(), "x", "").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn session_is_created_once_and_locked() {
        let a = session_dir().unwrap();
        let b = session_dir().unwrap();
        assert_eq!(a, b);
        assert_eq!(a.parent(), Some(crate::tools::temp_dir().as_path()));
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with(&format!("s{}-", std::process::id())),
            "{name}"
        );
        let probe = File::open(a.join(LOCK_FILE)).unwrap();
        assert!(matches!(
            probe.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
    }

    /// A test root with a loose file, an old `restore-<pid>` directory, a session
    /// nobody uses and a session the test holds. The held lock is returned.
    fn sample_root() -> (tempfile::TempDir, File) {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        std::fs::write(r.join("a-HEAD.txt"), "old").unwrap();
        std::fs::create_dir_all(r.join("restore-123/src")).unwrap();
        std::fs::write(r.join("restore-123/src/x.rs"), "copy").unwrap();
        for s in ["s1-1", "s2-2"] {
            std::fs::create_dir(r.join(s)).unwrap();
            std::fs::write(r.join(s).join(LOCK_FILE), "").unwrap();
            std::fs::write(r.join(s).join("f.000.txt"), "x").unwrap();
        }
        let held = File::open(r.join("s2-2").join(LOCK_FILE)).unwrap();
        held.lock_shared().unwrap();
        (root, held)
    }

    fn names(root: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn purge_removes_old_entries_and_keeps_sessions_in_use() {
        let (root, _held) = sample_root();
        let all = names(root.path());
        purge(root.path(), SystemTime::now()).unwrap();
        assert_eq!(names(root.path()), all, "recent entries are kept");

        let later = SystemTime::now() + std::time::Duration::from_secs(2 * 24 * 3600);
        purge(root.path(), later).unwrap();
        assert_eq!(names(root.path()), ["s2-2"]);
        assert!(root.path().join("s2-2/f.000.txt").exists());
        assert!(in_use(&root.path().join("s2-2")));
    }

    #[test]
    fn clear_removes_everything_but_sessions_in_use() {
        let (root, _held) = sample_root();
        assert_eq!(clear_count(root.path()), 3);
        assert_eq!(clear(root.path()), 3);
        assert_eq!(names(root.path()), ["s2-2"]);
        assert_eq!(clear_count(root.path()), 0);
        assert!(!in_use(&root.path().join("s1-1")));
    }

    #[test]
    fn claims_hold_the_session_of_a_path() {
        let (root, held) = sample_root();
        held.unlock().unwrap();
        let r = root.path();
        assert!(!in_use(&r.join("s1-1")));
        let claim = claim(r, &r.join("s1-1/f.000.txt")).unwrap();
        assert!(in_use(&r.join("s1-1")));
        assert_eq!(clear(r), 3);
        assert_eq!(names(r), ["s1-1"]);
        drop(claim);
        assert!(!in_use(&r.join("s1-1")));
        std::fs::write(r.join("loose.txt"), "").unwrap();
        assert!(super::claim(r, &r.join("loose.txt")).is_none());

        assert!(is_inside(r, &r.join("s1-1/f.000.txt")));
        assert!(is_inside(r, &r.join("loose.txt")));
        assert!(!is_inside(r, r), "the root itself");
        assert!(!is_inside(r, &r.join("s1-1/../loose.txt/../../x")));
        let outside = tempfile::NamedTempFile::new().unwrap();
        assert!(!is_inside(r, outside.path()));
        assert!(!is_inside(r, &r.join("missing.txt")));
    }
}
