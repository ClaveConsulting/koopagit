//! Running one git command at a time in its own process tree, so that Abort
//! stops git and every process it started (`CProgressDlg::OnCancel`,
//! `KillProcessTree`). Shared by the progress dialog and the Sync dialog.
//!
//! No Slint here. The platform code lives in `unix` and `windows`; this file
//! never names a platform.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::output::spawn_reader;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

/// How long git gets to stop after a gentle stop before the whole tree is
/// killed: upstream waits 10 s after Ctrl+C.
const GRACE: Duration = Duration::from_secs(10);

/// How one [`Runner::run`] ended.
#[derive(Debug)]
pub enum RunResult {
    /// Git exited and was reaped: the exit code, `None` when a signal ended it.
    Exited(Option<i32>),
    /// The runner was aborted before this command started.
    NotStarted,
    /// Git could not be started.
    SpawnFailed(io::Error),
}

struct Slot {
    aborted: bool,
    /// The running command's process tree, stored from the spawn until git
    /// has exited and before it is reaped.
    tree: Option<sys::Tree>,
}

struct Inner {
    slot: Mutex<Slot>,
    grace: Duration,
}

/// Runs the commands of one job and stops them on [`Runner::abort`]. Clones
/// share the same state: the job thread runs, the UI thread aborts. The abort
/// flag is never reset.
#[derive(Clone)]
pub struct Runner {
    inner: Arc<Inner>,
}

impl Default for Runner {
    fn default() -> Self {
        Self::new()
    }
}

impl Runner {
    pub fn new() -> Self {
        Self::with_grace(GRACE)
    }

    pub fn with_grace(grace: Duration) -> Self {
        Runner {
            inner: Arc::new(Inner {
                slot: Mutex::new(Slot {
                    aborted: false,
                    tree: None,
                }),
                grace,
            }),
        }
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.inner.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_aborted(&self) -> bool {
        self.slot().aborted
    }

    /// Runs `cmd` to the end on the calling thread, streaming its stdout and
    /// stderr into `push`. Returns only after git has exited and been reaped.
    pub fn run(&self, cmd: Command, push: impl Fn(&str) + Send + Sync + 'static) -> RunResult {
        let push = Arc::new(push);
        let err = push.clone();
        self.run_split(cmd, move |t| push(t), move |t| err(t))
    }

    /// [`Runner::run`] with stdout and stderr streamed into separate callbacks.
    pub fn run_split(
        &self,
        mut cmd: Command,
        on_stdout: impl Fn(&str) + Send + 'static,
        on_stderr: impl Fn(&str) + Send + 'static,
    ) -> RunResult {
        // Spawning under the lock: an abort either comes first (nothing
        // starts) or finds the tree stored (and signals it).
        let mut child = {
            let mut slot = self.slot();
            if slot.aborted {
                return RunResult::NotStarted;
            }
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            match sys::spawn(&mut cmd) {
                Ok((child, tree)) => {
                    slot.tree = Some(tree);
                    child
                }
                Err(e) => return RunResult::SpawnFailed(e),
            }
        };
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|s| spawn_reader(Box::new(s) as Box<dyn Read + Send>, on_stdout)),
            child
                .stderr
                .take()
                .map(|s| spawn_reader(Box::new(s) as Box<dyn Read + Send>, on_stderr)),
        ]
        .into_iter()
        .flatten()
        .collect();
        // A pipe ends only when every process holding it has exited.
        for r in readers {
            let _ = r.join();
        }
        self.finish(child)
    }

    /// Git's pipes are closed: wait for it to exit, sweep an aborted tree,
    /// forget the tree while git is still a zombie, then reap.
    fn finish(&self, mut child: Child) -> RunResult {
        sys::wait_exit(&child);
        {
            let mut slot = self.slot();
            if slot.aborted
                && let Some(tree) = &slot.tree
            {
                tree.kill();
            }
            slot.tree = None;
        }
        RunResult::Exited(child.wait().ok().and_then(|s| s.code()))
    }

    /// Stops the running command's whole process tree: gently first, hard
    /// after the grace period. Never blocks; a second call does nothing.
    pub fn abort(&self) {
        {
            let mut slot = self.slot();
            if slot.aborted {
                return;
            }
            slot.aborted = true;
            let Some(tree) = &slot.tree else {
                // Nothing runs, and nothing starts after this.
                return;
            };
            tree.stop_gently();
        }
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(me.inner.grace);
            if let Some(tree) = &me.slot().tree {
                tree.kill();
            }
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(script);
        cmd
    }

    fn gone(pid: i32) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            // SAFETY: signal 0 only checks that the process exists.
            let r = unsafe { libc::kill(pid, 0) };
            if r == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// Runs `script` on a thread; returns the collected output
    /// and a receiver for the result.
    fn start(runner: &Runner, script: &str) -> (Arc<Mutex<String>>, mpsc::Receiver<RunResult>) {
        let out = Arc::new(Mutex::new(String::new()));
        let (tx, rx) = mpsc::channel();
        let (r, o, cmd) = (runner.clone(), out.clone(), sh(script));
        std::thread::spawn(move || {
            let res = r.run(cmd, move |t| o.lock().unwrap().push_str(t));
            let _ = tx.send(res);
        });
        (out, rx)
    }

    /// Waits until the output holds a full line and returns it as a pid.
    fn first_pid(out: &Arc<Mutex<String>>) -> i32 {
        let start = Instant::now();
        loop {
            let text = out.lock().unwrap().clone();
            if let Some((line, _)) = text.split_once('\n') {
                return line.trim().parse().unwrap();
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no pid in {text:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn abort_from_another_thread(runner: &Runner) {
        let r = runner.clone();
        std::thread::spawn(move || r.abort()).join().unwrap();
    }

    #[test]
    fn abort_ends_a_child_and_its_grandchild() {
        let runner = Runner::new();
        let (out, rx) = start(&runner, "sleep 60 & echo $!; wait");
        let grandchild = first_pid(&out);
        abort_from_another_thread(&runner);
        let res = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("run returned");
        assert!(matches!(res, RunResult::Exited(_)), "{res:?}");
        assert!(gone(grandchild));
        assert!(runner.is_aborted());
    }

    #[test]
    fn sigterm_is_escalated_to_sigkill() {
        let runner = Runner::with_grace(Duration::from_millis(200));
        let (out, rx) = start(&runner, "trap '' TERM; sleep 60 & echo $!; wait");
        let grandchild = first_pid(&out);
        abort_from_another_thread(&runner);
        let res = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("run returned");
        assert!(matches!(res, RunResult::Exited(None)), "{res:?}");
        assert!(gone(grandchild));
    }

    #[test]
    fn a_grandchild_holding_the_pipes_does_not_outlive_an_abort() {
        let runner = Runner::new();
        let (out, rx) = start(&runner, "(sleep 60; :) & echo $!; exit 0");
        let grandchild = first_pid(&out);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        abort_from_another_thread(&runner);
        let res = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("run returned");
        assert!(matches!(res, RunResult::Exited(Some(0))), "{res:?}");
        assert!(gone(grandchild));
    }

    #[test]
    fn abort_before_the_spawn_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let runner = Runner::new();
        runner.abort();
        runner.abort();
        let res = runner.run(sh(&format!("touch '{}'", marker.display())), |_| {});
        assert!(matches!(res, RunResult::NotStarted), "{res:?}");
        assert!(!marker.exists());
    }

    #[test]
    fn a_normal_run_streams_both_pipes_and_returns_the_code() {
        let runner = Runner::new();
        let out = Arc::new(Mutex::new(String::new()));
        let o = out.clone();
        let res = runner.run(sh("echo out; echo err >&2; exit 3"), move |t| {
            o.lock().unwrap().push_str(t)
        });
        assert!(matches!(res, RunResult::Exited(Some(3))), "{res:?}");
        let text = out.lock().unwrap().clone();
        assert!(text.contains("out\n") && text.contains("err\n"), "{text:?}");
        assert!(!runner.is_aborted());
    }

    #[test]
    fn run_split_keeps_stdout_and_stderr_apart() {
        let runner = Runner::new();
        let (out, err) = (
            Arc::new(Mutex::new(String::new())),
            Arc::new(Mutex::new(String::new())),
        );
        let (o, e) = (out.clone(), err.clone());
        let res = runner.run_split(
            sh("echo out; echo err >&2; exit 2"),
            move |t| o.lock().unwrap().push_str(t),
            move |t| e.lock().unwrap().push_str(t),
        );
        assert!(matches!(res, RunResult::Exited(Some(2))), "{res:?}");
        assert_eq!(*out.lock().unwrap(), "out\n");
        assert_eq!(*err.lock().unwrap(), "err\n");
    }

    #[test]
    fn a_missing_program_is_a_spawn_failure() {
        let runner = Runner::new();
        let res = runner.run(Command::new("/nonexistent/koopagit-git"), |_| {});
        assert!(matches!(res, RunResult::SpawnFailed(_)), "{res:?}");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn abort_ends_a_running_command() {
        let runner = Runner::new();
        let r = runner.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut cmd = Command::new("cmd");
            cmd.args(["/c", "ping -n 60 127.0.0.1"]);
            let _ = tx.send(r.run(cmd, |_| {}));
        });
        std::thread::sleep(Duration::from_millis(500));
        let start = Instant::now();
        runner.abort();
        let res = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("run returned");
        assert!(matches!(res, RunResult::Exited(_)), "{res:?}");
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
