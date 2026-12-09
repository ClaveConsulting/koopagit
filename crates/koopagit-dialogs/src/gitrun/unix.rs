//! Unix: git leads a new process group, and signals go to the whole group.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

/// Git's process group; its id is git's pid.
pub struct Tree {
    pgid: libc::pid_t,
}

/// Starts `cmd` as the leader of a new process group. Every process git
/// starts joins that group unless it changes its group itself.
pub fn spawn(cmd: &mut Command) -> io::Result<(Child, Tree)> {
    cmd.process_group(0);
    let child = cmd.spawn()?;
    let pgid = child.id() as libc::pid_t;
    Ok((child, Tree { pgid }))
}

impl Tree {
    /// SIGTERM to the group, so git can remove `index.lock` and its ref locks.
    pub fn stop_gently(&self) {
        self.signal(libc::SIGTERM);
    }

    /// SIGKILL to the group.
    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
    }

    fn signal(&self, sig: libc::c_int) {
        // SAFETY: plain syscall. The group id is reserved while git is not yet
        // reaped, which the runner guarantees while a `Tree` is stored. An
        // empty group (ESRCH) is not an error here.
        unsafe {
            libc::kill(-self.pgid, sig);
        }
    }
}

/// Waits until git has exited, without reaping it, so its pid and process
/// group id stay reserved while it is a zombie.
pub fn wait_exit(child: &Child) {
    loop {
        // SAFETY: `info` is a plain C struct the call fills in.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if r == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
    }
}
