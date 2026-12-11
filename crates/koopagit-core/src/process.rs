//! Waiting on spawned child processes that nobody else waits on.
//!
//! A child that exits before its parent stays a zombie on Unix until it is
//! waited on. Viewers, launcher invocations and external tools are started and
//! forgotten, so a small thread per child waits on it.
//!
//! [`spawn_background`] starts a process that outlives the caller's terminal.

use std::io;
use std::process::{Child, Command, ExitStatus, Stdio};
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

/// Starts `cmd` in the background, detached from the caller's terminal:
/// standard input, output and error closed, in a new session on Linux and
/// macOS, with a hidden console on Windows. A spawn error is returned at once.
///
/// The child is not waited on. Every caller is a short-lived process (the
/// launcher, the `koopagit-shell` helper) or Explorer on Windows, where an
/// exited child leaves no zombie.
pub fn spawn_background(cmd: &mut Command) -> io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    new_session(cmd);
    hide_console(cmd);
    cmd.spawn().map(drop)
}

/// Makes the child the leader of a new session. A new session has no
/// controlling terminal, so the hangup the kernel sends when the terminal
/// closes does not reach the child, and neither does Ctrl+C.
#[cfg(unix)]
fn new_session(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs between fork and exec. `setsid` is
    // async-signal-safe, and the closure allocates nothing.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
}

#[cfg(not(unix))]
fn new_session(_cmd: &mut Command) {}

/// On Windows, a console program started from Explorer would open a console
/// window. `CREATE_NO_WINDOW` gives it a hidden console instead, which the
/// `git` processes it starts inherit. `DETACHED_PROCESS` is not used: Windows
/// ignores `CREATE_NO_WINDOW` when both are set, and every console program the
/// child started would then open its own window.
#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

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

    /// Waits up to 10 seconds for `file` and returns its text.
    fn wait_for_file(file: &std::path::Path) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !file.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the child never wrote its file"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // The file can exist before its text is written.
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::read_to_string(file).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn spawn_background_returns_while_the_child_runs_in_its_own_session() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("out");
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!(
            "sleep 0.3; echo \"$$ $(ps -o pgid= -p $$)\" > '{}'",
            file.display()
        ));
        spawn_background(&mut cmd).unwrap();
        assert!(!file.exists(), "spawn_background waited for the child");
        let text = wait_for_file(&file);
        let ids: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(ids.len(), 2, "{text:?}");
        // `setsid` makes the child the leader of its own process group.
        assert_eq!(ids[0], ids[1], "{text:?}");
    }

    #[cfg(windows)]
    #[test]
    fn spawn_background_returns_while_the_child_runs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("out");
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd");
        cmd.arg("/c").raw_arg(format!(
            "ping -n 2 127.0.0.1 > nul & echo done> \"{}\"",
            file.display()
        ));
        spawn_background(&mut cmd).unwrap();
        assert!(!file.exists(), "spawn_background waited for the child");
        assert!(wait_for_file(&file).contains("done"));
    }

    #[test]
    fn spawn_background_reports_a_missing_program() {
        let mut cmd = Command::new("koopagit-no-such-program-for-test");
        assert!(spawn_background(&mut cmd).is_err());
    }

    #[test]
    fn spawn_detached_reports_a_missing_program() {
        let mut cmd = Command::new("koopagit-no-such-program-for-test");
        assert!(spawn_detached(&mut cmd).is_err());
    }
}
