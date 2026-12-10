//! Saved Data "Authentication data" on Windows: the credentials Git
//! Credential Manager stores, whose target matches `git:*`
//! (`SetSavedDataPage.cpp`).

use windows_sys::Win32::Security::Credentials::{
    CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree,
};

/// `git:*` as a NUL-terminated wide string.
fn filter() -> Vec<u16> {
    "git:*".encode_utf16().chain(Some(0)).collect()
}

/// The target name and type of every `git:*` credential.
fn list() -> Vec<(Vec<u16>, u32)> {
    let filter = filter();
    let mut count = 0u32;
    let mut creds: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `filter` is NUL-terminated; on success `creds` points at `count`
    // credentials that stay valid until `CredFree`.
    let ok = unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut creds) };
    if ok == 0 || creds.is_null() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        // SAFETY: `i < count`, and each entry is a valid `CREDENTIALW`.
        let cred = unsafe { &**creds.add(i) };
        if cred.TargetName.is_null() {
            continue;
        }
        let mut len = 0;
        // SAFETY: `TargetName` is a NUL-terminated wide string.
        while unsafe { *cred.TargetName.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` wide chars plus the NUL are readable.
        let name = unsafe { std::slice::from_raw_parts(cred.TargetName, len + 1) }.to_vec();
        out.push((name, cred.Type));
    }
    // SAFETY: `creds` came from `CredEnumerateW`.
    unsafe { CredFree(creds as *const _) };
    out
}

/// How many `git:*` credentials are stored.
pub fn count() -> usize {
    list().len()
}

/// Deletes every `git:*` credential.
pub fn clear() -> Result<(), String> {
    let mut failed = Vec::new();
    for (name, kind) in list() {
        // SAFETY: `name` is NUL-terminated.
        if unsafe { CredDeleteW(name.as_ptr(), kind, 0) } == 0 {
            failed.push(String::from_utf16_lossy(&name[..name.len() - 1]));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Could not delete the credentials: {}",
            failed.join(", ")
        ))
    }
}
