//! Runs the built `koopagit-shell status` on names that are not UTF-8.
#![cfg(unix)]

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use koopagit_core::git_cli::Git;

#[test]
fn status_survives_a_non_utf8_name() {
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
        git.run(["config", k, v]).unwrap();
    }
    std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-qm", "one"]).unwrap();
    std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
    let cafe = dir.path().join(OsStr::from_bytes(b"caf\xe9.txt"));
    if let Err(e) = std::fs::write(&cafe, "c\n") {
        eprintln!("skipped: this file system refuses a non-UTF-8 name ({e})");
        return;
    }
    let paths: Vec<OsString> = [
        cafe.clone(),
        dir.path().join("a.txt"),
        dir.path().join("b.txt"),
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    let settings = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_koopagit-shell"))
        .arg("status")
        .args(&paths)
        .env("HOME", settings.path())
        .env("XDG_CONFIG_HOME", settings.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout.last(), Some(&0));
    let records: Vec<&[u8]> = out.stdout[..out.stdout.len() - 1]
        .split(|&b| b == 0)
        .collect();
    assert_eq!(
        records.len(),
        3,
        "{:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    let record = |id: &str, p: &OsString| [id.as_bytes(), b"\t", p.as_bytes()].concat();
    assert_eq!(records[0], record("unversioned", &paths[0]));
    assert_eq!(records[1], record("modified", &paths[1]));
    assert_eq!(records[2], record("normal", &paths[2]));
}
