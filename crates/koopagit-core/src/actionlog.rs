//! The action log (`LogFile.cpp`): what the progress dialog ran, appended to
//! `logfile.txt` beside the settings file and trimmed to `MaxLinesInLogfile`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::settings::Settings;

/// The settings key of the line cap ("Max. lines in action log").
pub const MAX_LINES_KEY: &str = "MaxLinesInLogfile";
/// Upstream's default cap.
pub const DEFAULT_MAX_LINES: u32 = 4000;

/// How long `append` waits for another process (upstream: 10 tries of 200 ms).
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// `logfile.txt` beside the settings file (upstream:
/// `%LOCALAPPDATA%\TortoiseGit\logfile.txt`).
pub fn path() -> PathBuf {
    Settings::default_path()
        .and_then(|p| p.parent().map(|d| d.join("logfile.txt")))
        .unwrap_or_else(|| crate::tools::temp_dir().join("logfile.txt"))
}

/// The cap stored in `settings`.
pub fn max_lines(settings: &Settings) -> u32 {
    settings.dword(MAX_LINES_KEY, DEFAULT_MAX_LINES)
}

/// Appends one block for `repo` to the action log at [`path`]. Does nothing
/// when `max_lines` is 0.
pub fn append(repo: &Path, lines: &[String], max_lines: u32) -> io::Result<()> {
    let now = gix::date::Time::now_local_or_utc();
    append_to(
        &path(),
        &stamp(now.seconds, now.offset),
        repo,
        lines,
        max_lines,
    )
}

/// [`append`] to `file`, with the time line's `YYYY-MM-DD - HH:MM:SS` given.
pub fn append_to(
    file: &Path,
    stamp: &str,
    repo: &Path,
    lines: &[String],
    max_lines: u32,
) -> io::Result<()> {
    if max_lines == 0 {
        return Ok(());
    }
    let mut block = Vec::with_capacity(lines.len() + 2);
    block.push(String::new());
    block.push(format!("{stamp} - {}", repo.display()));
    block.extend(lines.iter().cloned());

    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let Some(_lock) = lock(file)? else {
        // Another process holds the log: give up, as upstream does.
        return Ok(());
    };
    let old = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let old: Vec<&str> = old.lines().collect();
    let new = block.len();
    let keep = (max_lines as usize).max(new) - new;
    let skip = old.len().saturating_sub(keep);

    let tmp = file.with_file_name(format!(
        "{}.tmp",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    {
        let mut out = io::BufWriter::new(std::fs::File::create(&tmp)?);
        for l in &old[skip..] {
            writeln!(out, "{l}")?;
        }
        for l in &block {
            writeln!(out, "{l}")?;
        }
        out.flush()?;
    }
    std::fs::rename(&tmp, file)
}

/// An exclusive lock on `<file>.lock`. `None` when another process holds it
/// longer than [`LOCK_TIMEOUT`]; a file system without locks writes unlocked.
fn lock(file: &Path) -> io::Result<Option<Option<std::fs::File>>> {
    let lock_path = file.with_file_name(format!(
        "{}.lock",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Some(Some(f))),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_TIMEOUT => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) if e.kind() == io::ErrorKind::Unsupported => {
                return Ok(Some(None));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// `YYYY-MM-DD - HH:MM:SS` of `seconds` since the epoch in `offset` seconds east.
pub fn stamp(seconds: i64, offset: i32) -> String {
    let local = seconds + i64::from(offset);
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let s = local.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} - {:02}:{:02}:{:02}",
        s / 3600,
        (s / 60) % 60,
        s % 60
    )
}

/// Days since 1970-01-01 to `(year, month, day)` (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn stamp_format() {
        assert_eq!(stamp(0, 0), "1970-01-01 - 00:00:00");
        assert_eq!(stamp(1_765_360_800, 3600), "2025-12-10 - 11:00:00");
    }

    #[test]
    fn block_format_and_append() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logfile.txt");
        let repo = Path::new("/r");
        append_to(&f, "S1", repo, &lines(&["git fetch", "done"]), 100).unwrap();
        append_to(&f, "S2", repo, &lines(&["x"]), 100).unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "\nS1 - /r\ngit fetch\ndone\n\nS2 - /r\nx\n"
        );
    }

    #[test]
    fn cap_keeps_the_newest_lines() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logfile.txt");
        let repo = Path::new("/r");
        append_to(&f, "S1", repo, &lines(&["a", "b", "c"]), 100).unwrap();
        // 5 old lines, a 3-line block, cap 5: the 2 newest old lines stay.
        append_to(&f, "S2", repo, &lines(&["d"]), 5).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "b\nc\n\nS2 - /r\nd\n");
    }

    #[test]
    fn a_block_over_the_cap_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logfile.txt");
        let repo = Path::new("/r");
        append_to(&f, "S1", repo, &lines(&["old"]), 100).unwrap();
        append_to(&f, "S2", repo, &lines(&["1", "2", "3"]), 2).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "\nS2 - /r\n1\n2\n3\n");
    }

    #[test]
    fn zero_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logfile.txt");
        append_to(&f, "S", Path::new("/r"), &lines(&["x"]), 0).unwrap();
        assert!(!f.exists());
    }
}
