//! Slint dialogs for KoopaGit, modelled on TortoiseProc's.

// The Slint components live in their own crate so editing this one doesn't
// recompile the generated code.
pub use koopagit_ui::*;

pub mod about;
pub mod afterfetch;
pub mod applypatch;
pub mod askpass;
pub mod blame;
pub mod browser;
pub mod clone;
pub mod commit;
pub mod confirm;
pub mod diffcaret;
pub mod diffcmd;
pub mod diffpane;
pub mod editor;
pub mod export;
pub mod filediff;
pub mod filelist;
pub mod filelist_actions;
pub mod filelist_columns;
pub mod filelist_menu;
pub mod fileops;
pub mod findbox;
pub mod format;
pub mod geometry;
pub mod gitrun;
pub mod gravatar;
pub mod lfs;
pub mod listprogress;
pub mod msgbox;
pub mod osopen;
pub mod output;
pub mod patchpane;
pub mod pick;
pub mod platform;
pub mod progress;
pub mod pullfetch;
pub mod push;
pub mod rebase;
pub mod refs;
pub mod remote_util;
pub mod selection;
pub mod settings;
pub mod snapshot;
pub mod subadd;
pub mod subdiff;
pub mod subupdate;
pub mod sync;
pub mod trashcan;
pub mod viewers;
pub mod window;
pub mod worker;
pub mod workingtree;
pub mod worktree;

pub mod clipboard;
pub mod log;
pub mod logcolumns;
pub mod menus;
pub mod misc;
pub mod nonmodal;
pub mod refbrowse;
pub mod reflog;
pub mod repobrowser;
pub mod reset;
// Worker C: menus for reflog/refs/rebase/viewers.
pub mod commit_message_menu;
pub mod prompt;
pub mod rowsel;

// Worker E: remaining commands.
pub mod extras;
pub mod hookrun;
pub mod revgraph;
pub mod sendmail;
pub mod svn;

pub use nonmodal::keep_alive;

use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;

pub type DialogResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Everything a dialog needs: the repository, settings and the launcher arguments.
pub struct Context {
    pub repo: Repo,
    pub settings: Settings,
    pub invocation: Invocation,
    /// Absolute target paths (`/path`, `/pathfile`); may be empty.
    pub paths: Vec<PathBuf>,
}

impl Context {
    /// Target paths relative to the work-tree root (git pathspecs); the root
    /// itself becomes an empty list. Fails at the first path that cannot be
    /// mapped into the tree, since dropping it would widen the dialog to the
    /// whole work tree.
    pub fn rel_paths(&self) -> koopagit_core::Result<Vec<String>> {
        let mut rels = Vec::new();
        for p in &self.paths {
            let rel = self.repo.relative_path(p)?;
            if !rel.is_empty() {
                rels.push(rel);
            }
        }
        Ok(rels)
    }

    /// The single path or common directory shown in window titles.
    pub fn title_path(&self) -> PathBuf {
        match self.paths.as_slice() {
            [] => self.repo.workdir().to_owned(),
            [one] => one.clone(),
            many => common_dir(many).unwrap_or_else(|| self.repo.workdir().to_owned()),
        }
    }

    /// `CAppUtils::SetWindowTitle`: `<path> - <dialog> - KoopaGit`.
    pub fn window_title(&self, dialog: &str) -> String {
        window_title(&self.title_path(), dialog)
    }

    /// `/command:... /path:<workdir>` for post-command buttons.
    pub fn launch(&self, command: &str) -> Invocation {
        Invocation::new(command).with_paths([self.repo.workdir()])
    }
}

/// The `DialogTitles` setting and the work tree, set once per process by the
/// launcher ([`set_title_mode`]). Unset means mode 0: full paths.
static TITLE_MODE: std::sync::OnceLock<(u32, Option<PathBuf>)> = std::sync::OnceLock::new();

/// Sets how window titles show a path (the `DialogTitles` setting): 1 shows it
/// from the folder name of `root`, the found work tree. Only the first call
/// counts.
pub fn set_title_mode(dialog_titles: u32, root: Option<PathBuf>) {
    let _ = TITLE_MODE.set((dialog_titles, root));
}

pub fn window_title(path: &Path, dialog: &str) -> String {
    match TITLE_MODE.get() {
        Some((mode, root)) => title_with_mode(path, dialog, *mode, root.as_deref()),
        None => title_with_mode(path, dialog, 0, None),
    }
}

fn title_with_mode(path: &Path, dialog: &str, mode: u32, root: Option<&Path>) -> String {
    // The work tree is canonical; a path given through a link is not. Only a
    // canonical form under the work tree is used; any other path stays as given.
    let canonical;
    let path = match root {
        Some(root) if mode == 1 && !path.starts_with(root) => {
            canonical = path.canonicalize().ok().filter(|c| c.starts_with(root));
            canonical.as_deref().unwrap_or(path)
        }
        _ => path,
    };
    let max = 80usize.saturating_sub(dialog.len());
    let p = koopagit_core::startup::title_path(path, root, mode);
    let p = if p.chars().count() > max {
        let tail: String = p
            .chars()
            .rev()
            .take(max.saturating_sub(3))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("...{tail}")
    } else {
        p
    };
    format!("{p} - {dialog} - KoopaGit")
}

fn common_dir(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut iter = paths.iter();
    let mut common = iter.next()?.clone();
    for p in iter {
        while !p.starts_with(&common) {
            common = common.parent()?.to_owned();
        }
    }
    Some(common)
}

/// The launcher (this executable) with `invocation` and `/wait`, so it runs the
/// command in the process it starts and does not start a copy of itself.
pub fn launcher_command(invocation: &Invocation) -> std::process::Command {
    let exe = std::env::current_exe().unwrap_or_else(|_| "koopagit-proc".into());
    let mut cmd = std::process::Command::new(exe);
    cmd.args(invocation.clone().with_switch("wait").to_args());
    cmd
}

/// Starts another launcher process for `/command:` invocations (post-command
/// buttons, context-menu actions inside dialogs). Errors are reported on stderr;
/// a failed spawn must not take down the current dialog.
pub fn spawn_launcher(invocation: &Invocation) {
    if let Err(e) = koopagit_core::process::spawn_detached(&mut launcher_command(invocation)) {
        eprintln!("koopagit: failed to launch {:?}: {e}", invocation.command);
    }
}

/// Starts the launcher as [`spawn_launcher`] does, and runs `done` on the UI
/// thread once the launched process has exited (a dialog that refreshes after
/// the one it opened closes). When the launcher cannot start, it reports on
/// stderr and `done` does not run.
pub fn spawn_launcher_then(invocation: &Invocation, done: impl FnOnce() + Send + 'static) {
    let mut child = match launcher_command(invocation).spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("koopagit: failed to launch {:?}: {e}", invocation.command);
            return;
        }
    };
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = slint::invoke_from_event_loop(done);
    });
}

/// Writes `text` to a temporary UTF-8 file (`SaveCommitUnicodeFile`) and returns its path.
/// The file is unique in this process's temp session.
pub fn temp_message_file(text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let (path, mut file) = koopagit_core::tempfiles::new_file("msg", ".txt")?;
    file.write_all(text.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_command_adds_wait() {
        let cmd = launcher_command(&Invocation::new("log"));
        let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["/command:log", "/wait"]);
    }

    #[test]
    fn message_files_go_to_the_session() {
        let a = temp_message_file("one").unwrap();
        let b = temp_message_file("two").unwrap();
        assert_ne!(a, b);
        let session = koopagit_core::tempfiles::session_dir().unwrap();
        assert_eq!(a.parent(), Some(session.as_path()));
        assert_eq!(a.extension().unwrap(), "txt");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
    }

    #[test]
    fn dialog_titles_mode_shows_the_path_from_the_repository_folder() {
        let root = Path::new("/home/me/proj");
        let file = root.join("src");
        assert_eq!(
            title_with_mode(&file, "Log", 1, Some(root)),
            format!(
                "{} - Log - KoopaGit",
                Path::new("proj").join("src").display()
            )
        );
        assert_eq!(
            title_with_mode(root, "Log", 1, Some(root)),
            "proj - Log - KoopaGit"
        );
        assert_eq!(
            title_with_mode(&file, "Log", 0, Some(root)),
            format!("{} - Log - KoopaGit", file.display())
        );
        // A path that reaches the work tree through a link still counts.
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir(&real).unwrap();
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert_eq!(
                title_with_mode(&link, "Commit", 1, Some(&real)),
                "repo - Commit - KoopaGit"
            );
            // A path outside the work tree keeps the form it was given in.
            let other = dir.path().canonicalize().unwrap().join("other");
            std::fs::create_dir(&other).unwrap();
            let other_link = dir.path().join("other-link");
            std::os::unix::fs::symlink(&other, &other_link).unwrap();
            assert_eq!(
                title_with_mode(&other_link, "Commit", 1, Some(&real)),
                format!("{} - Commit - KoopaGit", other_link.display())
            );
        }
    }

    #[test]
    fn titles_and_common_dir() {
        assert_eq!(
            window_title(Path::new("/r/a"), "Commit"),
            "/r/a - Commit - KoopaGit"
        );
        assert_eq!(
            common_dir(&[PathBuf::from("/r/a/x"), PathBuf::from("/r/b")]),
            Some(PathBuf::from("/r"))
        );
    }

    /// A selected path outside the tree is an error, not a dropped entry that
    /// would widen the dialog to the whole work tree.
    #[test]
    fn rel_paths_refuses_a_path_outside_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        koopagit_core::git_cli::Git::new(dir.path())
            .run(["init", "-q"])
            .unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        let other = tempfile::tempdir().unwrap();
        let repo = koopagit_core::Repo::discover(dir.path()).unwrap();
        let mut ctx = Context {
            repo,
            settings: Settings::load(&other.path().join("s.ini")).unwrap(),
            invocation: Invocation::new("commit"),
            paths: vec![dir.path().join("a.txt")],
        };
        assert_eq!(ctx.rel_paths().unwrap(), ["a.txt"]);
        ctx.paths.push(other.path().to_owned());
        let err = ctx.rel_paths().unwrap_err();
        assert!(
            matches!(&err, koopagit_core::Error::PathOutsideWorkTree(p, _) if p == other.path()),
            "{err}"
        );
    }
}
#[path = "menus/log.rs"]
pub mod log_menu;
pub mod logactions;
pub mod logtools;
