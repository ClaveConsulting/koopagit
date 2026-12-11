//! Running the `git` executable, the way TortoiseGit does for mutating operations.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::startup::GitProbe;
use crate::{Error, Result};

/// Environment variable that overrides the git executable (TortoiseGit's "Git.exe Path" setting).
pub const GIT_EXE_ENV: &str = "KOOPAGIT_GIT";

/// Environment variable naming the askpass program git and ssh run to ask for credentials
/// (TortoiseGit's `SshAskPass.exe`). The launcher sets it; unset or empty means none.
pub const ASKPASS_ENV: &str = "KOOPAGIT_ASKPASS";

/// Captured result of a git invocation.
#[derive(Debug, Clone)]
pub struct GitOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Output of [`Git::run_capped`]: stdout up to the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capped {
    pub text: String,
    /// What git wrote, cut at the same place as `text`.
    pub bytes: Vec<u8>,
    /// Git wrote more than the cap (the text ends after the last full line
    /// before it), or `stop` ended the read.
    pub cut: bool,
}

/// Argument budget of one command line on Windows. The limit is 32,767 characters; the rest
/// leaves room for the git executable's path and for what [`compat_args`] and
/// [`Git::command`] add.
pub const WINDOWS_ARGS_BUDGET: usize = 30_000;

/// Argument budget of one command line on macOS and Linux. They allow about 1 MiB and at
/// least 2 MiB, shared with the environment, so this leaves a wide margin.
pub const UNIX_ARGS_BUDGET: usize = 128 * 1024;

/// The budget of the platform KoopaGit runs on.
#[cfg(windows)]
pub const ARGS_BUDGET: usize = WINDOWS_ARGS_BUDGET;
/// The budget of the platform KoopaGit runs on.
#[cfg(not(windows))]
pub const ARGS_BUDGET: usize = UNIX_ARGS_BUDGET;

/// What one argument adds to a command line: its UTF-8 length (never below the UTF-16 length
/// Windows counts), a space and two quotes, and one more for each `"` and `\` it may escape.
fn arg_cost(arg: &str) -> usize {
    arg.len() + 3 + arg.bytes().filter(|b| matches!(b, b'"' | b'\\')).count()
}

#[cfg(test)]
fn args_cost(args: &[String]) -> usize {
    args.iter().map(|a| arg_cost(a)).sum()
}

/// `prefix` followed by `items`, split into command lines that each stay within the
/// platform's argument budget. Every line starts with the whole `prefix`
/// (TortoiseGit's `CMassiveGitTask`). No items gives no lines.
pub fn chunk_args(prefix: &[String], items: &[String]) -> Vec<Vec<String>> {
    chunk_args_within(prefix, items, ARGS_BUDGET)
}

fn chunk_args_within(prefix: &[String], items: &[String], budget: usize) -> Vec<Vec<String>> {
    let base: usize = prefix.iter().map(|a| arg_cost(a)).sum();
    let mut lines = Vec::new();
    let mut line: Vec<String> = Vec::new();
    let mut cost = base;
    for item in items {
        let c = arg_cost(item);
        if !line.is_empty() && cost + c > budget {
            lines.push(prefix.iter().cloned().chain(line.drain(..)).collect());
            cost = base;
        }
        line.push(item.clone());
        cost += c;
    }
    if !line.is_empty() {
        lines.push(prefix.iter().cloned().chain(line).collect());
    }
    lines
}

/// A git invocation rooted in a working directory.
#[derive(Debug, Clone)]
pub struct Git {
    exe: PathBuf,
    workdir: PathBuf,
    askpass: Option<PathBuf>,
}

impl Git {
    pub fn new(workdir: impl Into<PathBuf>) -> Self {
        let exe = std::env::var_os(GIT_EXE_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("git"));
        let askpass = std::env::var_os(ASKPASS_ENV)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        Git {
            exe,
            workdir: workdir.into(),
            askpass,
        }
    }

    /// A [`Git`] that runs `exe` instead of the configured git, for tests that need a
    /// stand-in without setting the process-wide [`GIT_EXE_ENV`].
    pub fn with_exe(exe: impl Into<PathBuf>, workdir: impl Into<PathBuf>) -> Self {
        Git {
            exe: exe.into(),
            ..Git::new(workdir)
        }
    }

    /// Replaces the askpass program read from [`ASKPASS_ENV`].
    pub fn with_askpass(mut self, askpass: Option<PathBuf>) -> Self {
        self.askpass = askpass;
        self
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// The command line [`Git::command`] runs for `args`, as progress dialogs echo it
    /// (`git <args>`, after [`compat_args`] adapted it to the installed git).
    pub fn command_line<S: AsRef<str>>(&self, args: &[S]) -> String {
        let args = args.iter().map(|a| OsString::from(a.as_ref())).collect();
        let args = compat_args(args, || version_of(&self.exe));
        let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
        format!("git {}", args.join(" "))
    }

    /// A [`Command`] ready to run `git <args>` in the working directory, for callers
    /// that want to stream output (progress dialogs).
    ///
    /// Every git process starts here, so this refuses an argument holding U+FFFD:
    /// that is what a lossy UTF-8 conversion puts in place of a file name's
    /// non-UTF-8 bytes, and git would act on a different, or no, file.
    pub fn command<I, S>(&self, args: I) -> Result<Command>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        // An argument that is not UTF-8 is a real name's exact bytes and passes.
        if let Some(arg) = args
            .iter()
            .filter_map(|a| a.to_str())
            .find(|a| a.contains(char::REPLACEMENT_CHARACTER))
        {
            return Err(Error::UnrepresentablePath {
                arg: arg.to_owned(),
            });
        }
        let args = compat_args(args, || version_of(&self.exe));
        let mut cmd = Command::new(&self.exe);
        cmd.current_dir(&self.workdir)
            .envs(self.child_env())
            .stdin(Stdio::null())
            .args(args);
        Ok(cmd)
    }

    /// The variables [`Git::command`] sets on every git child.
    fn child_env(&self) -> Vec<(&'static str, OsString)> {
        let mut v: Vec<(&'static str, OsString)> = vec![
            // Never let git block on an interactive prompt or open an editor/pager.
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("GIT_EDITOR", "true".into()),
            ("GIT_PAGER", "cat".into()),
            ("LC_ALL", "C".into()),
            // KoopaGit's dialogs stay open for a long time. Git's opportunistic index refresh
            // (a lock it takes only to be helpful) must not collide with the user's own commands.
            ("GIT_OPTIONAL_LOCKS", "0".into()),
        ];
        // Git and ssh ask the askpass program before they would try the terminal
        // (CGit::CheckMsysGitDir). `force` makes ssh use it without DISPLAY or with a
        // terminal; DISPLAY is left alone (docs/divergences.md).
        if let Some(askpass) = &self.askpass {
            for key in ["GIT_ASKPASS", "SSH_ASKPASS", "GIT_ASK_YESNO"] {
                v.push((key, askpass.clone().into_os_string()));
            }
            v.push(("SSH_ASKPASS_REQUIRE", "force".into()));
        }
        v
    }

    /// The environment a git child of this [`Git`] gets: the process
    /// environment with the variables [`Git::command`] sets laid over it
    /// ("Show Environment Variables").
    pub fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        for (k, v) in self.child_env() {
            env.insert(k.into(), v);
        }
        env.into_iter().collect()
    }

    /// Runs `git <args>`, capturing output, without treating a non-zero exit as an error.
    pub fn output<I, S>(&self, args: I) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let out = self.command(args)?.output()?;
        Ok(GitOutput {
            code: out.status.code(),
            stdout: decode(out.stdout),
            stderr: decode(out.stderr),
        })
    }

    /// Like [`Git::output`], with `input` written to git's standard input. The
    /// input is written from a separate thread, so a git process that fills
    /// its output pipe first cannot block on it.
    pub fn output_with_input<I, S>(&self, args: I, input: &[u8]) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let out = self.output_bytes_with_input(args, input)?;
        Ok(GitOutput {
            code: out.status.code(),
            stdout: decode(out.stdout),
            stderr: decode(out.stderr),
        })
    }

    /// Like [`Git::output_with_input`], with git's output as raw bytes, for
    /// output that carries its own byte counts (`cat-file --batch`).
    pub fn output_bytes_with_input<I, S>(&self, args: I, input: &[u8]) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let mut child = self
            .command(args)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        let out = std::thread::scope(|scope| {
            if let Some(mut stdin) = stdin {
                scope.spawn(move || {
                    use std::io::Write;
                    // Git may exit before reading everything; its exit code tells.
                    let _ = stdin.write_all(input);
                });
            }
            child.wait_with_output()
        })?;
        Ok(out)
    }

    /// Runs `git <args>` and returns stdout, failing on a non-zero exit.
    pub fn run<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let out = self.output(args.iter().cloned())?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(Error::GitFailed {
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" "),
                code: out.code,
                stderr: out.stderr,
            })
        }
    }

    /// Runs `git <args>` and reads at most `cap` bytes of stdout, in pieces.
    /// Past the cap, the text is cut after its last full line and git is
    /// killed. `stop` is asked between reads; when it holds, git is killed
    /// and what was read so far comes back marked as cut. A non-zero exit
    /// of a git that was not killed is an error.
    pub fn run_capped<I, S>(&self, args: I, cap: usize, stop: impl Fn() -> bool) -> Result<Capped>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        use std::io::Read;

        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let mut child = self
            .command(args.iter().cloned())?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Drained on its own thread, so a chatty stderr never blocks git.
        let stderr = child.stderr.take().map(|mut e| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = e.read_to_end(&mut buf);
                buf
            })
        });
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let mut buf = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        let mut cut = false;
        loop {
            if stop() {
                cut = true;
                break;
            }
            let n = match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e.into());
                }
            };
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > cap {
                let end = buf[..cap]
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .map_or(0, |p| p + 1);
                buf.truncate(end);
                cut = true;
                break;
            }
        }
        drop(stdout);
        if cut {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let stderr = stderr
            .and_then(|t| t.join().ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        if !cut && !status.success() {
            return Err(Error::GitFailed {
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" "),
                code: status.code(),
                stderr,
            });
        }
        Ok(Capped {
            text: String::from_utf8_lossy(&buf).into_owned(),
            bytes: buf,
            cut,
        })
    }

    /// Runs each command line in order and stops at the first failure.
    pub fn run_all<I>(&self, commands: I) -> Result<()>
    where
        I: IntoIterator<Item = Vec<String>>,
    {
        for args in commands {
            self.run(args)?;
        }
        Ok(())
    }
}

/// `path` as a git command-line argument (`--file <path>`). On Windows a
/// canonicalized path starts with `\\?\`, which git cannot use: it fails to
/// lock a config file there. The prefix is dropped (`\\?\UNC\` becomes `\\`).
pub fn path_arg(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        strip_verbatim(&s).into_owned()
    } else {
        s.into_owned()
    }
}

fn strip_verbatim(s: &str) -> std::borrow::Cow<'_, str> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}").into()
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(s).into()
    }
}

/// Undoes git's C-style path quoting (`"a\"b.txt"`, `"\303\274.txt"`). Text that is not
/// wrapped in double quotes is returned unchanged. Git quotes a path that holds `"`, `\` or a
/// control character, and (unless `core.quotepath=false`) non-ASCII bytes as octal escapes.
pub fn unquote_path(s: &str) -> String {
    let Some(inner) = s
        .len()
        .checked_sub(2)
        .and_then(|_| s.strip_prefix('"'))
        .and_then(|r| r.strip_suffix('"'))
    else {
        return s.to_owned();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let Some(&esc) = bytes.get(i) else {
            out.push(b);
            break;
        };
        i += 1;
        match esc {
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b't' => out.push(b'\t'),
            b'n' => out.push(b'\n'),
            b'v' => out.push(0x0b),
            b'f' => out.push(0x0c),
            b'r' => out.push(b'\r'),
            b'"' | b'\\' => out.push(esc),
            b'0'..=b'3' => {
                let digits = bytes
                    .get(i..i + 2)
                    .filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)));
                if let Some(d) = digits {
                    out.push(((esc - b'0') << 6) | ((d[0] - b'0') << 3) | (d[1] - b'0'));
                    i += 2;
                } else {
                    out.extend([b'\\', esc]);
                }
            }
            other => out.extend([b'\\', other]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decodes git's output. Valid UTF-8 is taken as is, without a copy; other
/// bytes are replaced with U+FFFD, which [`Git::command`] then refuses to hand
/// back to git. NUL, tab and newline survive either way, so parsing stays correct.
pub fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

type Version = (u32, u32);

/// Separators in TortoiseGit's command lines that older git rejects: the command words,
/// the separator, and the first git release that accepts it there. Linux and WSL use the
/// distribution's git (Ubuntu 22.04 ships 2.34, Debian 12 2.39, Ubuntu 24.04 2.43).
/// Every other command KoopaGit passes `--` or `--end-of-options` to accepts it in 2.34
/// (checked in an `ubuntu:22.04` container). `git blame` has no form with
/// `--end-of-options` before the revision and `--` before the path in any release, so
/// [`Repo::blame`](crate::Repo::blame) refuses a revision that starts with `-` itself.
const OLD_GIT_SEPARATORS: &[(&[&str], &str, Version)] = &[
    // Kept as an argument: "only one reference expected, 2 given" / "option
    // '--end-of-options' must come before non-option arguments" (2.44 release notes).
    (&["checkout"], "--end-of-options", (2, 44)),
    (&["reset"], "--end-of-options", (2, 44)),
    // Counted as an argument before these parsed options: "usage: git remote rename ...".
    (&["remote", "rename"], "--", (2, 36)),
    (&["remote", "rm"], "--", (2, 38)),
    (&["remote", "remove"], "--", (2, 38)),
];

/// Adapts TortoiseGit's argument list to the installed git: drops the separators listed in
/// [`OLD_GIT_SEPARATORS`] when git is older than the release that accepts them. A separator
/// is kept when the next argument starts with `-`, so such a revision or name still fails
/// instead of becoming an option. `version` is only asked when an affected command is seen.
fn compat_args(
    mut args: Vec<OsString>,
    version: impl FnOnce() -> Option<Version>,
) -> Vec<OsString> {
    let Some(start) = subcommand_index(&args) else {
        return args;
    };
    let Some(&(words, separator, fixed)) = OLD_GIT_SEPARATORS.iter().find(|(words, ..)| {
        args.len() >= start + words.len() && words.iter().zip(&args[start..]).all(|(w, a)| a == *w)
    }) else {
        return args;
    };
    let after = start + words.len();
    let Some(pos) = args[after..]
        .iter()
        .position(|a| a == separator)
        .map(|p| after + p)
    else {
        return args;
    };
    let protects_dash = args
        .get(pos + 1)
        .is_some_and(|next| next.to_string_lossy().starts_with('-') && next != "--");
    if !protects_dash && version().is_some_and(|v| v < fixed) {
        args.remove(pos);
    }
    args
}

/// Index of the git subcommand in `args`, skipping global options (`-c <key=value>`, `-C <dir>`).
fn subcommand_index(args: &[OsString]) -> Option<usize> {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        if a == "-c" || a == "-C" {
            i += 2;
        } else if a.to_string_lossy().starts_with('-') {
            i += 1;
        } else {
            return Some(i);
        }
    }
    None
}

/// What `<exe> --version` prints, asked once per executable. A program that
/// cannot be found or started is [`GitProbe::NotFound`]; a non-zero exit or
/// output without a version is [`GitProbe::Unreadable`].
pub fn probe(exe: &Path) -> GitProbe {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, GitProbe>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(exe) {
        return p.clone();
    }
    let p = match Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            GitProbe::NotFound
        }
        Err(e) => GitProbe::Unreadable(e.to_string()),
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            match parse_version(&stdout).filter(|_| out.status.success()) {
                Some((major, minor)) => GitProbe::Version {
                    major,
                    minor,
                    line: stdout.lines().next().unwrap_or_default().trim().to_owned(),
                },
                None => GitProbe::Unreadable(
                    format!("{stdout}{}", String::from_utf8_lossy(&out.stderr))
                        .trim()
                        .to_owned(),
                ),
            }
        }
    };
    cache.lock().unwrap().insert(exe.to_owned(), p.clone());
    p
}

/// The git KoopaGit runs: [`GIT_EXE_ENV`] when set, else the first `git`
/// (`git.exe` on Windows) on `PATH`, else `git`.
pub fn resolve_exe() -> PathBuf {
    resolve_exe_from(std::env::var_os(GIT_EXE_ENV), std::env::var_os("PATH"))
}

fn resolve_exe_from(configured: Option<OsString>, path: Option<OsString>) -> PathBuf {
    if let Some(exe) = configured.filter(|e| !e.is_empty()) {
        return PathBuf::from(exe);
    }
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    path.and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|exe| exe.is_file())
    })
    .unwrap_or_else(|| PathBuf::from("git"))
}

/// `(major, minor)` of the git at `exe`, from `git --version`, asked once per executable.
fn version_of(exe: &Path) -> Option<Version> {
    match probe(exe) {
        GitProbe::Version { major, minor, .. } => Some((major, minor)),
        GitProbe::NotFound | GitProbe::Unreadable(_) => None,
    }
}

/// Parses `git version 2.43.0` (also `2.45.1.windows.1`, `2.39.3 (Apple Git-146)`).
fn parse_version(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.trim().strip_prefix("git version ")?.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_arg_drops_the_verbatim_prefix() {
        assert_eq!(strip_verbatim(r"\\?\C:\a\.tgitconfig"), r"C:\a\.tgitconfig");
        assert_eq!(strip_verbatim(r"\\?\UNC\srv\share\x"), r"\\srv\share\x");
        assert_eq!(strip_verbatim("/tmp/a/.tgitconfig"), "/tmp/a/.tgitconfig");
        assert_eq!(strip_verbatim(r"C:\a"), r"C:\a");
        assert_eq!(path_arg(Path::new("/tmp/a")), "/tmp/a");
        #[cfg(windows)]
        assert_eq!(path_arg(Path::new(r"\\?\C:\a")), r"C:\a");
    }

    #[cfg(unix)]
    #[test]
    fn with_exe_runs_the_given_program_with_the_arguments_unchanged() {
        let dir = std::env::temp_dir();
        let git = Git::with_exe("/bin/sh", &dir);
        let out = git.output(["-c", "echo hi; pwd"]).unwrap();
        assert!(out.success());
        assert!(out.stdout.starts_with("hi\n"), "{}", out.stdout);
        assert_eq!(git.command_line(&["-c", "x"]), "git -c x");
    }

    fn adapt(args: &str, version: (u32, u32)) -> String {
        let args = args.split(' ').map(OsString::from).collect();
        let out: Vec<_> = compat_args(args, || Some(version))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        out.join(" ")
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    fn flat_items(lines: &[Vec<String>], prefix_len: usize) -> Vec<String> {
        lines
            .iter()
            .flat_map(|l| l[prefix_len..].iter().cloned())
            .collect()
    }

    #[test]
    fn chunking_with_a_small_budget() {
        let prefix = strs(&["add", "-f", "--"]);
        assert!(chunk_args_within(&prefix, &[], 100).is_empty());

        let few = strs(&["a", "b"]);
        let one = chunk_args_within(&prefix, &few, 1000);
        assert_eq!(one, vec![strs(&["add", "-f", "--", "a", "b"])]);

        let items: Vec<String> = (0..50).map(|i| format!("file-{i:03}.txt")).collect();
        let budget = 200;
        let lines = chunk_args_within(&prefix, &items, budget);
        assert!(lines.len() > 1);
        for l in &lines {
            assert_eq!(&l[..3], &prefix[..]);
            assert!(l.len() > 3, "no line without items");
            assert!(args_cost(l) <= budget, "{}", args_cost(l));
        }
        assert_eq!(flat_items(&lines, 3), items);

        let big = "x".repeat(500);
        let items = vec![s("a"), big.clone(), s("b")];
        let lines = chunk_args_within(&prefix, &items, 100);
        assert_eq!(
            lines,
            vec![
                strs(&["add", "-f", "--", "a"]),
                vec![s("add"), s("-f"), s("--"), big],
                strs(&["add", "-f", "--", "b"]),
            ]
        );
    }

    fn s(v: &str) -> String {
        v.to_owned()
    }

    /// An independent model of how Windows builds a command line from arguments
    /// (`CommandLineToArgvW` rules): quotes around each argument, `\"` for a quote
    /// and doubled backslashes before a quote or the closing quote.
    fn windows_quote(arg: &str) -> String {
        let mut out = String::from("\"");
        let mut backslashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                c => {
                    out.extend(std::iter::repeat_n('\\', backslashes));
                    out.push(c);
                    backslashes = 0;
                }
            }
        }
        out.extend(std::iter::repeat_n('\\', backslashes * 2));
        out.push('"');
        out
    }

    fn windows_units(exe_len: usize, args: &[String]) -> usize {
        exe_len
            + args
                .iter()
                .map(|a| 1 + windows_quote(a).encode_utf16().count())
                .sum::<usize>()
    }

    fn many_paths(n: usize) -> Vec<String> {
        (0..n)
            .map(|i| match i % 4 {
                0 => {
                    format!("dir with space/sub\\folder/file number {i:06} \u{e6}\u{f8}\u{e5}.txt")
                }
                1 => format!("-dash/very/long/directory/name/for/testing/{i:06}.txt"),
                2 => format!("dir/it's/q\"uote/ends-with-backslash-{i:06}\\"),
                _ => format!("plain/path/with/many/components/to/make/it/long/{i:06}.rs"),
            })
            .collect()
    }

    #[test]
    fn windows_budget_keeps_the_command_line_below_the_limit() {
        let prefix = strs(&["-c", "core.quotepath=false", "add", "-f", "--"]);
        let items = many_paths(2000);
        assert!(items.iter().map(|i| i.len()).sum::<usize>() > 100_000);
        let lines = chunk_args_within(&prefix, &items, WINDOWS_ARGS_BUDGET);
        assert!(lines.len() > 3);
        for l in &lines {
            // A 260-character executable path in front, as the longest ordinary one.
            let units = windows_units(260 + "git".len(), l);
            assert!(units < 32_767, "{units}");
        }
        assert_eq!(flat_items(&lines, prefix.len()), items);
    }

    #[test]
    fn unix_budget_is_respected() {
        let prefix = strs(&["add", "-f", "--"]);
        let items = many_paths(20_000);
        let lines = chunk_args_within(&prefix, &items, UNIX_ARGS_BUDGET);
        assert!(lines.len() > 1);
        for l in &lines {
            assert!(args_cost(l) <= UNIX_ARGS_BUDGET);
        }
        assert_eq!(flat_items(&lines, prefix.len()), items);
        // The public helper uses the platform's budget.
        for l in chunk_args(&prefix, &items) {
            assert!(args_cost(&l) <= ARGS_BUDGET);
        }
    }

    #[test]
    fn run_all_runs_in_order_and_stops_at_the_first_failure() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run_all([strs(&["config", "a.b", "1"]), strs(&["config", "c.d", "2"])])
            .unwrap();
        assert_eq!(git.run(["config", "c.d"]).unwrap().trim(), "2");
        let err = git.run_all([
            strs(&["config", "e.f", "3"]),
            strs(&["no-such-command"]),
            strs(&["config", "g.h", "4"]),
        ]);
        assert!(err.is_err());
        assert_eq!(git.run(["config", "e.f"]).unwrap().trim(), "3");
        assert!(!git.output(["config", "g.h"]).unwrap().success());
        git.run_all(Vec::<Vec<String>>::new()).unwrap();
    }

    #[test]
    fn environment_holds_every_command_variable() {
        let git = Git::new(".").with_askpass(Some("/x/askpass".into()));
        let cmd = git.command(["status"]).unwrap();
        let env = git.environment();
        for (k, v) in cmd.get_envs() {
            let found = env.iter().find(|(ek, _)| ek == k).map(|(_, ev)| ev);
            assert_eq!(found.map(OsString::as_os_str), v, "{k:?}");
        }
        assert!(cmd.get_envs().count() >= 9);
    }

    #[test]
    fn commands_do_not_take_optional_locks() {
        let cmd = Git::new(".").command(["status"]).unwrap();
        let lock = cmd
            .get_envs()
            .find(|(k, _)| *k == "GIT_OPTIONAL_LOCKS")
            .and_then(|(_, v)| v);
        assert_eq!(lock, Some(std::ffi::OsStr::new("0")));
    }

    #[test]
    fn unquotes_c_style_paths() {
        assert_eq!(unquote_path("plain.txt"), "plain.txt");
        assert_eq!(unquote_path(r#""a\"b.txt""#), "a\"b.txt");
        assert_eq!(unquote_path(r#""a\\b.txt""#), "a\\b.txt");
        assert_eq!(unquote_path(r#""\303\274.txt""#), "ü.txt");
        assert_eq!(unquote_path(r#""a\tb\nc""#), "a\tb\nc");
        assert_eq!(unquote_path("\""), "\"");
        assert_eq!(unquote_path("\"\""), "");
        assert_eq!(unquote_path("\"a"), "\"a");
    }

    #[test]
    fn probe_of_a_missing_executable_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe(&dir.path().join("no-git")), GitProbe::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn probe_reads_versions_and_reports_other_output() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Another test thread forking while the file was open for writing
            // makes exec fail with "Text file busy", and `probe` caches that.
            // Wait until the script can run before probing it.
            for _ in 0..100 {
                match Command::new(&path).output() {
                    Err(e) if e.raw_os_error() == Some(26) => {
                        std::thread::sleep(std::time::Duration::from_millis(20))
                    }
                    _ => break,
                }
            }
            path
        };
        let hello = script("hello", "echo hello");
        assert_eq!(probe(&hello), GitProbe::Unreadable("hello".into()));
        let failing = script(
            "failing",
            "echo 'git version 2.40.0'; echo oops >&2; exit 1",
        );
        assert_eq!(
            probe(&failing),
            GitProbe::Unreadable("git version 2.40.0\noops".into())
        );
        let old = script("old", "echo 'git version 2.33.8 (Apple Git-1)'");
        assert_eq!(
            probe(&old),
            GitProbe::Version {
                major: 2,
                minor: 33,
                line: "git version 2.33.8 (Apple Git-1)".into()
            }
        );
        assert_eq!(version_of(&old), Some((2, 33)));
        assert_eq!(version_of(&hello), None);
    }

    #[test]
    fn resolve_exe_prefers_the_setting_then_path() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "git.exe" } else { "git" };
        std::fs::write(dir.path().join(name), "").unwrap();
        let empty = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([empty.path(), dir.path()]).unwrap();
        assert_eq!(
            resolve_exe_from(Some("/opt/git/bin/git".into()), Some(path.clone())),
            PathBuf::from("/opt/git/bin/git")
        );
        assert_eq!(resolve_exe_from(None, Some(path)), dir.path().join(name));
        assert_eq!(
            resolve_exe_from(None, Some(empty.path().into())),
            PathBuf::from("git")
        );
        assert_eq!(resolve_exe_from(None, None), PathBuf::from("git"));
    }

    #[test]
    fn parses_git_versions() {
        assert_eq!(parse_version("git version 2.43.0\n"), Some((2, 43)));
        assert_eq!(parse_version("git version 2.45.1.windows.1"), Some((2, 45)));
        assert_eq!(
            parse_version("git version 2.39.3 (Apple Git-146)"),
            Some((2, 39))
        );
        assert_eq!(parse_version("not git"), None);
    }

    #[test]
    fn old_git_checkout_and_reset_lose_end_of_options() {
        let old = (2, 43);
        assert_eq!(
            adapt("reset --hard --end-of-options 192d48a0 --", old),
            "reset --hard 192d48a0 --"
        );
        assert_eq!(
            adapt("checkout --end-of-options master --", old),
            "checkout master --"
        );
        assert_eq!(
            adapt(
                "-c core.quotepath=false checkout -f --end-of-options HEAD -- a",
                old
            ),
            "-c core.quotepath=false checkout -f HEAD -- a"
        );
    }

    #[test]
    fn old_git_remote_rename_and_remove_lose_the_separator() {
        assert_eq!(
            adapt("remote rename -- origin up", (2, 35)),
            "remote rename origin up"
        );
        let rename = "remote rename -- origin up";
        assert_eq!(adapt(rename, (2, 36)), rename);
        assert_eq!(adapt("remote rm -- origin", (2, 37)), "remote rm origin");
        assert_eq!(
            adapt("remote remove -- origin", (2, 34)),
            "remote remove origin"
        );
        let rm = "remote rm -- origin";
        assert_eq!(adapt(rm, (2, 38)), rm);
        // `remote add` always accepted it.
        let add = "remote add -- origin u";
        assert_eq!(adapt(add, (2, 34)), add);
        // A name that looks like an option must keep failing, not run as one.
        let dash = "remote rm -- -v";
        assert_eq!(adapt(dash, (2, 34)), dash);
    }

    #[test]
    fn end_of_options_is_kept_where_git_understands_it() {
        let line = "reset --hard --end-of-options HEAD --";
        assert_eq!(adapt(line, (2, 44)), line);
        assert_eq!(adapt(line, (3, 0)), line);
        let log = "log -1 --format=%B --end-of-options HEAD --";
        assert_eq!(adapt(log, (2, 34)), log);
        // A revision that looks like an option must keep failing, not run as one.
        let dash = "checkout --end-of-options --orphan --";
        assert_eq!(adapt(dash, (2, 34)), dash);
    }

    #[test]
    fn version_is_only_asked_for_affected_commands() {
        let args = vec![OsString::from("status")];
        compat_args(args, || panic!("git --version should not run"));
        let args = ["log", "--end-of-options", "HEAD"]
            .map(OsString::from)
            .to_vec();
        compat_args(args, || panic!("git --version should not run"));
    }

    fn env_of(cmd: &Command, key: &str) -> Option<Option<OsString>> {
        cmd.get_envs()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.map(OsString::from))
    }

    #[test]
    fn askpass_sets_the_prompt_variables() {
        let p = PathBuf::from("/opt/koopagit/koopagit-askpass");
        let cmd = Git::new(".")
            .with_askpass(Some(p.clone()))
            .command(["fetch"])
            .unwrap();
        for key in ["GIT_ASKPASS", "SSH_ASKPASS", "GIT_ASK_YESNO"] {
            assert_eq!(env_of(&cmd, key), Some(Some(p.clone().into())), "{key}");
        }
        assert_eq!(
            env_of(&cmd, "SSH_ASKPASS_REQUIRE"),
            Some(Some("force".into()))
        );
        assert_eq!(env_of(&cmd, "GIT_TERMINAL_PROMPT"), Some(Some("0".into())));
    }

    #[test]
    fn no_askpass_leaves_the_command_as_before() {
        let cmd = Git::new(".").with_askpass(None).command(["fetch"]).unwrap();
        for key in [
            "GIT_ASKPASS",
            "SSH_ASKPASS",
            "GIT_ASK_YESNO",
            "SSH_ASKPASS_REQUIRE",
        ] {
            assert_eq!(env_of(&cmd, key), None, "{key}");
        }
        assert_eq!(env_of(&cmd, "GIT_TERMINAL_PROMPT"), Some(Some("0".into())));
    }

    /// Runs `git credential fill` for https://example.com with `script` as the askpass
    /// program, and no credential helper of the machine.
    #[cfg(unix)]
    fn credential_fill(script: &str) -> std::process::Output {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let askpass = dir.path().join("askpass.sh");
        std::fs::write(&askpass, script).unwrap();
        std::fs::set_permissions(&askpass, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cmd = Git::new(dir.path())
            .with_askpass(Some(askpass))
            .command(["-c", "credential.helper=", "credential", "fill"])
            .unwrap();
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"protocol=https\nhost=example.com\n\n")
            .unwrap();
        child.wait_with_output().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn git_reads_credentials_from_the_askpass_program() {
        let out = credential_fill(
            "#!/bin/sh\ncase \"$1\" in *Username*) echo user ;; *) echo s3cret ;; esac\n",
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stderr}");
        assert!(stdout.contains("username=user"), "{stdout}");
        assert!(stdout.contains("password=s3cret"), "{stdout}");
        assert!(!stderr.contains("s3cret"), "{stderr}");
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_askpass_fails_with_gits_error() {
        let out = credential_fill("#!/bin/sh\nexit 1\n");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(stderr.contains("could not read Username"), "{stderr}");
    }

    /// Runs the real `git`: both commands must work whatever version is installed.
    #[test]
    fn checkout_and_reset_run_on_the_installed_git() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
            git.run(["config", k, v]).unwrap();
        }
        std::fs::write(dir.path().join("f"), "1").unwrap();
        git.run(["add", "f"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        git.run(["branch", "dev"]).unwrap();
        std::fs::write(dir.path().join("f"), "2").unwrap();
        git.run(["reset", "--hard", "--end-of-options", "HEAD", "--"])
            .unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("f")).unwrap(), "1");
        git.run(["checkout", "--end-of-options", "dev", "--"])
            .unwrap();
        let head = git.run(["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
        assert_eq!(head.trim(), "dev");
        std::fs::write(dir.path().join("f"), "3").unwrap();
        git.run(["checkout", "-f", "--end-of-options", "HEAD", "--", "f"])
            .unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("f")).unwrap(), "1");
    }

    fn repo_with_lines(n: usize) -> (tempfile::TempDir, Git) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
            git.run(["config", k, v]).unwrap();
        }
        std::fs::write(dir.path().join("f"), "").unwrap();
        git.run(["add", "f"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        let text: String = (0..n).map(|i| format!("line {i}\n")).collect();
        std::fs::write(dir.path().join("f"), text).unwrap();
        (dir, git)
    }

    #[test]
    fn capped_output_is_whole_when_short() {
        let (_dir, git) = repo_with_lines(3);
        let full = git.run(["diff", "--no-color"]).unwrap();
        let got = git
            .run_capped(["diff", "--no-color"], 1 << 20, || false)
            .unwrap();
        assert!(!got.cut);
        assert_eq!(got.text, full);
    }

    #[test]
    fn capped_output_is_cut_at_a_line_end() {
        let (_dir, git) = repo_with_lines(50_000);
        let full = git.run(["diff", "--no-color"]).unwrap();
        let got = git
            .run_capped(["diff", "--no-color"], 1000, || false)
            .unwrap();
        assert!(got.cut);
        assert!(
            got.text.len() <= 1000 && got.text.len() > 900,
            "{}",
            got.text.len()
        );
        assert!(got.text.ends_with('\n'));
        assert!(full.starts_with(&got.text));
    }

    #[test]
    fn capped_output_reports_git_errors() {
        let (_dir, git) = repo_with_lines(1);
        let err = git
            .run_capped(["diff", "no-such-rev"], 1000, || false)
            .unwrap_err();
        assert!(err.to_string().contains("no-such-rev"), "{err}");
    }

    #[test]
    fn capped_output_stops_when_asked() {
        let (_dir, git) = repo_with_lines(50_000);
        let got = git
            .run_capped(["diff", "--no-color"], 1 << 30, || true)
            .unwrap();
        assert!(got.cut);
    }
}
