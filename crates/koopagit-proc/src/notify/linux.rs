//! Linux: a D-Bus signal on the session bus that the Nautilus extension subscribes to.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const OBJECT_PATH: &str = "/dev/koopagit/Shell";
const INTERFACE: &str = "dev.koopagit.Shell";
const MEMBER: &str = "StatusChanged";

/// Broadcasts `dev.koopagit.Shell.StatusChanged` with body `(ay)`: the root's raw
/// bytes, without a trailing NUL. No session bus means nothing is sent. `paths` is
/// not used.
pub fn changed(root: &Path, _paths: &[PathBuf]) {
    let Ok(bus) = zbus::blocking::Connection::session() else {
        return;
    };
    let body: (&[u8],) = (root.as_os_str().as_bytes(),);
    let _ = bus.emit_signal(None::<&str>, OBJECT_PATH, INTERFACE, MEMBER, &body);
}
