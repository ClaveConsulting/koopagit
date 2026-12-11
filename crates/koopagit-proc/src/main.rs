//! `koopagit-proc /command:<name> /path:<path> ...` — KoopaGit's launcher, with TortoiseGitProc's command line.
//!
//! Also accepts `koopagit <command> [options] [path...]` (see [`cli`]).

mod cli;
mod detach;
mod notify;
mod refresh;
mod update;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use koopagit_core::Repo;
use koopagit_core::git_cli::{self, Git};
use koopagit_core::gitconfig::{ConfigScope, GitConfig};
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::{Settings, keys};
use koopagit_core::startup;
use koopagit_dialogs::{Context, DialogResult, msgbox};

/// Which repository a command needs (`Command::PathRequirement`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// No repository (about, clone, settings, repocreate, ...).
    Nothing,
    /// A working tree must be found (`WorkingTreeRequired`, the default).
    WorkingTree,
    /// A working tree or a bare repository (`WorkingTreeOrBareRepoRequired`, log).
    WorkingTreeOrBare,
}

/// Every TortoiseGitProc command name, with whether KoopaGit implements it.
const COMMANDS: &[(&str, Needs)] = &[
    ("about", Needs::Nothing),
    ("add", Needs::WorkingTree),
    ("blame", Needs::WorkingTree),
    ("branch", Needs::WorkingTreeOrBare),
    ("cat", Needs::WorkingTree),
    ("cleanup", Needs::WorkingTree),
    ("clone", Needs::Nothing),
    ("commit", Needs::WorkingTree),
    ("conflicteditor", Needs::WorkingTree),
    ("diff", Needs::Nothing),
    ("dropcopyadd", Needs::WorkingTree),
    ("dropmove", Needs::WorkingTree),
    ("fetch", Needs::WorkingTree),
    ("formatpatch", Needs::WorkingTree),
    ("export", Needs::WorkingTree),
    ("ignore", Needs::WorkingTree),
    ("importpatch", Needs::Nothing),
    ("log", Needs::WorkingTreeOrBare),
    ("merge", Needs::WorkingTree),
    ("prevdiff", Needs::WorkingTree),
    ("pull", Needs::WorkingTree),
    ("push", Needs::WorkingTree),
    ("remove", Needs::WorkingTree),
    ("rebase", Needs::WorkingTree),
    ("rename", Needs::WorkingTree),
    ("repocreate", Needs::Nothing),
    ("repostatus", Needs::WorkingTree),
    ("resolve", Needs::WorkingTree),
    ("revert", Needs::WorkingTree),
    ("sendmail", Needs::WorkingTree),
    ("settings", Needs::Nothing),
    ("showcompare", Needs::WorkingTree),
    ("switch", Needs::WorkingTree),
    ("tag", Needs::WorkingTreeOrBare),
    ("updatecheck", Needs::Nothing),
    ("stashsave", Needs::WorkingTree),
    ("stashapply", Needs::WorkingTree),
    ("stashpop", Needs::WorkingTree),
    ("subadd", Needs::WorkingTree),
    ("subupdate", Needs::WorkingTree),
    ("subsync", Needs::WorkingTree),
    ("reflog", Needs::WorkingTree),
    ("refbrowse", Needs::WorkingTree),
    ("svndcommit", Needs::WorkingTree),
    ("svnrebase", Needs::WorkingTree),
    ("svnfetch", Needs::WorkingTree),
    ("svnignore", Needs::WorkingTree),
    ("sync", Needs::WorkingTree),
    ("requestpull", Needs::WorkingTree),
    ("bisect", Needs::WorkingTree),
    ("repobrowser", Needs::WorkingTree),
    ("revisiongraph", Needs::WorkingTree),
    ("daemon", Needs::WorkingTree),
    ("pgpfp", Needs::Nothing),
    ("commitisonrefs", Needs::WorkingTree),
    ("lfslocks", Needs::WorkingTree),
    ("lfslock", Needs::WorkingTree),
    ("lfsunlock", Needs::WorkingTree),
    ("newworktree", Needs::WorkingTree),
    ("worktreelist", Needs::WorkingTree),
    ("dropnewworktree", Needs::WorkingTree),
    ("inaccessible", Needs::Nothing),
    ("firststart", Needs::Nothing),
];

/// Names TortoiseGitProc reserves but KoopaGit does not run: upstream's
/// compiled-out commands (`#if 0`) and `stashlist`, then KoopaGit's own
/// unbuilt `autotexttest` and `registerwin11contextmenu`.
const RESERVED: &[&str] = &[
    "crash",
    "dropcopy",
    "pastecopy",
    "pastemove",
    "rebuildiconcache",
    "unignore",
    "stashlist",
    "autotexttest",
    "registerwin11contextmenu",
];

/// Commands that run without git and without a path (TortoiseProc.cpp:221).
const NO_GIT: &[&str] = &["about", "pgpfp", "updatecheck", "firststart"];

const NOT_IMPLEMENTED: &str = "Command not implemented";

/// What a `/command:` name runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lookup {
    Run(&'static str, Needs),
    /// A reserved name: "Command not implemented", then About.
    NotImplemented,
    /// A missing or unknown name.
    About,
}

/// Finds a command by an exact, case-sensitive compare
/// (`Commands/Command.cpp`).
fn lookup(command: &str) -> Lookup {
    if let Some(&(name, needs)) = COMMANDS.iter().find(|(n, _)| *n == command) {
        Lookup::Run(name, needs)
    } else if RESERVED.contains(&command) {
        Lookup::NotImplemented
    } else {
        Lookup::About
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Help, version and usage errors go to the terminal, not a message box.
    let parsed =
        (!cli::is_upstream_syntax(&args)).then(|| cli::parse(&args).unwrap_or_else(|e| e.exit()));
    // `koopagit update` runs in the terminal and opens no window. It is not a
    // TortoiseGitProc command, so `/command:update` still opens About.
    if parsed
        .as_ref()
        .is_some_and(|i| i.command == update::COMMAND)
    {
        apply_git_exe_path(&Settings::load_default());
        return update::run();
    }
    let invocation = match parsed {
        Some(i) => Ok(i),
        None => Invocation::parse(args.iter().cloned()),
    };
    // Without `/wait`, a copy of the launcher runs the command and the
    // terminal gets its prompt back at once, as for the GUI TortoiseGitProc.
    if let Ok(inv) = &invocation
        && detaches(Some(inv))
    {
        return match start_copy(inv) {
            Ok(()) => ExitCode::SUCCESS,
            Err(text) => {
                let text = format!("could not start the dialog: {text}");
                eprintln!("koopagit: {text}");
                koopagit_dialogs::platform::init();
                msgbox::error("KoopaGit", &text);
                ExitCode::FAILURE
            }
        };
    }
    koopagit_dialogs::platform::init();
    // `DeleteOldTempFiles`, in the background so the command never waits for it.
    std::thread::spawn(|| {
        let root = koopagit_core::tools::temp_dir();
        let _ = koopagit_core::tempfiles::purge(&root, std::time::SystemTime::now());
    });
    let settings = Settings::load_default();
    // reg `Debug` = 1 shows the command line first (TortoiseProc.cpp:161).
    if settings.dword(keys::DEBUG, 0) == 1 {
        msgbox::info("KoopaGit", &startup::debug_text(&args));
    }
    let invocation = match invocation {
        Ok(i) => i,
        Err(e) => {
            msgbox::error("KoopaGit", &e.to_string());
            return ExitCode::FAILURE;
        }
    };
    // `/urlhandler:<url>` replaces the whole command line with a clone.
    let invocation = if invocation.has("urlhandler") {
        let url = invocation.get("urlhandler").unwrap_or_default();
        match Invocation::from_url_handler(url) {
            Some(clone) => clone,
            None => {
                msgbox::error("KoopaGit", &unknown_url_text(url));
                return ExitCode::FAILURE;
            }
        }
    } else {
        invocation
    };
    // Every progress window of this process reads `/closeonend` from here,
    // as upstream's dialogs read the process command line.
    koopagit_dialogs::progress::set_command_line_close_on_end(invocation.close_on_end());
    // The configured git, before anything probes it (About, the git check).
    apply_git_exe_path(&settings);
    let (name, needs) = match lookup(&invocation.command) {
        Lookup::Run(name, needs) => (name, needs),
        // A missing or unknown name opens About, like TortoiseGitProc.
        Lookup::About => ("about", Needs::Nothing),
        Lookup::NotImplemented => {
            msgbox::error("KoopaGit", NOT_IMPLEMENTED);
            let _ = exit_code(koopagit_dialogs::about::run());
            return ExitCode::FAILURE;
        }
    };

    // Commands that need no git (about, firststart, ...) skip the checks.
    let needs_git = !NO_GIT.contains(&name);
    if needs_git {
        let exe = git_cli::resolve_exe();
        if let Some(problem) = startup::git_problem(&git_cli::probe(&exe), &exe, cfg!(windows)) {
            return ask_git_problem(&problem);
        }
    }

    let paths = match invocation.paths() {
        Ok(p) => p,
        Err(e) => {
            msgbox::error("KoopaGit", &e.to_string());
            return ExitCode::FAILURE;
        }
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .map(|p| if p.is_absolute() { p } else { cwd.join(p) })
        .collect();
    let probe = probe_paths(&paths, invocation.get_path("bkpath"), &cwd);
    // `/submodule` treats the first path as a file, so a submodule folder
    // opens its superproject (TortoiseProc.cpp:303).
    let submodule_parent = probe
        .first()
        .filter(|_| invocation.has("submodule"))
        .and_then(|p| Repo::discover_as_file(p).ok());
    let repo = if submodule_parent.is_some() {
        submodule_parent
    } else if needs == Needs::WorkingTreeOrBare {
        probe
            .iter()
            .find_map(|p| Repo::discover_including_bare(p).ok())
    } else {
        probe.iter().find_map(|p| Repo::discover(p).ok())
    };

    // Git and ssh ask for credentials through koopagit-askpass (TortoiseGit's
    // SshAskPass.exe next to TortoiseGitProc.exe). Child launchers inherit it.
    if let Some(helper) = askpass_to_set(
        std::env::var_os(koopagit_core::git_cli::ASKPASS_ENV),
        koopagit_dialogs::askpass::helper_path(),
    ) {
        // SAFETY: single-threaded at this point; no other thread reads the environment.
        unsafe { std::env::set_var(koopagit_core::git_cli::ASKPASS_ENV, helper) };
    }

    // A config file that git cannot parse, before the repository requirement,
    // so a broken `.git/config` shows its real cause (docs/divergences.md).
    if needs_git {
        let folder = match (&repo, probe.first()) {
            (Some(repo), _) => repo.workdir().to_owned(),
            (None, Some(p)) if p.is_dir() => p.clone(),
            (None, Some(p)) => p.parent().map_or_else(|| cwd.clone(), Path::to_owned),
            (None, None) => cwd.clone(),
        };
        if let Ok(out) = Git::new(&folder).output(["config", "--list", "-z"])
            && let Some(text) = startup::config_problem(out.success(), &out.stderr)
        {
            ask_config_problem(&text, &folder);
            return ExitCode::FAILURE;
        }
    }

    koopagit_dialogs::set_title_mode(
        settings.dword(keys::DIALOG_TITLES, 0),
        repo.as_ref().map(|r| r.workdir().to_owned()),
    );

    // `PushCommand` / `PullCommand` loop over their paths.
    if matches!(name, "push" | "pull") && paths.len() > 1 {
        return run_per_root(name, &invocation, &paths);
    }

    // The working tree the file managers re-query when the command ends, and the
    // command's paths for Explorer (TortoiseGit's `CShellUpdater`).
    let changed_root = refresh::refresh_root(
        name,
        repo.as_ref().map(Repo::workdir),
        paths.first().map(PathBuf::as_path),
        &cwd,
    );
    let changed_paths = if changed_root.is_some() {
        paths.clone()
    } else {
        Vec::new()
    };

    let result = match (needs, repo) {
        (Needs::WorkingTree, None) => {
            msgbox::error("KoopaGit", "No working directory found.");
            return ExitCode::FAILURE;
        }
        (Needs::WorkingTreeOrBare, None) => {
            msgbox::error("KoopaGit", "No valid git repository found.");
            return ExitCode::FAILURE;
        }
        (_, Some(repo)) => {
            // Commands without a repository requirement (clone, settings, ...)
            // keep the caller's working directory.
            if needs != Needs::Nothing {
                let _ = std::env::set_current_dir(repo.workdir());
            }
            let mut ctx = Context {
                repo,
                settings,
                invocation: invocation.clone(),
                paths,
            };
            dispatch(name, Some(&mut ctx), &invocation)
        }
        (Needs::Nothing, None) => dispatch(name, None, &invocation),
    };
    // However the command ended: a failed merge or rebase changes the tree too.
    if let Some(root) = &changed_root {
        notify::changed(root, &changed_paths);
    }
    exit_code(result)
}

/// Whether the launcher starts a copy of itself and exits at once: it has an
/// invocation, and the invocation has no `/wait`. A command line that does
/// not parse shows its error in this process.
fn detaches(invocation: Option<&Invocation>) -> bool {
    invocation.is_some_and(|i| !i.has("wait"))
}

/// Starts this executable again with `inv` and `/wait`. The error is
/// `<exe>: <error>`.
fn start_copy(inv: &Invocation) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("koopagit-proc: {e}"))?;
    detach::detach(&exe, inv).map_err(|e| format!("{}: {e}", exe.display()))
}

/// The process status for a dialog's result; an error is shown first.
fn exit_code(result: DialogResult<i32>) -> ExitCode {
    match result {
        Ok(0) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(e) => {
            msgbox::error("KoopaGit", &e.to_string());
            ExitCode::FAILURE
        }
    }
}

/// The text for a `/urlhandler:` value KoopaGit does not open.
fn unknown_url_text(url: &str) -> String {
    format!(
        "The URL '{url}' cannot be cloned.\nKoopaGit opens tgit://clone/, github-windows://openRepo/, x-github-client://openRepo/, smartgit://cloneRepo/ and git:// links."
    )
}

/// `IDS_PROC_NOMSYSGIT` and its buttons (TortoiseProc.cpp:228-239): Set Git
/// path opens the First Start wizard at its git page, the website button opens
/// the download page, Abort stops. The process ends after each.
fn ask_git_problem(problem: &startup::GitProblem) -> ExitCode {
    match msgbox::ask("KoopaGit", &problem.text, &problem.buttons()) {
        Some(0) => {
            let wizard = Invocation::new("firststart").with("page", "2");
            exit_code(dispatch("firststart", None, &wizard))
        }
        Some(1) => {
            koopagit_dialogs::browser::open_url(problem.website);
            ExitCode::FAILURE
        }
        _ => ExitCode::FAILURE,
    }
}

/// The config parse error and its buttons (TortoiseProc.cpp:351-381). Edit
/// .git/config is offered only when a git directory is found from `folder`.
fn ask_config_problem(text: &str, folder: &Path) {
    let local = Repo::git_dir_upwards(folder).map(|dir| dir.join("config"));
    let mut buttons = Vec::new();
    if local.is_some() {
        buttons.push(EDIT_LOCAL);
    }
    buttons.extend([EDIT_GLOBAL, "A&bort"]);
    let file = match msgbox::ask("KoopaGit", text, &buttons).and_then(|i| buttons.get(i)) {
        Some(&EDIT_LOCAL) => local,
        Some(&EDIT_GLOBAL) => GitConfig::new(None).file_of(ConfigScope::Global),
        _ => return,
    };
    if let Some(file) = file
        && let Err(e) = koopagit_dialogs::editor::open(&file)
    {
        msgbox::error("KoopaGit", &format!("{}: {e}", file.display()));
    }
}

const EDIT_LOCAL: &str = "&Edit .git/config";
const EDIT_GLOBAL: &str = "Edit &global .gitconfig";

/// Where to look for the repository: the `/path:` values; with none, `/bkpath:`
/// (the folder a window was opened on) and then the current directory.
fn probe_paths(paths: &[PathBuf], bkpath: Option<PathBuf>, cwd: &Path) -> Vec<PathBuf> {
    if !paths.is_empty() {
        return paths.to_vec();
    }
    bkpath
        .filter(|b| !b.as_os_str().is_empty())
        .map(|b| if b.is_absolute() { b } else { cwd.join(b) })
        .into_iter()
        .chain([cwd.to_owned()])
        .collect()
}

/// Which of `paths` Push and Pull run for: each path that is the root of a
/// working tree (`root_of` gives the root that contains a path), in order.
/// The second value tells whether any path was skipped.
fn roots_to_run(
    paths: &[PathBuf],
    root_of: impl Fn(&Path) -> Option<PathBuf>,
) -> (Vec<PathBuf>, bool) {
    let mut run = Vec::new();
    let mut skipped = false;
    for p in paths {
        if root_of(p).as_deref() == Some(p.as_path()) {
            run.push(p.clone());
        } else {
            skipped = true;
        }
    }
    (run, skipped)
}

/// Runs Push or Pull once for each given working-tree root, one after the
/// other. Succeeds only when every path ran and every run succeeded.
fn run_per_root(name: &str, invocation: &Invocation, paths: &[PathBuf]) -> ExitCode {
    let canonical: Vec<PathBuf> = paths
        .iter()
        .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()))
        .collect();
    let (roots, skipped) = roots_to_run(&canonical, |p| {
        Repo::discover(p).ok().map(|r| r.workdir().to_owned())
    });
    let mut ok = !skipped;
    for root in roots {
        let Ok(repo) = Repo::discover(&root) else {
            ok = false;
            continue;
        };
        let _ = std::env::set_current_dir(&root);
        let mut ctx = Context {
            repo,
            settings: Settings::load_default(),
            invocation: invocation.clone(),
            paths: vec![root.clone()],
        };
        let result = dispatch(name, Some(&mut ctx), invocation);
        // Pull changes each working tree it runs in; push sends nothing. Explorer
        // is told about the whole root, so no single paths are needed.
        if let Some(changed) = refresh::refresh_root(name, Some(&root), None, &root) {
            notify::changed(&changed, &[]);
        }
        match result {
            Ok(0) => {}
            Ok(_) => ok = false,
            Err(e) => {
                msgbox::error("KoopaGit", &e.to_string());
                ok = false;
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn dispatch(name: &str, ctx: Option<&mut Context>, inv: &Invocation) -> DialogResult<i32> {
    use koopagit_dialogs as d;
    match (name, ctx) {
        ("commit", Some(ctx)) => d::commit::run(ctx),
        ("diff", ctx) => d::diffcmd::diff(ctx.as_deref(), inv),
        ("prevdiff", Some(ctx)) => d::diffcmd::prevdiff(ctx, inv),
        ("showcompare", Some(ctx)) => d::diffcmd::showcompare(ctx, inv),
        ("conflicteditor", Some(ctx)) => d::diffcmd::conflicteditor(ctx, inv),
        ("blame", Some(ctx)) => d::diffcmd::blame(ctx, inv),
        ("push", Some(ctx)) => d::push::run(ctx),
        ("pull", Some(ctx)) => d::pullfetch::run_pull(ctx),
        ("fetch", Some(ctx)) => d::pullfetch::run_fetch(ctx),
        ("sync", Some(ctx)) => d::sync::run(ctx),
        ("clone", ctx) => {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            match ctx {
                Some(ctx) => d::clone::run(&cwd, inv, &ctx.settings),
                None => d::clone::run(&cwd, inv, &Settings::load_default()),
            }
        }
        ("settings", ctx) => match ctx {
            Some(ctx) => d::settings::run(Some(&ctx.repo), ctx.settings.clone(), inv),
            None => d::settings::run(None, Settings::load_default(), inv),
        },
        ("switch", Some(ctx)) => d::refs::switch(ctx),
        ("branch", Some(ctx)) => d::refs::branch_tag(ctx, false),
        ("tag", Some(ctx)) => d::refs::branch_tag(ctx, true),
        ("merge", Some(ctx)) => d::refs::merge(ctx),
        ("stashsave", Some(ctx)) => d::refs::stash_save(ctx),
        ("stashapply", Some(ctx)) => d::refs::stash_apply_pop(ctx, false),
        ("stashpop", Some(ctx)) => d::refs::stash_apply_pop(ctx, true),
        ("rebase", Some(ctx)) => d::rebase::run(ctx),
        ("add", Some(ctx)) => d::fileops::add(ctx),
        ("revert", Some(ctx)) => d::fileops::revert(ctx),
        ("remove", Some(ctx)) => d::fileops::remove(ctx),
        ("resolve", Some(ctx)) => d::fileops::resolve(ctx),
        ("rename", Some(ctx)) => d::fileops::rename(ctx),
        ("ignore", Some(ctx)) => d::fileops::ignore(ctx),
        ("cleanup", Some(ctx)) => d::fileops::cleanup(ctx),
        ("repostatus", Some(ctx)) => d::workingtree::run(ctx),
        ("repocreate", _) => d::fileops::repocreate(inv),
        ("inaccessible", _) => d::fileops::inaccessible(inv),
        ("log", Some(ctx)) => d::log::run(ctx),
        ("reflog", Some(ctx)) => d::reflog::run(ctx),
        ("refbrowse", Some(ctx)) => d::refbrowse::run(ctx),
        ("subupdate", Some(ctx)) => d::subupdate::run(ctx),
        ("subsync", Some(ctx)) => d::subupdate::sync(ctx),
        ("bisect", Some(ctx)) => d::misc::bisect(ctx),
        ("lfslock", Some(ctx)) => d::misc::lfs(ctx, true),
        ("lfsunlock", Some(ctx)) => d::misc::lfs(ctx, false),
        ("lfslocks", Some(ctx)) => d::lfs::locks(ctx),
        ("cat", Some(ctx)) => d::misc::cat(ctx),
        ("export", Some(ctx)) => d::export::export(ctx),
        ("formatpatch", Some(ctx)) => d::export::format_patch(ctx),
        ("importpatch", Some(ctx)) => d::applypatch::run(ctx),
        ("importpatch", None) => d::applypatch::run_choosing_repository(inv),
        ("newworktree", Some(ctx)) => d::worktree::new_worktree(ctx, None),
        ("dropnewworktree", Some(ctx)) => d::worktree::drop_new_worktree(ctx),
        ("worktreelist", Some(ctx)) => d::worktree::list(ctx),
        ("subadd", Some(ctx)) => d::subadd::submodule_add(ctx),
        ("requestpull", Some(ctx)) => d::subadd::request_pull(ctx),
        ("repobrowser", Some(ctx)) => d::repobrowser::run(ctx),
        // Worker E: remaining commands.
        ("revisiongraph", Some(ctx)) => d::revgraph::run(ctx),
        ("sendmail", Some(ctx)) => d::sendmail::run(ctx),
        ("svndcommit", Some(ctx)) => d::svn::dcommit(ctx),
        ("svnrebase", Some(ctx)) => d::svn::rebase(ctx),
        ("svnfetch", Some(ctx)) => d::svn::fetch(ctx),
        ("svnignore", Some(ctx)) => d::svn::ignore(ctx),
        ("daemon", Some(ctx)) => d::extras::daemon(ctx),
        ("pgpfp", _) => d::extras::pgpfp(),
        ("updatecheck", _) => d::extras::updatecheck(),
        ("commitisonrefs", Some(ctx)) => d::extras::commit_is_on_refs(ctx),
        ("firststart", ctx) => {
            let page = inv.get_long("page").unwrap_or(0).clamp(0, 4) as i32;
            match ctx {
                Some(ctx) => d::extras::firststart(Some(&ctx.repo), ctx.settings.clone(), page),
                None => d::extras::firststart(None, Settings::load_default(), page),
            }
        }
        ("dropmove", Some(ctx)) => d::extras::dropmove(ctx),
        ("dropcopyadd", Some(ctx)) => d::extras::dropcopyadd(ctx),
        ("about", _) => d::about::run(),
        // A name in COMMANDS without a dialog for this context.
        _ => {
            msgbox::error("KoopaGit", NOT_IMPLEMENTED);
            Ok(1)
        }
    }
}

/// Points `KOOPAGIT_GIT` at the `GitExePath` setting's git, when it is set,
/// and appends "Extra PATH" (`MSysGitExtra`) to `PATH`, as
/// `CGit::CheckMsysGitDir` does for every git child. Child launchers inherit both.
fn apply_git_exe_path(settings: &Settings) {
    if let Some(git) = Some(settings.string(koopagit_core::settings::keys::GIT_EXE_PATH, ""))
        .filter(|g| !g.is_empty())
    {
        let exe = PathBuf::from(&git).join(if cfg!(windows) { "git.exe" } else { "git" });
        // SAFETY: no other thread reads the environment at this point.
        unsafe { std::env::set_var(koopagit_core::git_cli::GIT_EXE_ENV, exe) };
    }
    if let Some(path) = extend_path(
        std::env::var_os("PATH").as_deref(),
        &settings.string("MSysGitExtra", ""),
    ) {
        // SAFETY: no other thread reads the environment at this point.
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// The value to give `KOOPAGIT_ASKPASS`: the helper found next to the launcher, unless
/// the variable is already set. A value the user set, even an empty one (no prompt), is kept.
fn askpass_to_set(current: Option<OsString>, helper: Option<PathBuf>) -> Option<PathBuf> {
    match current {
        Some(_) => None,
        None => helper,
    }
}

/// `PATH` with each folder of `extra` appended that is not in it yet
/// (`CEnvironment::AddToPath`). `None` when nothing changes.
fn extend_path(current: Option<&std::ffi::OsStr>, extra: &str) -> Option<OsString> {
    let mut dirs: Vec<PathBuf> = current
        .map(|c| std::env::split_paths(c).collect())
        .unwrap_or_default();
    let before = dirs.len();
    for dir in std::env::split_paths(extra) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if dirs.len() == before {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

#[cfg(test)]
mod tests {
    use super::{Lookup, extend_path, lookup};

    #[test]
    fn help_and_rtfm_open_about_like_any_unknown_command() {
        assert!(matches!(lookup("help"), Lookup::About));
        assert!(matches!(lookup("rtfm"), Lookup::About));
    }

    #[test]
    fn extra_path_is_appended_once() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let cur = std::ffi::OsString::from(format!("/a{sep}/b"));
        let extra = format!("/c{sep}/a{sep}/c");
        assert_eq!(
            extend_path(Some(&cur), &extra),
            Some(format!("/a{sep}/b{sep}/c").into())
        );
        let now = extend_path(Some(&cur), &extra).unwrap();
        assert_eq!(extend_path(Some(&now), &extra), None);
        assert_eq!(extend_path(Some(&cur), ""), None);
        assert_eq!(extend_path(None, "/c"), Some("/c".into()));
    }

    use super::*;

    fn needs(name: &str) -> Option<Needs> {
        COMMANDS.iter().find(|(n, _)| *n == name).map(|(_, n)| *n)
    }

    #[test]
    fn push_and_pull_run_for_each_root() {
        let roots = [PathBuf::from("/a"), PathBuf::from("/b")];
        let root_of = |p: &Path| roots.iter().find(|r| p.starts_with(r)).cloned();
        assert_eq!(
            roots_to_run(&[PathBuf::from("/a"), PathBuf::from("/b")], root_of),
            (vec![PathBuf::from("/a"), PathBuf::from("/b")], false)
        );
        // A sub-folder is not a root; it is skipped and fails the exit code.
        assert_eq!(
            roots_to_run(&[PathBuf::from("/a"), PathBuf::from("/b/src")], root_of),
            (vec![PathBuf::from("/a")], true)
        );
        assert_eq!(
            roots_to_run(&[PathBuf::from("/c")], root_of),
            (vec![], true)
        );
        assert_eq!(
            roots_to_run(&[PathBuf::from("/b")], root_of),
            (vec![PathBuf::from("/b")], false)
        );
        // The given order is kept.
        assert_eq!(
            roots_to_run(&[PathBuf::from("/b"), PathBuf::from("/a")], root_of).0,
            [PathBuf::from("/b"), PathBuf::from("/a")]
        );
    }

    #[test]
    fn create_branch_and_tag_open_bare_repositories() {
        assert_eq!(needs("branch"), Some(Needs::WorkingTreeOrBare));
        assert_eq!(needs("tag"), Some(Needs::WorkingTreeOrBare));
    }

    #[test]
    fn commands_are_looked_up_exactly() {
        assert_eq!(lookup("log"), Lookup::Run("log", Needs::WorkingTreeOrBare));
        assert_eq!(lookup("clone"), Lookup::Run("clone", Needs::Nothing));
        assert_eq!(lookup("Log"), Lookup::About);
        assert_eq!(lookup("LOG"), Lookup::About);
        assert_eq!(lookup("nosuchcommand"), Lookup::About);
        assert_eq!(lookup(""), Lookup::About);
        for name in [
            "crash",
            "dropcopy",
            "pastecopy",
            "pastemove",
            "rebuildiconcache",
            "unignore",
            "stashlist",
            "autotexttest",
            "registerwin11contextmenu",
        ] {
            assert_eq!(lookup(name), Lookup::NotImplemented, "{name}");
        }
    }

    #[test]
    fn no_git_and_reserved_lists_agree_with_the_commands() {
        for name in NO_GIT {
            assert!(COMMANDS.iter().any(|(n, _)| n == name), "{name}");
        }
        for name in RESERVED {
            assert!(!COMMANDS.iter().any(|(n, _)| n == name), "{name}");
        }
    }

    #[test]
    fn a_bkpath_only_invocation_finds_the_repository_at_bkpath() {
        let repo_dir = tempfile::tempdir().unwrap();
        koopagit_core::git_cli::Git::new(repo_dir.path())
            .run(["init", "-q"])
            .unwrap();
        // The current directory is outside any repository.
        let cwd = tempfile::tempdir().unwrap();
        let inv = Invocation::new("subupdate").with("bkpath", repo_dir.path());
        let probe = probe_paths(&[], inv.get_path("bkpath"), cwd.path());
        assert_eq!(probe, [repo_dir.path().to_owned(), cwd.path().to_owned()]);
        let found = probe.iter().find_map(|p| Repo::discover(p).ok()).unwrap();
        assert_eq!(
            found.workdir().canonicalize().unwrap(),
            repo_dir.path().canonicalize().unwrap()
        );
    }

    #[test]
    fn paths_win_over_bkpath_and_the_current_directory_is_the_last_resort() {
        let cwd = Path::new("/cwd");
        let one = [PathBuf::from("/p")];
        assert_eq!(probe_paths(&one, Some("/bk".into()), cwd), one);
        assert_eq!(probe_paths(&[], None, cwd), [PathBuf::from("/cwd")]);
        assert_eq!(
            probe_paths(&[], Some("rel".into()), cwd),
            [PathBuf::from("/cwd/rel"), PathBuf::from("/cwd")]
        );
    }

    #[test]
    fn every_notifying_command_is_a_command() {
        for name in refresh::NOTIFYING {
            assert!(
                COMMANDS.iter().any(|(n, _)| n == name),
                "{name} is not in COMMANDS"
            );
        }
    }

    #[test]
    fn only_an_invocation_without_wait_detaches() {
        // A parse error shows its box in the launcher's own process.
        assert!(!detaches(None));
        assert!(detaches(Some(&Invocation::new("log"))));
        assert!(!detaches(Some(&Invocation::new("log").with_switch("wait"))));
    }

    #[test]
    fn askpass_is_filled_only_when_unset() {
        let helper = PathBuf::from("/opt/koopagit/koopagit-askpass");
        assert_eq!(
            askpass_to_set(None, Some(helper.clone())),
            Some(helper.clone())
        );
        assert_eq!(askpass_to_set(None, None), None);
        // A value the user set, even an empty one, is kept.
        assert_eq!(
            askpass_to_set(Some("/usr/bin/ksshaskpass".into()), Some(helper.clone())),
            None
        );
        assert_eq!(askpass_to_set(Some("".into()), Some(helper)), None);
    }
}
