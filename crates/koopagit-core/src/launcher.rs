//! The `TortoiseGitProc /command:<name> /path:<path> ...` command-line grammar.
//!
//! Shell extensions build these command lines; the launcher (`koopagit-proc`)
//! parses them. Keeping both sides here guarantees they agree.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::{Error, Result};

/// The keys whose values are file paths. Only these may hold a value that is
/// not valid UTF-8; [`Invocation::get_path`] reads them.
pub const PATH_KEYS: &[&str] = &[
    "path",
    "pathfile",
    "path2",
    "base",
    "mine",
    "theirs",
    "merged",
    "diff",
    "patchfile",
    "patchpath",
    "origfile",
    "modifiedfile",
    "outfile",
    "savepath",
    "logmsgfile",
    "droptarget",
];

/// A parsed launcher invocation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Invocation {
    /// The `/command:` value as given (TortoiseGit compares it case-sensitively
    /// with its lower-case names); [`Invocation::new`] lower-cases it.
    pub command: String,
    /// Every other `/key:value` (or bare `/key`, stored with an empty value),
    /// except `/path:`. Keys are lowercased like TortoiseGit's `CCmdLineParser`.
    params: BTreeMap<String, OsString>,
    /// The `/path:` values, in order. On Windows there is at most one, holding
    /// TortoiseGit's `*`-joined list; elsewhere each path is its own `/path:`.
    path: Vec<OsString>,
}

impl Invocation {
    pub fn new(command: impl Into<String>) -> Self {
        Invocation {
            command: command.into().to_lowercase(),
            ..Default::default()
        }
    }

    /// The invocation a `/urlhandler:<url>` command line becomes:
    /// `/command:clone /url:<clone url> /hasurlhandler`. `None` when the URL
    /// is not one KoopaGit opens ([`crate::startup::url_handler`]).
    pub fn from_url_handler(url: &str) -> Option<Self> {
        let url = crate::startup::url_handler(url)?;
        Some(
            Invocation::new("clone")
                .with("url", url)
                .with_switch("hasurlhandler"),
        )
    }

    /// Builder: sets `/key:value`. Setting `path` replaces every path.
    pub fn with(mut self, key: &str, value: impl Into<OsString>) -> Self {
        let key = key.to_lowercase();
        if key == "path" {
            self.path = vec![value.into()];
        } else {
            self.params.insert(key, value.into());
        }
        self
    }

    /// Builder: sets `/path:` from one or more paths. On Windows they are
    /// `*`-separated as TortoiseGit does; elsewhere each one is its own
    /// `/path:` argument, since `*` is legal in a file name there.
    pub fn with_paths<P: Into<PathBuf>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        let paths: Vec<OsString> = paths
            .into_iter()
            .map(|p| p.into().into_os_string())
            .collect();
        if paths.is_empty() {
            return self;
        }
        if cfg!(windows) {
            self.path = vec![paths.join(OsStr::new("*"))];
        } else {
            self.path = paths;
        }
        self
    }

    /// Builder: sets a bare `/key` switch.
    pub fn with_switch(self, key: &str) -> Self {
        self.with(key, "")
    }

    /// Builder: removes `/key` (`path` removes every path).
    pub fn without(mut self, key: &str) -> Self {
        let key = key.to_lowercase();
        if key == "path" {
            self.path.clear();
        } else {
            self.params.remove(&key);
        }
        self
    }

    /// Parses launcher arguments (excluding the program name) like TortoiseGit's
    /// `CCmdLineParser`: `/key:value`, `-key:value`, `/key value` and bare `/key`.
    /// Keys are case-insensitive; if a key is repeated the first occurrence wins,
    /// except `/path:` outside Windows, where every occurrence is one more path.
    /// A value that is not valid UTF-8 is accepted only for a [`PATH_KEYS`] key.
    /// A value that starts with `"` ends at the next lone `"`, and `""` inside it
    /// is one `"`. On Linux and macOS a [`PATH_KEYS`] key in the `/key value`
    /// form also takes a value that starts with `/` (an absolute path), unless
    /// it has the shape `/<name>:`, which is the next key.
    pub fn parse<I, S>(args: I) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let args: Vec<Vec<u8>> = args
            .into_iter()
            .map(|a| a.into().into_encoded_bytes())
            .collect();
        let mut inv = Invocation::default();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            i += 1;
            let Some(body) = arg.strip_prefix(b"/").or_else(|| arg.strip_prefix(b"-")) else {
                return Err(Error::InvalidCommandLine(format!(
                    "unexpected argument '{}' (expected /key:value)",
                    String::from_utf8_lossy(arg)
                )));
            };
            let (key, value): (&[u8], Cow<[u8]>) = match body.iter().position(|&b| b == b':') {
                Some(colon) => (&body[..colon], unquote(&body[colon + 1..])),
                // `/key value`: the next argument is the value unless it is an option.
                None => match args.get(i) {
                    Some(next) if takes_value(body, next) => {
                        i += 1;
                        (body, unquote(next))
                    }
                    _ => (body, Cow::Borrowed(&b""[..])),
                },
            };
            let Ok(key) = std::str::from_utf8(key) else {
                return Err(Error::InvalidCommandLine(format!(
                    "the key in '{}' is not valid UTF-8",
                    String::from_utf8_lossy(arg)
                )));
            };
            if key.is_empty() {
                return Err(Error::InvalidCommandLine(format!(
                    "empty key in '{}'",
                    String::from_utf8_lossy(arg)
                )));
            }
            let key = key.to_lowercase();
            // SAFETY: `value` is a whole argument or the part of one after its
            // first ASCII ':', with ASCII quotes removed at its ends or out of a
            // `""` pair (whose other `"` stays between the pieces), so every cut
            // is at an ASCII byte: a valid split point of the encoded bytes.
            let value = unsafe { OsString::from_encoded_bytes_unchecked(value.into_owned()) };
            if value.to_str().is_none() && !PATH_KEYS.contains(&key.as_str()) {
                return Err(Error::InvalidCommandLine(format!(
                    "the value of /{key} is not valid UTF-8"
                )));
            }
            if key == "path" {
                if !cfg!(windows) || inv.path.is_empty() {
                    inv.path.push(value);
                }
            } else {
                inv.params.entry(key).or_insert(value);
            }
        }
        match inv.params.remove("command") {
            Some(c) if !c.is_empty() => inv.command = c.to_string_lossy().into_owned(),
            // TortoiseGitProc without /command shows the About dialog.
            _ => inv.command = "about".to_owned(),
        }
        Ok(inv)
    }

    /// Renders back to argument form (program name excluded).
    pub fn to_args(&self) -> Vec<OsString> {
        let arg = |k: &str, v: &OsStr| {
            let mut a = OsString::from(format!("/{k}"));
            if !v.is_empty() {
                a.push(":");
                a.push(escape_value(v));
            }
            a
        };
        let mut args = vec![OsString::from(format!("/command:{}", self.command))];
        let mut paths_done = self.path.is_empty();
        for (k, v) in &self.params {
            if !paths_done && k.as_str() > "path" {
                args.extend(self.path.iter().map(|p| arg("path", p)));
                paths_done = true;
            }
            args.push(arg(k, v));
        }
        if !paths_done {
            args.extend(self.path.iter().map(|p| arg("path", p)));
        }
        args
    }

    /// The value of `/key` when it is valid UTF-8. For `path` that is the single
    /// path when there is exactly one; [`Invocation::paths`] gives every path.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_os(key)?.to_str()
    }

    /// The raw value of `/key`, as [`Invocation::get`] but without the UTF-8 check.
    pub fn get_os(&self, key: &str) -> Option<&OsStr> {
        let key = key.to_lowercase();
        if key == "path" {
            match self.path.as_slice() {
                [one] => Some(one.as_os_str()),
                _ => None,
            }
        } else {
            self.params.get(&key).map(OsString::as_os_str)
        }
    }

    /// The value of the path key `/key` as a path.
    pub fn get_path(&self, key: &str) -> Option<PathBuf> {
        self.get_os(key).map(PathBuf::from)
    }

    /// Whether `/key` is present (with or without a value).
    pub fn has(&self, key: &str) -> bool {
        let key = key.to_lowercase();
        if key == "path" {
            !self.path.is_empty()
        } else {
            self.params.contains_key(&key)
        }
    }

    /// Integer value of `/key:n`, like `CCmdLineParser::GetLongVal`.
    pub fn get_long(&self, key: &str) -> Option<i64> {
        self.get(key)?.trim().parse().ok()
    }

    /// The target paths: every `/path:` (split on `*` on Windows), plus the
    /// records of `/pathfile:`.
    pub fn paths(&self) -> Result<Vec<PathBuf>> {
        if self.has("path") && self.has("pathfile") {
            return Err(Error::InvalidCommandLine(
                "The parameters '/path' and '/pathfile' are mutually exclusive.\nYou must only specify one of them.".to_owned(),
            ));
        }
        if self.path.iter().any(|p| p.is_empty()) {
            return Err(Error::InvalidCommandLine("invalid /path".to_owned()));
        }
        let mut paths: Vec<PathBuf> = if cfg!(windows) {
            self.path
                .iter()
                .flat_map(|p| {
                    p.to_string_lossy()
                        .split('*')
                        .filter(|p| !p.is_empty())
                        .map(PathBuf::from)
                        .collect::<Vec<_>>()
                })
                .collect()
        } else {
            self.path.iter().map(PathBuf::from).collect()
        };
        if let Some(file) = self.get_path("pathfile") {
            let contents = std::fs::read(&file)?;
            paths.extend(decode_pathfile(&contents));
            if self.has("deletepathfile") {
                let _ = std::fs::remove_file(&file);
            }
        }
        Ok(paths)
    }

    /// `/closeonend:n`, TortoiseGit's progress-dialog auto-close mode
    /// (overrides the `AutoCloseGitProgress` setting).
    pub fn close_on_end(&self) -> Option<CloseOnEnd> {
        self.has("closeonend")
            .then(|| CloseOnEnd::from_value(self.get_long("closeonend").unwrap_or(0)))
    }
}

/// Progress-dialog auto-close modes (`AUTOCLOSE_*`, `ProgressDlg.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloseOnEnd {
    /// 0: close manually.
    #[default]
    Manual,
    /// 1: close on success if no post-command buttons are offered.
    IfNoOptions,
    /// 2: close on success.
    IfNoErrors,
}

impl CloseOnEnd {
    /// Values 3 and 4 are documented upstream but unimplemented; like any
    /// other value they mean "manual".
    pub fn from_value(v: i64) -> Self {
        match v {
            1 => CloseOnEnd::IfNoOptions,
            2 => CloseOnEnd::IfNoErrors,
            _ => CloseOnEnd::Manual,
        }
    }

    /// The mode both progress dialogs' constructors pick: `/closeonend:N`
    /// when given, else the `AutoCloseGitProgress` setting.
    pub fn choose(command_line: Option<CloseOnEnd>, setting: u32) -> CloseOnEnd {
        command_line.unwrap_or_else(|| CloseOnEnd::from_value(i64::from(setting)))
    }

    /// Whether a window closes itself when its job ends (`OnCmdEnd`): never
    /// on failure; with IfNoOptions only when no post-command button is offered.
    pub fn closes(self, ok: bool, has_post_actions: bool) -> bool {
        ok && match self {
            CloseOnEnd::Manual => false,
            CloseOnEnd::IfNoOptions => !has_post_actions,
            CloseOnEnd::IfNoErrors => true,
        }
    }
}

/// Reads a value as `CCmdLineParser` does: one that starts with `"` runs to the
/// next `"` not followed by another `"`, with `""` read as one `"` and the bytes
/// after the closing `"` dropped. Any other value is returned unchanged.
fn unquote(v: &[u8]) -> Cow<'_, [u8]> {
    let Some(rest) = v.strip_prefix(b"\"") else {
        return Cow::Borrowed(v);
    };
    let mut out = Vec::with_capacity(rest.len());
    let mut bytes = rest.iter().copied().peekable();
    while let Some(b) = bytes.next() {
        if b == b'"' && bytes.next_if_eq(&b'"').is_none() {
            break;
        }
        out.push(b);
    }
    Cow::Owned(out)
}

/// `CCmdLineParser::EscapeValue` for a value that starts with `"`: wrapped in
/// quotes with every `"` doubled, so [`unquote`] gives it back. Other values
/// are written as they are.
fn escape_value(v: &OsStr) -> Cow<'_, OsStr> {
    let bytes = v.as_encoded_bytes();
    if !bytes.starts_with(b"\"") {
        return Cow::Borrowed(v);
    }
    let mut out = vec![b'"'];
    for &b in bytes {
        if b == b'"' {
            out.push(b'"');
        }
        out.push(b);
    }
    out.push(b'"');
    // SAFETY: only ASCII quotes were inserted, between whole encoded characters.
    Cow::Owned(unsafe { OsString::from_encoded_bytes_unchecked(out) })
}

/// Whether `next` is the value of the bare key `/key` (the `/key value` form).
fn takes_value(key: &[u8], next: &[u8]) -> bool {
    if next.starts_with(b"-") {
        return false;
    }
    if !next.starts_with(b"/") {
        return true;
    }
    // On Linux and macOS an absolute path starts with `/`. A path key is never
    // a bare switch, so it takes such a value unless it looks like `/<name>:`.
    cfg!(unix)
        && std::str::from_utf8(key).is_ok_and(|k| PATH_KEYS.contains(&k.to_lowercase().as_str()))
        && !looks_like_key(next)
}

/// `/<name>:<anything>` with a name of one or more ASCII letters or digits.
fn looks_like_key(arg: &[u8]) -> bool {
    let Some(body) = arg.strip_prefix(b"/") else {
        return false;
    };
    let name_len = body
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    name_len > 0 && body.get(name_len) == Some(&b':')
}

/// Writes a pathfile `decode_pathfile` reads: UTF-8 lines on Windows, each
/// path's raw bytes followed by a NUL byte on Linux and macOS.
pub fn encode_pathfile(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for p in paths {
        if cfg!(windows) {
            bytes.extend(p.to_string_lossy().as_bytes());
            bytes.push(b'\n');
        } else {
            bytes.extend(p.as_os_str().as_encoded_bytes());
            bytes.push(0);
        }
    }
    bytes
}

/// Reads a pathfile by its first bytes: `FF FE` is TortoiseGit's UTF-16LE
/// lines; otherwise a NUL byte means NUL-terminated raw paths (written on
/// Linux and macOS, where a name may hold a newline or trailing spaces);
/// otherwise UTF-8 lines with an optional BOM.
fn decode_pathfile(bytes: &[u8]) -> Vec<PathBuf> {
    let lines = |text: &str| -> Vec<PathBuf> {
        text.lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return lines(&String::from_utf16_lossy(&units));
    }
    if bytes.contains(&0) {
        return bytes
            .split(|&b| b == 0)
            .filter(|r| !r.is_empty())
            .map(path_from_bytes)
            .collect();
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    lines(&String::from_utf8_lossy(bytes))
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_drops_a_key() {
        let inv = Invocation::new("rebase")
            .with("upstream", "main")
            .with_switch("force")
            .with_paths(["/r"]);
        let rest = inv.without("Upstream");
        assert!(!rest.has("upstream"));
        assert!(rest.has("force"));
        assert!(rest.has("path"));
        assert!(!rest.clone().without("path").has("path"));
    }

    #[test]
    fn encoded_pathfiles_decode_to_the_same_paths() {
        let paths = [
            PathBuf::from("/r/with space.patch"),
            PathBuf::from("/r/Grüße 日本.patch"),
            PathBuf::from("/r/plain"),
        ];
        assert_eq!(decode_pathfile(&encode_pathfile(&paths)), paths);
    }

    #[cfg(windows)]
    #[test]
    fn parses_tortoisegitproc_style_arguments() {
        let inv = Invocation::parse([
            "/command:Log",
            r#"/path:"C:\repo\a.txt*C:\repo\b""#,
            "/closeonend:2",
            "-Amend",
        ])
        .unwrap();
        assert_eq!(inv.command, "Log");
        assert_eq!(
            inv.paths().unwrap(),
            [PathBuf::from(r"C:\repo\a.txt"), PathBuf::from(r"C:\repo\b")]
        );
        assert_eq!(inv.close_on_end(), Some(CloseOnEnd::IfNoErrors));
        assert!(inv.has("amend"));
        assert_eq!(inv.get("amend"), Some(""));
    }

    #[test]
    fn close_mode_command_line_beats_the_setting() {
        use CloseOnEnd::*;
        assert_eq!(CloseOnEnd::choose(Some(Manual), 2), Manual);
        assert_eq!(CloseOnEnd::choose(Some(IfNoErrors), 0), IfNoErrors);
        let from_setting: Vec<CloseOnEnd> = (0..4).map(|v| CloseOnEnd::choose(None, v)).collect();
        assert_eq!(from_setting, [Manual, IfNoOptions, IfNoErrors, Manual]);
    }

    #[test]
    fn close_mode_table() {
        use CloseOnEnd::*;
        // (mode, ok, has_post_actions) -> closes
        let table = [
            (Manual, true, false, false),
            (Manual, true, true, false),
            (Manual, false, false, false),
            (Manual, false, true, false),
            (IfNoOptions, true, false, true),
            (IfNoOptions, true, true, false),
            (IfNoOptions, false, false, false),
            (IfNoOptions, false, true, false),
            (IfNoErrors, true, false, true),
            (IfNoErrors, true, true, true),
            (IfNoErrors, false, false, false),
            (IfNoErrors, false, true, false),
        ];
        for (mode, ok, post, want) in table {
            assert_eq!(mode.closes(ok, post), want, "{mode:?} ok={ok} post={post}");
        }
    }

    #[test]
    fn space_separated_values_first_key_wins_and_exclusive_paths() {
        let inv = Invocation::parse([
            "/command",
            "commit",
            "/logmsg",
            "hi",
            "/LogMsg:other",
            "/closeonend:4",
        ])
        .unwrap();
        assert_eq!(inv.command, "commit");
        assert_eq!(inv.get("logmsg"), Some("hi"));
        assert_eq!(inv.close_on_end(), Some(CloseOnEnd::Manual));
        let both = Invocation::parse(["/command:add", "/path:a", "/pathfile:b"]).unwrap();
        assert!(both.paths().is_err());
    }

    fn parsed(args: &[&str]) -> Invocation {
        Invocation::parse(args).unwrap()
    }

    #[test]
    fn the_command_keeps_its_case() {
        assert_eq!(parsed(&["/command:Log"]).command, "Log");
        assert_eq!(parsed(&["/command:log"]).command, "log");
        assert_eq!(parsed(&["/path:x"]).command, "about");
        assert_eq!(parsed(&["/command:"]).command, "about");
    }

    #[test]
    fn quoted_values() {
        let cases: &[(&[&str], &str)] = &[
            (&[r#"/logmsg:"a ""b"" c""#], r#"a "b" c"#),
            (&["/logmsg", r#""x""#], "x"),
            (&[r#"/logmsg:"open"#], "open"),
            (&[r#"/logmsg:"a"tail"#], "a"),
            (&[r#"/logmsg:x"y"#], r#"x"y"#),
            (&["/logmsg", r#""say ""hi""""#], r#"say "hi""#),
            (&[r#"/logmsg:"""#], ""),
        ];
        for (args, want) in cases {
            assert_eq!(parsed(args).get("logmsg"), Some(*want), "{args:?}");
        }
    }

    #[test]
    fn values_with_quotes_round_trip() {
        for value in [r#""quoted""#, r#"a"b"#, r#"""#, r#""a""b"#] {
            let inv = Invocation::new("commit").with("logmsg", value);
            let args = inv.to_args();
            assert_eq!(Invocation::parse(args.clone()).unwrap(), inv, "{args:?}");
        }
        let args = Invocation::new("commit").with("logmsg", r#""q""#).to_args();
        assert_eq!(args[1], r#"/logmsg:"""q""""#);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_key_takes_a_slash_value_on_unix() {
        let inv = parsed(&["/command:log", "/path", "/home/me/repo"]);
        assert_eq!(inv.paths().unwrap(), [PathBuf::from("/home/me/repo")]);
        let inv = parsed(&["/path", "/tmp", "/command:log"]);
        assert_eq!(inv.paths().unwrap(), [PathBuf::from("/tmp")]);
        assert_eq!(inv.command, "log");
        let inv = parsed(&["/path", "/command:log"]);
        assert_eq!(inv.get("path"), Some(""));
        assert!(inv.paths().is_err());
        assert_eq!(inv.command, "log");
        let inv = parsed(&["/logmsg", "/x"]);
        assert_eq!(inv.get("logmsg"), Some(""));
        assert!(inv.has("x"));
        let inv = parsed(&["/path", "-x"]);
        assert_eq!(inv.get("path"), Some(""));
        assert!(inv.has("x"));
        let inv = parsed(&["/PathFile", "/tmp/list", "/merged", "/r/m"]);
        assert_eq!(inv.get("pathfile"), Some("/tmp/list"));
        assert_eq!(inv.get("merged"), Some("/r/m"));
        let inv = parsed(&["/path", "/a:b"]);
        assert_eq!(inv.get("path"), Some(""));
        assert!(inv.has("a"));
    }

    #[cfg(windows)]
    #[test]
    fn a_slash_value_is_the_next_key_on_windows() {
        let inv = parsed(&["/path", r"C:\r"]);
        assert_eq!(inv.get("path"), Some(r"C:\r"));
        let inv = parsed(&["/path", "/x"]);
        assert_eq!(inv.get("path"), Some(""));
        assert!(inv.has("x"));
    }

    #[test]
    fn url_handler_invocations() {
        let inv = Invocation::from_url_handler("tgit://clone/https://h/r.git").unwrap();
        assert_eq!(inv.command, "clone");
        assert_eq!(inv.get("url"), Some("https://h/r.git"));
        assert!(inv.has("hasurlhandler"));
        assert!(!inv.has("path"));
        assert_eq!(Invocation::from_url_handler("https://h/r.git"), None);
    }

    #[test]
    fn missing_command_means_about() {
        assert_eq!(
            Invocation::parse(Vec::<String>::new()).unwrap().command,
            "about"
        );
        assert!(Invocation::parse(["log"]).is_err());
    }

    #[test]
    fn round_trips_and_reads_pathfile() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("paths.tmp");
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "/x/one\r\n/x/two\r\n".encode_utf16() {
            utf16.extend(u.to_le_bytes());
        }
        std::fs::write(&file, utf16).unwrap();
        let inv = Invocation::new("commit")
            .with("pathfile", file.as_os_str())
            .with_switch("deletepathfile");
        let parsed = Invocation::parse(inv.to_args()).unwrap();
        assert_eq!(parsed, inv);
        assert_eq!(
            parsed.paths().unwrap(),
            [PathBuf::from("/x/one"), PathBuf::from("/x/two")]
        );
        assert!(!file.exists());
    }

    #[cfg(not(windows))]
    #[test]
    fn a_star_is_part_of_the_name_outside_windows() {
        let inv =
            Invocation::parse(["/command:Log", r#"/path:"C:\repo\a.txt*C:\repo\b""#]).unwrap();
        assert_eq!(
            inv.paths().unwrap(),
            [PathBuf::from(r"C:\repo\a.txt*C:\repo\b")]
        );
        let two = Invocation::parse(["/command:log", "/path:/r/a", "/PATH:/r/b"]).unwrap();
        assert_eq!(
            two.paths().unwrap(),
            [PathBuf::from("/r/a"), PathBuf::from("/r/b")]
        );
        assert_eq!(two.get("path"), None);
        assert!(two.has("path"));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_values_only_for_path_keys() {
        use std::os::unix::ffi::OsStrExt;
        let name = OsStr::from_bytes(b"/r/caf\xe9.txt");
        let mut arg = OsString::from("/path:");
        arg.push(name);
        let inv = Invocation::parse([OsString::from("/command:commit"), arg]).unwrap();
        assert_eq!(inv.paths().unwrap(), [PathBuf::from(name)]);
        assert_eq!(
            inv.get_path("path").as_deref(),
            Some(std::path::Path::new(name))
        );
        assert_eq!(inv.get("path"), None);
        let parsed = Invocation::parse(inv.to_args()).unwrap();
        assert_eq!(parsed, inv);

        let mut msg = OsString::from("/logmsg:");
        msg.push(OsStr::from_bytes(b"caf\xe9"));
        let err = Invocation::parse([OsString::from("/command:commit"), msg]).unwrap_err();
        assert!(matches!(err, Error::InvalidCommandLine(_)), "{err}");
        assert_eq!(
            err.to_string(),
            "invalid command line: the value of /logmsg is not valid UTF-8"
        );
    }

    #[cfg(unix)]
    #[test]
    fn odd_names_round_trip_through_the_arguments() {
        let names = ["/r/a*b", "/r/line\nbreak", "/r/trailing  "];
        let inv = Invocation::new("commit").with_paths(names);
        let args = inv.to_args();
        assert_eq!(args.len(), 4);
        let parsed = Invocation::parse(args).unwrap();
        assert_eq!(parsed, inv);
        assert_eq!(parsed.paths().unwrap(), names.map(PathBuf::from));
    }

    #[cfg(unix)]
    #[test]
    fn reads_a_nul_separated_pathfile_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("paths.tmp");
        std::fs::write(
            &file,
            b"/r/a*b\0/r/line\nbreak\0/r/trailing  \0/r/caf\xe9\0",
        )
        .unwrap();
        let inv = Invocation::new("commit").with("pathfile", file.as_os_str());
        assert_eq!(
            inv.paths().unwrap(),
            [
                PathBuf::from("/r/a*b"),
                PathBuf::from("/r/line\nbreak"),
                PathBuf::from("/r/trailing  "),
                PathBuf::from(OsStr::from_bytes(b"/r/caf\xe9")),
            ]
        );
        assert!(file.exists());
    }

    #[test]
    fn reads_utf16_with_crlf_and_utf8_pathfiles() {
        let dir = tempfile::tempdir().unwrap();
        let utf16_file = dir.path().join("utf16.tmp");
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "/x/é one  \r\n\r\n/x/two\r\n".encode_utf16() {
            utf16.extend(u.to_le_bytes());
        }
        std::fs::write(&utf16_file, utf16).unwrap();
        let inv = Invocation::new("add").with("pathfile", utf16_file.as_os_str());
        assert_eq!(
            inv.paths().unwrap(),
            [PathBuf::from("/x/é one"), PathBuf::from("/x/two")]
        );
        let utf8_file = dir.path().join("utf8.tmp");
        std::fs::write(&utf8_file, "\u{FEFF}/x/a \n/x/b\n").unwrap();
        let inv = Invocation::new("add").with("pathfile", utf8_file.as_os_str());
        assert_eq!(
            inv.paths().unwrap(),
            [PathBuf::from("/x/a"), PathBuf::from("/x/b")]
        );
    }
}
