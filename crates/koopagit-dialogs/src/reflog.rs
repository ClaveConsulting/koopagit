//! `/command:reflog [/ref:<ref>]` — `CRefLogDlg` ("RefLog"). The shell's
//! "Stash List" opens it with `/ref:refs/stash`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::commands;
use koopagit_core::git_cli::Git;
use koopagit_core::history::ReflogEntry;
use koopagit_core::launcher::Invocation;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::confirm::{Confirm, OUT_OF_DATE};
use crate::log_menu::{ALL_PARENTS, EXTRA_AFTER_MERGE, ONLY_MERGED, parent_label};
use crate::logactions;
use crate::menus::ActionId;
use crate::menus::reflog::{self as menu, ClipRow, ReflogAction as A, ReflogMenuInput};
use crate::progress::PostAction;
use crate::rowsel::ListSel;
use crate::{Context, DialogResult, RefLogDialog, ReflogRow, spawn_launcher};

pub const STASH_REF: &str = "refs/stash";

/// Display form of a reflog selector: `refs/stash@{1}` -> `stash@{1}`,
/// `refs/heads/main@{0}` -> `main@{0}`.
pub fn short_selector(selector: &str) -> String {
    selector
        .strip_prefix("refs/heads/")
        .or_else(|| selector.strip_prefix("refs/"))
        .unwrap_or(selector)
        .to_owned()
}

/// The refs offered in the "Ref:" box: HEAD, the stash (if any), local branches.
pub fn ref_choices(repo: &Repo) -> Vec<String> {
    let mut refs = vec!["HEAD".to_owned()];
    if repo.has_stash() {
        refs.push(STASH_REF.to_owned());
    }
    refs.extend(
        repo.local_branches()
            .unwrap_or_default()
            .into_iter()
            .map(|b| format!("refs/heads/{b}")),
    );
    refs
}

/// The reflog delete command for one selector (`stash drop` for stash entries).
pub fn delete_args(selector: &str) -> Vec<String> {
    let short = short_selector(selector);
    if short.starts_with("stash@{") || short.starts_with("stash{") {
        commands::stash_drop(&short)
    } else {
        vec![
            "reflog".into(),
            "delete".into(),
            "--".into(),
            selector.to_owned(),
        ]
    }
}

/// What a confirmed question will do. It stores the entries' identity, not row
/// numbers, so a reload cannot make it act on other entries.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Pending {
    /// The reflog and the entries (selector and commit id) to delete from it.
    Delete {
        refname: String,
        entries: Vec<ReflogEntry>,
    },
    /// Commit ids in list order, and the parent (1-based, 0 = first) to revert
    /// merges against.
    Revert {
        ids: Vec<String>,
        parent: u32,
    },
    ClearStash,
}

/// The entries a pending delete asked about, when `fresh` (the reflog as it is
/// now) still holds every one of them under the same selector and commit id.
fn resolve_delete(pending: &Pending, fresh: &[ReflogEntry]) -> Option<Vec<ReflogEntry>> {
    let Pending::Delete { entries, .. } = pending else {
        return None;
    };
    entries
        .iter()
        .map(|e| {
            fresh
                .iter()
                .find(|f| f.selector == e.selector && f.id == e.id)
                .cloned()
        })
        .collect()
}

struct State {
    refs: Vec<String>,
    refname: String,
    entries: Vec<ReflogEntry>,
    head: Option<String>,
    current_branch: String,
    merge_active: bool,
    confirm: Confirm<Pending>,
}

pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let dlg = RefLogDialog::new()?;
    let workdir = ctx.repo.workdir().to_owned();
    dlg.set_dialog_title(crate::window_title(&workdir, "RefLog").into());
    let mut refs = ref_choices(&ctx.repo);
    let wanted = ctx.invocation.get("ref").unwrap_or("HEAD").to_owned();
    let index = match refs.iter().position(|r| *r == wanted) {
        Some(i) => i,
        None => {
            refs.push(wanted);
            refs.len() - 1
        }
    };
    let labels: Vec<SharedString> = refs.iter().map(|r| r.as_str().into()).collect();
    dlg.set_refs(ModelRc::new(VecModel::from(labels)));
    dlg.set_ref_index(index as i32);

    let state = Rc::new(RefCell::new(State {
        refs,
        refname: String::new(),
        entries: Vec::new(),
        head: None,
        current_branch: String::new(),
        merge_active: false,
        confirm: Confirm::default(),
    }));
    let sel = Rc::new(ListSel::default());
    let model = Rc::new(VecModel::<ReflogRow>::default());
    dlg.set_rows(ModelRc::from(model.clone()));

    let paint: Rc<dyn Fn()> = {
        let model = model.clone();
        let sel = sel.clone();
        Rc::new(move || {
            for i in 0..model.row_count() {
                if let Some(mut r) = model.row_data(i) {
                    let s = sel.is_selected(i);
                    if r.selected != s {
                        r.selected = s;
                        model.set_row_data(i, r);
                    }
                }
            }
        })
    };

    let reload: Rc<dyn Fn()> = {
        let state = state.clone();
        let weak = dlg.as_weak();
        let workdir = workdir.clone();
        let sel = sel.clone();
        let paint = paint.clone();
        let model = model.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let refname = state
                .borrow()
                .refs
                .get(d.get_ref_index() as usize)
                .cloned()
                .unwrap_or_else(|| "HEAD".to_owned());
            let repo = Repo::discover(&workdir).ok();
            let entries = repo
                .as_ref()
                .and_then(|r| r.reflog(&refname).ok())
                .unwrap_or_default();
            let rows: Vec<ReflogRow> = entries
                .iter()
                .map(|e| ReflogRow {
                    sha: e.id[..e.id.len().min(8)].to_string().into(),
                    selector: short_selector(&e.selector).into(),
                    action: e.action.clone().into(),
                    message: e.message.clone().into(),
                    date: crate::format::short_datetime(e.time, e.offset).into(),
                    selected: false,
                })
                .collect();
            model.set_vec(rows);
            d.set_is_stash(refname == STASH_REF);
            sel.reset(entries.len(), true);
            let mut st = state.borrow_mut();
            // A question about the old list is withdrawn with its notice.
            if st.confirm.withdraw() {
                d.set_notice_text("".into());
                d.set_notice_buttons(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
                d.set_notice_error(false);
            }
            if let Some(repo) = &repo {
                let rs = repo.state();
                st.head = rs.head;
                st.current_branch = rs.branch.unwrap_or_default();
                st.merge_active = rs.merge_active;
            }
            st.entries = entries;
            st.refname = refname;
            drop(st);
            paint();
        })
    };
    reload();

    let actions = Rc::new_cyclic(|me| Actions {
        workdir: workdir.clone(),
        has_wc: true,
        state: state.clone(),
        sel: sel.clone(),
        weak: dlg.as_weak(),
        reload: reload.clone(),
        paint: paint.clone(),
        me: me.clone(),
    });
    {
        let reload = reload.clone();
        dlg.on_ref_changed(move || reload());
    }
    {
        let reload = reload.clone();
        dlg.on_refresh(move || reload());
    }
    {
        let (sel, paint) = (sel.clone(), paint.clone());
        dlg.on_row_clicked(move |row, toggle, range| {
            sel.click(row as usize, toggle, range);
            paint();
        });
    }
    {
        let (sel, paint) = (sel.clone(), paint.clone());
        dlg.on_row_right(move |row| {
            sel.right(row as usize);
            paint();
        });
    }
    {
        let (sel, paint, model) = (sel.clone(), paint.clone(), model.clone());
        dlg.on_key_step(move |delta, extend| {
            sel.key(delta, extend, model.row_count());
            paint();
        });
    }
    {
        let a = actions.clone();
        dlg.on_menu_for(move |row| {
            let a2 = a.clone();
            a.sel.cache.get(row, move || a2.menu(row as usize))
        });
    }
    {
        let a = actions.clone();
        dlg.on_menu_action(move |row, id| a.run(row as usize, id));
    }
    {
        let a = actions.clone();
        // The reflog's default (double-click) item is "Show log...".
        dlg.on_row_activated(move |row| a.run(row as usize, A::ShowLog.id()));
    }
    {
        let a = actions.clone();
        dlg.on_clear_stash(move || a.ask_clear());
    }
    {
        let a = actions.clone();
        dlg.on_notice_clicked(move |i| a.notice_clicked(i));
    }
    {
        let weak = dlg.as_weak();
        // `/outfile:<file>`: OK with exactly one entry selected writes its
        // commit hash (`CRefLogDlg::OnBnClickedOk`, `m_SelectedHash`).
        let outfile = ctx.invocation.get_path("outfile");
        let a = actions.clone();
        dlg.on_ok(move || {
            if let Some(file) = &outfile {
                let rows = a.sel.sel.borrow().to_vec();
                if let [row] = rows.as_slice()
                    && let Some(e) = a.entries(&[*row]).first()
                    && let Err(err) = std::fs::write(file, format!("{}\n", e.id))
                {
                    eprintln!("koopagit: {err}");
                }
            }
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    crate::window::run(&dlg, crate::window::names::REFLOG)?;
    Ok(0)
}

struct Actions {
    workdir: PathBuf,
    has_wc: bool,
    state: Rc<RefCell<State>>,
    sel: Rc<ListSel>,
    weak: slint::Weak<RefLogDialog>,
    reload: Rc<dyn Fn()>,
    /// Repaints the selection.
    paint: Rc<dyn Fn()>,
    /// This `Actions`, for the Find box.
    me: std::rc::Weak<Actions>,
}

impl Actions {
    /// Shows a notice. It replaces any question, so the question is withdrawn.
    fn notice(&self, text: &str, buttons: &[&str], error: bool) {
        self.state.borrow_mut().confirm.withdraw();
        self.show_notice(text, buttons, error);
    }

    /// Shows a question in the notice bar and remembers what it will do.
    fn confirm(&self, text: &str, buttons: &[&str], pending: Pending) {
        self.show_notice(text, buttons, false);
        self.state.borrow_mut().confirm.ask(pending);
    }

    fn show_notice(&self, text: &str, buttons: &[&str], error: bool) {
        if let Some(d) = self.weak.upgrade() {
            d.set_notice_text(text.into());
            let labels: Vec<SharedString> = buttons.iter().map(|b| (*b).into()).collect();
            d.set_notice_buttons(ModelRc::new(VecModel::from(labels)));
            d.set_notice_error(error);
        }
    }

    fn launch(&self, command: &str) -> Invocation {
        Invocation::new(command).with_paths([self.workdir.clone()])
    }

    fn entries(&self, rows: &[usize]) -> Vec<ReflogEntry> {
        let st = self.state.borrow();
        rows.iter()
            .filter_map(|&r| st.entries.get(r).cloned())
            .collect()
    }

    fn menu(&self, row: usize) -> Vec<crate::menus::Entry> {
        let rows = self.sel.effective(row);
        // Read when the menu opens: a bisect or a stash may have changed since the load.
        let repo = Repo::discover(&self.workdir).ok();
        let rs = repo.as_ref().map(|r| r.state());
        let tops = stash_tops(&self.workdir);
        let st = self.state.borrow();
        let first = rows.first().and_then(|&r| st.entries.get(r));
        let last = rows.last().and_then(|&r| st.entries.get(r));
        let short = |e: Option<&ReflogEntry>| {
            e.map(|e| e.id[..e.id.len().min(8)].to_owned())
                .unwrap_or_default()
        };
        menu::build(&ReflogMenuInput {
            count: rows.len(),
            is_stash: st.refname == STASH_REF,
            is_head: first.is_some_and(|e| st.head.as_deref() == Some(e.id.as_str())),
            merge_active: st.merge_active,
            has_wc: self.has_wc,
            current_branch: st.current_branch.clone(),
            contiguous: ListSel::contiguous(&rows),
            first_short: short(first),
            last_short: short(last),
            parent_labels: match (rows.len(), first, &repo) {
                (1, Some(e), Some(repo)) => parent_labels(repo, &e.id),
                _ => Vec::new(),
            },
            bisect_active: rs.as_ref().is_some_and(|s| s.bisect_active),
            stash_exists: !tops.is_empty(),
            is_stash_top: first.is_some_and(|e| tops.contains(&e.id)),
        })
    }

    fn git_job(&self, title: &str, commands: Vec<Vec<String>>, post: Vec<PostAction>) {
        if let Err(e) =
            logactions::git_job(&self.workdir, title, commands, post, self.reload.clone())
        {
            self.notice(&e, &[], true);
        }
    }

    /// "Search log messages...": the Find box over selector, action, message and hash.
    fn open_find(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        crate::findbox::open(move |text| {
            let Some(a) = weak.upgrade() else {
                return false;
            };
            let rows: Vec<String> = a.state.borrow().entries.iter().map(find_text).collect();
            let focused = a.sel.sel.borrow().current();
            let Some(r) = crate::findbox::find_next(&rows, focused, text) else {
                return false;
            };
            a.sel.sel.borrow_mut().select_only(r);
            a.sel.cache.invalidate();
            (a.paint)();
            if let Some(d) = a.weak.upgrade() {
                d.invoke_scroll_to_row(r as i32);
            }
            true
        });
    }

    fn copy(&self, text: &str) {
        if !crate::clipboard::copy(text) {
            self.notice(text, &["OK"], false);
        }
    }

    fn run(&self, row: usize, id: i32) {
        // `k`: the parent (1-based) or a merge diff mode chosen in a submenu.
        let Some((action, k)) = menu::decode(id) else {
            return;
        };
        // The menu acts on the rows that were selected when it opened.
        self.sel.right(row);
        let rows = self.sel.effective(row);
        let sel = self.entries(&rows);
        let Some(e) = sel.first().cloned() else {
            return;
        };
        let last = sel.last().cloned().unwrap_or_else(|| e.clone());
        let id = e.id.clone();
        match action {
            A::CompareWithWorkingTree => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", id)
                    .with("revision2", ""),
            ),
            A::UnifiedDiff if matches!(k, ALL_PARENTS | ONLY_MERGED | EXTRA_AFTER_MERGE) => {
                crate::logactions::show_combined_diff(&self.workdir, &id, k)
            }
            A::UnifiedDiff => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", parent_rev(&id, k))
                    .with("revision2", id)
                    .with_switch("unified"),
            ),
            A::CompareWithPrevious => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", parent_rev(&id, k))
                    .with("revision2", id),
            ),
            A::ShowLog => spawn_launcher(
                &self
                    .launch("log")
                    .with("endrev", id.clone())
                    .with("rev", id),
            ),
            A::BrowseRepository => spawn_launcher(&self.launch("repobrowser").with("rev", id)),
            A::Merge => spawn_launcher(&self.launch("merge").with("rev", id)),
            A::Reset => {
                let reload = self.reload.clone();
                if let Err(err) = crate::reset::show(self.workdir.clone(), &id, move |_| reload()) {
                    self.notice(&err.to_string(), &[], true);
                }
            }
            A::SwitchToRev => spawn_launcher(&self.launch("switch").with("rev", id)),
            A::CreateBranch => spawn_launcher(&self.launch("branch").with("rev", id)),
            A::CreateTag => spawn_launcher(&self.launch("tag").with("rev", id)),
            A::RebaseOnto => spawn_launcher(&self.launch("rebase").with("upstream", id)),
            A::Export => spawn_launcher(&self.launch("export").with("rev", id)),
            A::Revert => {
                let text = if rows.len() == 1 {
                    "Do you really want to revert the changes of the selected commit?".to_owned()
                } else {
                    format!(
                        "Do you really want to revert the changes of the {} selected commits?",
                        rows.len()
                    )
                };
                let pending = Pending::Revert {
                    ids: sel.iter().map(|e| e.id.clone()).collect(),
                    parent: k,
                };
                self.confirm(&text, &["Revert", "Abort"], pending);
            }
            A::EditNotes => self.edit_notes(&id),
            A::DeleteRef => {
                // Re-read the reflog: refuse to delete from a stale view.
                let refname = self.state.borrow().refname.clone();
                let fresh = Repo::discover(&self.workdir)
                    .and_then(|r| r.reflog(&refname))
                    .unwrap_or_default();
                let stale = {
                    let st = self.state.borrow();
                    fresh.len() != st.entries.len()
                        || fresh.first().map(|e| &e.id) != st.entries.first().map(|e| &e.id)
                        || fresh.last().map(|e| &e.id) != st.entries.last().map(|e| &e.id)
                };
                if stale {
                    self.notice(OUT_OF_DATE, &[], true);
                    return;
                }
                let text = if rows.len() == 1 {
                    format!(
                        "\"{}\" will be permanently deleted. It can NOT be recovered!\n\nDo you really want to continue?",
                        short_selector(&e.selector)
                    )
                } else {
                    format!(
                        "Do you really want to permanently delete the {} selected refs? It can NOT be recovered!",
                        rows.len()
                    )
                };
                let pending = Pending::Delete {
                    refname,
                    entries: sel.clone(),
                };
                self.confirm(&text, &["Delete", "Abort"], pending);
            }
            A::StashApply => self.git_job(
                "Stash Apply",
                vec![commands::stash_apply(&short_selector(&e.selector))],
                Vec::new(),
            ),
            A::CompareRevisions => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", last.id.clone())
                    .with("revision2", id),
            ),
            A::UnifiedDiff2 => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", last.id.clone())
                    .with("revision2", id)
                    .with_switch("unified"),
            ),
            A::LogRange => spawn_launcher(
                &self
                    .launch("log")
                    .with("range", format!("{}..{id}", last.id)),
            ),
            A::LogRangeReverse => spawn_launcher(
                &self
                    .launch("log")
                    .with("range", format!("{id}..{}", last.id)),
            ),
            A::LogRangeReachableFromOnlyOne => spawn_launcher(
                &self
                    .launch("log")
                    .with("range", format!("{}...{id}", last.id)),
            ),
            A::CherryPick => {
                // Oldest first: the reflog lists newest first.
                let revs: Vec<String> = sel.iter().rev().map(|e| e.id.clone()).collect();
                spawn_launcher(
                    &self
                        .launch("rebase")
                        .with_switch("cherrypick")
                        .with("revs", revs.join(",")),
                );
            }
            A::FormatPatch => {
                let inv = if sel.len() > 1 {
                    self.launch("formatpatch")
                        .with("startrev", format!("{}~1", last.id))
                        .with("endrev", id)
                } else {
                    self.launch("formatpatch").with("startrev", id)
                };
                spawn_launcher(&inv);
            }
            A::CopyFull | A::CopySha | A::CopyMessages => {
                let dates: Vec<String> = sel
                    .iter()
                    .map(|e| crate::format::short_datetime(e.time, e.offset))
                    .collect();
                let clip: Vec<ClipRow<'_>> = sel
                    .iter()
                    .zip(&dates)
                    .map(|(e, d)| ClipRow {
                        hash: &e.id,
                        date: d,
                        action: &e.action,
                        message: &e.message,
                    })
                    .collect();
                let text = match action {
                    A::CopyFull => menu::copy_full(&clip),
                    A::CopySha => menu::copy_sha(&clip),
                    _ => menu::copy_messages(&clip),
                };
                self.copy(&text);
            }
            A::ShowBranches => spawn_launcher(&self.launch("commitisonrefs").with("rev", id)),
            A::StashPop => spawn_launcher(&logactions::stash_pop_invocation(&self.workdir)),
            A::StashList => spawn_launcher(&logactions::stash_list_invocation(&self.workdir)),
            A::BisectGood | A::BisectBad => {
                let (title, cmd) = logactions::bisect_mark(action == A::BisectGood, Some(&id));
                self.git_job(title, vec![cmd], Vec::new());
            }
            A::BisectSkip => {
                let ids: Vec<String> = sel.iter().map(|e| e.id.clone()).collect();
                self.git_job(
                    "Bisect skip",
                    logactions::bisect_skip_commands(&ids),
                    Vec::new(),
                );
            }
            A::BisectStart if sel.len() == 2 => self.git_job(
                "Bisect start",
                vec![logactions::bisect_start_command(&id, &last.id)],
                Vec::new(),
            ),
            A::BisectStart => {}
            A::Pull => spawn_launcher(&logactions::pull_invocation(&self.workdir)),
            A::FindEntry => {
                if let Some(me) = self.me.upgrade() {
                    me.open_find();
                }
            }
        }
    }

    fn edit_notes(&self, id: &str) {
        let current = Git::new(&self.workdir)
            .run(["notes", "show", id])
            .unwrap_or_default();
        let workdir = self.workdir.clone();
        let id = id.to_owned();
        let reload = self.reload.clone();
        crate::prompt::text(
            "Edit Notes",
            "Notes:",
            current.trim_end(),
            move |text: &str| {
                let args = if text.trim().is_empty() {
                    vec![
                        "notes".into(),
                        "remove".into(),
                        "--ignore-missing".into(),
                        id.clone(),
                    ]
                } else {
                    vec![
                        "notes".into(),
                        "add".into(),
                        "-f".into(),
                        "-m".into(),
                        text.to_owned(),
                        id.clone(),
                    ]
                };
                let out = Git::new(&workdir).output(args);
                reload();
                match out {
                    Ok(o) if o.success() => None,
                    Ok(o) => Some(o.stderr),
                    Err(e) => Some(e.to_string()),
                }
            },
        );
    }

    fn ask_clear(&self) {
        let n = self.state.borrow().entries.len();
        self.confirm(
            &format!("Do you really want to delete ALL {n} stash?"),
            &["Yes", "No"],
            Pending::ClearStash,
        );
    }

    fn notice_clicked(&self, i: i32) {
        let pending = self.state.borrow_mut().confirm.answer(i);
        self.show_notice("", &[], false);
        let Some(pending) = pending else {
            return;
        };
        match pending {
            Pending::ClearStash => self.git_job(
                "Clear stash",
                vec![vec!["stash".into(), "clear".into()]],
                Vec::new(),
            ),
            Pending::Delete {
                ref refname,
                entries: _,
            } => {
                // The list may have changed since the question: read it again.
                let fresh = Repo::discover(&self.workdir).and_then(|r| r.reflog(refname));
                let Some(entries) = fresh
                    .ok()
                    .and_then(|fresh| resolve_delete(&pending, &fresh))
                else {
                    self.notice(OUT_OF_DATE, &[], true);
                    return;
                };
                // Last to first, so stash indices stay valid.
                let cmds = entries
                    .iter()
                    .rev()
                    .map(|e| delete_args(&e.selector))
                    .collect();
                self.git_job("Delete", cmds, Vec::new());
            }
            Pending::Revert { ids, parent } => {
                // Parents are read in-process; an error counts as "not a merge".
                let repo = Repo::discover(&self.workdir).ok();
                let cmds = ids
                    .iter()
                    .map(|id| {
                        let merge = repo
                            .as_ref()
                            .and_then(|r| r.parent_summaries(id).ok())
                            .is_some_and(|p| p.len() > 1);
                        let mut c = vec!["revert".into(), "--no-edit".into(), "--no-commit".into()];
                        if merge {
                            c.extend(["-m".into(), parent.max(1).to_string()]);
                        }
                        c.push(id.clone());
                        c
                    })
                    .collect();
                let post = vec![PostAction::on_success("Commit", self.launch("commit"))];
                self.git_job("Revert", cmds, post);
            }
        }
    }
}

/// Parent `k` (1-based; 0 = the first) of `id` as a revision.
/// The text the Find box searches in a row: selector, action, message and hash.
fn find_text(e: &ReflogEntry) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        short_selector(&e.selector),
        e.action,
        e.message,
        e.id
    )
}

/// The commit `refs/stash` points to and its index commit (`^2`); empty
/// without a stash.
fn stash_tops(workdir: &Path) -> Vec<String> {
    let git = Git::new(workdir);
    let read = |rev: &str| {
        git.output(["rev-parse", "--verify", "--quiet", rev])
            .ok()
            .filter(|o| o.success())
            .map(|o| o.stdout.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let Some(top) = read("refs/stash^{commit}") else {
        return Vec::new();
    };
    let mut tops = vec![top];
    tops.extend(read("refs/stash^2"));
    tops
}

fn parent_rev(id: &str, k: u32) -> String {
    format!("{id}^{}", k.max(1))
}

/// `Parent %d: "<subject>" (<hash>)` labels of `id`'s parents, for the
/// merge submenus (LLB:1706).
fn parent_labels(repo: &Repo, id: &str) -> Vec<String> {
    repo.parent_summaries(id)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(k, (p, subject))| parent_label(k + 1, subject, p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stash_tops_are_the_stash_and_its_index_commit() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        for c in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.name", "T"],
            vec!["config", "user.email", "t@e"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            git.run(c).unwrap();
        }
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        git.run(["add", "a.txt"]).unwrap();
        git.run(["commit", "-qm", "a"]).unwrap();
        assert!(stash_tops(dir.path()).is_empty());
        std::fs::write(dir.path().join("a.txt"), "b\n").unwrap();
        git.run(["stash", "-q"]).unwrap();
        let top = git.run(["rev-parse", "refs/stash"]).unwrap();
        let index = git.run(["rev-parse", "refs/stash^2"]).unwrap();
        assert_eq!(
            stash_tops(dir.path()),
            [top.trim().to_owned(), index.trim().to_owned()]
        );
    }

    #[test]
    fn merge_parents() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "T"],
            &["config", "user.email", "t@example.com"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["checkout", "-q", "-b", "side"],
            &["commit", "-q", "--allow-empty", "-m", "side work"],
            &["checkout", "-q", "main"],
            &["commit", "-q", "--allow-empty", "-m", "main work"],
            &["merge", "-q", "--no-ff", "-m", "merge", "side"],
        ] {
            git.run(args.iter().copied()).unwrap();
        }
        let head = git.run(["rev-parse", "HEAD"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let labels = parent_labels(&repo, head.trim());
        assert_eq!(labels.len(), 2);
        assert!(
            labels[0].starts_with("Parent 1: \"main work\""),
            "{labels:?}"
        );
        assert!(
            labels[1].starts_with("Parent 2: \"side work\""),
            "{labels:?}"
        );
        assert_eq!(parent_labels(&repo, "HEAD~1").len(), 1);
        assert_eq!(parent_rev("abc", 0), "abc^1");
        assert_eq!(parent_rev("abc", 2), "abc^2");
    }

    #[test]
    fn selectors() {
        assert_eq!(short_selector("refs/stash@{1}"), "stash@{1}");
        assert_eq!(short_selector("refs/heads/main@{0}"), "main@{0}");
        assert_eq!(short_selector("HEAD@{2}"), "HEAD@{2}");
        assert_eq!(
            delete_args("refs/stash@{1}").join(" "),
            "stash drop -- stash@{1}"
        );
        assert_eq!(
            delete_args("refs/heads/main@{0}").join(" "),
            "reflog delete -- refs/heads/main@{0}"
        );
    }

    #[test]
    fn pending_delete_is_refused_after_the_rows_shift() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "T"],
            &["config", "user.email", "t@example.com"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
        ] {
            git.run(args.iter().copied()).unwrap();
        }
        let stash = |n: u32| {
            std::fs::write(dir.path().join("f.txt"), n.to_string()).unwrap();
            git.run(["add", "f.txt"]).unwrap();
            git.run(["stash", "push", "-q", "-m", &format!("s{n}")])
                .unwrap();
        };
        // The first stash needs a tracked file to change.
        std::fs::write(dir.path().join("f.txt"), "0").unwrap();
        git.run(["add", "f.txt"]).unwrap();
        git.run(["commit", "-q", "-m", "file"]).unwrap();
        for n in 1..=3 {
            stash(n);
        }
        let repo = Repo::discover(dir.path()).unwrap();
        let before = repo.reflog(STASH_REF).unwrap();
        assert_eq!(before.len(), 3);
        // The user is asked about stash@{1}.
        let pending = Pending::Delete {
            refname: STASH_REF.to_owned(),
            entries: vec![before[1].clone()],
        };
        let resolved = resolve_delete(&pending, &before).expect("nothing changed");
        assert_eq!(resolved, vec![before[1].clone()]);
        assert_eq!(
            delete_args(&resolved[0].selector).join(" "),
            "stash drop -- stash@{1}"
        );
        // Another window creates a stash: every row shifts by one.
        stash(4);
        let after = repo.reflog(STASH_REF).unwrap();
        assert_eq!(after.len(), 4);
        assert_eq!(resolve_delete(&pending, &after), None);
        // A pending action that is not a delete never resolves as one.
        assert_eq!(resolve_delete(&Pending::ClearStash, &after), None);
    }
}
