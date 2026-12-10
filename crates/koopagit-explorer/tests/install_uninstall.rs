//! Runs install.ps1's elevated uninstall step against temporary folders.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn extension_registered() -> bool {
    Command::new("reg")
        .args([
            "query",
            r"HKCR\CLSID\{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}\InprocServer32",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn touch(dir: &Path, rel: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"").unwrap();
}

fn run_uninstall(dest: &Path) {
    let repo = repo();
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(repo.join("install.ps1"))
        .args(["-ElevatedStep", "uninstall", "-Source"])
        .arg(&repo)
        .arg("-Dest")
        .arg(dest)
        .status()
        .unwrap();
    assert!(status.success(), "install.ps1 exited with {status}");
}

/// The script would unregister a developer's real extension, so skip then.
fn skip() -> bool {
    if extension_registered() {
        eprintln!("skipped: the KoopaGit Explorer extension is registered on this machine");
        return true;
    }
    false
}

const OWN: [&str; 5] = [
    "koopagit-proc.exe",
    "koopagit-merge.exe",
    "koopagit_explorer.dll",
    "koopagit.cmd",
    "koopagit_explorer.dll.old-123",
];

#[test]
fn shared_folder_keeps_other_files() {
    if skip() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("Tools");
    for f in OWN {
        touch(&dest, f);
    }
    touch(&dest, r"icons\NormalIcon.ico");
    for f in [
        "other.exe",
        "notes.old-1",
        r"icons\other.ico",
        r"sub\keep.txt",
    ] {
        touch(&dest, f);
    }
    run_uninstall(&dest);
    assert!(dest.exists());
    for f in OWN {
        assert!(!dest.join(f).exists(), "{f} should be gone");
    }
    assert!(!dest.join(r"icons\NormalIcon.ico").exists());
    for f in [
        "other.exe",
        "notes.old-1",
        r"icons\other.ico",
        r"sub\keep.txt",
    ] {
        assert!(dest.join(f).exists(), "{f} should stay");
    }
}

#[test]
fn koopagit_only_folder_is_removed() {
    if skip() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("KoopaGit");
    for f in &OWN[..4] {
        touch(&dest, f);
    }
    touch(&dest, r"icons\ModifiedIcon.ico");
    run_uninstall(&dest);
    assert!(!dest.exists());
}

#[test]
fn missing_folder_is_not_created() {
    if skip() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("nothing");
    run_uninstall(&dest);
    assert!(!dest.exists());
}
