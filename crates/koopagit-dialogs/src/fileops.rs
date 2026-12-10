//! File operations: Add, Revert, Resolve, Remove, Rename, Ignore, Clean up,
//! Create repository and Inaccessible (spec-dialogs §2.4–2.9, §2.11).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::fileops::{self, CleanOptions, CleanType, IgnoreFile, IgnoreType};
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::workdir_key;
use koopagit_core::status::{Action, StatusEntry, StatusOptions};
use koopagit_core::{Repo, git_cli::Git};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::commit::set_checked;
use crate::filelist::{self, Item};
use crate::filelist_actions::{FileListEnv, FileListHost, FileListMenu, LateRefresh};
use crate::filelist_columns::ColumnConfig;
use crate::filelist_menu::PopMask;
use crate::listprogress::{self, ListJob, RowAction};
use crate::progress::{PostAction, Prepare, When, default_close_on_end};
use crate::refs::run_job;
use crate::{
    CleanDialog, Context, CreateRepoDialog, DialogResult, FileListBridge, FileListDialog,
    IgnoreDialog, InputDialog, msgbox, spawn_launcher,
};

/// Whether `entry` lies under one of the repository-relative `filters`.
fn under(path: &str, filters: &[String]) -> bool {
    filters.is_empty()
        || filters
            .iter()
            .any(|f| path == f || path.starts_with(&format!("{f}/")))
}

/// Which rows a file-list dialog shows and pre-checks.
struct ListSpec {
    title: &'static str,
    empty: &'static str,
    /// The container, default and allowed columns (`Init`).
    columns: ColumnConfig,
    extra_check: &'static str,
    /// Context-menu entries this dialog allows (spec-menus §1.2).
    menu: PopMask,
    /// Upstream help topic for F1 and the Help button (`crate::help`).
    help_topic: &'static str,
}

/// The note under a file-list dialog's list, read on each load (Revert's
/// unversioned note).
type ListNote = Option<Rc<dyn Fn() -> String>>;

/// `RevertDlg`'s note: with `UnversionedAsModified` on, an unversioned file
/// under the selected `filters` (none: the whole tree) is pointed out.
fn unversioned_note(
    as_modified: bool,
    entries: &[StatusEntry],
    filters: &[String],
) -> &'static str {
    let found = as_modified
        && entries
            .iter()
            .any(|e| e.action() == Action::Unversioned && under(&e.path, filters));
    if found {
        "Note: the folder contains unversioned items"
    } else {
        ""
    }
}

/// Add (`IDD_ADD`).
const ADD_LIST: ListSpec = ListSpec {
    title: "Add",
    empty: "There is nothing to add.\nAll the files and folders are either under version control,\nhave been ignored or the global ignore configuration setting.",
    columns: ColumnConfig::ADD,
    extra_check: "Include ignored files",
    menu: PopMask::ADD_DLG,
    help_topic: "HIDD_ADD",
};

/// Revert (`IDD_REVERT`).
const REVERT_LIST: ListSpec = ListSpec {
    title: "Revert",
    empty: "No files or folders were modified. There is nothing for KoopaGit to revert!",
    columns: ColumnConfig::REVERT,
    extra_check: "",
    menu: PopMask::REVERT_DLG,
    help_topic: "HIDD_REVERT",
};

/// Resolve (`IDD_RESOLVE`).
const RESOLVE_LIST: ListSpec = ListSpec {
    title: "Resolve",
    empty: "No conflicted files.",
    columns: ColumnConfig::RESOLVE,
    extra_check: "",
    menu: PopMask::RESOLVE_DLG,
    help_topic: "HIDD_RESOLVE",
};

/// Shows a FileListDialog; returns the checked entries, or `None` on cancel.
fn pick_files(
    ctx: &Context,
    spec: &ListSpec,
    load: Rc<dyn Fn(bool) -> Vec<Item>>,
    note: ListNote,
) -> DialogResult<Option<Vec<StatusEntry>>> {
    let dlg = FileListDialog::new()?;
    dlg.set_dialog_title(ctx.window_title(spec.title).into());
    dlg.set_help_topic(spec.help_topic.into());
    dlg.set_empty_text(spec.empty.into());
    dlg.set_extra_check_text(spec.extra_check.into());
    if let Some(note) = &note {
        dlg.set_note_text(note().into());
    }
    let items: Rc<RefCell<Vec<Item>>> = Rc::default();
    let numstat: Rc<RefCell<HashMap<String, (u32, u32)>>> = Rc::default();
    let model = Rc::new(VecModel::<crate::FileRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));
    let columns = Rc::new(VecModel::<crate::FileColumn>::default());
    dlg.set_columns(ModelRc::from(columns.clone()));
    let resort: LateRefresh = Rc::default();
    let list_menu = {
        let items = items.clone();
        let weak = dlg.as_weak();
        FileListMenu::new(
            FileListEnv::working_tree(
                0,
                ctx.repo.workdir(),
                spec.menu,
                &ctx.window_title(spec.title),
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
    list_menu.set_columns(spec.columns, ctx.repo.state().uses_lfs);
    dlg.set_chooser(list_menu.chooser_model());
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
    // A load: the rows, the data of the shown columns, the current sort.
    let load = {
        let numstat = numstat.clone();
        let menu = Rc::downgrade(&list_menu);
        let workdir = ctx.repo.workdir().to_owned();
        Rc::new(move |extra: bool| -> Vec<Item> {
            let mut items = load(extra);
            let Some(menu) = menu.upgrade() else {
                return items;
            };
            let repo = Repo::discover(&workdir).ok();
            let mut ns = numstat.borrow_mut();
            // No HEAD yet (or any git failure) leaves the line-count columns empty.
            *ns = match &repo {
                Some(r) if menu.wants_numstat() => r.numstat("HEAD").unwrap_or_default(),
                _ => HashMap::new(),
            };
            if let Some(r) = &repo {
                filelist::show_lfs_error(filelist::read_meta(
                    r,
                    &mut items,
                    menu.wants_time_size(),
                    menu.wants_lfs(),
                ));
            }
            menu.sort(&mut items, &ns);
            items
        })
    };
    *items.borrow_mut() = load(false);
    let sync = {
        let items = items.clone();
        let model = model.clone();
        let weak = dlg.as_weak();
        let list_menu = list_menu.clone();
        let numstat = numstat.clone();
        Rc::new(move || {
            let it = items.borrow();
            let numstat = numstat.borrow();
            model.set_vec(
                it.iter()
                    .map(|i| list_menu.row(i, &numstat))
                    .collect::<Vec<_>>(),
            );
            list_menu.after_rebuild();
            if let Some(d) = weak.upgrade() {
                d.set_stats_text(filelist::stats_text(&it).into());
            }
        })
    };
    sync();
    {
        let items = items.clone();
        let numstat = numstat.clone();
        let sync = sync.clone();
        let menu = Rc::downgrade(&list_menu);
        *resort.borrow_mut() = Some(Rc::new(move || {
            if let Some(menu) = menu.upgrade() {
                menu.sort(&mut items.borrow_mut(), &numstat.borrow());
            }
            sync();
        }));
    }
    // A checkbox click and Space (all selected rows at once) both end here;
    // the stats text is updated once per batch.
    let toggle_rows = {
        let items = items.clone();
        let weak = dlg.as_weak();
        Rc::new(move |rows: &[usize], c: bool| {
            set_checked(&mut items.borrow_mut(), rows, c);
            if let Some(d) = weak.upgrade() {
                d.set_stats_text(filelist::stats_text(&items.borrow()).into());
            }
        })
    };
    {
        let toggle_rows = toggle_rows.clone();
        dlg.on_row_toggled(move |i, c| {
            if let Ok(i) = usize::try_from(i) {
                toggle_rows(&[i], c);
            }
        });
    }
    list_menu.set_on_toggle(move |rows, c| toggle_rows(rows, c));
    {
        let items = items.clone();
        let sync = sync.clone();
        dlg.on_select_all(move |c| {
            for it in items.borrow_mut().iter_mut() {
                it.checked = c;
            }
            sync();
        });
    }
    {
        let items = items.clone();
        let sync = sync.clone();
        let weak = dlg.as_weak();
        let load = load.clone();
        dlg.on_extra_toggled(move || {
            if let Some(d) = weak.upgrade() {
                *items.borrow_mut() = load(d.get_extra_checked());
                sync();
            }
        });
    }
    {
        // F5 and file-list menu actions: reload, keeping the check marks.
        let items = items.clone();
        let sync = sync.clone();
        let weak = dlg.as_weak();
        let note = note.clone();
        dlg.on_refresh(move || {
            let Some(d) = weak.upgrade() else { return };
            if let Some(note) = &note {
                d.set_note_text(note().into());
            }
            let old: HashMap<String, bool> = items
                .borrow()
                .iter()
                .map(|i| (i.entry.path.clone(), i.checked))
                .collect();
            let mut fresh = load(d.get_extra_checked());
            for it in &mut fresh {
                if let Some(c) = old.get(&it.entry.path) {
                    it.checked = *c;
                }
            }
            *items.borrow_mut() = fresh;
            sync();
        });
    }
    {
        let items = items.clone();
        let workdir = ctx.repo.workdir().to_owned();
        dlg.on_row_activated(move |i| {
            if let Some(it) = items.borrow().get(i as usize) {
                spawn_launcher(&Invocation::new("diff").with_paths([workdir.join(&it.entry.path)]));
            }
        });
    }
    let accepted = Rc::new(RefCell::new(false));
    {
        let accepted = accepted.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            *accepted.borrow_mut() = true;
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    if !*accepted.borrow() {
        return Ok(None);
    }
    Ok(Some(
        items
            .borrow()
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.entry.clone())
            .collect(),
    ))
}

fn to_items(
    ctx: &Context,
    entries: Vec<StatusEntry>,
    check: impl Fn(&StatusEntry) -> bool,
) -> Vec<Item> {
    entries
        .into_iter()
        .map(|entry| Item {
            meta: Default::default(),
            checked: check(&entry),
            is_dir: ctx.repo.workdir().join(&entry.path).is_dir(),
            parent_no: 0,
            staging: None,
            entry,
        })
        .collect()
}

// ---------------------------------------------------------------- Add

/// `/command:add`: files are added directly; folders open the Add dialog.
pub fn add(ctx: &mut Context) -> DialogResult<i32> {
    let rel = ctx.rel_paths()?;
    let all_files = !ctx.paths.is_empty() && ctx.paths.iter().all(|p| p.is_file());
    let paths: Vec<String> = if all_files {
        rel
    } else {
        let repo_dir = ctx.repo.workdir().to_owned();
        let filters = rel.clone();
        let workdir = repo_dir.clone();
        let load: Rc<dyn Fn(bool) -> Vec<Item>> = Rc::new(move |ignored| {
            let Ok(repo) = Repo::discover(&workdir) else {
                return vec![];
            };
            let entries = repo
                .status(
                    StatusOptions {
                        unversioned: true,
                        ignored,
                    },
                    &filters,
                )
                .unwrap_or_default()
                .into_iter()
                .filter(|e| {
                    matches!(
                        e.action(),
                        Action::Unversioned | Action::Ignored | Action::Missing
                    ) && under(&e.path, &filters)
                })
                .collect::<Vec<_>>();
            entries
                .into_iter()
                .map(|entry| Item {
                    meta: Default::default(),
                    checked: entry.action() == Action::Unversioned,
                    is_dir: repo.workdir().join(&entry.path).is_dir(),
                    parent_no: 0,
                    staging: None,
                    entry,
                })
                .collect()
        });
        let spec = ADD_LIST;
        let Some(entries) = pick_files(ctx, &spec, load, None)? else {
            return Ok(1);
        };
        entries.into_iter().map(|e| e.path).collect()
    };
    if paths.is_empty() {
        return Ok(1);
    }
    let mut post = vec![PostAction::on_success("Commit...", ctx.launch("commit"))];
    // "Add as Executable (+x)" / "Add as Symlink" (RC:3984, 3989).
    let files: Vec<String> = paths
        .iter()
        .filter(|p| ctx.repo.workdir().join(p).is_file())
        .cloned()
        .collect();
    if !files.is_empty() {
        post.push(PostAction::git(
            "Add as Executable (+x)",
            When::Success,
            koopagit_core::misccmds::add_executable_args(&files),
        ));
        // The files are hashed when the button is clicked, on the follow-up
        // window's thread (TortoiseGit's button handler does the work).
        if files.len() <= 50 {
            post.push(PostAction::prepared(
                "Add as Symlink",
                When::Success,
                Prepare {
                    build: symlink_commands,
                    files,
                },
            ));
        }
    }
    let ok = listprogress::run(ListJob {
        name: "Add",
        title_path: ctx.title_path(),
        git: ctx.repo.git(),
        command_row: true,
        action: RowAction::Added,
        skipped: Vec::new(),
        steps: fileops::add_steps(&paths),
        info_on_success: "",
        post_actions: post,
        close_on_end: default_close_on_end(),
    })?;
    Ok(if ok { 0 } else { 1 })
}

/// "Add as Symlink": `git hash-object -w` per file, then one
/// `update-index --add --cacheinfo 120000,<blob>,<file>` per file. The first
/// failing `hash-object` stops it, so no `update-index` runs.
fn symlink_commands(git: &Git, files: &[String]) -> Result<Vec<Vec<String>>, String> {
    files
        .iter()
        .map(|f| {
            let blob = git
                .run(["hash-object", "-w", "--", f])
                .map_err(|e| e.to_string())?;
            Ok(koopagit_core::misccmds::add_symlink_args(blob.trim(), f))
        })
        .collect()
}

// ---------------------------------------------------------------- Revert

/// `/command:revert`.
pub fn revert(ctx: &mut Context) -> DialogResult<i32> {
    let filters = ctx.rel_paths()?;
    let direct: Vec<String> = ctx
        .paths
        .iter()
        .filter(|p| p.is_file() || !p.exists())
        .map(|p| ctx.repo.relative_path(p))
        .collect::<Result<_, _>>()?;
    let entries: Vec<StatusEntry> = ctx
        .repo
        .status(StatusOptions::default(), &[])?
        .into_iter()
        .filter(|e| under(&e.path, &filters))
        .collect();
    let initial = to_items(ctx, entries, |e| {
        direct.contains(&e.path)
            || e.action() == Action::Added
            || direct.is_empty() && filters.is_empty()
    });
    let first_load = Rc::new(RefCell::new(Some(initial)));
    let load: Rc<dyn Fn(bool) -> Vec<Item>> = {
        let workdir = ctx.repo.workdir().to_owned();
        let filters = filters.clone();
        Rc::new(move |_| {
            if let Some(items) = first_load.borrow_mut().take() {
                return items;
            }
            // Refresh: re-read the status; new rows start unchecked.
            let Ok(repo) = Repo::discover(&workdir) else {
                return vec![];
            };
            repo.status(StatusOptions::default(), &[])
                .unwrap_or_default()
                .into_iter()
                .filter(|e| under(&e.path, &filters))
                .map(|entry| Item {
                    meta: Default::default(),
                    checked: false,
                    is_dir: repo.workdir().join(&entry.path).is_dir(),
                    parent_no: 0,
                    staging: None,
                    entry,
                })
                .collect()
        })
    };
    let spec = REVERT_LIST;
    let note: ListNote = Some(Rc::new({
        let workdir = ctx.repo.workdir().to_owned();
        let filters = filters.clone();
        let as_modified = ctx.settings.bool(
            koopagit_core::settings::keys::UNVERSIONED_AS_MODIFIED,
            false,
        );
        move || {
            if !as_modified {
                return String::new();
            }
            let entries = Repo::discover(&workdir)
                .and_then(|r| r.status(StatusOptions::with_unversioned(), &[]))
                .unwrap_or_default();
            unversioned_note(as_modified, &entries, &filters).to_owned()
        }
    }));
    let Some(entries) = pick_files(ctx, &spec, load, note)? else {
        return Ok(1);
    };
    if entries.is_empty() {
        return Ok(1);
    }
    // The plan comes first: when it fails, nothing is trashed or run.
    let plan = match fileops::revert("HEAD", &revert_targets(ctx.repo.workdir(), entries.clone())) {
        Ok(plan) => plan,
        Err(e) => {
            msgbox::error("KoopaGit", &e);
            return Ok(1);
        }
    };
    // `RevertWithRecycleBin`: move the files to the trash before git restores
    // them, except added files (and renamed ones unless
    // `RevertRenamedFilesWithRecycleBin`).
    if ctx.settings.bool("RevertWithRecycleBin", true) {
        let renamed_too = ctx.settings.bool("RevertRenamedFilesWithRecycleBin", true);
        let to_trash: Vec<PathBuf> = entries
            .iter()
            .filter(|e| match e.action() {
                Action::Added | Action::Copied => false,
                Action::Renamed => renamed_too,
                _ => true,
            })
            .map(|e| ctx.repo.workdir().join(&e.path))
            .filter(|p| p.is_file())
            .collect();
        let failed = crate::trashcan::move_to_trash(&to_trash);
        if !failed.is_empty() {
            let list: Vec<String> = failed.iter().map(|p| p.display().to_string()).collect();
            msgbox::error(
                "KoopaGit",
                &format!(
                    "Could not move these files to the trash; they will be reverted anyway:\n{}",
                    list.join("\n")
                ),
            );
        }
    }
    let post: Vec<PostAction> = handle_submodules(ctx.repo.workdir(), "HEAD", &plan.submodules)
        .into_iter()
        .collect();
    let ok = listprogress::run(ListJob {
        name: "Revert",
        title_path: ctx.title_path(),
        git: ctx.repo.git(),
        command_row: true,
        action: RowAction::Reverted,
        skipped: Vec::new(),
        steps: plan.steps,
        info_on_success: "",
        post_actions: post,
        close_on_end: default_close_on_end(),
    })?;
    Ok(if ok { 0 } else { 1 })
}

/// The rows to revert with what the working tree holds now: whether the
/// path, and the old path of a rename, is a folder.
pub(crate) fn revert_targets(
    workdir: &Path,
    entries: Vec<StatusEntry>,
) -> Vec<fileops::RevertTarget> {
    entries
        .into_iter()
        .map(|entry| fileops::RevertTarget {
            is_dir: workdir.join(&entry.path).is_dir(),
            old_is_dir: entry
                .old_path
                .as_ref()
                .is_some_and(|o| workdir.join(o).is_dir()),
            entry,
        })
        .collect()
}

/// `RevertProgressCommand`'s "Handle submodules" button: one Submodule Diff
/// from `rev` to the working tree per reverted submodule. `None` when the
/// revert touched none.
pub(crate) fn handle_submodules(
    workdir: &Path,
    rev: &str,
    submodules: &[String],
) -> Option<PostAction> {
    let mut invocations = submodules.iter().map(|rel| {
        Invocation::new("diff")
            .with_switch("submodule")
            .with("startrev", rev)
            .with("endrev", crate::subdiff::ZERO_REV)
            .with_paths([workdir.join(rel)])
    });
    let first = invocations.next()?;
    let mut action = PostAction::on_success("Handle submodules", first);
    action.more = invocations.collect();
    Some(action)
}

// ---------------------------------------------------------------- Resolve

/// `/command:resolve [/noquestion] [/silent]`.
pub fn resolve(ctx: &mut Context) -> DialogResult<i32> {
    let filters = ctx.rel_paths()?;
    let conflicted: Vec<StatusEntry> = ctx
        .repo
        .status(StatusOptions::default(), &[])?
        .into_iter()
        .filter(|e| e.action() == Action::Unmerged && under(&e.path, &filters))
        .collect();
    let requested: Vec<String> = if ctx.invocation.has("noquestion") {
        if filters.is_empty() {
            conflicted.into_iter().map(|e| e.path).collect()
        } else {
            filters
        }
    } else {
        let first_load = Rc::new(RefCell::new(Some(to_items(ctx, conflicted, |_| true))));
        let load: Rc<dyn Fn(bool) -> Vec<Item>> = {
            let workdir = ctx.repo.workdir().to_owned();
            let filters = filters.clone();
            Rc::new(move |_| {
                if let Some(items) = first_load.borrow_mut().take() {
                    return items;
                }
                let Ok(repo) = Repo::discover(&workdir) else {
                    return vec![];
                };
                repo.status(StatusOptions::default(), &[])
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|e| e.action() == Action::Unmerged && under(&e.path, &filters))
                    .map(|entry| Item {
                        meta: Default::default(),
                        checked: true,
                        is_dir: repo.workdir().join(&entry.path).is_dir(),
                        parent_no: 0,
                        staging: None,
                        entry,
                    })
                    .collect()
            })
        };
        let spec = RESOLVE_LIST;
        let note: ListNote = Some(Rc::new(|| {
            "Reminder: Commit your change after resolve".to_owned()
        }));
        let Some(entries) = pick_files(ctx, &spec, load, note)? else {
            return Ok(1);
        };
        entries.into_iter().map(|e| e.path).collect()
    };
    // Only paths git still has as unmerged are resolved; the rest are
    // reported as skipped (`ResolveProgressCommand`).
    let unmerged: Vec<String> = ctx
        .repo
        .status(StatusOptions::default(), &[])?
        .into_iter()
        .filter(|e| e.action() == Action::Unmerged)
        .map(|e| e.path)
        .collect();
    let (paths, skipped) = split_resolve(&requested, &unmerged);
    if paths.is_empty() && skipped.is_empty() {
        return Ok(1);
    }
    if ctx.invocation.has("silent") {
        let git = ctx.repo.git();
        let mut success = true;
        for cmd in fileops::resolve(&paths) {
            if !git.output(cmd)?.success() {
                success = false;
                break;
            }
        }
        remove_merge_temp_files(ctx.repo.workdir(), &paths);
        return Ok(if success { 0 } else { 1 });
    }
    let ok = listprogress::run(ListJob {
        name: "Resolve",
        title_path: ctx.title_path(),
        git: ctx.repo.git(),
        command_row: false,
        action: RowAction::Resolved,
        skipped,
        steps: fileops::resolve_steps(&paths),
        info_on_success: "You need commit your change after resolve conflict",
        post_actions: vec![PostAction::on_success("Commit...", ctx.launch("commit"))],
        close_on_end: default_close_on_end(),
    })?;
    if ok {
        remove_merge_temp_files(ctx.repo.workdir(), &paths);
    }
    Ok(if ok { 0 } else { 1 })
}

/// Splits the paths Resolve was asked for into `(to_resolve, skipped)`: an
/// unmerged path is resolved, a folder is replaced by the unmerged files
/// under it, and any other path is skipped. Duplicates are dropped and the
/// order of `requested` is kept.
pub fn split_resolve(requested: &[String], unmerged: &[String]) -> (Vec<String>, Vec<String>) {
    fn add(v: &mut Vec<String>, p: &str) {
        if !v.iter().any(|x| x == p) {
            v.push(p.to_owned());
        }
    }
    let (mut to_resolve, mut skipped) = (Vec::new(), Vec::new());
    for r in requested {
        if unmerged.contains(r) {
            add(&mut to_resolve, r);
            continue;
        }
        let inside: Vec<&String> = unmerged
            .iter()
            .filter(|u| under(u, std::slice::from_ref(r)))
            .collect();
        if inside.is_empty() {
            add(&mut skipped, r);
        }
        for u in inside {
            add(&mut to_resolve, u);
        }
    }
    (to_resolve, skipped)
}

/// Deletes merge-tool leftovers of each path: the conflict editor's
/// `<file>.BASE<ext>`, `.LOCAL<ext>` and `.REMOTE<ext>`
/// ([`koopagit_core::tools::merge_temp_path`]), and `<file>.BASE`, `.LOCAL`,
/// `.REMOTE`, `.BACKUP` and `.orig`.
pub(crate) fn remove_merge_temp_files(workdir: &Path, paths: &[String]) {
    for p in paths {
        koopagit_core::tools::remove_merge_temp_files(&workdir.join(p));
        for suffix in ["BASE", "LOCAL", "REMOTE", "BACKUP", "orig"] {
            let _ = std::fs::remove_file(workdir.join(format!("{p}.{suffix}")));
        }
    }
}

// ---------------------------------------------------------------- Remove

/// `/command:remove [/keep]`: confirmation, then one `git rm` per path.
pub fn remove(ctx: &mut Context) -> DialogResult<i32> {
    let keep = ctx.invocation.has("keep");
    let rel: Vec<String> = ctx
        .paths
        .iter()
        .map(|p| ctx.repo.relative_path(p))
        .collect::<Result<_, _>>()?;
    if rel.is_empty() {
        return Ok(1);
    }
    let suffix = if keep { " from the index" } else { "" };
    let question = if rel.len() == 1 {
        format!("Do you really want to remove \"{}\"{suffix}?", rel[0])
    } else {
        format!(
            "Do you really want to remove the {} selected files/directories{suffix}?",
            rel.len()
        )
    };
    // RemoveCommand.cpp:124 and :149 default to the second button.
    if msgbox::ask_default("KoopaGit", &question, &["Remove", "Abort"], 1) != Some(0) {
        return Ok(1);
    }
    let git = ctx.repo.git();
    let mut removed = 0;
    for p in &rel {
        let out = git.output(fileops::remove(p, keep))?;
        if out.success() {
            removed += 1;
        } else if msgbox::ask_default(
            "KoopaGit",
            &format!("{}{}", out.stdout, out.stderr),
            &["Ignore", "Abort"],
            1,
        ) != Some(0)
        {
            break;
        }
    }
    msgbox::info("KoopaGit", &format!("{removed} files removed."));
    Ok(0)
}

// ---------------------------------------------------------------- Rename

/// Help topic of the Rename prompts (`IDD_RENAME`).
pub const RENAME_HELP: &str = "HIDD_RENAME";

/// Shows an input box; returns the entered text or `None` on cancel.
/// `help_topic` is the upstream dialog's help topic for F1.
pub fn input(
    help_topic: &str,
    title: &str,
    label: &str,
    value: &str,
    validate: impl Fn(&str) -> Option<String> + 'static,
) -> DialogResult<Option<String>> {
    let dlg = InputDialog::new()?;
    dlg.set_help_topic(help_topic.into());
    dlg.set_dialog_title(title.into());
    dlg.set_label(label.into());
    dlg.set_value(value.into());
    let result: Rc<RefCell<Option<String>>> = Rc::default();
    {
        let weak = dlg.as_weak();
        let result = result.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let v = d.get_value().to_string();
            if let Some(err) = validate(&v) {
                d.set_notice_text(err.into());
                return;
            }
            *result.borrow_mut() = Some(v);
            let _ = d.hide();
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    Ok(result.take())
}

/// `/command:rename`: `git mv` within the same directory.
pub fn rename(ctx: &mut Context) -> DialogResult<i32> {
    let Some(path) = ctx.paths.first().cloned() else {
        return Ok(1);
    };
    let old_rel = ctx.repo.relative_path(&path)?;
    let old_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().map(Path::to_owned).unwrap_or_default();
    let check_dir = dir.clone();
    let original = old_name.clone();
    let Some(new_name) = input(
        RENAME_HELP,
        &ctx.window_title("Rename"),
        &format!("Enter the new name for \"{old_name}\":"),
        &old_name,
        move |v| {
            let v = v.trim();
            if v.is_empty() || v.contains('/') || v.contains('\\') {
                Some("Invalid name.".to_owned())
            } else if v != original && check_dir.join(v).exists() {
                Some("A file or folder with that name already exists.".to_owned())
            } else {
                None
            }
        },
    )?
    else {
        return Ok(1);
    };
    let new_name = new_name.trim();
    if new_name == old_name {
        return Ok(0);
    }
    let new_rel = match old_rel.rsplit_once('/') {
        Some((d, _)) => format!("{d}/{new_name}"),
        None => new_name.to_owned(),
    };
    let out = ctx.repo.git().output(fileops::rename(&old_rel, &new_rel))?;
    if !out.success() {
        msgbox::error("KoopaGit", &format!("{}{}", out.stdout, out.stderr));
        return Ok(1);
    }
    Ok(0)
}

// ---------------------------------------------------------------- Ignore

/// `/command:ignore [/onlymask] [/delete]`.
pub fn ignore(ctx: &mut Context) -> DialogResult<i32> {
    let dlg = IgnoreDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Ignore").into());
    // Upstream quirk: the file radio is initialised from the type (0), so the
    // root .gitignore is the effective default.
    dlg.set_ignore_type(0);
    dlg.set_ignore_file(0);
    let accepted = Rc::new(RefCell::new(false));
    {
        let accepted = accepted.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            *accepted.borrow_mut() = true;
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    if !*accepted.borrow() {
        return Ok(1);
    }
    let kind = if dlg.get_ignore_type() == 1 {
        IgnoreType::Recursive
    } else {
        IgnoreType::InFolder
    };
    let file = match dlg.get_ignore_file() {
        1 => IgnoreFile::Containing,
        2 => IgnoreFile::InfoExclude,
        _ => IgnoreFile::Root,
    };
    let only_mask = ctx.invocation.has("onlymask");
    let mut targets = Vec::new();
    for p in &ctx.paths {
        let rel = ctx.repo.relative_path(p)?;
        if let Some(entry) = fileops::ignore_entry(&rel, p.is_dir(), kind, file, only_mask)
            && let Err(e) = ctx.repo.apply_ignore(&entry)
        {
            msgbox::error("KoopaGit", &format!("{} Open Failure\n{e}", entry.file));
            return Ok(1);
        }
        targets.push(rel);
    }
    if ctx.invocation.has("delete") && !targets.is_empty() {
        let keep = msgbox::ask("KoopaGit", "Keep file locally?", &["Yes", "No"]) == Some(0);
        let git = ctx.repo.git();
        let mut removed = 0;
        for t in &targets {
            let out = if keep {
                git.output(["rm", "--cache", "-r", "-f", "--", t])?
            } else {
                git.output(fileops::remove(t, false))?
            };
            if out.success() {
                removed += 1;
            } else if msgbox::ask(
                "KoopaGit",
                &format!("{}{}", out.stdout, out.stderr),
                &["OK", "Cancel"],
            ) != Some(0)
            {
                break;
            }
        }
        msgbox::info("KoopaGit", &format!("{removed} files removed."));
    }
    Ok(0)
}

// ---------------------------------------------------------------- Cleanup

/// `/command:cleanup` — the Clean dialog, then `git clean`.
pub fn cleanup(ctx: &mut Context) -> DialogResult<i32> {
    let key = workdir_key(ctx.repo.workdir());
    let type_key = format!(r"History\CleanType\{key}");
    let dir_key = format!(r"History\CleanDir\{key}");
    let dlg = CleanDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Clean").into());
    dlg.set_clean_type(ctx.settings.dword(&type_key, 0).min(2) as i32);
    dlg.set_directories(ctx.settings.bool(&dir_key, true));
    dlg.set_no_recycle(!ctx.settings.bool("RevertWithRecycleBin", true));
    // Post buttons after a dry run re-launch the clean without the dialog
    // (`/noui /cleantype:N /dirs:0|1 /nestedrepos:0|1 /submodules:0|1 /recycle:0|1`).
    let noui = ctx.invocation.has("noui");
    if noui {
        let inv = &ctx.invocation;
        dlg.set_clean_type(inv.get_long("cleantype").unwrap_or(0).clamp(0, 2) as i32);
        dlg.set_directories(inv.get_long("dirs") == Some(1));
        dlg.set_nested_repos(inv.get_long("nestedrepos") == Some(1));
        dlg.set_submodules(inv.get_long("submodules") == Some(1));
        dlg.set_no_recycle(inv.get_long("recycle") != Some(1));
        dlg.set_dry_run(false);
    }
    let accepted = Rc::new(RefCell::new(noui));
    {
        let accepted = accepted.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            *accepted.borrow_mut() = true;
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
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
    if !noui {
        crate::window::prepare(&dlg);
        dlg.run()?;
    }
    if !*accepted.borrow() {
        return Ok(1);
    }
    let kind = CleanType::from_index(dlg.get_clean_type() as u32);
    if !noui {
        ctx.settings.set(&type_key, kind.index());
        ctx.settings.set_bool(&dir_key, dlg.get_directories());
        let _ = ctx.settings.save();
    }

    // Each selected path runs its own `git clean` (`CleanupCommand.cpp`): the
    // pathspec is the selected directory, or a selected file's directory.
    let mut dirs = fileops::clean_dirs(&ctx.paths, Path::is_dir);
    if dirs.is_empty() {
        dirs.push(ctx.repo.workdir().to_owned());
    }
    let base = CleanOptions {
        kind,
        directories: dlg.get_directories(),
        nested_repos: dlg.get_nested_repos(),
        dry_run: dlg.get_dry_run(),
        path: None,
    };
    let mut all = Vec::new();
    for dir in dirs {
        let rel = ctx.repo.relative_path(dir)?;
        all.push(CleanOptions {
            path: Some(rel).filter(|r| !r.is_empty()),
            ..base.clone()
        });
    }
    let opts = base;
    let mut cmds: Vec<Vec<String>> = all.iter().map(fileops::clean).collect();
    if dlg.get_submodules() {
        // Same clean in every initialised submodule (recursively).
        let mut sub = vec![
            "submodule".to_owned(),
            "foreach".to_owned(),
            "--recursive".to_owned(),
        ];
        sub.push(format!("git {}", fileops::clean(&opts).join(" ")));
        cmds.push(sub);
    }
    let use_recycle = !dlg.get_no_recycle();
    if use_recycle && !opts.dry_run {
        return clean_to_trash(ctx, &all, dlg.get_submodules());
    }
    let mut post = vec![PostAction::on_failure("Retry", ctx.launch("cleanup"))];
    if opts.dry_run {
        // "Clean to recycle bin" / "Clean permanently" (RC:5074-5075); the
        // preferred one first, depending on "Do not use recycle bin".
        let relaunch = |recycle: bool| {
            let inv = ctx
                .launch("cleanup")
                .with_switch("noui")
                .with("cleantype", kind.index().to_string())
                .with("dirs", u8::from(opts.directories).to_string())
                .with("nestedrepos", u8::from(opts.nested_repos).to_string())
                .with("submodules", u8::from(dlg.get_submodules()).to_string())
                .with("recycle", u8::from(recycle).to_string());
            inv.with_paths(ctx.paths.clone())
        };
        let to_trash = PostAction::on_success("Clean to recycle bin", relaunch(true));
        let permanent = PostAction::on_success("Clean permanently", relaunch(false));
        if use_recycle {
            post.extend([to_trash, permanent]);
        } else {
            post.extend([permanent, to_trash]);
        }
    }
    let ok = run_job(ctx, "Clean", cmds, post)?;
    Ok(if ok { 0 } else { 1 })
}

/// Recycle-bin clean (`CleanupCommand.cpp:68-100, 229-275`): ask git what it
/// would remove, then move those paths to the trash.
fn clean_to_trash(
    ctx: &Context,
    entries: &[CleanOptions],
    submodules: bool,
) -> DialogResult<i32> {
    let git = ctx.repo.git();
    let mut out = String::new();
    for opts in entries {
        let dry = CleanOptions {
            dry_run: true,
            ..opts.clone()
        };
        let mut args = vec!["-c".to_owned(), "core.quotepath=false".to_owned()];
        args.extend(fileops::clean(&dry));
        out.push_str(&git.run(&args)?);
    }
    if submodules && let Some(first) = entries.first() {
        let inner = format!(
            "git -c core.quotepath=false {}",
            fileops::clean(&CleanOptions {
                path: None,
                dry_run: true,
                ..first.clone()
            })
            .join(" ")
        );
        out.push_str(&git.run(["submodule", "foreach", "--recursive", &inner])?);
    }
    // Nested pathspecs list the same item twice.
    let mut paths: Vec<PathBuf> = Vec::new();
    for p in koopagit_core::misccmds::parse_clean_dry_run(&out) {
        let full = ctx.repo.workdir().join(p);
        if !paths.contains(&full) {
            paths.push(full);
        }
    }
    if paths.is_empty() {
        msgbox::info("Clean", "Nothing to clean.");
        return Ok(0);
    }
    let failed = crate::trashcan::move_to_trash(&paths);
    if failed.is_empty() {
        msgbox::info(
            "Clean",
            &format!("{} item(s) moved to the recycle bin.", paths.len()),
        );
        Ok(0)
    } else {
        let list: Vec<String> = failed.iter().map(|p| p.display().to_string()).collect();
        msgbox::error(
            "Clean",
            &format!("Could not move to the recycle bin:\n{}", list.join("\n")),
        );
        Ok(1)
    }
}

// ---------------------------------------------------------------- Create repository

/// Folders that should not become repository roots (platform equivalents of
/// TortoiseGit's special-folder list).
fn is_special_folder(dir: &Path) -> bool {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    dir.parent().is_none()
        || home.as_deref() == Some(dir)
        || home
            .as_ref()
            .is_some_and(|h| ["Desktop", "Documents"].iter().any(|d| h.join(d) == dir))
}

/// `/command:repocreate` — the Git Init dialog.
pub fn repocreate(inv: &Invocation) -> DialogResult<i32> {
    let folder = inv
        .paths()?
        .into_iter()
        .next()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let folder = if folder.is_absolute() {
        folder
    } else {
        std::env::current_dir()?.join(folder)
    };
    let title = crate::window_title(&folder, "Git Init");
    if is_special_folder(&folder)
        && msgbox::ask(
            &title,
            &format!(
                "The target folder \n{}\nis a special folder and is not supposed to be a repository root!\nAre you sure you want to initialize a git repository inside that folder?",
                folder.display()
            ),
            &["Abort", "Proceed"],
        ) != Some(1)
    {
        return Ok(1);
    }
    let dlg = CreateRepoDialog::new()?;
    dlg.set_dialog_title(title.clone().into());
    dlg.set_bare(
        folder
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with(".git")),
    );
    let accepted = Rc::new(RefCell::new(false));
    let not_empty = folder
        .read_dir()
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    let display = folder.display().to_string();
    {
        let accepted = accepted.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            if d.get_bare() && not_empty {
                d.set_notice_text(
                    format!("The target folder \n{display}\nis not empty!\nAre you sure you want to initialize a bare repository there?").into(),
                );
                d.set_notice_buttons(crate::refs::string_model(&["Abort".into(), "Proceed".into()]));
                return;
            }
            *accepted.borrow_mut() = true;
            let _ = d.hide();
        });
    }
    {
        let accepted = accepted.clone();
        let weak = dlg.as_weak();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            d.set_notice_text("".into());
            if i == 1 {
                *accepted.borrow_mut() = true;
                let _ = d.hide();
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    if !*accepted.borrow() {
        return Ok(1);
    }
    let parent = folder
        .ancestors()
        .find(|a| a.is_dir())
        .map(Path::to_owned)
        .unwrap_or_else(std::env::temp_dir);
    let out = Git::new(parent).output(fileops::init(&folder.to_string_lossy(), dlg.get_bare()))?;
    if !out.success() {
        msgbox::error(
            &title,
            &format!("Could not initialize a new repository.\n\n{}", out.stderr),
        );
        return Ok(1);
    }
    msgbox::info(
        &title,
        &format!("Initialized empty Git repository in {}.", folder.display()),
    );
    Ok(0)
}

// ---------------------------------------------------------------- Inaccessible

/// `/command:inaccessible`: explains why a folder with `.git` cannot be opened.
pub fn inaccessible(inv: &Invocation) -> DialogResult<i32> {
    let folder = inv.paths()?.into_iter().next().unwrap_or_default();
    let detail = match Repo::discover(&folder) {
        Ok(_) => "The repository could be opened now.".to_owned(),
        Err(e) => e.to_string(),
    };
    let detail = if folder.as_os_str().is_empty() {
        detail
    } else {
        let probe = Git::new(&folder).output(["rev-parse", "--git-dir"]);
        match probe {
            Ok(o) if !o.success() => o.stderr,
            _ => detail,
        }
    };
    msgbox::info(
        &crate::window_title(&folder, "Inaccessible"),
        &format!(
            "The repository in\n{}\nis not accessible.\n\nThis usually means the .git folder is damaged, owned by another user (see git's safe.directory), or uses an unsupported format.\n\nDetails:\n{}",
            folder.display(),
            detail.trim()
        ),
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revert_notes_unversioned_items_under_the_selection() {
        let e = |p: &str, a: Option<Action>| StatusEntry {
            path: p.into(),
            old_path: None,
            staged: None,
            unstaged: a,
        };
        let entries = [
            e("src/a.rs", Some(Action::Modified)),
            e("src/new.rs", Some(Action::Unversioned)),
        ];
        let note = "Note: the folder contains unversioned items";
        assert_eq!(unversioned_note(true, &entries, &[]), note);
        assert_eq!(unversioned_note(true, &entries, &["src".into()]), note);
        assert_eq!(unversioned_note(true, &entries, &["docs".into()]), "");
        assert_eq!(unversioned_note(false, &entries, &[]), "");
        assert_eq!(unversioned_note(true, &entries[..1], &[]), "");
    }

    fn args(inv: &Invocation) -> Vec<String> {
        inv.to_args()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn handle_submodules_opens_one_submodule_diff_each() {
        assert!(handle_submodules(Path::new("/r"), "HEAD", &[]).is_none());
        let zero = "0".repeat(40);
        let a = handle_submodules(
            Path::new("/r"),
            "HEAD~1",
            &["lib/a".to_owned(), "b".to_owned()],
        )
        .unwrap();
        assert_eq!(a.label, "Handle submodules");
        assert!(matches!(a.when, When::Success));
        // Path::join uses the platform's separator ("\\" on Windows).
        let path = |rel: &str| format!("/path:{}", Path::new("/r").join(rel).display());
        assert_eq!(
            args(&a.invocation),
            [
                "/command:diff".to_owned(),
                format!("/endrev:{zero}"),
                path("lib/a"),
                "/startrev:HEAD~1".to_owned(),
                "/submodule".to_owned(),
            ]
        );
        assert_eq!(a.more.len(), 1);
        assert!(args(&a.more[0]).contains(&path("b")));
    }

    #[test]
    fn file_lists_send_their_help_topic() {
        assert_eq!(ADD_LIST.help_topic, "HIDD_ADD");
        assert_eq!(REVERT_LIST.help_topic, "HIDD_REVERT");
        assert_eq!(RESOLVE_LIST.help_topic, "HIDD_RESOLVE");
        for spec in [ADD_LIST, REVERT_LIST, RESOLVE_LIST] {
            assert_ne!(crate::help::page(spec.help_topic), "index.html");
        }
    }

    #[test]
    fn symlink_commands_hash_each_file_or_fail() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q"]).unwrap();
        std::fs::write(dir.path().join("l"), "target").unwrap();
        let cmds = symlink_commands(&git, &["l".to_owned()]).unwrap();
        assert_eq!(cmds.len(), 1);
        let blob = git.run(["hash-object", "--", "l"]).unwrap();
        assert_eq!(
            cmds[0],
            koopagit_core::misccmds::add_symlink_args(blob.trim(), "l")
        );
        assert!(symlink_commands(&git, &["l".to_owned(), "missing".to_owned()]).is_err());
    }

    #[test]
    fn path_filters_and_special_folders() {
        assert!(under("a/b.txt", &["a".into()]));
        assert!(!under("ab/c", &["a".into()]));
        assert!(under("x", &[]));
        assert!(is_special_folder(Path::new("/")));
    }

    #[test]
    fn resolve_splits_requested_paths_by_the_unmerged_list() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let unmerged = v(&["a.txt", "dir/x", "dir/y"]);
        let (to, skipped) = split_resolve(&v(&["a.txt", "dir", "c.txt", "a.txt"]), &unmerged);
        assert_eq!(to, v(&["a.txt", "dir/x", "dir/y"]));
        assert_eq!(skipped, v(&["c.txt"]));
        let (to, skipped) = split_resolve(&v(&["dir/x", "dir"]), &unmerged);
        assert_eq!(to, v(&["dir/x", "dir/y"]));
        assert!(skipped.is_empty());
    }

    #[test]
    fn resolve_cleanup_removes_the_conflict_editor_stage_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        let names = [
            "d/a.txt.BASE.txt",
            "d/a.txt.LOCAL.txt",
            "d/a.txt.REMOTE.txt",
            "d/a.txt.BASE",
            "d/a.txt.orig",
        ];
        for f in names.iter().chain(&["d/a.txt"]) {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        remove_merge_temp_files(dir.path(), &["d/a.txt".to_owned()]);
        for f in names {
            assert!(!dir.path().join(f).exists(), "{f}");
        }
        assert!(dir.path().join("d/a.txt").exists());
    }
}
