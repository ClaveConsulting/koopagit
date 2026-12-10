//! The launcher's startup rules (`TortoiseProc.cpp`, `InitInstance`) as pure
//! functions over what the launcher found. None of them runs a process or
//! reads a file; `koopagit-proc` does that and shows the dialogs.

use std::ffi::OsString;
use std::path::Path;

/// The clone URL for a `/urlhandler:<url>` value, by upstream's rules: the
/// prefixes are compared case-sensitively and nothing is URL-decoded. `None`
/// for any other value, or when nothing is left after the prefix.
pub fn url_handler(url: &str) -> Option<String> {
    let clone_url = if let Some(rest) = url.strip_prefix("tgit://clone/") {
        rest
    } else if let Some(rest) = url
        .strip_prefix("github-windows://openRepo/")
        .or_else(|| url.strip_prefix("x-github-client://openRepo/"))
    {
        // The query string goes, unless the `?` is the first character.
        match rest.find('?') {
            Some(q) if q > 0 => &rest[..q],
            _ => rest,
        }
    } else if let Some(rest) = url.strip_prefix("smartgit://cloneRepo/") {
        rest
    } else if url.starts_with("git://") {
        url
    } else {
        return None;
    };
    (!clone_url.is_empty()).then(|| clone_url.to_owned())
}

/// What running `git --version` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitProbe {
    /// The executable does not exist or cannot be started.
    NotFound,
    /// It ran, but did not print a version: its output (stdout and stderr).
    Unreadable(String),
    /// `git version <major>.<minor>...`, with the first line of the output.
    Version {
        major: u32,
        minor: u32,
        line: String,
    },
}

/// The oldest git KoopaGit supports (Ubuntu 22.04's).
pub const MIN_GIT: (u32, u32) = (2, 34);

/// Why the launcher cannot use the git it found, and where to get another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitProblem {
    pub text: String,
    pub website: &'static str,
    pub website_label: &'static str,
}

impl GitProblem {
    /// The message box buttons: Set Git path, the website, Abort.
    pub fn buttons(&self) -> [&'static str; 3] {
        ["&Set Git path", self.website_label, "A&bort"]
    }
}

/// The problem with the git `exe` that `probe` describes, or `None` when it is
/// at least [`MIN_GIT`]. The texts follow the platform: `windows` names
/// git.exe and Git for Windows.
pub fn git_problem(probe: &GitProbe, exe: &Path, windows: bool) -> Option<GitProblem> {
    let text = match probe {
        GitProbe::NotFound if windows => "No git.exe found.\n\nKoopaGit requires a git.exe for its operations (e.g., such as provided by the Git for Windows package).".to_owned(),
        GitProbe::NotFound => "No git found.\n\nKoopaGit requires git for its operations (e.g., such as provided by your system's package manager).".to_owned(),
        GitProbe::Unreadable(output) => format!(
            "Could not get read version information from git.\nGot: \"{}\"",
            output.trim()
        ),
        GitProbe::Version { major, minor, .. } if (*major, *minor) >= MIN_GIT => return None,
        GitProbe::Version { line, .. } => format!(
            "KoopaGit requires Git >= {}.{}\n\nFound: {line} ({})",
            MIN_GIT.0,
            MIN_GIT.1,
            exe.display()
        ),
    };
    let (website, website_label) = if windows {
        (
            "https://gitforwindows.org/",
            "&Open Git for Windows WebSite",
        )
    } else {
        ("https://git-scm.com/downloads", "&Open Git WebSite")
    };
    Some(GitProblem {
        text,
        website,
        website_label,
    })
}

/// The text of the config error dialog, when `git config --list` failed
/// because a config file does not parse. Any other failure is `None`: git
/// reports it itself when the command runs.
pub fn config_problem(success: bool, stderr: &str) -> Option<String> {
    (!success && stderr.contains("bad config")).then(|| stderr.trim().to_owned())
}

/// The `Debug` message: the arguments (program name excluded) joined with one
/// space. An argument that is empty or holds a space, a tab or a `"` is
/// written as `EscapeValue` writes it.
pub fn debug_text(args: &[OsString]) -> String {
    args.iter()
        .map(|a| {
            let a = a.to_string_lossy();
            if a.is_empty() || a.contains([' ', '\t', '"']) {
                format!("\"{}\"", a.replace('"', "\"\""))
            } else {
                a.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The path a window title shows (`DialogTitles`). With mode 1 and `path`
/// under the work tree `root`, it is the path from the root folder's name
/// (`proj/src/a.rs`); otherwise the full path.
pub fn title_path(path: &Path, root: Option<&Path>, dialog_titles: u32) -> String {
    let shown = root
        .filter(|_| dialog_titles == 1)
        .filter(|root| path.starts_with(root))
        .and_then(Path::parent)
        .and_then(|parent| path.strip_prefix(parent).ok())
        .filter(|rel| !rel.as_os_str().is_empty());
    shown.unwrap_or(path).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn url_handler_prefixes() {
        let cases: &[(&str, Option<&str>)] = &[
            (
                "tgit://clone/https://example.com/r.git",
                Some("https://example.com/r.git"),
            ),
            (
                "github-windows://openRepo/https://github.com/o/r",
                Some("https://github.com/o/r"),
            ),
            (
                "x-github-client://openRepo/https://github.com/o/r",
                Some("https://github.com/o/r"),
            ),
            (
                "github-windows://openRepo/https://github.com/o/r?branch=main",
                Some("https://github.com/o/r"),
            ),
            (
                "x-github-client://openRepo/https://github.com/o/r?branch=x&y=1",
                Some("https://github.com/o/r"),
            ),
            (
                "github-windows://openRepo/?https://github.com/o/r",
                Some("?https://github.com/o/r"),
            ),
            (
                "smartgit://cloneRepo/ssh://host/r.git",
                Some("ssh://host/r.git"),
            ),
            ("git://host/r.git", Some("git://host/r.git")),
            // No decoding, and a `?` stays outside the GitHub prefixes.
            (
                "tgit://clone/https://h/a%20b?x=1",
                Some("https://h/a%20b?x=1"),
            ),
            ("tgit://clone/", None),
            ("smartgit://cloneRepo/", None),
            ("https://example.com/r.git", None),
            ("TGIT://clone/https://h/r", None),
            ("tgit://Clone/https://h/r", None),
            ("Git://host/r", None),
            ("", None),
        ];
        for (url, want) in cases {
            assert_eq!(url_handler(url).as_deref(), *want, "{url}");
        }
    }

    fn version(major: u32, minor: u32) -> GitProbe {
        GitProbe::Version {
            major,
            minor,
            line: format!("git version {major}.{minor}.1"),
        }
    }

    #[test]
    fn git_problems_on_windows() {
        let exe = Path::new(r"C:\Git\cmd\git.exe");
        let p = git_problem(&GitProbe::NotFound, exe, true).unwrap();
        assert_eq!(
            p.text,
            "No git.exe found.\n\nKoopaGit requires a git.exe for its operations (e.g., such as provided by the Git for Windows package)."
        );
        assert_eq!(p.website, "https://gitforwindows.org/");
        assert_eq!(
            p.buttons(),
            ["&Set Git path", "&Open Git for Windows WebSite", "A&bort"]
        );
        let p = git_problem(&GitProbe::Unreadable(" hello\n".into()), exe, true).unwrap();
        assert_eq!(
            p.text,
            "Could not get read version information from git.\nGot: \"hello\""
        );
        assert_eq!(p.website, "https://gitforwindows.org/");
        let p = git_problem(&version(2, 33), exe, true).unwrap();
        assert_eq!(
            p.text,
            "KoopaGit requires Git >= 2.34\n\nFound: git version 2.33.1 (C:\\Git\\cmd\\git.exe)"
        );
        assert_eq!(git_problem(&version(2, 34), exe, true), None);
        assert_eq!(git_problem(&version(3, 0), exe, true), None);
    }

    #[test]
    fn git_problems_on_unix() {
        let exe = Path::new("/usr/bin/git");
        let p = git_problem(&GitProbe::NotFound, exe, false).unwrap();
        assert_eq!(
            p.text,
            "No git found.\n\nKoopaGit requires git for its operations (e.g., such as provided by your system's package manager)."
        );
        assert_eq!(p.website, "https://git-scm.com/downloads");
        assert_eq!(
            p.buttons(),
            ["&Set Git path", "&Open Git WebSite", "A&bort"]
        );
        let p = git_problem(&GitProbe::Unreadable("x\ny".into()), exe, false).unwrap();
        assert_eq!(
            p.text,
            "Could not get read version information from git.\nGot: \"x\ny\""
        );
        assert_eq!(p.website_label, "&Open Git WebSite");
        let p = git_problem(&version(2, 33), exe, false).unwrap();
        assert_eq!(
            p.text,
            "KoopaGit requires Git >= 2.34\n\nFound: git version 2.33.1 (/usr/bin/git)"
        );
        assert_eq!(git_problem(&version(2, 34), exe, false), None);
        assert_eq!(git_problem(&version(3, 0), exe, false), None);
    }

    #[test]
    fn config_problems() {
        assert_eq!(config_problem(true, ""), None);
        assert_eq!(
            config_problem(false, "fatal: bad config line 3 in file .git/config\n"),
            Some("fatal: bad config line 3 in file .git/config".to_owned())
        );
        assert_eq!(
            config_problem(false, "fatal: detected dubious ownership in repository\n"),
            None
        );
    }

    #[test]
    fn debug_text_escapes_like_escape_value() {
        let args: Vec<OsString> = [
            "/command:log",
            "/path:/a b",
            r#"/logmsg:say "hi""#,
            "",
            "x\ty",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            debug_text(&args),
            r#"/command:log "/path:/a b" "/logmsg:say ""hi""" "" "x	y""#
        );
        assert_eq!(debug_text(&[]), "");
    }

    #[test]
    fn title_paths() {
        let root = PathBuf::from("/home/me/proj");
        let file = root.join("src").join("a.rs");
        let full = file.to_string_lossy().into_owned();
        assert_eq!(title_path(&file, Some(&root), 0), full);
        assert_eq!(
            title_path(&file, Some(&root), 1),
            Path::new("proj").join("src").join("a.rs").to_string_lossy()
        );
        assert_eq!(title_path(&root, Some(&root), 1), "proj");
        let outside = Path::new("/home/me/other/b.rs");
        assert_eq!(
            title_path(outside, Some(&root), 1),
            outside.to_string_lossy()
        );
        assert_eq!(title_path(&file, None, 1), full);
        assert_eq!(title_path(&file, Some(&root), 2), full);
        // A root without a parent shows the path unchanged.
        assert_eq!(title_path(Path::new("/a"), Some(Path::new("/")), 1), "/a");
    }
}
