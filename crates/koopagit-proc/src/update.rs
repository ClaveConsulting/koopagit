//! `koopagit update`: fetches `main` from the origin of the checkout this installation was
//! built from (or from the KoopaGit repository) into a folder of its own, and runs that
//! folder's installer with `--update` (`-Update` on Windows). The checkout is only read.
//!
//! An addition beyond TortoiseGit (docs/divergences.md). The build and install logic stays in
//! `install.sh` / `install.ps1`; this only finds the repository, keeps the update folder at the
//! latest commit and runs the installer.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use koopagit_core::git_cli::{Git, GitOutput};

/// The subcommand's name.
pub const COMMAND: &str = "update";

/// The branch an update follows, on the repository's `origin`.
const BRANCH: &str = "main";

/// The repository the installers clone, and the one an update follows when no source
/// checkout is found.
const REPO_URL: &str = "https://github.com/ClaveConsulting/koopagit.git";

/// In the update folder's git folder: the full hash of the commit the last successful install
/// built. Missing while an install has not finished, so the next update installs again.
const RECORD: &str = "koopagit-installed";

/// Set by the release workflow (`KOOPAGIT_PREBUILT=1`) for a prebuilt release binary.
const PREBUILT: bool = matches!(option_env!("KOOPAGIT_PREBUILT"), Some(v) if !v.is_empty());

/// The installers on `main`, as the README's install commands download them.
const INSTALL_SH_URL: &str =
    "https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh";
const INSTALL_PS1_URL: &str =
    "https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1";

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
    pub xdg_cache_home: Option<OsString>,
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
            xdg_cache_home: std::env::var_os("XDG_CACHE_HOME"),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    UpToDate,
    /// The last install was of this (other) commit.
    Update(String),
    Install,
}

/// The repository to follow, and the checkout that named it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    url: String,
    checkout: Option<PathBuf>,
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

/// The origin URL of `dir`, when it is a checkout that has one. This is the only git command
/// the update runs in a user's checkout.
fn origin_of(dir: &Path) -> Option<String> {
    if !is_checkout(dir) {
        return None;
    }
    let out = Git::new(dir)
        .output(["config", "--get", "remote.origin.url"])
        .ok()?;
    let url = out.stdout.trim();
    (out.success() && !url.is_empty()).then(|| url.to_owned())
}

/// The repository to follow: the origin of the first candidate that has one, else the
/// KoopaGit repository. `origin_of` reads a candidate's origin, `None` for a folder that is
/// not a checkout or has no origin.
fn find_source(candidates: &[PathBuf], origin_of: impl Fn(&Path) -> Option<String>) -> Source {
    candidates
        .iter()
        .find_map(|c| {
            origin_of(c).map(|url| Source {
                url,
                checkout: Some(c.clone()),
            })
        })
        .unwrap_or_else(|| Source {
            url: REPO_URL.to_owned(),
            checkout: None,
        })
}

/// The folder the update builds in and keeps between updates.
fn update_folder(os: Os, env: &Env) -> Result<PathBuf, String> {
    let missing = |name| format!("cannot find a folder to build in: {name} is not set.");
    match os {
        Os::Macos => env
            .home
            .as_ref()
            .map(|h| h.join("Library").join("Caches").join("KoopaGit"))
            .ok_or_else(|| missing("HOME")),
        Os::Linux => {
            let home = env.home.as_ref().ok_or_else(|| missing("HOME"))?;
            let cache = env
                .xdg_cache_home
                .as_ref()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cache"));
            Ok(cache.join("koopagit"))
        }
        Os::Windows => env
            .local_app_data
            .as_ref()
            .map(|d| d.join("KoopaGit"))
            .ok_or_else(|| missing("LOCALAPPDATA")),
    }
    .map(|d| d.join("update"))
}

fn installer_script(os: Os, src: &Path) -> PathBuf {
    src.join(match os {
        Os::Windows => "install.ps1",
        Os::Macos | Os::Linux => "install.sh",
    })
}

/// A binary that runs from `<build_dir>/target/` is a build, not an installation.
fn check_build_folder(os: Os, build_dir: &Path, exe: &Path) -> Result<(), String> {
    if exe.starts_with(build_dir.join("target")) {
        return Err(format!(
            "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
            exe.display(),
            installer_script(os, build_dir).display()
        ));
    }
    Ok(())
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

/// The environment the macOS installer needs: the folder holding `KoopaGit.app`, and the
/// `koopagit` command's folder when found. Refuses a binary outside `KoopaGit.app`.
fn macos_env(exe: &Path, bin_dir: Option<&Path>) -> Result<Vec<(&'static str, PathBuf)>, String> {
    let apps = apps_folder(exe).ok_or_else(|| {
        format!(
            "koopagit update only updates KoopaGit.app; this koopagit runs from {}.",
            exe.display()
        )
    })?;
    let mut env = vec![("KOOPAGIT_APPS_DIR", apps.to_path_buf())];
    env.extend(bin_dir.map(|d| ("KOOPAGIT_BIN_DIR", d.to_path_buf())));
    Ok(env)
}

/// The installer run for `exe`, an installed binary, built from `src` (the update folder).
/// `bin_dir` is the macOS `koopagit` command's folder, when found.
fn installer_command(
    os: Os,
    src: &Path,
    exe: &Path,
    bin_dir: Option<&Path>,
) -> Result<Installer, String> {
    let script = installer_script(os, src);
    let sh = |env| Installer {
        program: PathBuf::from("sh"),
        args: vec![script.clone().into(), "--update".into()],
        env,
    };
    Ok(match os {
        Os::Macos => sh(macos_env(exe, bin_dir)?),
        Os::Linux => sh(Vec::new()),
        Os::Windows => windows_installer(&script, exe),
    })
}

/// The Windows installer run: `install.ps1 -Update -Dest <folder of exe>`.
fn windows_installer(script: &Path, exe: &Path) -> Installer {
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

/// Where the installer of `os` is downloaded from.
fn installer_url(os: Os) -> &'static str {
    match os {
        Os::Macos | Os::Linux => INSTALL_SH_URL,
        Os::Windows => INSTALL_PS1_URL,
    }
}

/// The `curl` run that downloads the installer to `file`.
fn download_command(os: Os, file: &Path) -> Installer {
    Installer {
        program: PathBuf::from(match os {
            Os::Windows => "curl.exe",
            Os::Macos | Os::Linux => "curl",
        }),
        args: vec![
            "-fsSL".into(),
            installer_url(os).into(),
            "-o".into(),
            file.into(),
        ],
        env: Vec::new(),
    }
}

/// The installer run for `exe`, a prebuilt binary, from the downloaded installer `file`.
/// `bin_dir` is the macOS `koopagit` command's folder, when found; Linux and Windows
/// ignore it.
fn prebuilt_installer(
    os: Os,
    exe: &Path,
    bin_dir: Option<&Path>,
    file: &Path,
) -> Result<Installer, String> {
    let sh = |env| Installer {
        program: PathBuf::from("sh"),
        args: vec![file.into(), "--update".into()],
        env,
    };
    Ok(match os {
        Os::Macos => sh(macos_env(exe, bin_dir)?),
        Os::Linux => sh(vec![(
            "KOOPAGIT_BIN_DIR",
            exe.parent().unwrap_or(exe).to_path_buf(),
        )]),
        Os::Windows => windows_installer(file, exe),
    })
}

/// A new, empty folder `<base>/koopagit-update-<process id>`, or with `-1`, `-2`, ... after
/// it when that name exists. `create_dir` fails on an existing name, so nothing that
/// someone else made is ever written into.
fn new_temp_folder(base: &Path) -> Result<PathBuf, String> {
    let name = format!("koopagit-update-{}", std::process::id());
    let mut last = String::new();
    for n in 0..100 {
        let folder = if n == 0 {
            base.join(&name)
        } else {
            base.join(format!("{name}-{n}"))
        };
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!(
        "cannot create a temporary folder in {}: {last}",
        base.display()
    ))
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

/// `path` canonicalized, or `None` when it does not exist.
fn canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path)
        .map(without_verbatim_prefix)
        .ok()
}

/// What an update does, from: the binary was built in the update folder, the commit the
/// last successful install built (trimmed; `None` for no record), and the latest commit.
fn decide(built_here: bool, record: Option<&str>, latest: &str) -> Decision {
    match record {
        Some(r) if built_here && r == latest => Decision::UpToDate,
        Some(r) if built_here => Decision::Update(r.to_owned()),
        _ => Decision::Install,
    }
}

// ------------------------------------------------------------ the update folder

fn failed(args: &[&str], out: &GitOutput) -> String {
    let text = format!("{}{}", out.stderr, out.stdout);
    format!("git {} failed:\n{}", args.join(" "), text.trim_end())
}

/// Runs `git <args>` and returns its trimmed stdout; a non-zero exit is the error text.
fn git_text(git: &Git, args: &[&str]) -> Result<String, String> {
    let out = git
        .output(args)
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if out.success() {
        Ok(out.stdout.trim().to_owned())
    } else {
        Err(failed(args, &out))
    }
}

/// Removes `<folder>/.git`, whatever it is, and nothing else.
fn remove_git_data(folder: &Path) -> Result<(), String> {
    let git_dir = folder.join(".git");
    let result = match std::fs::symlink_metadata(&git_dir) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&git_dir),
        Ok(_) => std::fs::remove_file(&git_dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    result.map_err(|e| format!("cannot remove {}: {e}", git_dir.display()))
}

/// Steps 2 to 6 of "prepare the update folder": its own `.git`, its origin, the fetch of
/// `main`. Gives the latest commit's full hash.
fn prepare_once(folder: &Path, url: &str) -> Result<String, String> {
    let git_dir = folder.join(".git");
    let git = Git::new(folder);
    // No git command runs before the folder has its own .git: a repository around it
    // (a home folder kept in git) must never be used.
    if !git_dir.is_dir() {
        remove_git_data(folder)?;
        git_text(&git, &["init", "-q"])?;
    }
    let found = git_text(&git, &["rev-parse", "--absolute-git-dir"])?;
    let ours = canonical(Path::new(&found)).zip(canonical(&git_dir));
    if !ours.is_some_and(|(found, expected)| found == expected) {
        return Err(format!(
            "git rev-parse --absolute-git-dir failed:\n{found} is not {}",
            git_dir.display()
        ));
    }
    git_text(&git, &["config", "remote.origin.url", url])?;
    println!("Fetching {BRANCH} from {url}...");
    git_text(&git, &["fetch", "--no-tags", "origin", BRANCH])?;
    git_text(&git, &["rev-parse", "FETCH_HEAD"])
}

/// A failed git step means the folder's git data is damaged or half-made: remove `.git`
/// (never `target/`), so the caller can make it again.
fn recover(folder: &Path) -> Result<(), String> {
    println!("The update folder's git data is damaged; downloading it again.");
    remove_git_data(folder)
}

/// The update folder with its git data fetched from `url`. Gives the latest commit's full hash.
fn prepare_folder(folder: &Path, url: &str) -> Result<String, String> {
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    match prepare_once(folder, url) {
        Ok(latest) => Ok(latest),
        Err(_) => {
            recover(folder)?;
            prepare_once(folder, url)
        }
    }
}

fn check_out_once(folder: &Path) -> Result<(), String> {
    let git = Git::new(folder);
    git_text(&git, &["checkout", "--force", "--detach", "FETCH_HEAD"])?;
    // Ignored files stay, so `target/` does.
    git_text(&git, &["clean", "-ffdq"])?;
    Ok(())
}

/// The update folder's working tree at the fetched commit. A failure recovers the folder as
/// `prepare_folder` does, once. Gives the latest commit's full hash, as fetched last.
fn check_out(folder: &Path, url: &str, latest: &str) -> Result<String, String> {
    if check_out_once(folder).is_ok() {
        return Ok(latest.to_owned());
    }
    recover(folder)?;
    let latest = prepare_once(folder, url)?;
    check_out_once(folder)?;
    Ok(latest)
}

fn record_path(folder: &Path) -> PathBuf {
    folder.join(".git").join(RECORD)
}

fn read_record(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The first 7 characters of `rev`, for a commit the folder does not have.
fn first_seven(rev: &str) -> String {
    rev.chars().take(7).collect()
}

fn short(git: &Git, rev: &str) -> String {
    let commit = format!("{rev}^{{commit}}");
    git_text(
        git,
        &["rev-parse", "--verify", "--quiet", "--short", &commit],
    )
    .unwrap_or_else(|_| first_seven(rev))
}

/// `<short hash> <subject>` of `rev`.
fn describe(git: &Git, rev: &str) -> String {
    git_text(git, &["log", "-1", "--format=%h %s", rev]).unwrap_or_else(|_| first_seven(rev))
}

pub fn run() -> ExitCode {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map(without_verbatim_prefix);
    let result = match exe {
        Ok(exe) if PREBUILT => update_prebuilt(Os::current(), &Env::current(), &exe),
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

/// The whole command for a prebuilt binary: downloads the installer from `main` into a new
/// temporary folder and runs it with `--update`. It stops early, by itself, when the
/// installed version is the latest release. `exe` is the running binary, canonicalized.
fn update_prebuilt(os: Os, env: &Env, exe: &Path) -> Result<(), String> {
    println!("Checking the latest KoopaGit release...");
    let bin_dir = match os {
        Os::Macos => command_folder(&search_dirs(env), exe, |f| std::fs::read_to_string(f).ok()),
        Os::Linux | Os::Windows => None,
    };
    let temp = new_temp_folder(&std::env::temp_dir())?;
    let result = run_prebuilt_installer(os, env, exe, bin_dir.as_deref(), &temp);
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn run_prebuilt_installer(
    os: Os,
    env: &Env,
    exe: &Path,
    bin_dir: Option<&Path>,
    temp: &Path,
) -> Result<(), String> {
    let file = installer_script(os, temp);
    let installer = prebuilt_installer(os, exe, bin_dir, &file)?;

    let download = download_command(os, &file);
    let url = installer_url(os);
    let output = std::process::Command::new(&download.program)
        .args(&download.args)
        .output();
    let failure = match output {
        Ok(o) if o.status.success() => None,
        Ok(o) => {
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            Some(format!("{}{}", text(&o.stderr), text(&o.stdout)))
        }
        Err(e) => Some(format!("cannot run {}: {e}", download.program.display())),
    };
    if let Some(text) = failure {
        let text = text.trim_end();
        return Err(if text.is_empty() {
            format!("cannot download {url}")
        } else {
            format!("cannot download {url}\n{text}")
        });
    }

    // The installer draws its screens in this terminal and may ask for an administrator
    // password, so it inherits stdin, stdout and stderr. It runs in the temporary folder:
    // a KoopaGit clone as the current folder would make it build from source.
    let status = std::process::Command::new(&installer.program)
        .args(&installer.args)
        .envs(installer.env.iter().map(|(k, v)| (k, v)))
        .current_dir(temp)
        .status();
    if status.as_ref().is_ok_and(|s| s.success()) {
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

/// The whole command. `build_dir` is the checkout the binary was built from, and `exe` the
/// running binary, canonicalized.
fn update(os: Os, env: &Env, build_dir: &Path, exe: &Path) -> Result<(), String> {
    let candidates = source_candidates(os, build_dir, env);
    let source = find_source(&candidates, origin_of);
    match &source.checkout {
        Some(checkout) => {
            let checkout = canonical(checkout).unwrap_or_else(|| checkout.clone());
            println!("Source: {} (origin of {})", source.url, checkout.display());
        }
        None => println!(
            "Source: {} (no source checkout found; using the KoopaGit repository)",
            source.url
        ),
    }

    let build = canonical(build_dir);
    check_build_folder(os, build.as_deref().unwrap_or(build_dir), exe)?;
    let folder = update_folder(os, env)?;
    let bin_dir = match os {
        Os::Macos => command_folder(&search_dirs(env), exe, |f| std::fs::read_to_string(f).ok()),
        Os::Linux | Os::Windows => None,
    };
    let installer = installer_command(os, &folder, exe, bin_dir.as_deref())?;

    println!("Building in {}", folder.display());
    let latest = prepare_folder(&folder, &source.url)?;
    let git = Git::new(&folder);
    let record = record_path(&folder);
    let built_here = build.is_some() && build == canonical(&folder);
    match decide(built_here, read_record(&record).as_deref(), &latest) {
        Decision::UpToDate => {
            println!(
                "KoopaGit is already up to date ({}).",
                describe(&git, &latest)
            );
            return Ok(());
        }
        Decision::Update(from) => {
            println!("Updating {}..{}", short(&git, &from), short(&git, &latest))
        }
        Decision::Install => println!("Installing {}", describe(&git, &latest)),
    }

    let latest = check_out(&folder, &source.url, &latest)?;
    match std::fs::remove_file(&record) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot remove {}: {e}", record.display())),
    }
    // The installer draws its screens in this terminal and may ask for an
    // administrator password, so it inherits stdin, stdout and stderr. It pulls in
    // KOOPAGIT_SRC; the update folder's detached HEAD cannot pull.
    let status = std::process::Command::new(&installer.program)
        .args(&installer.args)
        .envs(installer.env.iter().map(|(k, v)| (k, v)))
        .env_remove("KOOPAGIT_SRC")
        .current_dir(&folder)
        .status();
    if status.as_ref().is_ok_and(|s| s.success()) {
        if let Err(e) = std::fs::write(&record, format!("{latest}\n")) {
            eprintln!(
                "warning: cannot write {}: {e}. The next koopagit update installs again.",
                record.display()
            );
        }
        println!("KoopaGit is updated to {}.", describe(&git, &latest));
        println!("Built in {}.", folder.display());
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
    fn prebuilt_installer_for_macos() {
        let exe = Path::new("/Applications/KoopaGit.app/Contents/MacOS/koopagit-proc");
        let file = Path::new("/tmp/x/install.sh");
        assert_eq!(
            prebuilt_installer(Os::Macos, exe, Some(Path::new("/home/u/bin")), file),
            Ok(Installer {
                program: p("sh"),
                args: vec![file.into(), "--update".into()],
                env: vec![
                    ("KOOPAGIT_APPS_DIR", p("/Applications")),
                    ("KOOPAGIT_BIN_DIR", p("/home/u/bin")),
                ],
            })
        );
        assert_eq!(
            prebuilt_installer(Os::Macos, exe, None, file).unwrap().env,
            [("KOOPAGIT_APPS_DIR", p("/Applications"))]
        );
    }

    #[test]
    fn prebuilt_installer_refuses_a_macos_binary_outside_koopagit_app() {
        for exe in [
            "/usr/local/bin/koopagit-proc",
            "/Applications/Other.app/Contents/MacOS/koopagit-proc",
            "/Applications/KoopaGit.app/Contents/MacOS/koopagit-merge",
        ] {
            assert_eq!(
                prebuilt_installer(
                    Os::Macos,
                    Path::new(exe),
                    None,
                    Path::new("/tmp/x/install.sh")
                ),
                Err(format!(
                    "koopagit update only updates KoopaGit.app; this koopagit runs from {exe}."
                ))
            );
        }
    }

    #[test]
    fn prebuilt_installer_for_linux() {
        let exe = Path::new("/home/u/.local/bin/koopagit-proc");
        let file = Path::new("/tmp/x/install.sh");
        let expected = Installer {
            program: p("sh"),
            args: vec![file.into(), "--update".into()],
            env: vec![("KOOPAGIT_BIN_DIR", p("/home/u/.local/bin"))],
        };
        assert_eq!(
            prebuilt_installer(Os::Linux, exe, None, file),
            Ok(expected.clone())
        );
        // The macOS command folder does not count on Linux.
        assert_eq!(
            prebuilt_installer(Os::Linux, exe, Some(Path::new("/elsewhere")), file),
            Ok(expected)
        );
    }

    #[test]
    fn prebuilt_installer_for_windows() {
        let dest = Path::new(r"C:\Program Files\KoopaGit");
        let exe = dest.join("koopagit-proc.exe");
        let file = Path::new(r"C:\Temp\x\install.ps1");
        let mut expected = args(&["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        expected.push(file.into());
        expected.extend(args(&["-Update", "-Dest"]));
        expected.push(dest.into());
        assert_eq!(
            prebuilt_installer(Os::Windows, &exe, None, file),
            Ok(Installer {
                program: p("powershell.exe"),
                args: expected,
                env: vec![],
            })
        );
    }

    #[test]
    fn the_installer_urls() {
        let sh = "https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh";
        let ps1 = "https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1";
        assert_eq!(installer_url(Os::Macos), sh);
        assert_eq!(installer_url(Os::Linux), sh);
        assert_eq!(installer_url(Os::Windows), ps1);
    }

    #[test]
    fn the_download_command() {
        let file = Path::new("/tmp/x/install.sh");
        for (os, program) in [
            (Os::Macos, "curl"),
            (Os::Linux, "curl"),
            (Os::Windows, "curl.exe"),
        ] {
            let mut expected = args(&["-fsSL", installer_url(os), "-o"]);
            expected.push(file.into());
            assert_eq!(
                download_command(os, file),
                Installer {
                    program: p(program),
                    args: expected,
                    env: vec![],
                }
            );
        }
    }

    #[test]
    fn new_temp_folder_takes_a_name_that_is_free() {
        let base = tempfile::tempdir().unwrap();
        let taken = base
            .path()
            .join(format!("koopagit-update-{}", std::process::id()));
        std::fs::create_dir(&taken).unwrap();
        std::fs::write(taken.join("keep"), "x").unwrap();
        let first = new_temp_folder(base.path()).unwrap();
        let second = new_temp_folder(base.path()).unwrap();
        assert_ne!(first, second);
        for folder in [&first, &second] {
            assert_ne!(folder, &taken);
            assert!(folder.starts_with(base.path()));
            assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
        }
        assert!(taken.join("keep").exists());
    }

    #[test]
    fn the_update_folder_for_each_platform() {
        assert_eq!(
            update_folder(Os::Macos, &unix_env()),
            Ok(p("/home/u").join("Library/Caches/KoopaGit/update"))
        );
        assert_eq!(
            update_folder(Os::Linux, &unix_env()),
            Ok(p("/home/u").join(".cache/koopagit/update"))
        );
        let empty = Env {
            xdg_cache_home: Some("".into()),
            ..unix_env()
        };
        assert_eq!(
            update_folder(Os::Linux, &empty),
            Ok(p("/home/u").join(".cache/koopagit/update")),
            "an empty XDG_CACHE_HOME counts as unset"
        );
        let set = Env {
            xdg_cache_home: Some("/cache".into()),
            ..unix_env()
        };
        assert_eq!(
            update_folder(Os::Linux, &set),
            Ok(p("/cache").join("koopagit").join("update"))
        );
        let windows = Env {
            local_app_data: Some(p(r"C:\Users\u\AppData\Local")),
            ..Env::default()
        };
        assert_eq!(
            update_folder(Os::Windows, &windows),
            Ok(p(r"C:\Users\u\AppData\Local")
                .join("KoopaGit")
                .join("update"))
        );
    }

    #[test]
    fn the_update_folder_needs_home_or_local_app_data() {
        for os in [Os::Macos, Os::Linux] {
            assert_eq!(
                update_folder(os, &Env::default()),
                Err("cannot find a folder to build in: HOME is not set.".into())
            );
        }
        assert_eq!(
            update_folder(Os::Windows, &unix_env()),
            Err("cannot find a folder to build in: LOCALAPPDATA is not set.".into())
        );
    }

    #[test]
    fn the_source_is_the_origin_of_the_first_checkout_that_has_one() {
        let candidates = [p("/a"), p("/b"), p("/c")];
        let origins = |dir: &Path| match dir.to_str().unwrap() {
            "/b" => Some("https://example.invalid/b.git".to_owned()),
            "/c" => Some("https://example.invalid/c.git".to_owned()),
            // "/a" is a checkout without an origin, or not a checkout.
            _ => None,
        };
        assert_eq!(
            find_source(&candidates, origins),
            Source {
                url: "https://example.invalid/b.git".into(),
                checkout: Some(p("/b")),
            }
        );
        assert_eq!(
            find_source(&candidates[..1], origins),
            Source {
                url: "https://github.com/ClaveConsulting/koopagit.git".into(),
                checkout: None,
            }
        );
        assert_eq!(find_source(&[], origins).checkout, None);
    }

    #[test]
    fn the_decision_table() {
        // Built in the update folder, and the record is the latest commit.
        assert_eq!(decide(true, Some("b"), "b"), Decision::UpToDate);
        // Built in the update folder, and the record is another commit.
        assert_eq!(decide(true, Some("a"), "b"), Decision::Update("a".into()));
        // Built in the update folder, and nothing was recorded.
        assert_eq!(decide(true, None, "b"), Decision::Install);
        // Built elsewhere, whatever the record says.
        assert_eq!(decide(false, Some("b"), "b"), Decision::Install);
        assert_eq!(decide(false, Some("a"), "b"), Decision::Install);
        assert_eq!(decide(false, None, "b"), Decision::Install);
    }

    #[test]
    fn a_build_folder_binary_is_refused() {
        let build = Path::new("/src");
        let exe = build.join("target").join("debug").join("koopagit-proc");
        for os in [Os::Macos, Os::Linux] {
            assert_eq!(
                check_build_folder(os, build, &exe),
                Err(format!(
                    "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
                    exe.display(),
                    build.join("install.sh").display()
                ))
            );
        }
        assert_eq!(
            check_build_folder(Os::Windows, build, &exe),
            Err(format!(
                "this koopagit runs from a build folder ({}), not from an installation. Run {} to install it.",
                exe.display(),
                build.join("install.ps1").display()
            ))
        );
        assert_eq!(
            check_build_folder(
                Os::Linux,
                build,
                Path::new("/home/u/.cargo/bin/koopagit-proc")
            ),
            Ok(())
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
            .trim()
            .to_owned()
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-q", "-m", text]);
    }

    /// A bare `origin` with `main` (a stand-in installer, ignoring `target/`), a user's
    /// checkout cloned from it, and a second clone that pushes new commits.
    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        origin: PathBuf,
        #[cfg(unix)]
        user: PathBuf,
        other: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().to_path_buf();
            let (seed, origin, user, other) = (
                root.join("seed"),
                root.join("origin.git"),
                root.join("user"),
                root.join("other"),
            );
            std::fs::create_dir_all(seed.join("crates/koopagit-proc")).unwrap();
            git(&seed, &["init", "-q"]);
            git(&seed, &["checkout", "-q", "-b", "main"]);
            std::fs::write(seed.join("crates/koopagit-proc/main.rs"), "").unwrap();
            std::fs::write(seed.join(".gitignore"), "target/\n").unwrap();
            let runs = root.join("installer-runs");
            let exit = root.join("installer-exit");
            std::fs::write(
                seed.join("install.sh"),
                format!(
                    "{{ echo \"args=$*\"; echo \"cwd=$(pwd)\"; echo \"src=${{KOOPAGIT_SRC-unset}}\"; }} >>'{}'\nexit \"$(cat '{}' 2>/dev/null || echo 0)\"\n",
                    runs.display(),
                    exit.display()
                ),
            )
            .unwrap();
            std::fs::write(seed.join("a.txt"), "one").unwrap();
            git(
                &seed,
                &["add", "crates", ".gitignore", "install.sh", "a.txt"],
            );
            commit(&seed, "Cargo.toml", "one");
            let s = |p: &Path| p.to_str().unwrap().to_owned();
            git(&root, &["clone", "-q", "--bare", &s(&seed), &s(&origin)]);
            git(&root, &["clone", "-q", &s(&origin), &s(&user)]);
            git(&root, &["clone", "-q", &s(&origin), &s(&other)]);
            Fixture {
                _tmp: tmp,
                root,
                origin,
                #[cfg(unix)]
                user,
                other,
            }
        }

        fn url(&self) -> String {
            self.origin.to_str().unwrap().to_owned()
        }

        /// A commit on `origin/main`, made through the second clone.
        fn push(&self, file: &str) -> String {
            commit(&self.other, file, file);
            git(&self.other, &["push", "-q", "origin", "main"]);
            self.origin_main()
        }

        fn origin_main(&self) -> String {
            git(&self.origin, &["rev-parse", "main"])
        }

        #[cfg(unix)]
        fn env(&self) -> Env {
            Env {
                home: Some(self.root.join("home")),
                xdg_cache_home: Some(self.root.join("cache").into()),
                xdg_state_home: Some(self.root.join("state").into()),
                koopagit_src: Some(self.user.clone().into()),
                ..Env::default()
            }
        }

        #[cfg(unix)]
        fn folder(&self) -> PathBuf {
            update_folder(Os::Linux, &self.env()).unwrap()
        }

        #[cfg(unix)]
        fn exe(&self) -> PathBuf {
            self.root.join("bin").join("koopagit-proc")
        }

        #[cfg(unix)]
        fn runs(&self) -> String {
            std::fs::read_to_string(self.root.join("installer-runs")).unwrap_or_default()
        }

        #[cfg(unix)]
        fn installer_exit(&self, code: i32) {
            std::fs::write(self.root.join("installer-exit"), code.to_string()).unwrap();
        }
    }

    /// The update folder brought to the latest commit, as `update` does before the install.
    fn sync(folder: &Path, url: &str) -> String {
        let latest = prepare_folder(folder, url).unwrap();
        check_out(folder, url, &latest).unwrap()
    }

    #[test]
    fn a_missing_update_folder_is_made_at_origin_main() {
        let fx = Fixture::new();
        let folder = fx.root.join("deep").join("er").join("update");
        let latest = sync(&folder, &fx.url());
        assert_eq!(latest, fx.origin_main());
        assert_eq!(git(&folder, &["rev-parse", "HEAD"]), latest);
        assert!(folder.join("Cargo.toml").is_file());
        assert_eq!(
            git(&folder, &["config", "remote.origin.url"]),
            fx.url(),
            "the folder stores the URL as its own origin"
        );
    }

    #[test]
    fn a_folder_that_is_behind_is_moved_and_cleaned_but_keeps_ignored_files() {
        let fx = Fixture::new();
        let folder = fx.root.join("update");
        sync(&folder, &fx.url());
        std::fs::create_dir_all(folder.join("target")).unwrap();
        std::fs::write(folder.join("target/keep"), "build").unwrap();
        std::fs::write(folder.join("untracked.txt"), "x").unwrap();
        std::fs::write(folder.join("a.txt"), "edited").unwrap();
        let new = fx.push("b.txt");
        assert_eq!(sync(&folder, &fx.url()), new);
        assert_eq!(git(&folder, &["rev-parse", "HEAD"]), new);
        assert!(folder.join("b.txt").is_file());
        assert!(!folder.join("untracked.txt").exists());
        assert_eq!(
            std::fs::read_to_string(folder.join("a.txt")).unwrap(),
            "one"
        );
        assert!(folder.join("target/keep").is_file());
    }

    #[test]
    fn a_damaged_folder_recovers_and_keeps_target() {
        type Damage = fn(&Path);
        let damages: [(&str, Damage); 3] = [
            ("a .git that is a file", |f| {
                std::fs::remove_dir_all(f.join(".git")).unwrap();
                std::fs::write(f.join(".git"), "gitdir: /nowhere").unwrap();
            }),
            ("a garbage HEAD", |f| {
                std::fs::write(f.join(".git/HEAD"), "garbage").unwrap();
            }),
            ("a leftover index.lock", |f| {
                std::fs::write(f.join(".git/index.lock"), "").unwrap();
            }),
        ];
        for (name, damage) in damages {
            let fx = Fixture::new();
            let folder = fx.root.join("update");
            sync(&folder, &fx.url());
            std::fs::create_dir_all(folder.join("target")).unwrap();
            std::fs::write(folder.join("target/keep"), "build").unwrap();
            let new = fx.push("b.txt");
            damage(&folder);
            assert_eq!(sync(&folder, &fx.url()), new, "{name}");
            assert_eq!(git(&folder, &["rev-parse", "HEAD"]), new, "{name}");
            assert!(folder.join("b.txt").is_file(), "{name}");
            assert!(folder.join("target/keep").is_file(), "{name}");
        }
    }

    #[test]
    fn a_folder_inside_a_git_repository_gets_its_own_git_folder() {
        let fx = Fixture::new();
        let parent = fx.root.join("parent");
        std::fs::create_dir(&parent).unwrap();
        git(&parent, &["init", "-q"]);
        commit(&parent, "p.txt", "parent");
        let (head, files) = (
            git(&parent, &["rev-parse", "HEAD"]),
            git(&parent, &["ls-files"]),
        );
        let folder = parent.join("sub").join("update");
        let latest = sync(&folder, &fx.url());
        assert!(folder.join(".git").is_dir());
        assert_eq!(git(&folder, &["rev-parse", "HEAD"]), latest);
        assert_eq!(git(&parent, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&parent, &["ls-files"]), files);
        assert!(
            Git::new(&parent)
                .output(["config", "--get", "remote.origin.url"])
                .unwrap()
                .stdout
                .is_empty(),
            "the parent repository has no origin"
        );
    }

    #[test]
    fn a_failed_fetch_stops_after_one_retry() {
        let fx = Fixture::new();
        let folder = fx.root.join("update");
        let err =
            prepare_folder(&folder, fx.root.join("no-such-repo").to_str().unwrap()).unwrap_err();
        assert!(
            err.starts_with("git fetch --no-tags origin main failed:"),
            "{err}"
        );
    }

    /// What the update must leave alone in a checkout.
    #[cfg(unix)]
    #[derive(Debug, PartialEq, Eq)]
    struct Snapshot {
        head: String,
        branch: String,
        status: String,
        stash: String,
        git_files: Vec<PathBuf>,
        index: Vec<u8>,
    }

    #[cfg(unix)]
    fn snapshot(dir: &Path) -> Snapshot {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                out.push(path.strip_prefix(base).unwrap().to_owned());
                if path.is_dir() {
                    walk(&path, base, out);
                }
            }
        }
        let mut git_files = Vec::new();
        let git_dir = dir.join(".git");
        walk(&git_dir, &git_dir, &mut git_files);
        git_files.sort();
        let branch = Git::new(dir)
            .output(["symbolic-ref", "--quiet", "HEAD"])
            .unwrap()
            .stdout;
        Snapshot {
            head: git(dir, &["rev-parse", "HEAD"]),
            branch,
            status: git(dir, &["status", "--porcelain"]),
            stash: git(dir, &["stash", "list"]),
            git_files,
            index: std::fs::read(git_dir.join("index")).unwrap(),
        }
    }

    #[cfg(unix)]
    fn user_work(fx: &Fixture) {
        let user = &fx.user;
        git(user, &["checkout", "-q", "-b", "feature"]);
        commit(user, "local.txt", "local commit");
        std::fs::write(user.join("a.txt"), "stashed").unwrap();
        git(user, &["stash", "push", "-q"]);
        std::fs::write(user.join("a.txt"), "unstaged change").unwrap();
        std::fs::write(user.join("Cargo.toml"), "staged change").unwrap();
        git(user, &["add", "Cargo.toml"]);
    }

    #[cfg(unix)]
    fn assert_installed_in_the_update_folder(fx: &Fixture, runs: usize) {
        let folder = fx.folder();
        let one = format!(
            "args=--update\ncwd={}\nsrc=unset\n",
            canonical(&folder).unwrap().display()
        );
        assert_eq!(fx.runs(), one.repeat(runs));
        assert_eq!(git(&folder, &["rev-parse", "HEAD"]), fx.origin_main());
        assert_eq!(
            read_record(&record_path(&folder)),
            Some(fx.origin_main()),
            "the record holds the installed commit"
        );
    }

    /// A checkout on a feature branch, with a commit that is not on `origin/main`, a changed
    /// tracked file, a staged change and a stash, is updated without being touched.
    #[cfg(unix)]
    #[test]
    fn a_checkout_on_a_feature_branch_is_left_as_it_was() {
        let fx = Fixture::new();
        fx.push("b.txt");
        user_work(&fx);
        snapshot(&fx.user); // the first status may refresh the index
        let before = snapshot(&fx.user);
        assert_eq!(update(Os::Linux, &fx.env(), &fx.user, &fx.exe()), Ok(()));
        assert_eq!(snapshot(&fx.user), before);
        assert_installed_in_the_update_folder(&fx, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_on_a_detached_head_is_left_as_it_was() {
        let fx = Fixture::new();
        git(&fx.user, &["checkout", "-q", "--detach"]);
        std::fs::write(fx.user.join("a.txt"), "changed").unwrap();
        fx.push("b.txt");
        snapshot(&fx.user);
        let before = snapshot(&fx.user);
        assert_eq!(before.branch, "");
        assert_eq!(update(Os::Linux, &fx.env(), &fx.user, &fx.exe()), Ok(()));
        assert_eq!(snapshot(&fx.user), before);
        assert_installed_in_the_update_folder(&fx, 1);
    }

    #[cfg(unix)]
    #[test]
    fn up_to_date_installs_nothing_and_a_failed_install_is_retried() {
        let fx = Fixture::new();
        let env = fx.env();
        let folder = fx.folder();
        let run = |build: &Path| update(Os::Linux, &env, build, &fx.exe());

        // The first update, from the user's checkout.
        assert_eq!(run(&fx.user), Ok(()));
        assert_installed_in_the_update_folder(&fx, 1);

        // Built in the update folder, and the record is the latest commit.
        assert_eq!(run(&folder), Ok(()));
        assert_installed_in_the_update_folder(&fx, 1);

        // A new commit, and an installer that fails.
        let new = fx.push("b.txt");
        fx.installer_exit(1);
        let log = fx.root.join("state").join("koopagit").join("install.log");
        assert_eq!(
            run(&folder),
            Err(format!(
                "the update failed. The installer's log is at {}. Run koopagit update again to retry.",
                log.display()
            ))
        );
        assert_eq!(fx.runs().matches("args=--update").count(), 2);
        assert_eq!(read_record(&record_path(&folder)), None);
        assert_eq!(git(&folder, &["rev-parse", "HEAD"]), new);

        // The next run installs again.
        fx.installer_exit(0);
        assert_eq!(run(&folder), Ok(()));
        assert_eq!(fx.runs().matches("args=--update").count(), 3);
        assert_eq!(read_record(&record_path(&folder)), Some(new));

        // And then it is up to date.
        assert_eq!(run(&folder), Ok(()));
        assert_eq!(fx.runs().matches("args=--update").count(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn the_source_url_comes_from_koopagit_src_when_the_build_path_is_gone() {
        let fx = Fixture::new();
        let gone = fx.root.join("no-such-build-folder");
        assert_eq!(update(Os::Linux, &fx.env(), &gone, &fx.exe()), Ok(()));
        assert_eq!(
            git(&fx.folder(), &["config", "remote.origin.url"]),
            fx.url()
        );
        assert_installed_in_the_update_folder(&fx, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_build_folder_binary_stops_before_any_download() {
        let fx = Fixture::new();
        // The command canonicalizes both paths; /var is a symlink on macOS.
        let user = fx.user.canonicalize().unwrap();
        let exe = user.join("target").join("release").join("koopagit-proc");
        let err = update(Os::Linux, &fx.env(), &fx.user, &exe).unwrap_err();
        assert!(
            err.starts_with("this koopagit runs from a build folder"),
            "{err}"
        );
        assert!(!fx.folder().exists());
    }
}
