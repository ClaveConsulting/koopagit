//! `/command:repostatus` — Check for modifications (`CChangedDlg`, "Working Tree").

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::workdir_key;
use koopagit_core::status::{Action, StatusOptions};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::filelist::{self, Item};
use crate::filelist_actions::{FileListEnv, FileListHost, FileListMenu, LateRefresh};
use crate::filelist_columns::ColumnConfig;
use crate::filelist_menu::PopMask;
use crate::worker::{Emit, LatestWorker};
use crate::{Context, DialogResult, FileListBridge, WorkingTreeDialog, spawn_launcher};

/// Summary line like the dialog's info labels.
fn summary(items: &[Item]) -> String {
    let count = |f: &dyn Fn(Action) -> bool| items.iter().filter(|i| f(i.entry.action())).count();
    format!(
        "{} modified, {} added, {} deleted, {} conflicted, {} non-versioned, {} ignored",
        count(&|a| matches!(a, Action::Modified | Action::Renamed)),
        count(&|a| matches!(a, Action::Added | Action::Copied)),
        count(&|a| matches!(a, Action::Deleted | Action::Missing)),
        count(&|a| a == Action::Unmerged),
        count(&|a| a == Action::Unversioned),
        count(&|a| a == Action::Ignored),
    )
}

/// One status load, read from the dialog when it is made.
#[derive(Debug, Clone)]
struct WorkingTreeRequest {
    show_unversioned: bool,
    show_ignored: bool,
    show_staged: bool,
    /// Repository-relative paths; empty for the whole project.
    filters: Vec<String>,
    /// Last Modified or Size is shown.
    time_size: bool,
    /// LFS Lock Owner is shown.
    lfs: bool,
}

/// What a load gives back to the UI thread.
struct Loaded {
    items: Vec<Item>,
    numstat: HashMap<String, (u32, u32)>,
    summary: String,
    lfs_error: Option<String>,
}

/// The status under the filters (plus every staged change when asked) and the
/// line counts against HEAD. Runs on the dialog's worker thread.
fn load(repo: &Repo, req: &WorkingTreeRequest) -> (Vec<Item>, HashMap<String, (u32, u32)>) {
    let entries = repo
        .status(
            StatusOptions {
                unversioned: req.show_unversioned,
                ignored: req.show_ignored,
            },
            &[],
        )
        .unwrap_or_default();
    let f = &req.filters;
    let list: Vec<Item> = entries
        .into_iter()
        .filter(|e| {
            f.is_empty()
                || f.iter()
                    .any(|p| e.path == *p || e.path.starts_with(&format!("{p}/")))
                || (req.show_staged && e.staged.is_some())
        })
        .map(|entry| Item {
            meta: Default::default(),
            checked: false,
            is_dir: repo.workdir().join(&entry.path).is_dir(),
            entry,
        })
        .collect();
    // No HEAD yet (or any git failure) leaves the line-count columns empty.
    (list, repo.numstat("HEAD").unwrap_or_default())
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let repo = &ctx.repo;
    let whole_key = format!(
        r"TortoiseProc\ShowWholeProject\{}",
        workdir_key(repo.workdir())
    );
    let dlg = WorkingTreeDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Working Tree").into());
    let branch = repo
        .current_branch()?
        .unwrap_or_else(|| "(no branch)".to_owned());
    dlg.set_branch(branch.into());
    dlg.set_show_unversioned(ctx.settings.bool("AddBeforeCommit", true));
    dlg.set_show_staged(
        ctx.settings
            .bool(r"TortoiseProc\ChangedFilesIncludeStaged", true),
    );
    dlg.set_whole_project(ctx.settings.bool(&whole_key, false));
    // Unversioned/ignored filters are only enabled for a single directory target.
    let single_dir = ctx.paths.len() <= 1 && ctx.paths.first().is_none_or(|p| p.is_dir());
    dlg.set_filters_enabled(single_dir);

    let items: Rc<RefCell<Vec<Item>>> = Rc::default();
    let model = Rc::new(VecModel::<crate::FileRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));
    let columns = Rc::new(VecModel::<crate::FileColumn>::default());
    dlg.set_columns(ModelRc::from(columns.clone()));
    let numstat: Rc<RefCell<HashMap<String, (u32, u32)>>> = Rc::default();
    let resort: LateRefresh = Rc::default();
    let workdir = repo.workdir().to_owned();
    let filters = ctx.rel_paths()?;

    // File-list context menu and multi-selection (ChangedDlg mask).
    let list_menu = {
        let items = items.clone();
        let weak = dlg.as_weak();
        FileListMenu::new(
            FileListEnv::working_tree(
                0,
                &workdir,
                PopMask::CHANGED_DLG,
                &ctx.window_title("Working Tree"),
            ),
            FileListHost {
                items: Box::new(move || items.borrow().clone()),
                model: model.clone(),
                refresh: Box::new(move || {
                    if let Some(d) = weak.upgrade() {
                        d.invoke_refresh();
                    }
                }),
                columns: columns.clone(),
                resort: {
                    let resort = resort.clone();
                    Box::new(move || {
                        let f = resort.borrow().clone();
                        if let Some(f) = f {
                            f();
                        }
                    })
                },
            },
        )
    };
    list_menu.set_columns(ColumnConfig::CHANGED, repo.state().uses_lfs);
    dlg.set_chooser(list_menu.chooser_model());
    // Rebuilds the rows from `items` in their current order.
    let rebuild = {
        let items = items.clone();
        let model = model.clone();
        let numstat = numstat.clone();
        let menu = Rc::downgrade(&list_menu);
        Rc::new(move || {
            let Some(menu) = menu.upgrade() else { return };
            let ns = numstat.borrow();
            model.set_vec(
                items
                    .borrow()
                    .iter()
                    .map(|i| menu.row(i, &ns))
                    .collect::<Vec<_>>(),
            );
            menu.after_rebuild();
        })
    };
    {
        let items = items.clone();
        let numstat = numstat.clone();
        let rebuild = rebuild.clone();
        let menu = Rc::downgrade(&list_menu);
        *resort.borrow_mut() = Some(Rc::new(move || {
            if let Some(menu) = menu.upgrade() {
                menu.sort(&mut items.borrow_mut(), &numstat.borrow());
            }
            rebuild();
        }));
    }
    FileListMenu::install(
        &dlg.global::<FileListBridge>(),
        std::slice::from_ref(&list_menu),
    );
    {
        // Enter diffs every selected row (spec-keyboard §1.1).
        let weak = dlg.as_weak();
        list_menu.set_on_activate(move |row| {
            if let Some(d) = weak.upgrade() {
                d.invoke_row_activated(row as i32);
            }
        });
    }

    // Status and numstat run on one worker; the newest request wins.
    let worker = {
        let weak = dlg.as_weak();
        let items = items.clone();
        let numstat = numstat.clone();
        let rebuild = rebuild.clone();
        let list_menu = list_menu.clone();
        let workdir = workdir.clone();
        Rc::new(LatestWorker::spawn(
            move || Repo::discover(&workdir).ok(),
            |repo: &mut Option<Repo>, req: WorkingTreeRequest, emit: &Emit<Loaded>| {
                let (items, numstat, lfs_error) = match repo {
                    Some(r) => {
                        let (mut items, numstat) = load(r, &req);
                        let e = filelist::read_meta(r, &mut items, req.time_size, req.lfs);
                        (items, numstat, e)
                    }
                    None => (Vec::new(), HashMap::new(), None),
                };
                let summary = summary(&items);
                emit.send(Loaded {
                    items,
                    numstat,
                    summary,
                    lfs_error,
                });
            },
            move |loaded: Loaded| {
                let Some(d) = weak.upgrade() else { return };
                let mut fresh = loaded.items;
                list_menu.sort(&mut fresh, &loaded.numstat);
                *items.borrow_mut() = fresh;
                *numstat.borrow_mut() = loaded.numstat;
                d.set_summary_text(loaded.summary.into());
                d.set_loading(false);
                rebuild();
                filelist::show_lfs_error(loaded.lfs_error);
            },
        ))
    };
    let refresh = {
        let weak = dlg.as_weak();
        let filters = filters.clone();
        let list_menu = list_menu.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            d.set_loading(true);
            worker.submit(WorkingTreeRequest {
                show_unversioned: d.get_show_unversioned(),
                show_ignored: d.get_show_ignored(),
                show_staged: d.get_show_staged(),
                filters: if d.get_whole_project() {
                    vec![]
                } else {
                    filters.clone()
                },
                time_size: list_menu.wants_time_size(),
                lfs: list_menu.wants_lfs(),
            });
        })
    };
    refresh();
    {
        let f = refresh.clone();
        dlg.on_refresh(move || f());
    }
    {
        let items = items.clone();
        let workdir = workdir.clone();
        dlg.on_row_activated(move |i| {
            if let Some(it) = items.borrow().get(i as usize) {
                spawn_launcher(&Invocation::new("diff").with_paths([workdir.join(&it.entry.path)]));
            }
        });
    }
    let target: Vec<std::path::PathBuf> = if ctx.paths.is_empty() {
        vec![workdir.clone()]
    } else {
        ctx.paths.clone()
    };
    {
        let workdir = workdir.clone();
        dlg.on_branch_clicked(move || {
            spawn_launcher(&Invocation::new("log").with_paths([workdir.clone()]));
        });
    }
    {
        let target = target.clone();
        let refresh = refresh.clone();
        dlg.on_commit(move || {
            spawn_launcher(&Invocation::new("commit").with_paths(target.clone()));
            refresh();
        });
    }
    {
        let workdir = workdir.clone();
        dlg.on_stash(move |i| {
            let inv = match i {
                0 => Invocation::new("stashsave"),
                1 => Invocation::new("stashpop"),
                2 => Invocation::new("stashapply"),
                _ => Invocation::new("reflog").with("ref", "refs/stash"),
            };
            spawn_launcher(&inv.with_paths([workdir.clone()]));
        });
    }
    {
        let target = target.clone();
        dlg.on_save_diff(move || {
            spawn_launcher(
                &Invocation::new("showcompare")
                    .with_switch("unified")
                    .with_paths(target.clone())
                    .with("revision1", "HEAD")
                    .with("revision2", "0000000000000000000000000000000000000000"),
            );
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_close_dialog(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    crate::window::run(&dlg, crate::window::names::WORKING_TREE)?;
    ctx.settings
        .set_bool("AddBeforeCommit", dlg.get_show_unversioned());
    ctx.settings.set_bool(
        r"TortoiseProc\ChangedFilesIncludeStaged",
        dlg.get_show_staged(),
    );
    ctx.settings.set_bool(&whole_key, dlg.get_whole_project());
    let _ = ctx.settings.save();
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_filters_and_keeps_staged() {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/in.txt"), "x").unwrap();
        std::fs::write(dir.path().join("staged.txt"), "x").unwrap();
        std::fs::write(dir.path().join("loose.txt"), "x").unwrap();
        git.run(["add", "--", "staged.txt"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let req = WorkingTreeRequest {
            show_unversioned: true,
            show_ignored: false,
            show_staged: true,
            filters: vec!["sub".into()],
            time_size: false,
            lfs: false,
        };
        let paths = |items: &[Item]| {
            items
                .iter()
                .map(|i| i.entry.path.clone())
                .collect::<Vec<_>>()
        };
        let (items, _) = load(&repo, &req);
        assert_eq!(paths(&items), ["staged.txt", "sub/in.txt"]);
        let (items, _) = load(
            &repo,
            &WorkingTreeRequest {
                show_staged: false,
                ..req.clone()
            },
        );
        assert_eq!(paths(&items), ["sub/in.txt"]);
    }
}
