//! `koopagit update`: fast-forwards the source checkout this installation was built from to
//! `origin/main` and runs that checkout's installer with `--update` (`-Update` on Windows).
//!
//! An addition beyond TortoiseGit (docs/divergences.md). The build and install logic stays in
//! `install.sh` / `install.ps1`; this only finds the checkout, checks it and runs the installer.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use koopagit_core::git_cli::Git;

/// The subcommand's name.
pub const COMMAND: &str = "update";

/// The branch an update follows, on the checkout's `origin`.
const BRANCH: &str = "main";

/// Recorded in the checkout's git folder while an update has not finished, so the next
/// `koopagit update` installs again even though the checkout is already up to date.
const PENDING: &str = "koopagit-update-pending";

const INSTALL_HELP: &str = "https://github.com/ClaveConsulting/koopagit#install";

/// The platform, as a value, so every platform's branch is tested on every platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    Windows,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// The environment values the update reads. Values are kept as found: an empty one is
/// handled where it is used.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub home: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub koopagit_src: Option<OsString>,
    pub xdg_state_home: Option<OsString>,
    /// The entries of `PATH`.
    pub path: Vec<PathBuf>,
}

impl Env {
    pub fn current() -> Env {
        let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        Env {
            home: var("HOME")
                .or_else(|| var("USERPROFILE"))
                .map(PathBuf::from),
            local_app_data: var("LOCALAPPDATA").map(PathBuf::from),
            koopagit_src: std::env::var_os("KOOPAGIT_SRC"),
            xdg_state_home: std::env::var_os("XDG_STATE_HOME"),
            path: std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
        }
    }
}

/// The installer run: program, arguments and the environment variables it adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(&'static str, PathBuf)>,
}

/// What the checkout looks like before the fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    /// Changes to tracked files; untracked files do not count.
    pub local_changes: bool,
}

/// The checkout's commit against the fetched `origin/main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commits {
    pub local: String,
    pub latest: String,
    /// `local` is an ancestor of `latest`.
    pub can_fast_forward: bool,
    /// An earlier update did not finish.
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Refuse(String),
    UpToDate,
    /// Install again without a fast-forward: the last update did not finish.
    Reinstall,
    FastForward,
}

/// The checkout this binary was built from: `koopagit-proc`'s manifest folder, two up.
fn build_checkout() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .unwrap_or(manifest)
        .to_path_buf()
}

/// Where to look for the source checkout, in order: the build folder, `KOOPAGIT_SRC`, then
/// the installer's default.
fn source_candidates(os: Os, build_dir: &Path, env: &Env) -> Vec<PathBuf> {
    let mut candidates = vec![build_dir.to_path_buf()];
    if let Some(src) = env.koopagit_src.as_ref().filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(src));
    }
    let default = match os {
        Os::Windows => env
            .local_app_data
            .as_ref()
            .map(|d| d.join("KoopaGit").join("src")),
        Os::Macos | Os::Linux => env
            .home
            .as_ref()
            .map(|h| h.join(".local").join("src").join("koopagit")),
    };
    candidates.extend(default);
    candidates
}

/// A KoopaGit source checkout: `Cargo.toml`, `crates/koopagit-proc/` and `.git` (a folder,
/// or a file in a worktree).
fn is_checkout(dir: &Path) -> bool {
    dir.join("Cargo.toml").is_file()
        && dir.join("crates").join("koopagit-proc").is_dir()
        && dir.join(".git").exists()
}

fn not_found(candidates: &[PathBuf]) -> String {
    let mut msg = String::from(
        "cannot find the KoopaGit source checkout this installation was built from.\nLooked in:\n",
    );
    for c in candidates {
        msg.push_str(&format!("  {}\n", c.display()));
    }
    msg.push_str(&format!(
        "Run the installer again instead; see {INSTALL_HELP}"
    ));
    msg
}

fn installer_script(os: Os, src: &Path) -> PathBuf {
    src.join(match os {
        Os::Windows => "install.ps1",
        Os::Macos | Os::Linux => "install.sh",
    })
}

/// The folder holding `KoopaGit.app` when `exe` is `<folder>/KoopaGit.app/Contents/MacOS/koopagit-proc`.
fn apps_folder(exe: &Path) -> Option<&Path> {
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).map(str::to_owned);
    if name(exe)? != "koopagit-proc" {
        return None;
    }
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (name(macos)? == "MacOS" && name(contents)? == "Contents" && name(app)? == "KoopaGit.app")
        .then_some(())?;
    app.parent()
}

/// The installer run for `exe`, an installed binary built from `src`. `bin_dir` is the
/// macOS `koopagit` command's folder, when found.
fn installer_command(
    os: Os,
    src: &Path,
    exe: &Path,
    bin_dir: Option<&Path>,
) -> Result<Installer, String> {
    let script = installer_script(os, src);
    if exe.starts_with(src.join("target")) {
        return Err(format!(
            "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
            exe.display(),
            script.display()
        ));
    }
    let sh = |env| Installer {
        program: PathBuf::from("sh"),
        args: vec![script.clone().into(), "--update".into()],
        env,
    };
    Ok(match os {
        Os::Macos => {
            let apps = apps_folder(exe).ok_or_else(|| {
                format!(
                    "koopagit update only updates KoopaGit.app; this koopagit runs from {}.",
                    exe.display()
                )
            })?;
            let mut env = vec![("KOOPAGIT_APPS_DIR", apps.to_path_buf())];
            env.extend(bin_dir.map(|d| ("KOOPAGIT_BIN_DIR", d.to_path_buf())));
            sh(env)
        }
        Os::Linux => sh(Vec::new()),
        Os::Windows => {
            let dest = exe.parent().unwrap_or(exe);
            let mut args: Vec<OsString> = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
                .iter()
                .map(OsString::from)
                .collect();
            args.push(script.into());
            args.extend(["-Update", "-Dest"].iter().map(OsString::from));
            args.push(dest.into());
            Installer {
                program: PathBuf::from("powershell.exe"),
                args,
                env: Vec::new(),
            }
        }
    })
}

/// The folder of the macOS `koopagit` command: the first of `dirs` holding a `koopagit`
/// file whose text names `exe` (the installer writes a wrapper that `exec`s it).
fn command_folder(
    dirs: &[PathBuf],
    exe: &Path,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<PathBuf> {
    let exe = exe.to_string_lossy();
    dirs.iter()
        .find(|d| read(&d.join("koopagit")).is_some_and(|text| names_path(&text, &exe)))
        .cloned()
}

/// Whether `text` holds `path` as a whole word: between quotes, spaces or line ends, so
/// `/Users/u/Applications/...` does not count as `/Applications/...`.
fn names_path(text: &str, path: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| c == '"' || c == '\'' || c.is_whitespace());
    text.match_indices(path).any(|(i, _)| {
        edge(text[..i].chars().next_back()) && edge(text[i + path.len()..].chars().next())
    })
}

/// The folders searched for the `koopagit` command: `PATH`, then `~/.local/bin`.
fn search_dirs(env: &Env) -> Vec<PathBuf> {
    let mut dirs = env.path.clone();
    dirs.extend(env.home.as_ref().map(|h| h.join(".local").join("bin")));
    dirs
}

/// The installer's log, where `install.sh` / `install.ps1` write it.
fn log_path(os: Os, env: &Env) -> Option<PathBuf> {
    match os {
        Os::Macos => env
            .home
            .as_ref()
            .map(|h| h.join("Library").join("Logs").join("KoopaGit")),
        Os::Linux => env
            .xdg_state_home
            .as_ref()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| env.home.as_ref().map(|h| h.join(".local").join("state")))
            .map(|d| d.join("koopagit")),
        Os::Windows => env.local_app_data.as_ref().map(|d| d.join("KoopaGit")),
    }
    .map(|d| d.join("install.log"))
}

/// `canonicalize` on Windows gives `\\?\C:\...`; PowerShell and `reg.exe` want `C:\...`.
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// The checks that need no network: the branch, then local changes.
fn refusal(src: &Path, checkout: &Checkout) -> Option<String> {
    let src = src.display();
    match &checkout.branch {
        None => Some(format!(
            "the source checkout {src} is not on a branch. Switch it to main, then run koopagit update again."
        )),
        Some(b) if b != BRANCH => Some(format!(
            "the source checkout {src} is on branch '{b}', not main. Switch it to main, then run koopagit update again."
        )),
        Some(_) if checkout.local_changes => Some(format!(
            "the source checkout {src} has local changes. Commit or discard them, then run koopagit update again."
        )),
        Some(_) => None,
    }
}

fn decide(src: &Path, checkout: &Checkout, commits: &Commits) -> Decision {
    if let Some(msg) = refusal(src, checkout) {
        Decision::Refuse(msg)
    } else if commits.local == commits.latest {
        if commits.pending {
            Decision::Reinstall
        } else {
            Decision::UpToDate
        }
    } else if commits.can_fast_forward {
        Decision::FastForward
    } else {
        Decision::Refuse(format!(
            "the source checkout {} has commits that are not on origin/main, so it cannot fast-forward. Run its installer yourself, or reset it to origin/main.",
            src.display()
        ))
    }
}

fn git_output(git: &Git, args: &[&str]) -> Result<koopagit_core::git_cli::GitOutput, String> {
    git.output(args)
        .map_err(|e| format!("git {}: {e}", args.join(" ")))
}

fn git_text(git: &Git, args: &[&str]) -> Result<String, String> {
    git.run(args)
        .map(|s| s.trim().to_owned())
        .map_err(|e| e.to_string())
}

fn failed(args: &[&str], out: &koopagit_core::git_cli::GitOutput) -> String {
    let text = format!("{}{}", out.stderr, out.stdout);
    format!("git {} failed:\n{}", args.join(" "), text.trim_end())
}

fn read_checkout(git: &Git) -> Result<Checkout, String> {
    let args = ["symbolic-ref", "--quiet", "--short", "HEAD"];
    let out = git_output(git, &args)?;
    let branch = match out.code {
        Some(0) => Some(out.stdout.trim().to_owned()),
        // --quiet: a detached HEAD exits 1 without a message.
        Some(1) => None,
        _ => return Err(failed(&args, &out)),
    };
    let status = git_text(git, &["status", "--porcelain", "--untracked-files=no"])?;
    Ok(Checkout {
        branch,
        local_changes: !status.is_empty(),
    })
}

fn fetch(git: &Git) -> Result<(), String> {
    let args = ["fetch", "origin", BRANCH];
    let out = git_output(git, &args)?;
    if out.success() {
        Ok(())
    } else {
        Err(failed(&args, &out))
    }
}

fn pending_marker(git: &Git) -> Result<PathBuf, String> {
    let dir = git_text(git, &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(dir).join(PENDING))
}

fn read_commits(git: &Git, marker: &Path) -> Result<Commits, String> {
    let local = git_text(git, &["rev-parse", "HEAD"])?;
    let latest = git_text(git, &["rev-parse", "FETCH_HEAD"])?;
    let args = ["merge-base", "--is-ancestor", "HEAD", "FETCH_HEAD"];
    let out = git_output(git, &args)?;
    let can_fast_forward = match out.code {
        Some(0) => true,
        Some(1) => false,
        _ => return Err(failed(&args, &out)),
    };
    Ok(Commits {
        local,
        latest,
        can_fast_forward,
        pending: marker.exists(),
    })
}

/// `<short hash> <subject>` of `rev`.
fn describe(git: &Git, rev: &str) -> String {
    git_text(git, &["log", "-1", "--format=%h %s", rev]).unwrap_or_else(|_| rev.to_owned())
}

fn short(git: &Git, rev: &str) -> String {
    git_text(git, &["rev-parse", "--short", rev]).unwrap_or_else(|_| rev.to_owned())
}

pub fn run() -> ExitCode {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map(without_verbatim_prefix);
    let result = match exe {
        Ok(exe) => update(Os::current(), &Env::current(), &build_checkout(), &exe),
        Err(e) => Err(format!("cannot find the running koopagit: {e}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// The whole command. `build_dir` is the checkout the binary was built from, and `exe` the
/// running binary, canonicalized.
fn update(os: Os, env: &Env, build_dir: &Path, exe: &Path) -> Result<(), String> {
    let candidates = source_candidates(os, build_dir, env);
    let src = candidates
        .iter()
        .find(|c| is_checkout(c))
        .ok_or_else(|| not_found(&candidates))?;
    let src = std::fs::canonicalize(src)
        .map(without_verbatim_prefix)
        .unwrap_or_else(|_| src.clone());
    println!("Source: {}", src.display());

    let bin_dir = match os {
        Os::Macos => command_folder(&search_dirs(env), exe, |f| std::fs::read_to_string(f).ok()),
        Os::Linux | Os::Windows => None,
    };
    let installer = installer_command(os, &src, exe, bin_dir.as_deref())?;

    let git = Git::new(&src);
    let checkout = read_checkout(&git)?;
    if let Some(msg) = refusal(&src, &checkout) {
        return Err(msg);
    }
    println!("Fetching origin {BRANCH}...");
    fetch(&git)?;
    let marker = pending_marker(&git)?;
    let commits = read_commits(&git, &marker)?;
    match decide(&src, &checkout, &commits) {
        Decision::Refuse(msg) => return Err(msg),
        Decision::UpToDate => {
            println!(
                "KoopaGit is already up to date ({}).",
                describe(&git, "HEAD")
            );
            return Ok(());
        }
        Decision::Reinstall => println!(
            "The last update did not finish. Installing {} again.",
            short(&git, "HEAD")
        ),
        Decision::FastForward => {
            println!(
                "Updating {}..{}",
                short(&git, "HEAD"),
                short(&git, "FETCH_HEAD")
            );
            let args = ["merge", "--ff-only", "FETCH_HEAD"];
            let out = git_output(&git, &args)?;
            if !out.success() {
                return Err(failed(&args, &out));
            }
        }
    }

    std::fs::write(&marker, b"").map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    // The installer draws its screens in this terminal and may ask for an
    // administrator password, so it inherits stdin, stdout and stderr.
    let status = std::process::Command::new(&installer.program)
        .args(&installer.args)
        .envs(installer.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&src)
        .status();
    if status.as_ref().is_ok_and(|s| s.success()) {
        // The update is done even when the marker cannot be removed; the next run installs again.
        let _ = std::fs::remove_file(&marker);
        println!("KoopaGit is updated to {}.", describe(&git, "HEAD"));
        return Ok(());
    }
    if let Err(e) = status {
        eprintln!("error: cannot run {}: {e}", installer.program.display());
    }
    let log = log_path(os, env)
        .map(|l| l.display().to_string())
        .unwrap_or_else(|| "unknown".into());
    Err(format!(
        "the update failed. The installer's log is at {log}. Run koopagit update again to retry."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn unix_env() -> Env {
        Env {
            home: Some(p("/home/u")),
            ..Env::default()
        }
    }

    #[test]
    fn candidates_keep_their_order() {
        let env = Env {
            koopagit_src: Some("/opt/src".into()),
            ..unix_env()
        };
        assert_eq!(
            source_candidates(Os::Linux, Path::new("/build/koopagit"), &env),
            [
                p("/build/koopagit"),
                p("/opt/src"),
                p("/home/u").join(".local/src/koopagit")
            ]
        );
        assert_eq!(
            source_candidates(Os::Macos, Path::new("/b"), &unix_env()),
            [p("/b"), p("/home/u").join(".local/src/koopagit")]
        );
    }

    #[test]
    fn candidates_skip_an_empty_koopagit_src() {
        let env = Env {
            koopagit_src: Some("".into()),
            ..unix_env()
        };
        assert_eq!(
            source_candidates(Os::Linux, Path::new("/b"), &env),
            [p("/b"), p("/home/u").join(".local/src/koopagit")]
        );
    }

    #[test]
    fn candidates_use_the_windows_default() {
        let env = Env {
            home: Some(p(r"C:\Users\u")),
            local_app_data: Some(p(r"C:\Users\u\AppData\Local")),
            ..Env::default()
        };
        assert_eq!(
            source_candidates(Os::Windows, Path::new(r"C:\b"), &env),
            [
                p(r"C:\b"),
                p(r"C:\Users\u\AppData\Local").join("KoopaGit").join("src")
            ]
        );
    }

    #[test]
    fn not_found_lists_every_candidate() {
        assert_eq!(
            not_found(&[p("/a"), p("/b")]),
            "cannot find the KoopaGit source checkout this installation was built from.\n\
             Looked in:\n  /a\n  /b\n\
             Run the installer again instead; see https://github.com/ClaveConsulting/koopagit#install"
        );
    }

    #[test]
    fn a_checkout_has_cargo_toml_the_launcher_crate_and_git() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(!is_checkout(root));
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::create_dir_all(root.join("crates/koopagit-proc")).unwrap();
        assert!(!is_checkout(root), "no .git");
        // A worktree's .git is a file.
        std::fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
        assert!(is_checkout(root));
    }

    fn checkout(branch: Option<&str>, local_changes: bool) -> Checkout {
        Checkout {
            branch: branch.map(str::to_owned),
            local_changes,
        }
    }

    fn commits(local: &str, latest: &str, can_fast_forward: bool, pending: bool) -> Commits {
        Commits {
            local: local.into(),
            latest: latest.into(),
            can_fast_forward,
            pending,
        }
    }

    #[test]
    fn decision_table() {
        let src = Path::new("/src");
        let main = checkout(Some("main"), false);
        let equal = commits("a", "a", true, false);
        assert_eq!(
            decide(src, &checkout(None, false), &equal),
            Decision::Refuse(
                "the source checkout /src is not on a branch. Switch it to main, then run koopagit update again."
                    .into()
            )
        );
        assert_eq!(
            decide(src, &checkout(Some("dev"), true), &equal),
            Decision::Refuse(
                "the source checkout /src is on branch 'dev', not main. Switch it to main, then run koopagit update again."
                    .into()
            ),
            "the branch is checked before local changes"
        );
        assert_eq!(
            decide(
                src,
                &checkout(Some("main"), true),
                &commits("a", "b", false, false)
            ),
            Decision::Refuse(
                "the source checkout /src has local changes. Commit or discard them, then run koopagit update again."
                    .into()
            ),
            "local changes are checked before the commits"
        );
        assert_eq!(decide(src, &main, &equal), Decision::UpToDate);
        assert_eq!(
            decide(src, &main, &commits("a", "a", true, true)),
            Decision::Reinstall
        );
        assert_eq!(
            decide(src, &main, &commits("a", "b", true, false)),
            Decision::FastForward
        );
        assert_eq!(
            decide(src, &main, &commits("a", "b", true, true)),
            Decision::FastForward
        );
        assert_eq!(
            decide(src, &main, &commits("a", "b", false, false)),
            Decision::Refuse(
                "the source checkout /src has commits that are not on origin/main, so it cannot fast-forward. Run its installer yourself, or reset it to origin/main."
                    .into()
            )
        );
    }

    fn args(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn installer_for_macos() {
        let exe = Path::new("/Applications/KoopaGit.app/Contents/MacOS/koopagit-proc");
        let src = Path::new("/src");
        assert_eq!(
            installer_command(Os::Macos, src, exe, Some(Path::new("/home/u/bin"))),
            Ok(Installer {
                program: p("sh"),
                args: vec![src.join("install.sh").into(), "--update".into()],
                env: vec![
                    ("KOOPAGIT_APPS_DIR", p("/Applications")),
                    ("KOOPAGIT_BIN_DIR", p("/home/u/bin")),
                ],
            })
        );
        // No command folder found: the user's KOOPAGIT_BIN_DIR, or the installer's default.
        assert_eq!(
            installer_command(Os::Macos, src, exe, None).unwrap().env,
            [("KOOPAGIT_APPS_DIR", p("/Applications"))]
        );
    }

    #[test]
    fn installer_for_linux() {
        let src = Path::new("/src");
        assert_eq!(
            installer_command(
                Os::Linux,
                src,
                Path::new("/home/u/.cargo/bin/koopagit-proc"),
                None
            ),
            Ok(Installer {
                program: p("sh"),
                args: vec![src.join("install.sh").into(), "--update".into()],
                env: vec![],
            })
        );
    }

    #[test]
    fn installer_for_windows() {
        let src = Path::new(r"C:\src");
        let dest = Path::new(r"C:\Program Files\KoopaGit");
        let exe = dest.join("koopagit-proc.exe");
        let mut expected = args(&["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        expected.push(src.join("install.ps1").into());
        expected.extend(args(&["-Update", "-Dest"]));
        expected.push(dest.into());
        assert_eq!(
            installer_command(Os::Windows, src, &exe, None),
            Ok(Installer {
                program: p("powershell.exe"),
                args: expected,
                env: vec![],
            })
        );
    }

    #[test]
    fn a_build_folder_binary_is_refused() {
        let src = Path::new("/src");
        let exe = src.join("target").join("debug").join("koopagit-proc");
        for os in [Os::Macos, Os::Linux] {
            assert_eq!(
                installer_command(os, src, &exe, None),
                Err(format!(
                    "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
                    exe.display(),
                    src.join("install.sh").display()
                ))
            );
        }
        assert_eq!(
            installer_command(Os::Windows, src, &exe, None),
            Err(format!(
                "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
                exe.display(),
                src.join("install.ps1").display()
            ))
        );
    }

    #[test]
    fn a_macos_binary_outside_koopagit_app_is_refused() {
        for exe in [
            "/usr/local/bin/koopagit-proc",
            "/Applications/Other.app/Contents/MacOS/koopagit-proc",
            "/Applications/KoopaGit.app/Contents/MacOS/koopagit-merge",
        ] {
            assert_eq!(
                installer_command(Os::Macos, Path::new("/src"), Path::new(exe), None),
                Err(format!(
                    "koopagit update only updates KoopaGit.app; this koopagit runs from {exe}."
                ))
            );
        }
    }

    #[test]
    fn the_command_folder_is_the_first_that_names_this_binary() {
        let exe = Path::new("/Applications/KoopaGit.app/Contents/MacOS/koopagit-proc");
        let wrapper =
            |app: &str| format!("#!/bin/sh\nexec \"{app}/Contents/MacOS/koopagit-proc\" \"$@\"\n");
        // Compare as paths: `Path::join` puts `\` between parts on Windows.
        let read = |f: &Path| {
            if f == p("/other").join("koopagit") {
                Some(wrapper("/Users/u/Applications/KoopaGit.app"))
            } else if f == p("/first").join("koopagit") || f == p("/second").join("koopagit") {
                Some(wrapper("/Applications/KoopaGit.app"))
            } else {
                None
            }
        };
        let dirs = [p("/none"), p("/other"), p("/first"), p("/second")];
        assert_eq!(command_folder(&dirs, exe, read), Some(p("/first")));
        assert_eq!(command_folder(&dirs[..2], exe, read), None);
        assert!(names_path(
            "exec /a/koopagit-proc \"$@\"",
            "/a/koopagit-proc"
        ));
        assert!(!names_path(
            "exec \"/a/koopagit-proc-old\"",
            "/a/koopagit-proc"
        ));
    }

    #[test]
    fn search_dirs_are_path_then_local_bin() {
        let env = Env {
            path: vec![p("/usr/bin"), p("/opt/bin")],
            ..unix_env()
        };
        assert_eq!(
            search_dirs(&env),
            [
                p("/usr/bin"),
                p("/opt/bin"),
                p("/home/u").join(".local/bin")
            ]
        );
    }

    #[test]
    fn log_paths() {
        assert_eq!(
            log_path(Os::Macos, &unix_env()),
            Some(p("/home/u").join("Library/Logs/KoopaGit/install.log"))
        );
        assert_eq!(
            log_path(Os::Linux, &unix_env()),
            Some(p("/home/u").join(".local/state/koopagit/install.log"))
        );
        let empty = Env {
            xdg_state_home: Some("".into()),
            ..unix_env()
        };
        assert_eq!(
            log_path(Os::Linux, &empty),
            Some(p("/home/u").join(".local/state/koopagit/install.log"))
        );
        let set = Env {
            xdg_state_home: Some("/state".into()),
            ..unix_env()
        };
        assert_eq!(
            log_path(Os::Linux, &set),
            Some(p("/state").join("koopagit").join("install.log"))
        );
        let windows = Env {
            local_app_data: Some(p(r"C:\Users\u\AppData\Local")),
            ..Env::default()
        };
        assert_eq!(
            log_path(Os::Windows, &windows),
            Some(
                p(r"C:\Users\u\AppData\Local")
                    .join("KoopaGit")
                    .join("install.log")
            )
        );
        assert_eq!(log_path(Os::Linux, &Env::default()), None);
    }

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(
            without_verbatim_prefix(p(r"\\?\C:\Program Files\KoopaGit")),
            p(r"C:\Program Files\KoopaGit")
        );
        assert_eq!(
            without_verbatim_prefix(p(r"\\?\UNC\server\share\x")),
            p(r"\\server\share\x")
        );
        assert_eq!(without_verbatim_prefix(p("/usr/bin")), p("/usr/bin"));
    }

    // ------------------------------------------------------------ git state

    fn git(dir: &Path, a: &[&str]) -> String {
        let id = [
            "-c",
            "user.name=KoopaGit Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        Git::new(dir)
            .run(id.iter().chain(a))
            .unwrap_or_else(|e| panic!("git {a:?}: {e}"))
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-q", "-m", text]);
    }

    fn state(dir: &Path) -> Decision {
        let g = Git::new(dir);
        let checkout = read_checkout(&g).unwrap();
        fetch(&g).unwrap();
        let marker = pending_marker(&g).unwrap();
        let commits = read_commits(&g, &marker).unwrap();
        decide(dir, &checkout, &commits)
    }

    #[test]
    fn git_state_and_decision() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (seed, origin, clone, other) = (
            root.join("seed"),
            root.join("origin.git"),
            root.join("clone"),
            root.join("other"),
        );
        std::fs::create_dir(&seed).unwrap();
        git(&seed, &["init", "-q"]);
        git(&seed, &["checkout", "-q", "-b", "main"]);
        commit(&seed, "a.txt", "one");
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        git(root, &["clone", "-q", "--bare", &s(&seed), &s(&origin)]);
        git(root, &["clone", "-q", &s(&origin), &s(&clone)]);
        git(root, &["clone", "-q", &s(&origin), &s(&other)]);

        // Up to date, and then a failed earlier update.
        assert_eq!(state(&clone), Decision::UpToDate);
        let marker = pending_marker(&Git::new(&clone)).unwrap();
        assert!(marker.ends_with("koopagit-update-pending"));
        std::fs::write(&marker, "").unwrap();
        assert_eq!(state(&clone), Decision::Reinstall);
        std::fs::remove_file(&marker).unwrap();

        // Behind: it can fast-forward.
        commit(&other, "b.txt", "two");
        git(&other, &["push", "-q", "origin", "main"]);
        assert_eq!(state(&clone), Decision::FastForward);
        git(&clone, &["merge", "-q", "--ff-only", "FETCH_HEAD"]);
        assert_eq!(state(&clone), Decision::UpToDate);

        // Ahead.
        commit(&clone, "c.txt", "three");
        assert!(matches!(state(&clone), Decision::Refuse(m) if m.contains("cannot fast-forward")));

        // Diverged.
        git(&other, &["pull", "-q", "--ff-only"]);
        commit(&other, "d.txt", "four");
        git(&other, &["push", "-q", "origin", "main"]);
        assert!(matches!(state(&clone), Decision::Refuse(m) if m.contains("cannot fast-forward")));
        git(&clone, &["reset", "-q", "--hard", "origin/main"]);
        git(&clone, &["merge", "-q", "--ff-only", "FETCH_HEAD"]);
        assert_eq!(state(&clone), Decision::UpToDate);

        // Local changes; an untracked file is not one.
        std::fs::write(clone.join("untracked.txt"), "x").unwrap();
        assert_eq!(state(&clone), Decision::UpToDate);
        std::fs::write(clone.join("a.txt"), "changed text").unwrap();
        assert!(matches!(state(&clone), Decision::Refuse(m) if m.contains("has local changes")));
        git(&clone, &["checkout", "-q", "--", "a.txt"]);

        // Another branch, and a detached HEAD.
        git(&clone, &["checkout", "-q", "-b", "feature"]);
        let g = Git::new(&clone);
        assert_eq!(read_checkout(&g).unwrap(), checkout(Some("feature"), false));
        assert!(matches!(state(&clone), Decision::Refuse(m) if m.contains("on branch 'feature'")));
        git(&clone, &["checkout", "-q", "--detach"]);
        assert_eq!(read_checkout(&g).unwrap(), checkout(None, false));
    }

    /// The whole command against a stand-in installer: a failed install is retried, and
    /// the next run after a good one is up to date.
    #[cfg(unix)]
    #[test]
    fn update_runs_the_installer_and_retries_a_failed_one() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (seed, origin, clone, other) = (
            root.join("seed"),
            root.join("origin.git"),
            root.join("clone"),
            root.join("other"),
        );
        std::fs::create_dir_all(seed.join("crates/koopagit-proc")).unwrap();
        git(&seed, &["init", "-q"]);
        git(&seed, &["checkout", "-q", "-b", "main"]);
        std::fs::write(seed.join("crates/koopagit-proc/main.rs"), "").unwrap();
        std::fs::write(
            seed.join("install.sh"),
            "echo \"$@\" >>../installer-runs\nexit \"$(cat ../installer-exit)\"\n",
        )
        .unwrap();
        git(&seed, &["add", "crates", "install.sh"]);
        commit(&seed, "Cargo.toml", "one");
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        git(root, &["clone", "-q", "--bare", &s(&seed), &s(&origin)]);
        git(root, &["clone", "-q", &s(&origin), &s(&clone)]);
        git(root, &["clone", "-q", &s(&origin), &s(&other)]);

        let env = Env {
            home: Some(root.join("home")),
            xdg_state_home: Some(root.join("state").into()),
            ..Env::default()
        };
        let exe = root.join("bin").join("koopagit-proc");
        let run = || update(Os::Linux, &env, &clone, &exe);
        let runs = || std::fs::read_to_string(root.join("installer-runs")).unwrap_or_default();
        let marker = pending_marker(&Git::new(&clone)).unwrap();

        assert_eq!(run(), Ok(()));
        assert_eq!(runs(), "", "up to date: no install");

        commit(&other, "b.txt", "two");
        git(&other, &["push", "-q", "origin", "main"]);
        std::fs::write(root.join("installer-exit"), "1").unwrap();
        let log = root.join("state").join("koopagit").join("install.log");
        assert_eq!(
            run(),
            Err(format!(
                "the update failed. The installer's log is at {}. Run koopagit update again to retry.",
                log.display()
            ))
        );
        assert_eq!(runs(), "--update\n");
        assert!(marker.exists());
        assert_eq!(
            git(&clone, &["rev-parse", "HEAD"]),
            git(&other, &["rev-parse", "HEAD"]),
            "the checkout was fast-forwarded"
        );

        std::fs::write(root.join("installer-exit"), "0").unwrap();
        assert_eq!(run(), Ok(()));
        assert_eq!(
            runs(),
            "--update\n--update\n",
            "the failed update is retried"
        );
        assert!(!marker.exists());

        assert_eq!(run(), Ok(()));
        assert_eq!(runs(), "--update\n--update\n");
    }
}
