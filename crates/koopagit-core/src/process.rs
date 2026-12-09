//! Waiting on spawned child processes that nobody else waits on.
//!
//! A child that exits before its parent stays a zombie on Unix until it is
//! waited on. Viewers, launcher invocations and external tools are started and
//! forgotten, so a small thread per child waits on it.

use std::io;
use std::process::{Child, Command, ExitStatus};
use std::thread::JoinHandle;

/// Starts a thread named `koopagit-reaper` that waits on `child` and returns its status.
///
/// When the thread cannot be started, the child is dropped (it keeps running,
/// as it did before this helper existed) and the error is returned.
pub fn reap(child: Child) -> io::Result<JoinHandle<io::Result<ExitStatus>>> {
    std::thread::Builder::new()
        .name("koopagit-reaper".to_owned())
        .stack_size(64 * 1024)
        .spawn(move || {
            let mut child = child;
            child.wait()
        })
}

/// Spawns `cmd` and hands the child to [`reap`]. A spawn error is returned at once.
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    let child = cmd.spawn()?;
    // A failed thread start only means the child is not waited on, as before.
    let _ = reap(child);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reap_returns_the_exit_status() {
        let child = Command::new("git")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let status = reap(child).unwrap().join().unwrap().unwrap();
        assert!(status.success());
    }

    #[test]
    fn spawn_detached_runs_the_program() {
        let mut cmd = Command::new("git");
        cmd.arg("--version").stdout(std::process::Stdio::null());
        assert!(spawn_detached(&mut cmd).is_ok());
    }

    #[test]
    fn spawn_detached_reports_a_missing_program() {
        let mut cmd = Command::new("koopagit-no-such-program-for-test");
        assert!(spawn_detached(&mut cmd).is_err());
    }
}
