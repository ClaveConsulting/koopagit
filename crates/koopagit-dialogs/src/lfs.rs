//! LFS lock and unlock jobs and the LFS Locks dialog.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::lfs::{self, LfsLock};
use koopagit_core::listops;
use koopagit_core::status::StatusEntry;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::filelist::{self, Item};
use crate::filelist_actions::{FileListEnv, FileListHost, FileListMenu};
use crate::filelist_menu::PopMask;
use crate::progress::{EndRules, PostAction, ProgressJob};
use crate::worker::{Emit, LatestWorker};
use crate::{Context, DialogResult, FileListBridge, FileRow, LfsLocksDialog, spawn_launcher};

/// The job `LFSSetLockedProgressCommand` runs: `git lfs lock|unlock [--force] -- <path>`
/// once per path, every path tried, one result line.
///
/// A failed unlock offers "Force unlock" (`/command:lfsunlock /force` on the
/// same paths), and a lock that succeeded opens Pull on the working tree.
pub fn lock_job(
    git: Git,
    title: String,
    workdir: &Path,
    lock: bool,
    force: bool,
    rels: &[String],
    close_on_end: CloseOnEnd,
) -> ProgressJob {
    let mut post_actions = Vec::new();
    if !lock {
        let inv = Invocation::new("lfsunlock")
            .with_switch("force")
            .with_paths(rels.iter().map(|r| workdir.join(r)));
        post_actions.push(PostAction::on_failure("Force unlock", inv));
    }
    ProgressJob {
        prepare: None,
        title,
        git,
        commands: listops::lfs_lock(lock, force, rels),
        post_actions,
        close_on_end,
        end: EndRules {
            keep_going: true,
            launch_on_success: lock.then(|| Invocation::new("pull").with_paths([workdir])),
            ..EndRules::default()
        },
    }
}

/// The progress window's "close on end" for a command-line job: `/closeonend`,
/// else the "Auto-close" setting.
pub(crate) fn close_on_end(ctx: &Context) -> CloseOnEnd {
    ctx.invocation.close_on_end().unwrap_or_else(|| {
        CloseOnEnd::from_value(i64::from(
            ctx.settings
                .dword(koopagit_core::settings::keys::AUTO_CLOSE_GIT_PROGRESS, 0),
        ))
    })
}

/// A lock's row: its path, its extension and its owner in the LFS Lock Owner column.
fn lock_row(lock: &LfsLock, checked: bool) -> FileRow {
    let item = Item {
        checked,
        ..lock_item(lock)
    };
    FileRow {
        // A lock has no status, so its path takes no status colour.
        kind: 0,
        ..filelist::to_row(&item, &std::collections::HashMap::new())
    }
}

/// The file-list menu's view of a lock: a tracked file with only its path.
fn lock_item(lock: &LfsLock) -> Item {
    Item {
        entry: StatusEntry {
            path: lock.path.clone(),
            old_path: None,
            staged: None,
            unstaged: None,
        },
        checked: false,
        is_dir: false,
        parent_no: 0,
        meta: filelist::FileMeta {
            lfs_owner: Some(lock.owner.clone()),
            ..Default::default()
        },
        staging: None,
    }
}

/// The text of a failed load (`FillLFSLocks`).
fn load_error_text(err: &str) -> String {
    format!("Failed to get LFS locks file list\n{err}")
}

/// Reads the locks when the repository uses LFS (`HasLFS`); none otherwise.
fn load_locks(repo: Option<&Repo>) -> Result<Vec<LfsLock>, String> {
    match repo {
        Some(r) if r.state().uses_lfs => lfs::read_locks(&r.git()),
        _ => Ok(Vec::new()),
    }
}

/// The dialog's rows: the locks and their check marks, in git's order.
#[derive(Default)]
struct Rows {
    locks: Vec<LfsLock>,
    checked: Vec<bool>,
}

impl Rows {
    fn items(&self) -> Vec<Item> {
        self.locks
            .iter()
            .zip(&self.checked)
            .map(|(l, &c)| Item {
                checked: c,
                ..lock_item(l)
            })
            .collect()
    }

    fn any_checked(&self) -> bool {
        self.checked.iter().any(|&c| c)
    }
}

/// `/command:lfslocks`: the LFS Locks dialog (`CLFSLocksDlg`).
pub fn locks(ctx: &mut Context) -> DialogResult<i32> {
    let title = ctx.window_title("LFS Locks");
    let workdir = ctx.repo.workdir().to_owned();
    let git = ctx.repo.git();
    let close_on_end = close_on_end(ctx);
    let dlg = LfsLocksDialog::new()?;
    dlg.set_dialog_title(title.as_str().into());
    let rows = Rc::new(RefCell::new(Rows::default()));
    let model = Rc::new(VecModel::<FileRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));

    let list_menu = {
        let rows = rows.clone();
        let weak = dlg.as_weak();
        FileListMenu::new(
            FileListEnv::working_tree(0, &workdir, PopMask::LFS_LOCKS_DLG, &title),
            FileListHost {
                items: Box::new(move || rows.borrow().items()),
                model: model.clone(),
                refresh: Box::new(move || {
                    if let Some(d) = weak.upgrade() {
                        d.invoke_refresh();
                    }
                }),
                columns: Rc::new(VecModel::default()),
                resort: Box::new(|| {}),
            },
        )
    };
    FileListMenu::install(
        &dlg.global::<FileListBridge>(),
        std::slice::from_ref(&list_menu),
    );

    // The marks as they are now, after a checkbox click, Space or "Select/deselect all".
    let marks_changed = {
        let rows = rows.clone();
        let weak = dlg.as_weak();
        Rc::new(move || {
            if let Some(d) = weak.upgrade() {
                d.set_any_checked(rows.borrow().any_checked());
            }
        })
    };
    let set_marks = {
        let rows = rows.clone();
        let model = model.clone();
        let marks_changed = marks_changed.clone();
        Rc::new(move |which: &[usize], c: bool| {
            {
                let mut r = rows.borrow_mut();
                for &i in which {
                    if let Some(m) = r.checked.get_mut(i) {
                        *m = c;
                    }
                    if let Some(mut row) = model.row_data(i)
                        && row.checked != c
                    {
                        row.checked = c;
                        model.set_row_data(i, row);
                    }
                }
            }
            marks_changed();
        })
    };
    {
        let set_marks = set_marks.clone();
        dlg.on_row_toggled(move |i, c| {
            if let Ok(i) = usize::try_from(i) {
                set_marks(&[i], c);
            }
        });
    }
    list_menu.set_on_toggle({
        let set_marks = set_marks.clone();
        move |which, c| set_marks(which, c)
    });
    {
        let set_marks = set_marks.clone();
        let rows = rows.clone();
        dlg.on_select_all(move |c| {
            let all: Vec<usize> = (0..rows.borrow().locks.len()).collect();
            set_marks(&all, c);
        });
    }
    {
        // Enter diffs every selected row (spec-keyboard §1.1); double-click does nothing.
        let weak = dlg.as_weak();
        list_menu.set_on_activate(move |row| {
            if let Some(d) = weak.upgrade() {
                d.invoke_row_activated(row as i32);
            }
        });
        let rows = rows.clone();
        let workdir = workdir.clone();
        dlg.on_row_activated(move |i| {
            let path = usize::try_from(i)
                .ok()
                .and_then(|i| rows.borrow().locks.get(i).map(|l| l.path.clone()));
            if let Some(path) = path {
                spawn_launcher(&Invocation::new("diff").with_paths([workdir.join(path)]));
            }
        });
    }

    // `LocksThread`: one worker, the newest load wins.
    let worker = {
        let rows = rows.clone();
        let model = model.clone();
        let list_menu = list_menu.clone();
        let weak = dlg.as_weak();
        let wd = workdir.clone();
        Rc::new(LatestWorker::spawn(
            move || Repo::discover(&wd).ok(),
            |repo: &mut Option<Repo>, (): (), emit: &Emit<Result<Vec<LfsLock>, String>>| {
                emit.send(load_locks(repo.as_ref()));
            },
            move |loaded: Result<Vec<LfsLock>, String>| {
                let Some(d) = weak.upgrade() else { return };
                let locks = match loaded {
                    Ok(locks) => {
                        d.set_empty_text("File list is empty".into());
                        locks
                    }
                    Err(e) => {
                        let text = load_error_text(&e);
                        d.set_empty_text(text.as_str().into());
                        crate::msgbox::ask_async("KoopaGit", &text, &["OK"], |_| {});
                        Vec::new()
                    }
                };
                model.set_vec(locks.iter().map(|l| lock_row(l, false)).collect::<Vec<_>>());
                let locked: HashSet<String> = locks.iter().map(|l| l.path.clone()).collect();
                *rows.borrow_mut() = Rows {
                    checked: vec![false; locks.len()],
                    locks,
                };
                list_menu.set_lfs_locks(Some(locked));
                list_menu.after_rebuild();
                d.set_all_checked(false);
                d.set_any_checked(false);
                d.set_loading(false);
            },
        ))
    };
    let load = {
        let rows = rows.clone();
        let model = model.clone();
        let list_menu = list_menu.clone();
        let weak = dlg.as_weak();
        let worker = worker.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            d.set_loading(true);
            d.set_any_checked(false);
            *rows.borrow_mut() = Rows::default();
            model.set_vec(Vec::new());
            list_menu.after_rebuild();
            worker.submit(());
        })
    };
    {
        // F5 and the file-list menu's actions.
        let load = load.clone();
        let weak = dlg.as_weak();
        dlg.on_refresh(move || {
            if let Some(d) = weak.upgrade()
                && !d.get_loading()
                && !d.get_unlocking()
            {
                load();
            }
        });
    }
    {
        // `OnBnClickedUnLock`: the checked rows, no confirmation, then reload.
        let load = load.clone();
        let rows = rows.clone();
        let weak = dlg.as_weak();
        let title = title.clone();
        dlg.on_unlock(move || {
            let Some(d) = weak.upgrade() else { return };
            if d.get_loading() || d.get_unlocking() {
                return;
            }
            let rels: Vec<String> = {
                let r = rows.borrow();
                r.locks
                    .iter()
                    .zip(&r.checked)
                    .filter(|(_, c)| **c)
                    .map(|(l, _)| l.path.clone())
                    .collect()
            };
            if rels.is_empty() {
                return;
            }
            let job = lock_job(
                git.clone(),
                format!("{title} - LFS Unlock"),
                &workdir,
                false,
                d.get_force(),
                &rels,
                close_on_end,
            );
            d.set_unlocking(true);
            let (weak, load) = (weak.clone(), load.clone());
            match crate::progress::start(job, move |_| {
                if let Some(d) = weak.upgrade() {
                    d.set_unlocking(false);
                    load();
                }
            }) {
                Ok(p) => crate::keep_alive(p),
                Err(e) => {
                    d.set_unlocking(false);
                    eprintln!("koopagit: {e}");
                }
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    load();
    crate::window::run(&dlg, crate::window::names::LFS_LOCKS)?;
    drop(worker);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_row_shows_path_extension_and_owner() {
        let lock = LfsLock {
            id: "3".into(),
            path: "art/hero.psd".into(),
            owner: "Ada".into(),
        };
        let row = lock_row(&lock, true);
        assert_eq!(row.path.as_str(), "art/hero.psd");
        assert_eq!(row.extension.as_str(), ".psd");
        assert_eq!(row.lfs_owner.as_str(), "Ada");
        assert_eq!(row.kind, 0);
        assert!(row.checked && !row.selected);
        assert!(row.added.is_empty() && row.removed.is_empty());
        let item = lock_item(&lock);
        assert_eq!(item.entry.path, "art/hero.psd");
        assert!(item.entry.staged.is_none() && item.entry.unstaged.is_none());
        assert!(!item.checked && !item.is_dir);
    }

    #[test]
    fn a_repository_without_lfs_has_no_locks() {
        assert_eq!(load_locks(None), Ok(vec![]));
        let dir = tempfile::tempdir().unwrap();
        let st = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(st.success());
        let repo = Repo::discover(dir.path()).unwrap();
        assert_eq!(load_locks(Some(&repo)), Ok(vec![]));
    }

    #[test]
    fn load_error_text_follows_upstream() {
        assert_eq!(
            load_error_text("not a git-lfs repo"),
            "Failed to get LFS locks file list\nnot a git-lfs repo"
        );
    }

    fn rels() -> Vec<String> {
        vec!["a/x.bin".to_owned(), "y.bin".to_owned()]
    }

    #[test]
    fn unlock_offers_force_unlock_on_failure() {
        let job = lock_job(
            Git::new("/w"),
            "t".into(),
            Path::new("/w"),
            false,
            false,
            &rels(),
            CloseOnEnd::Manual,
        );
        assert!(job.end.keep_going && job.end.launch_on_success.is_none());
        assert_eq!(job.commands.len(), 2);
        assert_eq!(job.commands[0].join(" "), "lfs unlock -- a/x.bin");
        let [post] = job.post_actions.as_slice() else {
            panic!("one post action");
        };
        assert_eq!(post.label, "Force unlock");
        assert_eq!(post.when, crate::progress::When::Failure);
        assert_eq!(post.invocation.command, "lfsunlock");
        assert!(post.invocation.has("force"));
        assert_eq!(
            post.invocation.paths().unwrap(),
            [Path::new("/w/a/x.bin"), Path::new("/w/y.bin")]
        );
    }

    #[test]
    fn forced_unlock_passes_force_and_still_offers_the_button() {
        let job = lock_job(
            Git::new("/w"),
            "t".into(),
            Path::new("/w"),
            false,
            true,
            &rels(),
            CloseOnEnd::Manual,
        );
        assert_eq!(job.commands[1].join(" "), "lfs unlock --force -- y.bin");
        assert_eq!(job.post_actions.len(), 1);
    }

    #[test]
    fn lock_pulls_after_success() {
        let job = lock_job(
            Git::new("/w"),
            "t".into(),
            Path::new("/w"),
            true,
            false,
            &rels(),
            CloseOnEnd::Manual,
        );
        assert!(job.end.keep_going && job.post_actions.is_empty());
        let pull = job.end.launch_on_success.unwrap();
        assert_eq!(pull.command, "pull");
        assert_eq!(pull.paths().unwrap(), [Path::new("/w")]);
        assert_eq!(job.commands[0].join(" "), "lfs lock -- a/x.bin");
    }
}
