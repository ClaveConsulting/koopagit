//! Runs the built `koopagit-shell invoke apply-clipboard-patch`, which reads
//! the patch from standard input and starts the merge viewer.

#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

#[test]
fn apply_clipboard_patch_reads_standard_input() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("args.out");
    let viewer = dir.path().join("fake-merge");
    std::fs::write(
        &viewer,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > '{0}.tmp' && mv '{0}.tmp' '{0}'\n",
            out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&viewer, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tmp = dir.path().join("tmp");
    std::fs::create_dir(&tmp).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_koopagit-shell"))
        .args(["invoke", "apply-clipboard-patch", "/wc"])
        .env("KOOPAGIT_MERGE", &viewer)
        .env("KOOPAGIT_SETTINGS", dir.path().join("settings.ini"))
        .env("TMPDIR", &tmp)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"--- a\n+++ b\n")
        .unwrap();
    assert!(child.wait().unwrap().success());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !out.exists() {
        assert!(std::time::Instant::now() < deadline, "the viewer never ran");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let got = std::fs::read(&out).unwrap();
    let args: Vec<String> = got
        .split(|&b| b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8(a.to_vec()).unwrap())
        .collect();
    assert_eq!(args.len(), 2, "{args:?}");
    assert_eq!(args[1], "/wc");
    let file = args[0].strip_prefix("/diff:").unwrap();
    assert!(
        file.starts_with(&*tmp.join("koopagit").to_string_lossy()),
        "{file}"
    );
    assert_eq!(std::fs::read(file).unwrap(), b"--- a\n+++ b\n");
}

#[test]
fn an_empty_patch_on_standard_input_fails() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_koopagit-shell"))
        .args(["invoke", "apply-clipboard-patch"])
        .env("KOOPAGIT_MERGE", dir.path().join("none"))
        .env("KOOPAGIT_SETTINGS", dir.path().join("settings.ini"))
        .env("TMPDIR", dir.path())
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
}
