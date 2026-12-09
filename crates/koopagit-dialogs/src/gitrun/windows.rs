//! Windows: git runs in a Job Object, which holds every process it starts.
//! There is no gentle stop: upstream's Ctrl+C needs a console the dialogs do
//! not have (docs/divergences.md).

use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, INFINITE, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    WaitForSingleObject,
};

/// The Job Object git runs in. The handle is closed on drop; the job is
/// created without `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
pub struct Tree {
    job: HANDLE,
}

// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Tree {}

impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: `job` is a handle this `Tree` owns.
        unsafe {
            CloseHandle(self.job);
        }
    }
}

impl Tree {
    pub fn stop_gently(&self) {
        self.kill();
    }

    pub fn kill(&self) {
        // SAFETY: `job` is a valid job handle while `self` lives.
        unsafe {
            TerminateJobObject(self.job, 1);
        }
    }
}

/// Starts `cmd` suspended, puts it in a new job, then lets it run, so no
/// helper can start before git is in the job.
pub fn spawn(cmd: &mut Command) -> io::Result<(Child, Tree)> {
    cmd.creation_flags(CREATE_SUSPENDED);
    let mut child = cmd.spawn()?;
    match attach(&child) {
        Ok(tree) => Ok((child, tree)),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

fn attach(child: &Child) -> io::Result<Tree> {
    // SAFETY: null attributes and name create an unnamed job with defaults.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    let tree = Tree { job };
    // SAFETY: both handles are valid; the child's is owned by `child`.
    if unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) } == 0 {
        return Err(io::Error::last_os_error());
    }
    resume_main_thread(child.id())?;
    Ok(tree)
}

/// Resumes the only thread of the suspended process `pid`.
fn resume_main_thread(pid: u32) -> io::Result<()> {
    // SAFETY: a thread snapshot of the whole system; closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: THREADENTRY32 is a plain C struct; dwSize is set as required.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut result = Err(io::Error::new(
        io::ErrorKind::NotFound,
        "the started git process has no thread",
    ));
    // SAFETY: `snap` is valid and `entry` is initialised for the walk.
    let mut more = unsafe { Thread32First(snap, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: the thread id comes from the snapshot; the handle is closed.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            result = if thread.is_null() {
                Err(io::Error::last_os_error())
            } else {
                let r = unsafe { ResumeThread(thread) };
                let r = if r == u32::MAX {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                };
                unsafe { CloseHandle(thread) };
                r
            };
            break;
        }
        more = unsafe { Thread32Next(snap, &mut entry) } != 0;
    }
    // SAFETY: `snap` is the snapshot handle opened above.
    unsafe { CloseHandle(snap) };
    result
}

/// Waits until git has exited. The open process handle keeps its id
/// reserved until the `Child` is dropped.
pub fn wait_exit(child: &Child) {
    // SAFETY: the handle is valid while `child` lives.
    unsafe {
        WaitForSingleObject(child.as_raw_handle() as HANDLE, INFINITE);
    }
}
