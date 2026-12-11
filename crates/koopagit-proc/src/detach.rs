//! Starting a copy of the launcher with `/wait`, so the terminal gets its
//! prompt back at once and the dialog outlives it.

use std::io;
use std::path::Path;

use koopagit_core::launcher::Invocation;

/// Starts `exe` with `invocation` and `/wait` in the background, detached from
/// the terminal, and returns without waiting for it. The copy runs the command
/// in its own process, because of `/wait`.
pub fn detach(exe: &Path, invocation: &Invocation) -> io::Result<()> {
    koopagit_core::process::spawn_background(
        std::process::Command::new(exe).args(invocation.clone().with_switch("wait").to_args()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A script that sleeps, then writes its NUL-separated arguments to `out`.
    #[cfg(unix)]
    fn fake_exe(dir: &Path, out: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("fake-exe");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nsleep 0.3\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > '{0}.tmp' && mv '{0}.tmp' '{0}'\n",
                out.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A process another test thread forks while the script is open for
        // writing holds that handle until it execs, and running the script
        // then fails with ETXTBSY. Once one run succeeds no such handle is
        // left, so the code under test never sees the error.
        loop {
            match std::process::Command::new(&script).status() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                r => {
                    r.unwrap();
                    break;
                }
            }
        }
        let _ = std::fs::remove_file(out);
        script
    }

    #[cfg(unix)]
    #[test]
    fn detach_returns_while_the_copy_runs_with_wait() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.out");
        let exe = fake_exe(dir.path(), &out);
        detach(&exe, &Invocation::new("log").with_paths(["a"])).unwrap();
        assert!(!out.exists(), "detach waited for the copy");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !out.exists() {
            assert!(std::time::Instant::now() < deadline, "the copy never ran");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read(&out).unwrap(),
            b"/command:log\0/path:a\0/wait\0"
        );
    }

    #[test]
    fn detach_reports_a_missing_program() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-launcher");
        assert!(detach(&missing, &Invocation::new("log")).is_err());
    }
}
