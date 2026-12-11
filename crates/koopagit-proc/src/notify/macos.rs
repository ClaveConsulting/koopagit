//! macOS: a distributed notification that the Finder Sync extension observes.

use std::path::{Path, PathBuf};

use core_foundation_sys::base::{CFIndex, CFRelease, kCFAllocatorDefault};
use core_foundation_sys::notification_center::{
    CFNotificationCenterGetDistributedCenter, CFNotificationCenterPostNotification,
};
use core_foundation_sys::string::{CFStringCreateWithBytes, CFStringRef, kCFStringEncodingUTF8};

/// The notification's name; the extension observes it by name.
const NAME: &str = "dev.koopagit.StatusChanged";

/// Posts `dev.koopagit.StatusChanged` with the root as the notification's object.
/// `userInfo` is not delivered to a sandboxed observer, so the root travels as the
/// object string. `paths` is not used.
pub fn changed(root: &Path, _paths: &[PathBuf]) {
    // macOS file names are UTF-8, so this conversion keeps every byte.
    let Some(root) = root.to_str() else { return };
    let name = cf_string(NAME);
    let object = cf_string(root);
    if !name.is_null() && !object.is_null() {
        // SAFETY: both strings are valid CFStrings; the center is a process-wide singleton.
        unsafe {
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDistributedCenter(),
                name,
                object.cast(),
                std::ptr::null(),
                1,
            );
        }
    }
    for s in [name, object] {
        if !s.is_null() {
            // SAFETY: created above with a +1 reference count.
            unsafe { CFRelease(s.cast()) };
        }
    }
}

/// A new CFString holding `s`, or null when it cannot be made.
fn cf_string(s: &str) -> CFStringRef {
    // SAFETY: the bytes are valid for `s.len()` and are copied by CoreFoundation.
    unsafe {
        CFStringCreateWithBytes(
            kCFAllocatorDefault,
            s.as_ptr(),
            s.len() as CFIndex,
            kCFStringEncodingUTF8,
            0,
        )
    }
}
