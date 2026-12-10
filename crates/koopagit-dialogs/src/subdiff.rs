//! The Submodule Diff window (`CSubmoduleDiffDlg`, IDD_DIFFSUBMODULE) that
//! `/command:diff /submodule` and gitlink paths open.

use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::launcher::Invocation;
use koopagit_core::subdiff::{self, ChangeType, SubmoduleDiff, SubmoduleDiffError};
use slint::ComponentHandle;

use crate::{Context, DialogResult, SubmoduleDiffDialog, msgbox, spawn_launcher};

/// The all-zero revision: the working tree (`GIT_REV_ZERO`).
pub const ZERO_REV: &str = "0000000000000000000000000000000000000000";

/// `IDS_SUBMODULEDIFF_*`: the text of a change type.
pub fn change_text(c: ChangeType) -> &'static str {
    match c {
        ChangeType::Unknown => "Unknown",
        ChangeType::Identical => "Identical",
        ChangeType::NewSubmodule => "New submodule",
        ChangeType::DeleteSubmodule => "Delete submodule",
        ChangeType::FastForward => "Fast Forward",
        ChangeType::Rewind => "Rewind",
        ChangeType::NewerTime => "Newer commit time",
        ChangeType::OlderTime => "Older commit time",
        ChangeType::SameTime => "Same commit time",
    }
}

/// `OnCtlColor`: the type field's background as `0xRRGGBB`, `None` for Identical.
pub fn change_colour(c: ChangeType) -> Option<u32> {
    match c {
        ChangeType::Identical => None,
        ChangeType::FastForward => Some(0xD3F99A),
        ChangeType::Rewind => Some(0xF9C7E5),
        ChangeType::NewerTime => Some(0xB0DFF4),
        ChangeType::OlderTime => Some(0xF4CF9F),
        _ => Some(0xDEDEDE),
    }
}

/// What the window shows for one [`SubmoduleDiff`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub path_line: String,
    pub from_hash: String,
    pub from_subject: String,
    pub from_bad: bool,
    pub from_log: bool,
    pub to_group: &'static str,
    pub type_text: &'static str,
    pub type_colour: Option<u32>,
    pub to_hash: String,
    pub to_dirty: bool,
    pub to_subject: String,
    pub to_bad: bool,
    pub to_log: bool,
    pub update_visible: bool,
    pub diff_enabled: bool,
    pub diff_menu: bool,
}

pub fn view(d: &SubmoduleDiff) -> View {
    let hash = |h: &Option<String>| h.clone().unwrap_or_default();
    let mut to_hash = hash(&d.to.hash);
    if d.dirty {
        to_hash.push_str("-dirty");
    }
    View {
        path_line: format!("Submodule \"{}\"", d.path.replace('\\', "/")),
        from_hash: hash(&d.from.hash),
        from_subject: d.from.subject.clone(),
        from_bad: d.from.hash.is_some() && !d.from.ok,
        from_log: d.from.hash.is_some(),
        to_group: if d.to_is_working_tree {
            "To (Working Tree)"
        } else {
            "To"
        },
        type_text: change_text(d.change),
        type_colour: change_colour(d.change),
        to_hash,
        to_dirty: d.dirty,
        to_subject: d.to.subject.clone(),
        to_bad: d.to.hash.is_some() && !d.to.ok,
        to_log: d.to.hash.is_some(),
        update_visible: !d.from.ok || !d.to.ok || d.to_is_working_tree,
        diff_enabled: d.from.ok && d.to.ok,
        diff_menu: d.dirty && d.change != ChangeType::Unknown,
    }
}

/// "Show log": `/command:log /path:<submodule> /endrev:<hash> /rev:<hash>`.
pub fn log_invocation(full: &Path, hash: &str) -> Invocation {
    Invocation::new("log")
        .with_paths([full])
        .with("endrev", hash)
        .with("rev", hash)
}

/// "Show diff": Check for modifications for an identical submodule, else the
/// Changed Files dialog from the "from" commit to the "to" commit, or to the
/// working tree for the drop-down's second entry (`to_working_tree`) and for
/// a dirty side of unknown type. `None` when a side could not be read.
pub fn show_diff_invocation(
    d: &SubmoduleDiff,
    full: &Path,
    to_working_tree: bool,
    alternative: bool,
) -> Option<Invocation> {
    if !(d.from.ok && d.to.ok) {
        return None;
    }
    let inv = if d.change == ChangeType::Identical {
        Invocation::new("repostatus").with_paths([full])
    } else {
        let wt = to_working_tree || (d.dirty && d.change == ChangeType::Unknown);
        let to = if wt {
            ZERO_REV.to_owned()
        } else {
            d.to.hash.clone().unwrap_or_default()
        };
        Invocation::new("showcompare")
            .with_paths([full])
            .with("revision1", d.from.hash.clone().unwrap_or_default())
            .with("revision2", to)
    };
    Some(if alternative {
        inv.with_switch("alternative")
    } else {
        inv
    })
}

/// "Update": `/command:subupdate /bkpath:<superproject> /selectedpath:<rel>`.
pub fn update_invocation(workdir: &Path, rel: &str) -> Invocation {
    Invocation::new("subupdate")
        .with("bkpath", workdir.as_os_str())
        .with("selectedpath", rel)
}

/// Reports an error of [`subdiff::submodule_diff`] as upstream's message boxes.
fn report(workdir: &Path, e: &SubmoduleDiffError) {
    match e {
        SubmoduleDiffError::NoDifference => msgbox::info("KoopaGit", "No differences found!"),
        SubmoduleDiffError::NoDifferenceMaybeNotUpdated => {
            if msgbox::ask(
                "KoopaGit",
                "No differences found! Submodule may not be updated. Update submodule now?",
                &["Yes", "No"],
            ) == Some(0)
            {
                spawn_launcher(&Invocation::new("subupdate").with("bkpath", workdir.as_os_str()));
            }
        }
        SubmoduleDiffError::Git(text) => msgbox::error("KoopaGit", text),
    }
}

fn apply(dlg: &SubmoduleDiffDialog, v: &View) {
    dlg.set_path_line(v.path_line.as_str().into());
    dlg.set_from_hash(v.from_hash.as_str().into());
    dlg.set_from_subject(v.from_subject.as_str().into());
    dlg.set_from_bad(v.from_bad);
    dlg.set_from_log_enabled(v.from_log);
    dlg.set_to_group(v.to_group.into());
    dlg.set_type_text(v.type_text.into());
    dlg.set_type_coloured(v.type_colour.is_some());
    dlg.set_type_colour(slint::Color::from_argb_encoded(
        0xFF00_0000 | v.type_colour.unwrap_or(0),
    ));
    dlg.set_to_hash(v.to_hash.as_str().into());
    dlg.set_to_dirty(v.to_dirty);
    dlg.set_to_subject(v.to_subject.as_str().into());
    dlg.set_to_bad(v.to_bad);
    dlg.set_to_log_enabled(v.to_log);
    dlg.set_update_visible(v.update_visible);
    dlg.set_diff_enabled(v.diff_enabled);
    dlg.set_diff_menu(v.diff_menu);
    if !v.diff_menu {
        dlg.set_diff_choice(0);
    }
}

/// Opens the Submodule Diff window for submodule `rel` between `start` and
/// `end` (spec-dialogs §2.3; `None` and `end` absent mean the working tree).
pub fn run(ctx: &Context, rel: &str, start: Option<&str>, end: Option<&str>) -> DialogResult<i32> {
    let workdir = ctx.repo.workdir().to_owned();
    let load = {
        let workdir = workdir.clone();
        let (rel, start, end) = (
            rel.to_owned(),
            start.map(str::to_owned),
            end.map(str::to_owned),
        );
        move || -> Result<SubmoduleDiff, SubmoduleDiffError> {
            let repo = Repo::discover(&workdir)?;
            subdiff::submodule_diff(&repo, &rel, start.as_deref(), end.as_deref())
        }
    };
    let diff = match load() {
        Ok(d) => d,
        Err(e) => {
            report(&workdir, &e);
            return Ok(1);
        }
    };
    let full: PathBuf = workdir.join(rel);
    let dlg = SubmoduleDiffDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Submodule Diff").into());
    apply(&dlg, &view(&diff));
    let current = std::rc::Rc::new(std::cell::RefCell::new(diff));

    for to_side in [false, true] {
        let current = current.clone();
        let full = full.clone();
        let open = move || {
            let d = current.borrow();
            let side = if to_side { &d.to } else { &d.from };
            if let Some(h) = &side.hash {
                spawn_launcher(&log_invocation(&full, h));
            }
        };
        if to_side {
            dlg.on_to_log(open);
        } else {
            dlg.on_from_log(open);
        }
    }
    {
        let current = current.clone();
        let full = full.clone();
        dlg.on_show_diff(move |entry, shift| {
            if let Some(inv) = show_diff_invocation(&current.borrow(), &full, entry == 1, shift) {
                spawn_launcher(&inv);
            }
        });
    }
    {
        let workdir = workdir.clone();
        let rel = rel.to_owned();
        dlg.on_update(move || spawn_launcher(&update_invocation(&workdir, &rel)));
    }
    {
        let weak = dlg.as_weak();
        let current = current.clone();
        let workdir = workdir.clone();
        // Upstream closes the dialog and opens it again; an error ends it.
        dlg.on_refresh(move || {
            let Some(d) = weak.upgrade() else { return };
            match load() {
                Ok(diff) => {
                    apply(&d, &view(&diff));
                    *current.borrow_mut() = diff;
                }
                Err(e) => {
                    report(&workdir, &e);
                    let _ = d.hide();
                }
            }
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::subdiff::SubmoduleSide;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn side(hash: Option<&str>, ok: bool) -> SubmoduleSide {
        SubmoduleSide {
            hash: hash.map(str::to_owned),
            subject: if ok { "subject" } else { "fatal: bad object" }.to_owned(),
            ok,
        }
    }

    fn diff(change: ChangeType, wt: bool, dirty: bool) -> SubmoduleDiff {
        SubmoduleDiff {
            path: "lib/sub".to_owned(),
            to_is_working_tree: wt,
            from: side(Some(A), true),
            to: side(Some(B), true),
            dirty,
            change,
        }
    }

    fn args(inv: &Invocation) -> Vec<String> {
        inv.to_args()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn change_types_have_upstream_texts_and_colours() {
        assert_eq!(change_text(ChangeType::FastForward), "Fast Forward");
        assert_eq!(change_text(ChangeType::NewerTime), "Newer commit time");
        assert_eq!(change_text(ChangeType::DeleteSubmodule), "Delete submodule");
        assert_eq!(change_colour(ChangeType::FastForward), Some(0xD3F99A));
        assert_eq!(change_colour(ChangeType::Rewind), Some(0xF9C7E5));
        assert_eq!(change_colour(ChangeType::NewerTime), Some(0xB0DFF4));
        assert_eq!(change_colour(ChangeType::OlderTime), Some(0xF4CF9F));
        assert_eq!(change_colour(ChangeType::SameTime), Some(0xDEDEDE));
        assert_eq!(change_colour(ChangeType::Unknown), Some(0xDEDEDE));
        assert_eq!(change_colour(ChangeType::NewSubmodule), Some(0xDEDEDE));
        assert_eq!(change_colour(ChangeType::Identical), None);
    }

    #[test]
    fn view_of_a_commit_range() {
        let v = view(&diff(ChangeType::FastForward, false, false));
        assert_eq!(v.path_line, "Submodule \"lib/sub\"");
        assert_eq!(v.to_group, "To");
        assert_eq!((v.from_hash.as_str(), v.to_hash.as_str()), (A, B));
        assert!(v.diff_enabled && !v.diff_menu && !v.update_visible);
        assert!(v.from_log && v.to_log && !v.from_bad && !v.to_bad);
    }

    #[test]
    fn view_of_a_dirty_working_tree() {
        let v = view(&diff(ChangeType::Rewind, true, true));
        assert_eq!(v.to_group, "To (Working Tree)");
        assert_eq!(v.to_hash, format!("{B}-dirty"));
        assert!(v.to_dirty && v.diff_menu && v.update_visible);
    }

    #[test]
    fn view_of_unreadable_and_missing_sides() {
        let mut d = diff(ChangeType::Unknown, false, false);
        d.to = side(Some(B), false);
        let v = view(&d);
        assert!(v.to_bad && !v.diff_enabled && v.update_visible && v.to_log);
        // A new submodule: no "from" side, its log button is disabled.
        let mut d = diff(ChangeType::NewSubmodule, false, false);
        d.from = SubmoduleSide::default();
        let v = view(&d);
        assert!(!v.from_log && !v.from_bad && v.from_hash.is_empty());
        assert!(v.update_visible && !v.diff_enabled);
    }

    #[test]
    fn show_log_and_update_command_lines() {
        let full = Path::new("/repo/lib/sub");
        assert_eq!(
            args(&log_invocation(full, A)),
            [
                "/command:log".to_owned(),
                format!("/endrev:{A}"),
                "/path:/repo/lib/sub".to_owned(),
                format!("/rev:{A}"),
            ]
        );
        assert_eq!(
            args(&update_invocation(Path::new("/repo"), "lib/sub")),
            [
                "/command:subupdate",
                "/bkpath:/repo",
                "/selectedpath:lib/sub"
            ]
        );
    }

    #[test]
    fn show_diff_command_lines() {
        let full = Path::new("/repo/lib/sub");
        let ff = diff(ChangeType::FastForward, false, false);
        assert_eq!(
            args(&show_diff_invocation(&ff, full, false, false).unwrap()),
            [
                "/command:showcompare".to_owned(),
                "/path:/repo/lib/sub".to_owned(),
                format!("/revision1:{A}"),
                format!("/revision2:{B}"),
            ]
        );
        // The drop-down's "Compare with working tree", with Shift held.
        let dirty = diff(ChangeType::FastForward, true, true);
        assert_eq!(
            args(&show_diff_invocation(&dirty, full, true, true).unwrap()),
            [
                "/command:showcompare".to_owned(),
                "/alternative".to_owned(),
                "/path:/repo/lib/sub".to_owned(),
                format!("/revision1:{A}"),
                format!("/revision2:{ZERO_REV}"),
            ]
        );
        // Identical: Check for modifications in the submodule.
        let same = diff(ChangeType::Identical, true, true);
        assert_eq!(
            args(&show_diff_invocation(&same, full, false, false).unwrap()),
            ["/command:repostatus", "/path:/repo/lib/sub"]
        );
        // A dirty side of unknown type goes to the working tree.
        let unknown = diff(ChangeType::Unknown, true, true);
        assert!(
            args(&show_diff_invocation(&unknown, full, false, false).unwrap())
                .contains(&format!("/revision2:{ZERO_REV}"))
        );
        // A side that could not be read: no diff.
        let mut bad = ff.clone();
        bad.from.ok = false;
        assert_eq!(show_diff_invocation(&bad, full, false, false), None);
    }
}
