//! Windows: the cache invalidation event and shell change notifications.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
use windows_sys::Win32::UI::Shell::{
    SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_FLUSHNOWAIT, SHCNF_PATHW, SHChangeNotify,
};

use crate::refresh::{explorer_items, folders_under};

/// The auto-reset event the Explorer extension checks before it uses its cached
/// overlay (upstream's `TortoiseGitCacheInvalidationEvent`).
const EVENT: &str = "KoopaGitCacheInvalidationEvent";
/// The most folders of the working tree that get `SHCNE_UPDATEDIR`.
const FOLDER_LIMIT: usize = 1000;

/// Sets the event, then sends `SHCNE_UPDATEITEM` for each of `explorer_items` and
/// `SHCNE_UPDATEDIR` for the root, the folders of `explorer_items` and up to
/// [`FOLDER_LIMIT`] folders of the working tree, each folder once.
pub fn changed(root: &Path, paths: &[PathBuf]) {
    invalidate_cache();
    let items = explorer_items(root, paths);
    for item in &items {
        notify(SHCNE_UPDATEITEM, item);
    }
    let mut folders: Vec<PathBuf> = std::iter::once(root.to_path_buf())
        .chain(items.into_iter().filter(|p| p.is_dir()))
        .chain(folders_under(root, FOLDER_LIMIT))
        .collect();
    let mut seen = std::collections::HashSet::new();
    folders.retain(|f| seen.insert(f.clone()));
    for folder in &folders {
        notify(SHCNE_UPDATEDIR, folder);
    }
}

/// Sets the named auto-reset event. When no Explorer extension holds it, it
/// vanishes on `CloseHandle`, which is fine.
fn invalidate_cache() {
    let name = wide(OsStr::new(EVENT));
    // SAFETY: `name` is NUL-terminated and outlives the call; the handle is closed once.
    unsafe {
        let event = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
        }
    }
}

fn notify(event: u32, path: &Path) {
    let path = wide(path.as_os_str());
    // SAFETY: `path` is a NUL-terminated UTF-16 path, as SHCNF_PATHW requires.
    unsafe {
        SHChangeNotify(
            event as i32,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            path.as_ptr().cast(),
            std::ptr::null(),
        );
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}
