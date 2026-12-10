//! Runs the built `koopagit-shell status` across two repositories and a folder
//! outside any repository, and on names that are not UTF-8.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use koopagit_core::git_cli::Git;

fn repo(dir: &Path) {
    let git = Git::new(dir);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@e"]).unwrap();
    git.run(["config", "commit.gpgsign", "false"]).unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/b.txt"), "b").unwrap();
    git.run(["add", "."]).unwrap();
    git.run(["commit", "-qm", "i"]).unwrap();
}

struct Fixture {
    _dirs: Vec<tempfile::TempDir>,
    settings: PathBuf,
    /// The folder the binary runs in: inside the first work tree.
    cwd: PathBuf,
    paths: Vec<PathBuf>,
    expected: String,
}

fn fixture() -> Fixture {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    repo(one.path());
    repo(two.path());
    let settings = outside.path().join("settings.ini");
    std::fs::write(&settings, "").unwrap();
    std::fs::write(one.path().join("a.txt"), "changed").unwrap();
    std::fs::write(two.path().join("new.txt"), "n").unwrap();
    std::fs::create_dir(one.path().join("empty")).unwrap();

    let one_root = one.path().canonicalize().unwrap();
    let two_root = two.path().canonicalize().unwrap();
    let out_root = outside.path().canonicalize().unwrap();
    let cases = [
        (one_root.join("a.txt"), "modified"),
        (two_root.join("new.txt"), "unversioned"),
        (out_root.join("settings.ini"), "none"),
        (one_root.join("sub"), "normal"),
        // Only an untracked file in it, and UnversionedAsModified is off.
        (two_root.clone(), "normal"),
        (one_root.clone(), "modified"),
        (two_root.join("a.txt"), "normal"),
        (one_root.join("a.txt"), "modified"),
        (one_root.join("sub/b.txt"), "normal"),
        (out_root.join("missing.txt"), "none"),
        (one_root.join("empty"), "unversioned"),
        (one_root.join("missing.txt"), "none"),
        (one_root.join("sub/missing.txt"), "none"),
    ];
    let expected = cases
        .iter()
        .map(|(p, id)| format!("{id}\t{}\0", p.display()))
        .collect();
    Fixture {
        cwd: one_root.join("sub"),
        _dirs: vec![one, two, outside],
        settings,
        paths: cases.into_iter().map(|(p, _)| p).collect(),
        expected,
    }
}

fn run(f: &Fixture, args: &[&str], stdin: Option<&[u8]>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_koopagit-shell"))
        .args(args)
        .current_dir(&f.cwd)
        .env("KOOPAGIT_SETTINGS", &f.settings)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn stdout(out: &Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn status_prints_one_record_per_path_in_order() {
    let f = fixture();
    let mut args = vec!["status".to_owned()];
    args.extend(f.paths.iter().map(|p| p.display().to_string()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(stdout(&run(&f, &args, None)), f.expected);
}

#[test]
fn status_reads_paths_from_stdin() {
    let f = fixture();
    let joined = |sep: &str, end: &str| {
        let mut s: String = f
            .paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(sep);
        s.push_str(end);
        s
    };
    for input in [
        joined("\0", "\0"),
        joined("\0", ""),
        joined("\n", "\n"),
        joined("\r\n", "\r\n"),
        joined("\n\n", ""),
    ] {
        let out = run(
            &f,
            &["status", "--stdin", "ignored-arg"],
            Some(input.as_bytes()),
        );
        assert_eq!(stdout(&out), f.expected, "input {input:?}");
    }
    // An empty list prints nothing, with or without --stdin.
    assert_eq!(stdout(&run(&f, &["status"], None)), "");
    assert_eq!(stdout(&run(&f, &["status", "--stdin"], Some(b""))), "");
}

#[test]
fn help_succeeds_and_mentions_stdin() {
    let f = fixture();
    for flag in ["--help", "-h", "help"] {
        let text = stdout(&run(&f, &[flag], None));
        assert!(text.contains("--stdin"), "{flag}: {text}");
        assert!(text.contains("separated by NUL"), "{flag}: {text}");
    }
    let bad = run(&f, &["bogus"], None);
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--stdin"));
}

#[cfg(unix)]
#[test]
fn status_survives_a_non_utf8_name() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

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
    let stdin: Vec<u8> = paths
        .iter()
        .flat_map(|p| [p.as_bytes(), b"\0"].concat())
        .collect();
    // The names as arguments, then as a NUL-separated list on standard input.
    for via_stdin in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_koopagit-shell"));
        cmd.arg("status")
            .env("HOME", settings.path())
            .env("XDG_CONFIG_HOME", settings.path())
            .env("KOOPAGIT_SETTINGS", settings.path().join("settings.ini"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if via_stdin {
            cmd.arg("--stdin").stdin(Stdio::piped());
        } else {
            cmd.args(&paths).stdin(Stdio::null());
        }
        let mut child = cmd.spawn().unwrap();
        if via_stdin {
            child.stdin.take().unwrap().write_all(&stdin).unwrap();
        }
        let out = child.wait_with_output().unwrap();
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
        assert_eq!(records[0], record("unversioned", &paths[0]), "{via_stdin}");
        assert_eq!(records[1], record("modified", &paths[1]), "{via_stdin}");
        assert_eq!(records[2], record("normal", &paths[2]), "{via_stdin}");
    }
}

#[test]
fn menu_reads_paths_from_stdin() {
    let f = fixture();
    let names: Vec<String> = f.paths.iter().map(|p| p.display().to_string()).collect();
    let with_args = |pre: &[&str]| {
        let mut args: Vec<&str> = vec!["menu"];
        args.extend_from_slice(pre);
        args.push("--");
        args.extend(names.iter().map(String::as_str));
        stdout(&run(&f, &args, None))
    };
    let plain = with_args(&[]);
    let extended = with_args(&["--extended"]);
    assert!(plain.starts_with('{'), "{plain}");
    assert_ne!(plain, extended);

    let nul: String = names.iter().map(|n| format!("{n}\0")).collect();
    let lines: String = names.iter().map(|n| format!("{n}\n")).collect();
    for input in [&nul, &lines] {
        let out = run(
            &f,
            &["menu", "--stdin", "ignored-arg"],
            Some(input.as_bytes()),
        );
        assert_eq!(stdout(&out), plain, "input {input:?}");
        let out = run(
            &f,
            &["menu", "--stdin", "--", "ignored-arg"],
            Some(input.as_bytes()),
        );
        assert_eq!(stdout(&out), plain, "input {input:?}");
        for args in [
            ["menu", "--extended", "--stdin"],
            ["menu", "--stdin", "--extended"],
        ] {
            let out = run(&f, &args, Some(input.as_bytes()));
            assert_eq!(stdout(&out), extended, "{args:?} input {input:?}");
        }
    }
}

#[test]
fn menu_without_stdin_flag_never_reads_stdin() {
    let f = fixture();
    let name = f.paths[0].display().to_string();
    let expected = stdout(&run(&f, &["menu", "--", &name], None));
    // Paths on stdin are ignored without --stdin.
    let other = f.paths[2].display().to_string();
    let out = run(&f, &["menu", "--", &name], Some(other.as_bytes()));
    assert_eq!(stdout(&out), expected);
}

#[test]
fn help_mentions_menu_stdin() {
    let f = fixture();
    let text = stdout(&run(&f, &["--help"], None));
    assert!(
        text.contains("koopagit-shell menu [--extended] [--background <dir>] --stdin"),
        "{text}"
    );
    assert!(
        text.contains("With --stdin, `status` and `menu` read their paths from standard input"),
        "{text}"
    );
}
