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
use std::time::{SystemTime, UNIX_EPOCH};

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
pub fn new_file(stem: &str, ext: &str) -> io::Result<(PathBuf, File)> {
    create_unique(&session_dir()?, stem, ext)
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
}
