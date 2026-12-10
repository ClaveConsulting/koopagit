//! `/pathfile:` handling: like the Explorer extension, pass many paths through
//! a temp file instead of the command line. On Windows the file is UTF-16LE
//! (TortoiseGit's format); elsewhere it holds NUL-terminated raw bytes, since
//! a file name there may hold a newline, trailing spaces or non-UTF-8 bytes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use koopagit_core::launcher::Invocation;

/// Rewrites an invocation with more than one path to use
/// `/pathfile:<tmp> /deletepathfile`, writing the file into `dir`.
/// Invocations with zero or one path are returned unchanged.
pub fn use_pathfile(inv: &Invocation, dir: &Path) -> std::io::Result<Invocation> {
    if inv.has("pathfile") {
        return Ok(inv.clone());
    }
    let paths = inv
        .paths()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    if paths.len() < 2 {
        return Ok(inv.clone());
    }
    let file = write_pathfile(dir, &paths)?;
    let mut pathfile = OsString::from("/pathfile:");
    pathfile.push(&file);
    let args: Vec<OsString> = inv
        .to_args()
        .into_iter()
        .filter(|a| !a.as_encoded_bytes().starts_with(b"/path:"))
        .chain([pathfile, "/deletepathfile".into()])
        .collect();
    Invocation::parse(args).map_err(|e| std::io::Error::other(e.to_string()))
}

/// Writes the paths into a new temp file in `dir`: on Windows one path per
/// line as UTF-16LE with BOM (`CTGitPathList::WriteToFile`), elsewhere each
/// path's bytes followed by one NUL byte.
pub fn write_pathfile(dir: &Path, paths: &[PathBuf]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let file = new_temp_path(dir);
    std::fs::write(&file, encode(paths))?;
    Ok(file)
}

/// A new temp file name in `dir`: `git<pid>-<nanos>.tmp`.
pub fn new_temp_path(dir: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.join(format!("git{}-{nanos}.tmp", std::process::id()))
}

#[cfg(windows)]
fn encode(paths: &[PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let mut bytes = vec![0xFF, 0xFE];
    for p in paths {
        for unit in p.as_os_str().encode_wide().chain("\n".encode_utf16()) {
            bytes.extend(unit.to_le_bytes());
        }
    }
    bytes
}

#[cfg(not(windows))]
fn encode(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for p in paths {
        bytes.extend(p.as_os_str().as_encoded_bytes());
        bytes.push(0);
    }
    bytes
}

/// The temp directory pathfiles go into.
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("koopagit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_paths_go_through_a_pathfile() {
        let dir = tempfile::tempdir().unwrap();
        let inv = Invocation::new("commit").with_paths(["/r/a", "/r/b"]);
        let out = use_pathfile(&inv, dir.path()).unwrap();
        assert!(!out.has("path"));
        assert!(out.has("deletepathfile"));
        let file = out.get_path("pathfile").unwrap();
        let bytes = std::fs::read(&file).unwrap();
        if cfg!(windows) {
            assert!(bytes.starts_with(&[0xFF, 0xFE]));
        } else {
            assert_eq!(bytes, b"/r/a\0/r/b\0");
        }
        // The launcher side reads it back (and deletes it).
        assert_eq!(
            out.paths().unwrap(),
            [PathBuf::from("/r/a"), PathBuf::from("/r/b")]
        );
        assert!(!file.exists());

        let single = Invocation::new("log").with_paths(["/r/a"]);
        assert_eq!(use_pathfile(&single, dir.path()).unwrap(), single);
    }

    #[cfg(unix)]
    #[test]
    fn odd_names_survive_the_pathfile() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let names = [
            PathBuf::from("/r/a*b"),
            PathBuf::from("/r/line\nbreak"),
            PathBuf::from("/r/trailing  "),
            PathBuf::from(std::ffi::OsStr::from_bytes(b"/r/caf\xe9.txt")),
        ];
        let inv = Invocation::new("commit").with_paths(names.clone());
        let out = use_pathfile(&inv, dir.path()).unwrap();
        let file = out.get_path("pathfile").unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(!bytes.starts_with(&[0xFF, 0xFE]));
        assert_eq!(bytes.iter().filter(|&&b| b == 0).count(), 4);
        assert_eq!(out.paths().unwrap(), names);
        assert!(!file.exists());
    }
}
