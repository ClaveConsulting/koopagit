//! `/command:subupdate` (`CSubmoduleUpdateDlg`, `SubmoduleUpdateCommand`) and
//! `/command:subsync` (`SubmoduleSyncCommand`). The rules live in
//! `koopagit_core::submodule`; this file wires them to the window.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::launcher::CloseOnEnd;
use koopagit_core::settings::{Settings, keys};
use koopagit_core::submodule::{self, UpdateOptions};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::progress::{EndRules, PostAction, ProgressJob};
use crate::{Context, DialogResult, RefCheckRow, SubmoduleUpdateDialog, msgbox};

/// The state of `Select/deselect all`: 0 no row checked, 1 every row, 2 some.
pub fn select_all_state(checked: &[bool]) -> i32 {
    if checked.iter().all(|c| !c) {
        0
    } else if checked.iter().all(|c| *c) {
        1
    } else {
        2
    }
}

/// What a click on `Select/deselect all` sets every row to: unchecked checks
/// every row, checked and mixed uncheck every row.
pub fn select_all_click(state: i32) -> bool {
    state == 0
}

/// OK needs at least one checked row.
pub fn ok_enabled(checked: &[bool]) -> bool {
    checked.iter().any(|c| *c)
}

/// The path shown in the window title: the root, or with `Whole Project` off and
/// a path filter the first filter path under it, plus `, ...` for more paths.
pub fn title_path(root: &Path, filter: &[String], whole_project: bool) -> PathBuf {
    match filter.first() {
        Some(first) if !whole_project => {
            let mut p = root.join(first).to_string_lossy().into_owned();
            if filter.len() > 1 {
                p.push_str(", ...");
            }
            PathBuf::from(p)
        }
        _ => root.to_owned(),
    }
}

/// Finds the superproject both commands act on, reopens the repository there
/// and returns its root. Shows the error and gives `None` when there is none.
fn superproject(ctx: &mut Context) -> Option<PathBuf> {
    let bk = ctx.invocation.get_path("bkpath");
    let start = submodule::start_folder(
        bk.as_deref(),
        ctx.paths.first().map(PathBuf::as_path),
        ctx.repo.workdir(),
    );
    let repo = submodule::superproject_root(&start).and_then(|r| Repo::discover(r).ok());
    let Some(repo) = repo else {
        msgbox::error("KoopaGit", "Could not find Super-project");
        return None;
    };
    let root = repo.workdir().to_owned();
    ctx.repo = repo;
    Some(root)
}

fn run_commands(
    ctx: &Context,
    title: &str,
    root: &Path,
    commands: Vec<Vec<String>>,
    post: Vec<PostAction>,
) -> DialogResult<i32> {
    let ok = crate::progress::run(ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: crate::window_title(root, title),
        git: ctx.repo.git(),
        commands,
        post_actions: post,
        close_on_end: ctx.invocation.close_on_end().unwrap_or_else(|| {
            CloseOnEnd::from_value(i64::from(
                ctx.settings.dword(keys::AUTO_CLOSE_GIT_PROGRESS, 0),
            ))
        }),
    })?;
    Ok(if ok { 0 } else { 1 })
}

/// What OK decided.
struct Decision {
    options: UpdateOptions,
    checked: Vec<String>,
    all_checked: bool,
}

fn model_checked(model: &VecModel<RefCheckRow>) -> Vec<bool> {
    model.iter().map(|r| r.checked).collect()
}

/// Shows the derived state: Select/deselect all and OK.
fn refresh(d: &SubmoduleUpdateDialog, model: &VecModel<RefCheckRow>) {
    let checked = model_checked(model);
    d.set_select_state(select_all_state(&checked));
    d.set_ok_enabled(ok_enabled(&checked));
}

/// `/command:subupdate`.
pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let Some(root) = superproject(ctx) else {
        return Ok(1);
    };
    let filter = submodule::path_filter(&root, &ctx.paths);
    let selected = ctx
        .invocation
        .get("selectedpath")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let settings: Rc<RefCell<Settings>> = Rc::new(RefCell::new(ctx.settings.clone()));
    let repo = Rc::new(Repo::discover(&root)?);
    let whole_key = submodule::whole_project_key(&root);
    let selection_key = submodule::selection_key(&root);

    let dlg = SubmoduleUpdateDialog::new()?;
    let options = UpdateOptions::load(&settings.borrow(), &root);
    dlg.set_do_init(options.init);
    dlg.set_recursive(options.recursive);
    dlg.set_force(options.force);
    dlg.set_no_fetch(options.no_fetch);
    dlg.set_merge(options.merge);
    dlg.set_rebase(options.rebase);
    dlg.set_remote(options.remote);
    dlg.set_whole_project_enabled(!filter.is_empty());
    dlg.set_whole_project(settings.borrow().bool(&whole_key, false));
    let model = Rc::new(VecModel::<RefCheckRow>::default());
    dlg.set_paths(ModelRc::from(model.clone()));

    // Fills the list (again on every Whole Project change): the rows start from
    // the wanted paths, so check marks changed by hand are lost, as upstream.
    let fill = {
        let weak = dlg.as_weak();
        let model = model.clone();
        let (root, filter) = (root.clone(), filter.clone());
        let settings = settings.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let whole = d.get_whole_project();
            d.set_dialog_title(
                crate::window_title(&title_path(&root, &filter, whole), "Submodule Update").into(),
            );
            let filter_now: &[String] = if whole { &[] } else { &filter };
            let paths = submodule::list(&repo, filter_now).unwrap_or_else(|e| {
                msgbox::error("KoopaGit", &format!("Could not get submodule list.\n{e}"));
                Vec::new()
            });
            let wanted = submodule::wanted_paths(
                selected.as_deref(),
                &settings.borrow().string(&selection_key, ""),
            );
            let checked = submodule::initially_checked(&paths, &wanted);
            model.set_vec(
                paths
                    .iter()
                    .zip(checked)
                    .map(|(p, checked)| RefCheckRow {
                        text: p.as_str().into(),
                        checked,
                    })
                    .collect::<Vec<_>>(),
            );
            refresh(&d, &model);
        })
    };
    fill();

    {
        let weak = dlg.as_weak();
        let model = model.clone();
        dlg.on_toggled(move |i, c| {
            if let Some(mut r) = model.row_data(i as usize) {
                r.checked = c;
                model.set_row_data(i as usize, r);
            }
            if let Some(d) = weak.upgrade() {
                refresh(&d, &model);
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let model = model.clone();
        dlg.on_select_all_clicked(move || {
            // The box has already cycled itself; the rule applies to the state
            // the rows were in before the click.
            let new = select_all_click(select_all_state(&model_checked(&model)));
            // Rebuilding the rows, not `set_row_data`: a row the user clicked no
            // longer follows its model value, but a new row does.
            let rows: Vec<RefCheckRow> = model
                .iter()
                .map(|r| RefCheckRow {
                    text: r.text,
                    checked: new,
                })
                .collect();
            model.set_vec(rows);
            if let Some(d) = weak.upgrade() {
                refresh(&d, &model);
            }
        });
    }
    {
        let settings = settings.clone();
        let fill = fill.clone();
        dlg.on_whole_project_toggled(move |on| {
            {
                let mut s = settings.borrow_mut();
                s.set_bool(&whole_key, on);
                let _ = s.save();
            }
            fill();
        });
    }
    let decided: Rc<RefCell<Option<Decision>>> = Rc::default();
    {
        let weak = dlg.as_weak();
        let model = model.clone();
        let decided = decided.clone();
        let settings = settings.clone();
        let root = root.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let marks = model_checked(&model);
            if !ok_enabled(&marks) {
                return;
            }
            let options = UpdateOptions {
                init: d.get_do_init(),
                recursive: d.get_recursive(),
                force: d.get_force(),
                no_fetch: d.get_no_fetch(),
                merge: d.get_merge(),
                rebase: d.get_rebase(),
                remote: d.get_remote(),
            };
            let checked: Vec<String> = model
                .iter()
                .filter(|r| r.checked)
                .map(|r| r.text.to_string())
                .collect();
            {
                let mut s = settings.borrow_mut();
                options.store(&mut s, &root);
                s.set(&submodule::selection_key(&root), checked.join("|"));
                let _ = s.save();
            }
            *decided.borrow_mut() = Some(Decision {
                options,
                checked,
                all_checked: select_all_state(&marks) == 1,
            });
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
    crate::window::run(&dlg, crate::window::names::SUBMODULE_UPDATE)?;

    let Some(decision) = decided.borrow_mut().take() else {
        return Ok(1);
    };
    // Whole Project and the options were saved as they changed; keep the
    // settings the progress run reads (AutoCloseGitProgress) current too.
    ctx.settings = settings.borrow().clone();
    let commands =
        submodule::update_commands(&decision.options, &decision.checked, decision.all_checked);
    let post = if submodule::bisect_in_progress(&ctx.repo) {
        // Only after a run that succeeded; the captions of the context menu entries.
        ["good", "bad", "skip", "reset"]
            .into_iter()
            .map(|verb| {
                PostAction::on_success(
                    &format!("Bisect {verb}"),
                    ctx.launch("bisect").with_switch(verb),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    run_commands(ctx, "Submodule Update", &root, commands, post)
}

/// `/command:subsync`: no dialog, one `git submodule sync` per selected folder.
pub fn sync(ctx: &mut Context) -> DialogResult<i32> {
    let Some(root) = superproject(ctx) else {
        return Ok(1);
    };
    let commands = submodule::sync_commands(&submodule::sync_targets(&root, &ctx.paths));
    run_commands(ctx, "Submodule Sync", &root, commands, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_all_follows_the_rows() {
        assert_eq!(select_all_state(&[]), 0);
        assert_eq!(select_all_state(&[false, false]), 0);
        assert_eq!(select_all_state(&[true, true]), 1);
        assert_eq!(select_all_state(&[true, false]), 2);
    }

    #[test]
    fn a_click_checks_from_unchecked_and_unchecks_from_checked_or_mixed() {
        assert!(select_all_click(0));
        assert!(!select_all_click(1));
        assert!(!select_all_click(2));
    }

    #[test]
    fn ok_needs_a_checked_row() {
        assert!(!ok_enabled(&[]));
        assert!(!ok_enabled(&[false, false]));
        assert!(ok_enabled(&[false, true]));
    }

    #[test]
    fn the_title_path_follows_whole_project_and_the_filter() {
        let root = Path::new("/r");
        let one = vec!["a".to_owned()];
        let two = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(title_path(root, &[], false), PathBuf::from("/r"));
        assert_eq!(title_path(root, &one, true), PathBuf::from("/r"));
        assert_eq!(title_path(root, &one, false), Path::new("/r").join("a"));
        let t = title_path(root, &two, false);
        assert!(t.to_string_lossy().ends_with("a, ..."), "{t:?}");
    }
}
