//! Tells the platform's file manager that a working tree changed, so it asks
//! for the overlays again (TortoiseGit's `CShellUpdater::Flush`).
//!
//! Every error is ignored: a missing file manager, bus or extension is normal.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn changed(_root: &std::path::Path, _paths: &[std::path::PathBuf]) {}
}

/// The longest the launcher waits for the notice before it exits.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Tells the file manager that `root`'s working tree changed. `paths` are the
/// command's paths, which only Explorer uses.
pub fn changed(root: &Path, paths: &[PathBuf]) {
    let (root, paths) = (root.to_path_buf(), paths.to_vec());
    run_bounded(move || platform::changed(&root, &paths), TIMEOUT);
}

/// Runs `f` on a new thread and waits for it at most `timeout`, so a hung
/// session bus or shell never keeps the launcher from exiting.
fn run_bounded(f: impl FnOnce() + Send + 'static, timeout: Duration) {
    let (done, finished) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("koopagit-notify".into())
        .spawn(move || {
            f();
            let _ = done.send(());
        });
    if spawned.is_ok() {
        // A panic drops the sender, which ends the wait at once.
        let _ = finished.recv_timeout(timeout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_hung_notice_is_waited_for_at_most_the_timeout() {
        let start = Instant::now();
        run_bounded(
            || std::thread::sleep(Duration::from_secs(30)),
            Duration::from_millis(100),
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_quick_notice_runs_to_its_end() {
        let (tx, rx) = std::sync::mpsc::channel();
        run_bounded(move || tx.send(7).unwrap(), Duration::from_secs(5));
        assert_eq!(rx.try_recv(), Ok(7));
    }

    #[test]
    fn a_panicking_notice_returns_at_once() {
        let start = Instant::now();
        run_bounded(|| panic!("no bus"), Duration::from_secs(30));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
