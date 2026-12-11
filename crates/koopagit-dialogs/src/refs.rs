//! Switch/Checkout, Create Branch/Tag, Merge, Abort Merge and Stash
//! (`CGitSwitchDlg`, `CCreateBranchTagDlg`, `CMergeDlg`, `CMergeAbortDlg`,
//! `CStashSaveDlg`, `CAppUtils::Stash*`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::commands::{
    self, MergeOptions, ResetType, StashUntracked, SwitchOptions, TriState,
};
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::progress::{Check, EndNotice, EndRules, PostAction, ProgressJob, When};
use crate::{
    AbortMergeDialog, BranchTagDialog, Context, DialogResult, MergeDialog, StashDialog,
    SwitchDialog, msgbox, spawn_launcher,
};

/// Lists offered by the "choose version" block.
#[derive(Debug, Clone, Default)]
pub struct Versions {
    /// Local branches, then `remotes/<remote>/<branch>`, then `FETCH_HEAD`.
    pub branches: Vec<String>,
    pub tags: Vec<String>,
}

impl Versions {
    pub fn load(ctx: &Context, skip_current: bool) -> Self {
        let repo = &ctx.repo;
        let current = repo.current_branch().ok().flatten();
        let mut branches: Vec<String> = repo
            .local_branches()
            .unwrap_or_default()
            .into_iter()
            .filter(|b| !(skip_current && Some(b) == current.as_ref()))
            .collect();
        branches.extend(
            repo.remote_branches()
                .unwrap_or_default()
                .into_iter()
                .map(|b| format!("remotes/{b}")),
        );
        if ctx.settings.bool("BranchesIncludeFetchHead", true)
            && repo.git_dir().join("FETCH_HEAD").exists()
        {
            branches.push("FETCH_HEAD".to_owned());
        }
        let mut tags = repo.tags().unwrap_or_default();
        if ctx.settings.bool("SortTagsReversed", false) {
            tags.reverse();
        }
        Versions { branches, tags }
    }

    /// Finds `rev` in the lists: `(mode, branch index, tag index)`.
    pub fn locate(&self, rev: &str) -> (i32, i32, i32) {
        let short = rev
            .strip_prefix("refs/heads/")
            .or_else(|| rev.strip_prefix("refs/"))
            .unwrap_or(rev);
        if let Some(i) = self.branches.iter().position(|b| b == short) {
            return (1, i as i32, 0);
        }
        let tag = rev.strip_prefix("refs/tags/").unwrap_or(rev);
        if let Some(i) = self.tags.iter().position(|t| t == tag) {
            return (2, 0, i as i32);
        }
        (3, 0, 0)
    }

    /// `ChooseVersion::GetSelectedRef`: branch or tag name, prefixed with
    /// `refs/heads/` / `refs/tags/` when the short name is ambiguous.
    pub fn selected(&self, mode: i32, branch: i32, tag: i32, commit: &str) -> String {
        match mode {
            0 => "HEAD".to_owned(),
            1 => {
                let b = self
                    .branches
                    .get(branch as usize)
                    .cloned()
                    .unwrap_or_default();
                if self.tags.contains(&b) {
                    format!("refs/heads/{b}")
                } else {
                    b
                }
            }
            2 => {
                let t = self.tags.get(tag as usize).cloned().unwrap_or_default();
                if self.branches.contains(&t) {
                    format!("refs/tags/{t}")
                } else {
                    t
                }
            }
            _ => commit.trim().to_owned(),
        }
    }
}

pub(crate) fn string_model(items: &[String]) -> ModelRc<SharedString> {
    let v: Vec<SharedString> = items.iter().map(|s| s.as_str().into()).collect();
    ModelRc::new(VecModel::from(v))
}

/// `git check-ref-format --branch`.
pub(crate) fn valid_branch_name(repo: &Repo, name: &str) -> bool {
    !name.trim().is_empty()
        && repo
            .git()
            .output(["check-ref-format", "--branch", name])
            .is_ok_and(|o| o.success())
}

pub(crate) fn ref_exists(repo: &Repo, full: &str) -> bool {
    repo.git()
        .output(["show-ref", "--verify", "--quiet", full])
        .is_ok_and(|o| o.success())
}

/// The remote prefix of a remote-tracking ref (`remotes/<r>/x` or `<r>/x`), if any.
fn remote_branch_part(version: &str, remotes: &[String]) -> Option<String> {
    let (name, create) = commands::switch_default_branch_name(version, remotes);
    create.then_some(name)
}

/// `CheckUserData` for operations that create commits.
pub(crate) fn check_user_data(ctx: &Context) -> bool {
    let (name, email) = ctx.repo.user_identity();
    if !name.is_empty() && !email.is_empty() {
        return true;
    }
    if msgbox::ask(
        "KoopaGit",
        "User name and email must be set before commit.\nDo you want to set these now?",
        &["Yes", "No"],
    ) == Some(0)
    {
        spawn_launcher(&ctx.launch("settings").with("page", "gitconfig"));
    }
    false
}

fn tristate(v: i32) -> TriState {
    match v {
        1 => TriState::On,
        0 => TriState::Off,
        _ => TriState::Default,
    }
}

fn has_submodules(ctx: &Context) -> bool {
    ctx.repo.workdir().join(".gitmodules").exists()
}

// ---------------------------------------------------------------- Switch

/// `/command:switch [/rev:<ref>]`.
pub fn switch(ctx: &mut Context) -> DialogResult<i32> {
    let versions = Versions::load(ctx, false);
    let remotes = ctx.repo.remotes();
    let dlg = SwitchDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Switch/Checkout").into());
    dlg.set_branches(string_model(&versions.branches));
    dlg.set_tags(string_model(&versions.tags));
    if let Some(rev) = ctx.invocation.get("rev").filter(|r| !r.is_empty()) {
        let (mode, b, t) = versions.locate(rev);
        dlg.set_mode(mode);
        dlg.set_branch_index(b);
        dlg.set_tag_index(t);
        if mode == 3 {
            dlg.set_commit_text(rev.into());
        }
    }
    let versions = Rc::new(versions);
    let settings = ctx.settings.clone();
    let default_name = {
        let versions = versions.clone();
        let weak = dlg.as_weak();
        let workdir = ctx.repo.workdir().to_owned();
        move || {
            let Some(d) = weak.upgrade() else { return };
            let mode = d.get_mode();
            let version = versions.selected(
                mode,
                d.get_branch_index(),
                d.get_tag_index(),
                d.get_commit_text().as_str(),
            );
            if let Some(name) = remote_branch_part(&version, &remotes) {
                d.set_branch_name(name.into());
                d.set_create_branch(true);
                d.set_track_enabled(true);
                d.set_track(2);
                return;
            }
            let shown = if mode == 3 {
                Repo::discover(&workdir)
                    .ok()
                    .and_then(|r| r.rev_parse(&version).ok())
                    .map(|h| h[..h.len().min(8)].to_owned())
                    .unwrap_or_else(|| version.clone())
            } else {
                version.clone()
            };
            d.set_branch_name(format!("Branch_{shown}").into());
            d.set_track_enabled(false);
            d.set_track(0);
            let create = match mode {
                3 => settings.bool("SwitchToCommitNewBranch", true),
                2 => settings.bool("SwitchToTagNewBranch", true),
                _ => false,
            };
            d.set_create_branch(create);
            if !create {
                d.set_override_branch(false);
            }
        }
    };
    let default_name = Rc::new(default_name);
    default_name();
    {
        let f = default_name.clone();
        dlg.on_version_changed(move || f());
    }
    let chosen: Rc<RefCell<Option<SwitchOptions>>> = Rc::default();
    // The options OK would use while the name-clash question is open.
    let pending: Rc<RefCell<Option<SwitchOptions>>> = Rc::default();
    let finish = {
        let weak = dlg.as_weak();
        let chosen = chosen.clone();
        move |opts: SwitchOptions| {
            *chosen.borrow_mut() = Some(opts);
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        }
    };
    let finish = Rc::new(finish);
    {
        let weak = dlg.as_weak();
        let versions = versions.clone();
        let workdir = ctx.repo.workdir().to_owned();
        let pending = pending.clone();
        let finish = finish.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let Ok(repo) = Repo::discover(&workdir) else { return };
            clear_question(&d.as_weak());
            let version = versions.selected(
                d.get_mode(),
                d.get_branch_index(),
                d.get_tag_index(),
                d.get_commit_text().as_str(),
            );
            if version.is_empty() {
                d.set_notice_text("Please select a branch, tag or commit.".into());
                return;
            }
            let new_branch = d.get_create_branch().then(|| d.get_branch_name().to_string());
            if let Some(b) = &new_branch {
                if !valid_branch_name(&repo, b) {
                    d.set_notice_text("Branch/Tag name must not be empty or is invalid.".into());
                    return;
                }
                if !d.get_override_branch() && ref_exists(&repo, &format!("refs/heads/{b}")) {
                    d.set_notice_text(
                        "Branch already exists. Choose a different name or check \"Override branch if exists\"."
                            .into(),
                    );
                    return;
                }
            }
            let tag_exists = new_branch
                .as_ref()
                .is_some_and(|b| ref_exists(&repo, &format!("refs/tags/{b}")));
            let clash = tag_clash(new_branch.as_deref(), tag_exists);
            let opts = SwitchOptions {
                version,
                new_branch,
                force: d.get_force(),
                merge: d.get_merge(),
                track: if d.get_track_enabled() {
                    tristate(d.get_track())
                } else {
                    TriState::Default
                },
                override_branch: d.get_override_branch(),
            };
            if clash {
                *pending.borrow_mut() = Some(opts);
                d.set_notice_text(SAME_TAG_NAME.into());
                d.set_notice_buttons(string_model(&["Continue".into(), "Abort".into()]));
                return;
            }
            finish(opts);
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_notice_clicked(move |i| {
            clear_question(&weak);
            let opts = pending.borrow_mut().take();
            if let (0, Some(opts)) = (i, opts) {
                finish(opts);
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
    let mode = dlg.get_mode();
    if mode == 3 || mode == 2 {
        let key = if mode == 3 {
            "SwitchToCommitNewBranch"
        } else {
            "SwitchToTagNewBranch"
        };
        if chosen.borrow().is_some() {
            ctx.settings.set_bool(key, dlg.get_create_branch());
            let _ = ctx.settings.save();
        }
    }
    let Some(opts) = chosen.take() else {
        return Ok(1);
    };
    Ok(if perform_switch(ctx, &opts)? { 0 } else { 1 })
}

/// What [`switch_job`] needs to know besides the options.
#[derive(Debug, Clone)]
pub struct SwitchFacts {
    pub workdir: PathBuf,
    pub title: String,
    /// `.gitmodules` exists.
    pub submodules: bool,
    pub close_on_end: CloseOnEnd,
}

/// The checkout of `CAppUtils::PerformSwitch` with its post-command buttons.
pub fn switch_job(facts: &SwitchFacts, opts: &SwitchOptions) -> ProgressJob {
    let launch = |c: &str| Invocation::new(c).with_paths([facts.workdir.clone()]);
    let mut post = Vec::new();
    if facts.submodules {
        post.push(PostAction::on_success(
            "Update submodules",
            launch("subupdate").with("bkpath", facts.workdir.to_string_lossy().into_owned()),
        ));
    }
    post.push(PostAction::on_success("Merge", launch("merge")));
    post.push(PostAction::launch(
        "Pull",
        When::SuccessIf(Check::OnBranch),
        launch("pull"),
    ));
    post.push(PostAction::on_success("Commit", launch("commit")));
    if opts.merge {
        post.push(PostAction::launch(
            "Resolve",
            When::FailureIf(Check::Conflicts),
            launch("resolve"),
        ));
    } else {
        post.push(PostAction::on_failure("Stash Save", launch("stashsave")));
    }
    post.push(PostAction::rerun("Retry", When::Failure));
    if !opts.merge {
        post.push(PostAction::job(
            "Checkout with merge",
            When::Failure,
            switch_job(
                facts,
                &SwitchOptions {
                    merge: true,
                    ..opts.clone()
                },
            ),
        ));
    }
    ProgressJob {
        prepare: None,
        title: facts.title.clone(),
        git: Git::new(&facts.workdir),
        commands: vec![commands::switch(opts)],
        post_actions: post,
        close_on_end: facts.close_on_end,
        end: EndRules {
            // `PerformSwitch`'s `m_PostExecCallback`.
            fail_if: opts
                .merge
                .then_some((Check::Conflicts, "Has merge conflict")),
            notice: None,
            ..EndRules::default()
        },
    }
}

/// `CAppUtils::PerformSwitch`.
pub fn perform_switch(ctx: &Context, opts: &SwitchOptions) -> DialogResult<bool> {
    let facts = SwitchFacts {
        workdir: ctx.repo.workdir().to_owned(),
        title: ctx.window_title("Switch/Checkout"),
        submodules: has_submodules(ctx),
        close_on_end: crate::progress::default_close_on_end(),
    };
    Ok(crate::progress::run(switch_job(&facts, opts))?)
}

/// Withdraws the notice bar's text and question buttons.
fn clear_question(weak: &slint::Weak<SwitchDialog>) {
    if let Some(d) = weak.upgrade() {
        d.set_notice_text("".into());
        d.set_notice_buttons(string_model(&[]));
    }
}

/// `IDS_B_SAMETAGNAMEEXISTS`.
const SAME_TAG_NAME: &str = "A tag with the same name as your entered branch name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it.";

/// Whether Switch's OK asks Continue / Abort: a new branch is created and a
/// tag already has its name (`CGitSwitchDlg::OnOK`).
pub fn tag_clash(new_branch: Option<&str>, tag_exists: bool) -> bool {
    new_branch.is_some() && tag_exists
}

// ---------------------------------------------------------------- Branch / Tag

/// `/command:branch` and `/command:tag` (`[/rev:<ref>] [/name:<name>]`).
pub fn branch_tag(ctx: &mut Context, is_tag: bool) -> DialogResult<i32> {
    let repo = &ctx.repo;
    let versions = Versions::load(ctx, false);
    let remotes = repo.remotes();
    let current = repo.current_branch()?.unwrap_or_default();
    let dlg = BranchTagDialog::new()?;
    let dialog_name = if is_tag {
        "Create Tag"
    } else {
        "Create Branch"
    };
    dlg.set_dialog_title(ctx.window_title(dialog_name).into());
    dlg.set_is_tag(is_tag);
    dlg.set_head_label(format!("HEAD ({current})").into());
    dlg.set_branches(string_model(&versions.branches));
    dlg.set_tags(string_model(&versions.tags));
    dlg.set_name(ctx.invocation.get("name").unwrap_or_default().into());
    if let Some(rev) = ctx.invocation.get("rev").filter(|r| !r.is_empty()) {
        let (mode, b, t) = versions.locate(rev);
        dlg.set_mode(mode);
        dlg.set_branch_index(b);
        dlg.set_tag_index(t);
        if mode == 3 {
            dlg.set_commit_text(rev.into());
        }
    }
    let bare = repo.is_bare();
    let (switch_enabled, switch_to) =
        switch_to_new_branch(bare, ctx.settings.bool("NewBranchSwitchTo", false));
    dlg.set_switch_enabled(switch_enabled);
    dlg.set_switch_to(switch_to);
    dlg.set_push(ctx.settings.bool("PushTag", false));
    let signing_key = repo
        .git()
        .run(["config", "--get", "user.signingkey"])
        .unwrap_or_default();
    dlg.set_sign_enabled(!signing_key.trim().is_empty());

    let versions = Rc::new(versions);
    let last_default: Rc<RefCell<String>> = Rc::default();
    let on_version = {
        let versions = versions.clone();
        let weak = dlg.as_weak();
        let last_default = last_default.clone();
        move || {
            let Some(d) = weak.upgrade() else { return };
            let mode = d.get_mode();
            let version = versions.selected(
                mode,
                d.get_branch_index(),
                d.get_tag_index(),
                d.get_commit_text().as_str(),
            );
            let remote = (mode == 1 && version.starts_with("remotes/"))
                .then(|| remote_branch_part(&version, &remotes))
                .flatten();
            d.set_track_enabled(!is_tag && remote.is_some());
            if let Some(name) = remote {
                let cur = d.get_name().to_string();
                if cur.is_empty() || cur == *last_default.borrow() {
                    d.set_name(name.clone().into());
                    *last_default.borrow_mut() = name;
                }
            }
        }
    };
    let on_version = Rc::new(on_version);
    on_version();
    {
        let f = on_version.clone();
        dlg.on_version_changed(move || f());
    }
    {
        let weak = dlg.as_weak();
        let last_default = last_default.clone();
        dlg.on_name_edited(move || {
            if let Some(d) = weak.upgrade()
                && d.get_name().as_str() != last_default.borrow().as_str()
            {
                d.set_track(0);
            }
        });
    }
    struct Choice {
        name: String,
        base: String,
        force: bool,
        track: TriState,
        switch_to: bool,
        sign: bool,
        push: bool,
        message: String,
    }
    let chosen: Rc<RefCell<Option<Choice>>> = Rc::default();
    // The choice OK would use while the name-clash question is open.
    let pending: Rc<RefCell<Option<Choice>>> = Rc::default();
    let finish = {
        let weak = dlg.as_weak();
        let chosen = chosen.clone();
        move |c: Choice| {
            *chosen.borrow_mut() = Some(c);
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        }
    };
    let finish = Rc::new(finish);
    {
        let weak = dlg.as_weak();
        let versions = versions.clone();
        let workdir = repo.workdir().to_owned();
        let current = current.clone();
        let pending = pending.clone();
        let finish = finish.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let Ok(repo) = Repo::discover_including_bare(&workdir) else {
                return;
            };
            clear_branch_tag_question(&d.as_weak());
            let name = d.get_name().trim().to_owned();
            let message = d.get_message().to_string();
            let sign = is_tag && d.get_sign();
            if sign && message.trim().is_empty() {
                d.set_notice_text("You must enter a log message for the commit".into());
                return;
            }
            let valid = if is_tag {
                !name.is_empty()
                    && repo
                        .git()
                        .output(["check-ref-format", &format!("refs/tags/{name}")])
                        .is_ok_and(|o| o.success())
            } else {
                valid_branch_name(&repo, &name)
            };
            if !valid {
                d.set_notice_text("Branch/Tag name must not be empty or is invalid.".into());
                return;
            }
            let (full, other) = if is_tag {
                (format!("refs/tags/{name}"), format!("refs/heads/{name}"))
            } else {
                (format!("refs/heads/{name}"), format!("refs/tags/{name}"))
            };
            if ref_exists(&repo, &full) {
                if !is_tag && name == current {
                    d.set_notice_text("Cannot force the current branch.".into());
                    return;
                }
                if !d.get_force() {
                    d.set_notice_text(
                        "A branch/tag with this name already exists. Use \"Force\" to overwrite it."
                            .into(),
                    );
                    return;
                }
            }
            let choice = Choice {
                name,
                base: versions.selected(
                    d.get_mode(),
                    d.get_branch_index(),
                    d.get_tag_index(),
                    d.get_commit_text().as_str(),
                ),
                force: d.get_force(),
                track: if d.get_track_enabled() {
                    tristate(d.get_track())
                } else {
                    TriState::Default
                },
                switch_to: !is_tag && d.get_switch_enabled() && d.get_switch_to(),
                sign,
                push: is_tag && d.get_push(),
                message,
            };
            // `CCreateBranchTagDlg::OnOK`: the short name would be ambiguous.
            if ref_exists(&repo, &other) {
                *pending.borrow_mut() = Some(choice);
                d.set_notice_text(clash_text(is_tag).into());
                d.set_notice_buttons(string_model(&["Continue".into(), "Abort".into()]));
                return;
            }
            finish(choice);
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_notice_clicked(move |i| {
            clear_branch_tag_question(&weak);
            let choice = pending.borrow_mut().take();
            if let (0, Some(c)) = (i, choice) {
                finish(c);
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
    let Some(c) = chosen.take() else {
        return Ok(1);
    };
    if is_tag {
        ctx.settings.set_bool("PushTag", c.push);
    } else if !bare {
        ctx.settings.set_bool("NewBranchSwitchTo", c.switch_to);
    }
    let _ = ctx.settings.save();

    let git = ctx.repo.git();
    let base = if c.base.is_empty() {
        "HEAD".to_owned()
    } else {
        c.base.clone()
    };
    let out = if is_tag {
        let file = (!c.message.trim().is_empty())
            .then(|| crate::temp_message_file(&c.message))
            .transpose()?;
        let args = commands::create_tag(
            &c.name,
            &base,
            c.force,
            c.sign,
            file.as_ref().map(|f| f.to_string_lossy()).as_deref(),
        );
        let out = git.output(args)?;
        if let Some(f) = file {
            let _ = std::fs::remove_file(f);
        }
        out
    } else {
        git.output(commands::create_branch(&c.name, &base, c.force, c.track))?
    };
    if !out.success() {
        msgbox::error("KoopaGit", &format!("{}{}", out.stdout, out.stderr));
        return Ok(1);
    }
    if is_tag {
        if c.push {
            spawn_launcher(
                &ctx.launch("push")
                    .with("branch", format!("refs/tags/{}", c.name)),
            );
        }
        return Ok(0);
    }
    let description = c.message.replace('\r', "");
    let key = format!("branch.{}.description", c.name);
    if description.trim().is_empty() {
        let _ = git.output(["config", "--unset", &key]);
    } else {
        let _ = git.output(["config", &key, description.trim()]);
    }
    if c.switch_to {
        let ok = perform_switch(
            ctx,
            &SwitchOptions {
                version: c.name,
                ..Default::default()
            },
        )?;
        return Ok(if ok { 0 } else { 1 });
    }
    Ok(0)
}

/// Withdraws the Create Branch/Tag notice bar's text and question buttons.
fn clear_branch_tag_question(weak: &slint::Weak<BranchTagDialog>) {
    if let Some(d) = weak.upgrade() {
        d.set_notice_text("".into());
        d.set_notice_buttons(string_model(&[]));
    }
}

/// The Continue / Abort question when the name exists in the other namespace:
/// `IDS_T_SAMEBRANCHNAMEEXISTS` for a tag, `IDS_B_SAMETAGNAMEEXISTS` for a branch.
pub fn clash_text(is_tag: bool) -> &'static str {
    if is_tag {
        SAME_BRANCH_NAME
    } else {
        SAME_TAG_NAME
    }
}

/// `IDS_T_SAMEBRANCHNAMEEXISTS`.
const SAME_BRANCH_NAME: &str = "A branch with the same name as your entered tag name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it.";

/// "Switch to new branch": `(enabled, checked)`. A bare repository has no
/// working tree to switch (`GitAdminDir::IsBareRepo`).
pub fn switch_to_new_branch(bare: bool, setting: bool) -> (bool, bool) {
    if bare {
        (false, false)
    } else {
        (true, setting)
    }
}

// ---------------------------------------------------------------- Merge

const STRATEGIES: [&str; 5] = ["", "resolve", "recursive", "ours", "subtree"];
const STRATEGY_OPTIONS: [&str; 11] = [
    "",
    "ours",
    "theirs",
    "patience",
    "ignore-space-change",
    "ignore-all-space",
    "ignore-space-at-eol",
    "renormalize",
    "no-renormalize",
    "rename-threshold",
    "subtree",
];
const AUTO_MESSAGE: &str = "<Auto Generated by Git>";
/// The Merge dialog's message history (`CMergeDlg`: `History\merge`, `logmsgs`).
const MERGE_HISTORY: &str = r"History\merge";

/// The message the Merge dialog keeps in its history: not empty, not
/// `<Auto Generated by Git>`, and "No commit" unchecked (`CMergeDlg`).
fn merge_history_entry(message: &str, no_commit: bool) -> Option<&str> {
    let m = message.trim();
    (!no_commit && !m.is_empty() && m != AUTO_MESSAGE).then_some(m)
}

/// `/command:merge` and `/command:merge /abort`.
pub fn merge(ctx: &mut Context) -> DialogResult<i32> {
    if ctx.invocation.has("abort") {
        return merge_abort(ctx);
    }
    if !check_user_data(ctx) {
        return Ok(1);
    }
    // Upstream refuses to merge while a (TortoiseGit) rebase is in progress.
    if ctx.repo.state().rebase_active {
        crate::msgbox::error(
            "KoopaGit",
            "A rebase is in progress. Continue or abort the rebase before merging.",
        );
        return Ok(1);
    }
    let repo = &ctx.repo;
    let versions = Versions::load(ctx, true);
    let current = repo.current_branch()?.unwrap_or_default();
    let dlg = MergeDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Merge").into());
    dlg.set_current_branch(current.clone().into());
    dlg.set_branches(string_model(&versions.branches));
    dlg.set_tags(string_model(&versions.tags));
    // Preselect the tracked/push remote branch of the current branch.
    let git = repo.git();
    let cfg = |k: String| {
        git.run(["config", "--get", &k])
            .map(|v| v.trim().to_owned())
            .unwrap_or_default()
    };
    let remote = cfg(format!("branch.{current}.pushremote"));
    let remote = if remote.is_empty() {
        cfg(format!("branch.{current}.remote"))
    } else {
        remote
    };
    let rb = cfg(format!("branch.{current}.merge"));
    let rb = rb.trim_start_matches("refs/heads/");
    let initial = ctx
        .invocation
        .get("rev")
        .map(str::to_owned)
        .unwrap_or_else(|| format!("remotes/{remote}/{rb}"));
    let (mode, b, t) = versions.locate(&initial);
    if mode != 3 {
        dlg.set_mode(mode);
        dlg.set_branch_index(b);
        dlg.set_tag_index(t);
    } else if ctx.invocation.has("rev") {
        // `/rev:<commit>` from the log's "Merge to ..." entry.
        dlg.set_mode(3);
        dlg.set_commit_text(initial.clone().into());
    }
    let log = cfg("merge.log".to_owned()).parse::<i32>().unwrap_or(0);
    dlg.set_log_count(if log > 0 { log } else { 20 });
    crate::commit_message_menu::wire(
        &dlg,
        crate::commit_message_menu::MessageMenu {
            history: ctx.settings.history(MERGE_HISTORY, "logmsgs"),
            template: AUTO_MESSAGE.to_owned(),
            clear_template_first: true,
            commit: None,
        },
    );

    let chosen: Rc<RefCell<Option<MergeOptions>>> = Rc::default();
    // The typed message that goes into the commit-message history.
    let history: Rc<RefCell<Option<String>>> = Rc::default();
    let versions = Rc::new(versions);
    {
        let weak = dlg.as_weak();
        let chosen = chosen.clone();
        let history = history.clone();
        let versions = versions.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let version = versions.selected(
                d.get_mode(),
                d.get_branch_index(),
                d.get_tag_index(),
                d.get_commit_text().as_str(),
            );
            if version.is_empty() {
                d.set_notice_text("Please select a branch, tag or commit.".into());
                return;
            }
            let strategy = STRATEGIES[d.get_strategy_index().clamp(0, 4) as usize];
            let option = STRATEGY_OPTIONS[d.get_option_index().clamp(0, 10) as usize];
            let message = d.get_message().to_string();
            let typed = merge_history_message(&message, d.get_squash()).map(str::to_owned);
            let message_file = typed
                .is_some()
                .then(|| crate::temp_message_file(&message).ok())
                .flatten()
                .map(|p| p.to_string_lossy().into_owned());
            *history.borrow_mut() = typed;
            *chosen.borrow_mut() = Some(MergeOptions {
                version,
                no_ff: d.get_no_ff(),
                ff_only: d.get_ff_only(),
                squash: d.get_squash(),
                no_commit: d.get_no_commit(),
                allow_unrelated_histories: false,
                log: d.get_use_log().then_some(d.get_log_count().max(1) as u32),
                strategy: (!strategy.is_empty()).then(|| strategy.to_owned()),
                strategy_option: (strategy == "recursive" && !option.is_empty())
                    .then(|| option.to_owned()),
                strategy_param: matches!(option, "rename-threshold" | "subtree")
                    .then(|| d.get_strategy_param().to_string())
                    .filter(|p| !p.is_empty()),
                message_file,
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
    crate::window::prepare(&dlg);
    dlg.run()?;
    // Saved on OK and on Cancel, as `CMergeDlg` does.
    if let Some(m) = merge_history_entry(&dlg.get_message(), dlg.get_no_commit()) {
        let max = ctx
            .settings
            .dword(koopagit_core::settings::keys::MAX_HISTORY_ITEMS, 25) as usize;
        ctx.settings.push_history(MERGE_HISTORY, "logmsgs", m, max);
        let _ = ctx.settings.save();
    }
    let Some(opts) = chosen.take() else {
        return Ok(1);
    };
    // `CMergeDlg::OnOK` adds the message to the commit-message history.
    if let Some(message) = history.take() {
        let max = ctx
            .settings
            .dword(koopagit_core::settings::keys::MAX_HISTORY_ITEMS, 25) as usize;
        ctx.settings.push_history(
            &crate::commit::history_key(ctx.repo.workdir()),
            "logmsgs",
            &message,
            max,
        );
        let _ = ctx.settings.save();
    }
    let facts = MergeFacts {
        workdir: ctx.repo.workdir().to_owned(),
        title: ctx.window_title("Merge"),
        git_svn: ctx.repo.state().is_git_svn,
        // "Remove branch" for a merged local branch (`AppUtils.cpp:3350`).
        local_branch: versions.branches.contains(&opts.version)
            && !opts.version.starts_with("remotes/")
            && opts.version != "FETCH_HEAD",
        close_on_end: crate::progress::default_close_on_end(),
    };
    let ended = crate::progress::run_ended(merge_job(&facts, &opts))?;
    if let Some(f) = &opts.message_file {
        let _ = std::fs::remove_file(f);
    }
    // `CAppUtils::Merge`: a cancelled progress dialog with conflicts opens Abort Merge.
    if opens_abort(!ended.post_clicked, Check::Conflicts.eval(&ctx.repo.git())) {
        merge_abort(ctx)?;
    }
    Ok(if ended.ok { 0 } else { 1 })
}

/// The message a Merge OK adds to the commit-message history: the trimmed
/// message, unless it is empty, the auto-generated placeholder, or Squash is on.
pub fn merge_history_message(message: &str, squash: bool) -> Option<&str> {
    let m = message.trim();
    (!squash && !m.is_empty() && m != AUTO_MESSAGE).then_some(m)
}

/// Whether Abort Merge opens after the merge: the window was closed without a
/// post-command button and the working tree has conflicts.
pub fn opens_abort(closed: bool, conflicts: bool) -> bool {
    closed && conflicts
}

/// `IDS_NEED_TO_RESOLVE_CONFLICTS_HINT`.
const MERGE_CONFLICTS_HINT: &str = "While merging, i.e. integrating changes of another (remote) branch into your local branch, a conflict in at least one file occurred. This means that you need to resolve this manually (i.e., you need to integrate your changes into a file which was also modified on another branch).\n\nAfter resolving all files, you need to perform a commit in order to complete the merge.\n\nIf you want to abort the merge, do a hard reset on HEAD or select abort merge on the context menu.\n\nSee help for more information.";

/// What [`merge_job`] needs to know besides the options.
#[derive(Debug, Clone)]
pub struct MergeFacts {
    pub workdir: PathBuf,
    pub title: String,
    /// `RepoState::is_git_svn`.
    pub git_svn: bool,
    /// The merged version is a local branch.
    pub local_branch: bool,
    pub close_on_end: CloseOnEnd,
}

/// The merge of `CAppUtils::DoMerge` with its post-command buttons and the
/// conflict information box.
pub fn merge_job(facts: &MergeFacts, opts: &MergeOptions) -> ProgressJob {
    let launch = |c: &str| Invocation::new(c).with_paths([facts.workdir.clone()]);
    let conflicts = When::FailureIf(Check::Conflicts);
    let mut post = vec![
        PostAction::launch("Resolve", conflicts.clone(), launch("resolve")),
        PostAction::launch("Commit", conflicts.clone(), launch("commit")),
        // `AppUtils.cpp:3313-3318`: offered when the histories share no merge base.
        PostAction::git(
            "Merge unrelated history",
            When::FailureWith("refusing to merge unrelated histories"),
            vec![commands::merge(&MergeOptions {
                allow_unrelated_histories: true,
                ..opts.clone()
            })],
        ),
        PostAction::on_failure("Stash Save", launch("stashsave")),
    ];
    if opts.no_commit || opts.squash {
        post.push(PostAction::on_success("Commit", launch("commit")));
    } else {
        if facts.local_branch {
            post.push(PostAction::git(
                "Remove branch",
                When::Success,
                vec![vec![
                    "branch".to_owned(),
                    "-D".to_owned(),
                    "--".to_owned(),
                    opts.version.clone(),
                ]],
            ));
        }
        post.push(PostAction::on_success("Push", launch("push")));
    }
    if facts.git_svn {
        post.push(PostAction::on_success("SVN DCommit", launch("svndcommit")));
    }
    ProgressJob {
        prepare: None,
        title: facts.title.clone(),
        git: Git::new(&facts.workdir),
        commands: vec![commands::merge(opts)],
        post_actions: post,
        close_on_end: facts.close_on_end,
        end: EndRules {
            fail_if: None,
            notice: Some(EndNotice {
                when: conflicts,
                text: MERGE_CONFLICTS_HINT.to_owned(),
                hide_key: "MergeConflictsNeedsCommit",
            }),
            ..EndRules::default()
        },
    }
}

/// `CAppUtils::MergeAbort` — Abort Merge dialog then `git reset`.
fn merge_abort(ctx: &mut Context) -> DialogResult<i32> {
    let dlg = AbortMergeDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Abort Merge").into());
    let accepted = Rc::new(RefCell::new(false));
    {
        let weak = dlg.as_weak();
        let accepted = accepted.clone();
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
    {
        let workdir = ctx.repo.workdir().to_owned();
        dlg.on_show_modified(move || {
            spawn_launcher(&Invocation::new("repostatus").with_paths([workdir.clone()]));
        });
    }
    crate::window::prepare(&dlg);
    dlg.run()?;
    if !*accepted.borrow() {
        return Ok(1);
    }
    let kind = match dlg.get_reset_type() {
        1 => ResetType::Mixed,
        2 => ResetType::Hard,
        _ => ResetType::Merge,
    };
    let ok = crate::progress::run(ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: ctx.window_title("Reset"),
        git: ctx.repo.git(),
        commands: vec![commands::reset(kind, "HEAD")],
        post_actions: vec![],
        close_on_end: crate::progress::default_close_on_end(),
    })?;
    Ok(if ok { 0 } else { 1 })
}

// ---------------------------------------------------------------- Stash

const INCLUDE_UNTRACKED_WARNING: &str = "You have checked \"include untracked\". This includes a \"git clean -fd\" call, so ignored files/directories are removed w/o using recycle bin.";

/// `/command:stashsave [/msg:<text>]`.
pub fn stash_save(ctx: &mut Context) -> DialogResult<i32> {
    if !check_user_data(ctx) {
        return Ok(1);
    }
    let dlg = StashDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Stash").into());
    dlg.set_message(ctx.invocation.get("msg").unwrap_or_default().into());
    let skip_warning = ctx.settings.bool("NoStashIncludeUntrackedWarning", false);
    // Continue with "Do not show again" checked; Abort is never remembered.
    let hide_warning = Rc::new(std::cell::Cell::new(false));
    let chosen: Rc<RefCell<Option<(String, StashUntracked)>>> = Rc::default();
    let finish = {
        let weak = dlg.as_weak();
        let chosen = chosen.clone();
        move || {
            let Some(d) = weak.upgrade() else { return };
            let untracked = if d.get_include_untracked() {
                StashUntracked::IncludeUntracked
            } else if d.get_all() {
                StashUntracked::All
            } else {
                StashUntracked::None
            };
            *chosen.borrow_mut() = Some((d.get_message().to_string(), untracked));
            let _ = d.hide();
        }
    };
    let finish = Rc::new(finish);
    {
        let weak = dlg.as_weak();
        let finish = finish.clone();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            if d.get_include_untracked() && !skip_warning {
                d.set_notice_text(INCLUDE_UNTRACKED_WARNING.into());
                d.set_notice_buttons(string_model(&["Continue".into(), "Abort".into()]));
                d.set_notice_check_text("Do not show again".into());
                d.set_notice_checked(false);
                return;
            }
            finish();
        });
    }
    {
        let weak = dlg.as_weak();
        let finish = finish.clone();
        let hide_warning = hide_warning.clone();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            let checked = d.get_notice_checked();
            d.set_notice_text("".into());
            d.set_notice_buttons(string_model(&[]));
            d.set_notice_check_text("".into());
            if i == 0 {
                hide_warning.set(checked);
                finish();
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
    let Some((message, untracked)) = chosen.take() else {
        return Ok(1);
    };
    if hide_warning.get() {
        ctx.settings
            .set_bool("NoStashIncludeUntrackedWarning", true);
        let _ = ctx.settings.save();
    }
    let git = ctx.repo.git();
    // `CAppUtils::StashSave` reads `refs/stash` before git runs.
    let before = crate::progress::ref_id(&git, "refs/stash");
    let ok = crate::progress::run(ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: ctx.window_title("Stash"),
        git,
        commands: vec![commands::stash_save(&message, untracked)],
        post_actions: stash_save_buttons(ctx.repo.workdir(), before),
        close_on_end: crate::progress::default_close_on_end(),
    })?;
    Ok(if ok { 0 } else { 1 })
}

/// Stash Save's post-command buttons: Stash Pop and Stash Apply, only when
/// `refs/stash` changed from `before` (git may have had nothing to stash).
pub fn stash_save_buttons(workdir: &std::path::Path, before: Option<String>) -> Vec<PostAction> {
    let launch = |c: &str| Invocation::new(c).with_paths([workdir.to_owned()]);
    let changed = When::SuccessIf(Check::RefChanged {
        name: "refs/stash".to_owned(),
        before,
    });
    vec![
        PostAction::launch("Stash Pop", changed.clone(), launch("stashpop")),
        PostAction::launch("Stash Apply", changed, launch("stashapply")),
    ]
}

/// The button values `CMessageBox::ShowCheck` stores.
const ID_YES: u32 = 6;
const ID_NO: u32 = 7;

/// A remembered Stash Pop "see changes?" answer: `Some(true)` for Yes (6),
/// `Some(false)` for No (7), `None` (ask) for anything else.
pub fn remembered_answer(value: u32) -> Option<bool> {
    match value {
        ID_YES => Some(true),
        ID_NO => Some(false),
        _ => None,
    }
}

/// The key that remembers Stash Pop's "see changes?" answer.
pub fn see_changes_key(conflicts: bool) -> &'static str {
    if conflicts {
        "StashPopShowConflictChanges"
    } else {
        "StashPopShowChanges"
    }
}

/// `/command:stashapply` and `/command:stashpop`.
pub fn stash_apply_pop(ctx: &mut Context, pop: bool) -> DialogResult<i32> {
    let args = if pop {
        commands::stash_pop()
    } else {
        commands::stash_apply(ctx.invocation.get("ref").unwrap_or_default())
    };
    let out = ctx.repo.git().output(args)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let conflicts = text.contains("CONFLICT");
    let what = if pop { "Stash Pop" } else { "Stash Apply" };
    if out.success() || (out.code == Some(1) && conflicts) {
        let message = if conflicts {
            format!(
                "{what} successful, but there are conflicts.\n\n{text}\nDo you want to see changes?"
            )
        } else {
            format!("{what} successful.\n\n{text}\nDo you want to see changes?")
        };
        let title = ctx.window_title(what);
        let see = if pop {
            // `StashPop(hwnd, 1)`: `CMessageBox::ShowCheck` remembers the button.
            let key = see_changes_key(conflicts);
            match remembered_answer(ctx.settings.dword(key, 0)) {
                Some(yes) => yes,
                None => {
                    let (answer, checked) = msgbox::ask_with_check(
                        &title,
                        &message,
                        &["Yes", "No"],
                        0,
                        Some("Do not show again"),
                    );
                    if checked && let Some(i) = answer {
                        ctx.settings.set(key, if i == 0 { ID_YES } else { ID_NO });
                        let _ = ctx.settings.save();
                    }
                    answer == Some(0)
                }
            }
        } else {
            msgbox::ask(&title, &message, &["Yes", "No"]) == Some(0)
        };
        if see {
            spawn_launcher(&ctx.launch("repostatus"));
        }
        Ok(0)
    } else {
        msgbox::error(
            &ctx.window_title(what),
            &format!("{what} failed!\n\n{text}"),
        );
        Ok(1)
    }
}

/// Runs a plain progress job with a close-on-end default (used by other modules).
pub(crate) fn run_job(
    ctx: &Context,
    title: &str,
    commands: Vec<Vec<String>>,
    post_actions: Vec<PostAction>,
) -> DialogResult<bool> {
    Ok(crate::progress::run(ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: ctx.window_title(title),
        git: ctx.repo.git(),
        commands,
        post_actions,
        close_on_end: crate::progress::default_close_on_end(),
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_history_keeps_only_written_messages() {
        assert_eq!(merge_history_entry("  Merge x\n", false), Some("Merge x"));
        assert_eq!(
            merge_history_entry("<Auto Generated by Git>\n", false),
            None
        );
        assert_eq!(merge_history_entry(" \n", false), None);
        assert_eq!(merge_history_entry("Merge x", true), None);
    }

    #[test]
    fn version_selection() {
        let v = Versions {
            branches: vec!["main".into(), "v1".into(), "remotes/origin/main".into()],
            tags: vec!["v1".into(), "v2".into()],
        };
        assert_eq!(v.selected(1, 0, 0, ""), "main");
        assert_eq!(v.selected(1, 1, 0, ""), "refs/heads/v1");
        assert_eq!(v.selected(2, 0, 0, ""), "refs/tags/v1");
        assert_eq!(v.selected(2, 0, 1, ""), "v2");
        assert_eq!(v.selected(3, 0, 0, " abc "), "abc");
        assert_eq!(v.selected(0, 0, 0, ""), "HEAD");
        assert_eq!(v.locate("refs/heads/main"), (1, 0, 0));
        assert_eq!(v.locate("remotes/origin/main"), (1, 2, 0));
        assert_eq!(v.locate("v2"), (2, 0, 1));
        assert_eq!(v.locate("1234abc"), (3, 0, 0));
        assert_eq!(
            remote_branch_part("remotes/origin/dev", &["origin".into()]),
            Some("dev".into())
        );
        assert_eq!(remote_branch_part("main", &["origin".into()]), None);
    }

    use crate::progress::{Facts, shows};

    /// The labels a job shows after a run that ended with `ok` and `facts`.
    fn shown(job: &ProgressJob, ok: bool, facts: &Facts) -> Vec<String> {
        job.post_actions
            .iter()
            .filter(|a| shows(&a.when, ok, "", facts))
            .map(|a| a.label.clone())
            .collect()
    }

    fn switch_facts(submodules: bool) -> SwitchFacts {
        SwitchFacts {
            workdir: PathBuf::from("/w"),
            title: "Switch".into(),
            submodules,
            close_on_end: CloseOnEnd::Manual,
        }
    }

    #[test]
    fn switch_buttons() {
        let plain = SwitchOptions {
            version: "topic".into(),
            ..Default::default()
        };
        let job = switch_job(&switch_facts(true), &plain);
        let on_branch = Facts::of([(Check::OnBranch, true)]);
        let detached = Facts::of([(Check::OnBranch, false)]);
        assert_eq!(
            shown(&job, true, &on_branch),
            ["Update submodules", "Merge", "Pull", "Commit"]
        );
        assert_eq!(
            shown(&job, true, &detached),
            ["Update submodules", "Merge", "Commit"]
        );
        assert_eq!(
            shown(&job, false, &Facts::default()),
            ["Stash Save", "Retry", "Checkout with merge"]
        );
        assert!(job.end.fail_if.is_none());
        let retry = job
            .post_actions
            .iter()
            .find(|a| a.label == "Retry")
            .unwrap();
        assert!(retry.rerun);
        assert_eq!(
            shown(&switch_job(&switch_facts(false), &plain), true, &on_branch),
            ["Merge", "Pull", "Commit"]
        );

        // "Checkout with merge" runs the same checkout with `--merge`.
        let follow = job
            .post_actions
            .iter()
            .find(|a| a.label == "Checkout with merge")
            .and_then(|a| a.job.clone())
            .unwrap();
        assert!(follow.commands[0].contains(&"--merge".to_owned()));
        assert_eq!(
            follow.end.fail_if,
            Some((Check::Conflicts, "Has merge conflict"))
        );
        assert!(
            !follow
                .post_actions
                .iter()
                .any(|a| a.label == "Checkout with merge")
        );
        let conflicts = Facts::of([(Check::Conflicts, true)]);
        assert_eq!(shown(&follow, false, &conflicts), ["Resolve", "Retry"]);
        assert_eq!(shown(&follow, false, &Facts::default()), ["Retry"]);

        let merge = SwitchOptions {
            merge: true,
            ..plain
        };
        let job = switch_job(&switch_facts(false), &merge);
        assert_eq!(job.commands, follow.commands);
        assert_eq!(shown(&job, false, &conflicts), ["Resolve", "Retry"]);
    }

    #[test]
    fn create_branch_tag_rules() {
        assert_eq!(
            clash_text(false),
            "A tag with the same name as your entered branch name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it."
        );
        assert_eq!(
            clash_text(true),
            "A branch with the same name as your entered tag name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it."
        );
        assert_eq!(switch_to_new_branch(true, true), (false, false));
        assert_eq!(switch_to_new_branch(true, false), (false, false));
        assert_eq!(switch_to_new_branch(false, true), (true, true));
        assert_eq!(switch_to_new_branch(false, false), (true, false));
    }

    fn merge_facts(git_svn: bool, local_branch: bool) -> MergeFacts {
        MergeFacts {
            workdir: PathBuf::from("/w"),
            title: "Merge".into(),
            git_svn,
            local_branch,
            close_on_end: CloseOnEnd::Manual,
        }
    }

    #[test]
    fn merge_buttons() {
        let opts = MergeOptions {
            version: "topic".into(),
            ..Default::default()
        };
        let conflicts = Facts::of([(Check::Conflicts, true)]);
        let none = Facts::default();
        let job = merge_job(&merge_facts(false, true), &opts);
        assert_eq!(shown(&job, true, &none), ["Remove branch", "Push"]);
        assert_eq!(
            shown(&job, false, &conflicts),
            ["Resolve", "Commit", "Stash Save"]
        );
        assert_eq!(shown(&job, false, &none), ["Stash Save"]);
        let unrelated: Vec<_> = job
            .post_actions
            .iter()
            .filter(|a| {
                shows(
                    &a.when,
                    false,
                    "fatal: refusing to merge unrelated histories",
                    &none,
                )
            })
            .map(|a| a.label.as_str())
            .collect();
        assert_eq!(unrelated, ["Merge unrelated history", "Stash Save"]);

        let job = merge_job(&merge_facts(true, false), &opts);
        assert_eq!(shown(&job, true, &none), ["Push", "SVN DCommit"]);
        assert_eq!(
            shown(&job, false, &conflicts),
            ["Resolve", "Commit", "Stash Save"]
        );

        let no_commit = MergeOptions {
            no_commit: true,
            ..opts.clone()
        };
        let job = merge_job(&merge_facts(false, true), &no_commit);
        assert_eq!(shown(&job, true, &none), ["Commit"]);
        let squash = MergeOptions {
            squash: true,
            ..opts
        };
        let job = merge_job(&merge_facts(true, true), &squash);
        assert_eq!(shown(&job, true, &none), ["Commit", "SVN DCommit"]);

        let notice = job.end.notice.unwrap();
        assert_eq!(notice.hide_key, "MergeConflictsNeedsCommit");
        assert!(shows(&notice.when, false, "", &conflicts));
        assert!(!shows(&notice.when, false, "", &none));
        assert!(!shows(&notice.when, true, "", &conflicts));
        assert!(notice.text.starts_with("While merging, i.e. integrating"));
        assert_eq!(notice.text.split("\n\n").count(), 4);
        assert!(!notice.text.replace("\n\n", "").contains('\n'));
        assert!(notice.text.ends_with("See help for more information."));
        assert!(job.end.fail_if.is_none());
    }

    #[test]
    fn merge_after_close_and_history() {
        assert!(opens_abort(true, true));
        assert!(!opens_abort(true, false));
        assert!(!opens_abort(false, true));
        assert!(!opens_abort(false, false));
        assert_eq!(merge_history_message("  fix it \n", false), Some("fix it"));
        assert_eq!(merge_history_message("fix it", true), None);
        assert_eq!(merge_history_message("   ", false), None);
        assert_eq!(merge_history_message(AUTO_MESSAGE, false), None);
    }

    #[test]
    fn stash_rules() {
        assert_eq!(remembered_answer(6), Some(true));
        assert_eq!(remembered_answer(7), Some(false));
        for other in [0, 1, 2, 5, 8, 100] {
            assert_eq!(remembered_answer(other), None);
        }
        assert_eq!(see_changes_key(true), "StashPopShowConflictChanges");
        assert_eq!(see_changes_key(false), "StashPopShowChanges");

        let buttons = stash_save_buttons(std::path::Path::new("/w"), Some("abc".into()));
        let changed = Check::RefChanged {
            name: "refs/stash".into(),
            before: Some("abc".into()),
        };
        let job = ProgressJob {
            post_actions: buttons,
            ..switch_job(&switch_facts(false), &SwitchOptions::default())
        };
        assert_eq!(
            shown(&job, true, &Facts::of([(changed.clone(), true)])),
            ["Stash Pop", "Stash Apply"]
        );
        assert!(shown(&job, true, &Facts::of([(changed.clone(), false)])).is_empty());
        assert!(shown(&job, false, &Facts::of([(changed, true)])).is_empty());
        assert_eq!(job.post_actions[0].invocation.command, "stashpop");
        assert_eq!(job.post_actions[1].invocation.command, "stashapply");
    }

    #[test]
    fn a_new_branch_named_like_a_tag_asks() {
        assert!(tag_clash(Some("v1"), true));
        assert!(!tag_clash(Some("v1"), false));
        assert!(!tag_clash(None, true));
    }

    /// `main` has `f` changed in the working tree; `topic` changed `f` too.
    fn conflicting_checkout() -> (tempfile::TempDir, Git) {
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
        std::fs::write(dir.path().join("f"), "1\n").unwrap();
        git.run(["add", "f"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        git.run(["checkout", "-qb", "topic"]).unwrap();
        std::fs::write(dir.path().join("f"), "topic\n").unwrap();
        git.run(["commit", "-qam", "topic"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("f"), "local\n").unwrap();
        (dir, git)
    }

    #[test]
    fn a_merge_checkout_with_conflicts_is_a_failure() {
        let (_dir, git) = conflicting_checkout();
        let opts = SwitchOptions {
            version: "topic".into(),
            merge: true,
            ..Default::default()
        };
        let out = git.output(commands::switch(&opts)).unwrap();
        assert!(out.success(), "git exits 0 with conflicts");
        let (check, _) = switch_job(&switch_facts(false), &opts).end.fail_if.unwrap();
        assert!(!crate::progress::ends_ok(out.success(), check.eval(&git)));
    }
}
