//! `/command:pull` and `/command:fetch` — `CPullFetchDlg`, `CAppUtils::DoPull`
//! and `CAppUtils::DoFetch` (including "Launch Rebase After Fetch").

use std::cell::RefCell;
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::afterfetch::{
    Checks, PullRebase, after_fetch_upstream, pull_rebase, submodule_name_for_path,
};
use koopagit_core::commands::{self, PullFetchOptions, ResetType};
use koopagit_core::gitconfig::ConfigMap;
use koopagit_core::launcher::Invocation;
use koopagit_core::remote::{ALL_REMOTES, remote_choices};
use koopagit_core::settings::Settings;
use slint::ComponentHandle;

use crate::afterfetch::AfterFetch;
use crate::msgbox::Remembered;
use crate::progress::{EndRules, LocalAction, PostAction, ProgressJob, When};
use crate::refbrowse::PICK_REMOTE;
use crate::remote_util::{
    merged, prune_default_label, pull_url_from_clipboard, remote_branches_of, save, strings,
    tags_default_label, tri, wd_key,
};
use crate::{Context, DialogResult, PullFetchDialog, msgbox, spawn_launcher};

/// What OK decided.
struct Decision {
    job: ProgressJob,
    /// The rebase after a successful fetch.
    after: Option<AfterFetch>,
    /// A plain pull: its conflicts get the hint and "see changes".
    pull: bool,
}

/// `IDS_NEED_TO_RESOLVE_CONFLICTS_HINT`, shown once per failed pull with conflicts.
const CONFLICT_HINT: &str = "While merging, i.e. integrating changes of another (remote) branch into your local branch, a conflict in at least one file occurred. This means that you need to resolve this manually (i.e., you need to integrate your changes into a file which was also modified on another branch).\n\nAfter resolving all files, you need to perform a commit in order to complete the merge.\n\nIf you want to abort the merge, do a hard reset on HEAD or select abort merge on the context menu.\n\nSee help for more information.";

pub fn run_pull(ctx: &mut Context) -> DialogResult<i32> {
    run(ctx, false)
}

pub fn run_fetch(ctx: &mut Context) -> DialogResult<i32> {
    run(ctx, true)
}

fn rebase_in_progress(repo: &Repo) -> bool {
    let g = repo.git_dir();
    g.join("rebase-merge").exists() || g.join("rebase-apply").exists()
}

/// `branch.<cur>.rebase` / `pull.rebase` as TortoiseGit reads them; `None`
/// is a detached HEAD.
pub(crate) fn configured_pull_rebase(repo: &Repo, branch: Option<&str>) -> PullRebase {
    let cfg = repo.config_list();
    let branch_value = branch.and_then(|b| cfg.get(&format!("branch.{b}.rebase")));
    pull_rebase(branch_value, cfg.get("pull.rebase"), branch.is_none())
}

/// The parent's `submodule.<name>.branch` when the work tree is a submodule
/// registered there; the parent's config wins over its `.gitmodules`.
fn submodule_branch(repo: &Repo) -> Option<String> {
    let wd = repo.workdir();
    let parent = Repo::discover_as_file(wd).ok()?;
    let rel = wd.strip_prefix(parent.workdir()).ok()?;
    let rel = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if rel.is_empty() {
        return None;
    }
    let modules = parent
        .git()
        .run(["config", "-f", ".gitmodules", "--list", "-z"])
        .map(|out| ConfigMap::parse(&out))
        .unwrap_or_default();
    let cfg = parent.config_list();
    let name =
        submodule_name_for_path(&modules, &rel).or_else(|| submodule_name_for_path(&cfg, &rel))?;
    let key = format!("submodule.{name}.branch");
    cfg.non_empty(&key).or_else(|| modules.non_empty(&key))
}

/// Remote Branch's first value: the tracked branch, else the parent's
/// submodule branch, else the current branch (`CPullFetchDlg::Refresh`).
fn default_remote_branch(
    repo: &Repo,
    current: Option<&str>,
    tracked: Option<&(String, String)>,
) -> String {
    tracked
        .map(|t| t.1.clone())
        .or_else(|| submodule_branch(repo))
        .or_else(|| current.map(str::to_owned))
        .unwrap_or_default()
}

/// The "Reset" post button: the Reset dialog on the tracked branch, Hard.
fn reset_action(reset_rev: &str) -> PostAction {
    PostAction::local(
        "Reset",
        When::Success,
        LocalAction::Reset {
            rev: reset_rev.to_owned(),
            reset_type: ResetType::Hard,
        },
    )
}

/// The fetch's post buttons (`DoFetch`, AppUtils.cpp:2585-2622).
fn fetch_post_actions(
    launch: &dyn Fn(&str) -> Invocation,
    is_fetch: bool,
    rebase: bool,
    all_remotes: bool,
    bare: bool,
    reset_rev: &str,
) -> Vec<PostAction> {
    let mut post = vec![PostAction::on_failure(
        "Retry",
        launch(if is_fetch { "fetch" } else { "pull" }),
    )];
    if all_remotes {
        post.push(PostAction::on_failure("Show log", launch("log")));
    }
    post.push(PostAction::on_success("Show log", launch("log")));
    post.push(reset_action(reset_rev));
    post.push(PostAction::on_success("Fetch...", launch("fetch")));
    if !rebase && !bare {
        post.push(PostAction::on_success("Rebase...", launch("rebase")));
    }
    post.push(PostAction::on_success(
        "Switch/Checkout...",
        launch("switch"),
    ));
    post
}

/// A plain pull's post buttons (`DoPull`).
fn pull_post_actions(
    launch: &dyn Fn(&str) -> Invocation,
    old_head: Option<&str>,
    has_submodules: bool,
    workdir: &std::path::Path,
    reset_rev: &str,
) -> Vec<PostAction> {
    let mut reset = reset_action(reset_rev);
    reset.when = When::FailureWithout("CONFLICT");
    let mut post = vec![
        PostAction::launch(
            "Resolve...",
            When::FailureWith("CONFLICT"),
            launch("resolve"),
        ),
        PostAction::launch("Commit...", When::FailureWith("CONFLICT"), launch("commit")),
        PostAction::launch("Pull...", When::FailureWithout("CONFLICT"), launch("pull")),
        PostAction::launch(
            "Stash Save...",
            When::FailureWithout("CONFLICT"),
            launch("stashsave"),
        ),
        reset,
    ];
    if let Some(old) = old_head {
        post.push(PostAction::on_success(
            "Pulled Diff",
            launch("showcompare")
                .with("revision1", old)
                .with("revision2", "HEAD"),
        ));
        post.push(PostAction::on_success(
            "Pulled Log",
            launch("log").with("range", format!("{old}..HEAD")),
        ));
    }
    if has_submodules {
        post.push(PostAction::on_success(
            "Submodule Update...",
            launch("subupdate").with("bkpath", workdir.to_string_lossy().into_owned()),
        ));
    }
    post
}

fn run(ctx: &mut Context, is_fetch: bool) -> DialogResult<i32> {
    let repo = &ctx.repo;
    if !is_fetch && rebase_in_progress(repo) {
        msgbox::error(
            "KoopaGit",
            "A rebase is in progress. Finish or abort it before pulling.",
        );
        return Ok(1);
    }
    let caption = if is_fetch { "Fetch" } else { "Pull" };
    let dlg = PullFetchDialog::new()?;
    dlg.set_dialog_title(ctx.window_title(caption).into());
    dlg.set_is_fetch(is_fetch);

    let current = repo.current_branch()?;
    let tracked = current.as_deref().and_then(|b| repo.tracking_branch(b));
    let remotes = repo.remotes();
    let choices = if is_fetch {
        remote_choices(&remotes)
    } else {
        remotes.clone()
    };
    dlg.set_remotes(strings(&choices));
    let saved = ctx
        .settings
        .string(&wd_key(r"History\PullRemote", repo), "");
    let wanted = ctx
        .invocation
        .get("remote")
        .map(str::to_owned)
        .or_else(|| tracked.as_ref().map(|t| t.0.clone()))
        .or_else(|| (!saved.is_empty()).then_some(saved))
        .unwrap_or_default();
    let index = choices
        .iter()
        .position(|c| *c == wanted)
        .or_else(|| {
            // Fetch with several remotes: "- all -" is first; prefer a real remote.
            (choices.first().map(String::as_str) == Some(ALL_REMOTES)).then_some(1)
        })
        .unwrap_or(0);
    dlg.set_remote_index(index.min(choices.len().saturating_sub(1)) as i32);
    let url_history = ctx.settings.history(r"History\PullURLS", "url");
    dlg.set_url_items(strings(&url_history));

    let branch_history = ctx.settings.history(r"History\PullRemoteBranch", "br");
    let remote_branch = default_remote_branch(repo, current.as_deref(), tracked.as_ref());
    let named_fetch_all = ctx.settings.bool("NamedRemoteFetchAll", true);
    if is_fetch && named_fetch_all {
        dlg.set_remote_branch_enabled(false);
    } else {
        dlg.set_remote_branch(remote_branch.into());
    }
    let sel_remote = choices.get(index).cloned().unwrap_or_default();
    dlg.set_remote_branch_items(strings(&merged(
        branch_history,
        remote_branches_of(repo, &sel_remote),
    )));
    dlg.set_show_depth(repo.is_shallow());
    dlg.set_use_depth(repo.is_shallow());

    let opt_key = format!(
        r"{}_{}",
        wd_key(r"TortoiseProc\PullFetch", repo),
        if is_fetch { 0 } else { 1 }
    );
    dlg.set_ff_only(!is_fetch && ctx.settings.bool(&format!(r"{opt_key}\ffonly"), false));
    let pull_cfg = if is_fetch {
        PullRebase::Off
    } else {
        configured_pull_rebase(repo, current.as_deref())
    };
    let locked = pull_cfg != PullRebase::Off;
    dlg.set_rebase_locked(locked);
    dlg.set_rebase(locked || ctx.settings.bool(&format!(r"{opt_key}\rebase"), false));
    dlg.set_rebase_enabled(!repo.gix().is_bare());

    let update_defaults = {
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        let choices = choices.clone();
        move || {
            let Some(d) = weak.upgrade() else { return };
            let Ok(repo) = Repo::discover(&workdir) else {
                return;
            };
            let remote = choices
                .get(d.get_remote_index().max(0) as usize)
                .filter(|r| *r != ALL_REMOTES)
                .cloned()
                .unwrap_or_default();
            d.set_tags_default(tags_default_label(&repo, &remote).into());
            d.set_prune_default(prune_default_label(&repo, &remote).into());
            // A fetch from an arbitrary URL always names its branch.
            d.set_remote_branch_enabled(d.get_use_url() || !(is_fetch && named_fetch_all));
        }
    };
    update_defaults();
    dlg.on_remote_changed(update_defaults);
    {
        // `OnBnClickedButtonBrowseRef`: Browse References with the
        // remote-tracking branches (KoopaGit has no remote-ref picker).
        let weak = dlg.as_weak();
        let workdir = repo.workdir().to_owned();
        let choices = choices.clone();
        dlg.on_pick_remote_branch(move || {
            let Some(d) = weak.upgrade() else { return };
            if !d.get_remote_branch_enabled() {
                return;
            }
            let remote = choices
                .get(d.get_remote_index().max(0) as usize)
                .filter(|r| *r != ALL_REMOTES)
                .or_else(|| choices.iter().find(|r| *r != ALL_REMOTES))
                .cloned()
                .unwrap_or_default();
            let branch = d.get_remote_branch().trim().to_owned();
            let rev = if branch.is_empty() {
                format!("refs/remotes/{remote}")
            } else {
                format!("refs/remotes/{remote}/{branch}")
            };
            let inv = Invocation::new("refbrowse")
                .with_paths([workdir.clone()])
                .with("rev", rev)
                .with("pickkind", PICK_REMOTE.to_string());
            let weak = weak.clone();
            let choices = choices.clone();
            crate::pick::launcher_picker(inv, move |picked| {
                let Some(d) = weak.upgrade() else { return };
                if !d.get_remote_branch_enabled() {
                    return;
                }
                let Some((remote, branch)) = crate::pick::split_remote_ref(&picked) else {
                    return;
                };
                d.set_remote_branch(branch.into());
                if !d.get_use_url()
                    && let Some(i) = choices.iter().position(|c| *c == remote)
                {
                    d.set_remote_index(i as i32);
                    d.invoke_remote_changed();
                }
            });
        });
    }
    {
        // PullFetchDlg.cpp:391: a `git pull`/`git fetch` line on the
        // clipboard fills the URL and remote branch, else the history.
        let weak = dlg.as_weak();
        dlg.on_url_chosen(move || {
            let Some(d) = weak.upgrade() else { return };
            let commands = if is_fetch {
                ["git fetch", "git pull"]
            } else {
                ["git pull", "git fetch"]
            };
            match crate::clipboard::text().and_then(|t| pull_url_from_clipboard(&t, commands)) {
                Some((url, branch)) => {
                    d.set_url(url.into());
                    if let Some(b) = branch {
                        d.set_remote_branch(b.into());
                    }
                }
                None => {
                    if let Some(first) = url_history.first() {
                        d.set_url(first.into());
                    }
                }
            }
        });
    }

    {
        let workdir = repo.workdir().to_owned();
        dlg.on_manage(move || {
            spawn_launcher(
                &Invocation::new("settings")
                    .with_paths([workdir.clone()])
                    .with("page", "gitremote"),
            );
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

    let decision: Rc<RefCell<Option<Decision>>> = Rc::new(RefCell::new(None));
    let inputs = Rc::new(Inputs {
        reset_rev: tracked
            .as_ref()
            .map(|(r, b)| format!("remotes/{r}/{b}"))
            .unwrap_or_default(),
        bare: repo.gix().is_bare(),
        pull_cfg,
        workdir: repo.workdir().to_owned(),
        title: ctx.window_title(caption),
        choices,
        tracked,
        old_head: repo.head_id()?,
        has_submodules: repo.workdir().join(".gitmodules").exists(),
        named_fetch_all,
        verbose: ctx.settings.bool("FetchVerbose", true),
        opt_key,
        settings: RefCell::new(ctx.settings.clone()),
        is_fetch,
    });
    {
        let weak = dlg.as_weak();
        let decision = decision.clone();
        let inputs = inputs.clone();
        dlg.on_ok(move || {
            if let Some(d) = weak.upgrade()
                && let Some(dec) = on_ok(&d, &inputs)
            {
                *decision.borrow_mut() = Some(dec);
                let _ = d.hide();
            }
        });
    }
    dlg.on_notice_clicked(|_| {});

    crate::window::prepare(&dlg);
    dlg.run()?;
    let Some(dec) = decision.borrow_mut().take() else {
        return Ok(1);
    };
    let (after, pull) = (dec.after, dec.pull);
    // `m_PostExecCallback`: runs in the window's event loop before its post buttons show.
    let ended = crate::progress::run_then(dec.job, move |ok, output| {
        if ok {
            if let Some(a) = after {
                crate::afterfetch::run(a, |_| {});
            }
        } else if pull && output.contains("CONFLICT") {
            msgbox::ask_remembered(
                Remembered {
                    key: "MergeConflictsNeedsCommit",
                    text: CONFLICT_HINT,
                    buttons: &["OK"],
                    values: &[1],
                    default: 0,
                },
                |_| {},
            );
        }
    })?;
    if pull && !ended.ok && !ended.post_clicked && ended.output.contains("CONFLICT") {
        let ask = msgbox::ask_default("KoopaGit", "Do you want to see changes?", &["Yes", "No"], 0);
        if ask == Some(0) {
            spawn_launcher(&Invocation::new("repostatus").with_paths([ctx.repo.workdir()]));
        }
    }
    Ok(if ended.ok { 0 } else { 1 })
}

struct Inputs {
    /// `remotes/<remote>/<branch>` of the tracked branch, for "Reset".
    reset_rev: String,
    bare: bool,
    pull_cfg: PullRebase,
    workdir: std::path::PathBuf,
    title: String,
    choices: Vec<String>,
    tracked: Option<(String, String)>,
    old_head: Option<String>,
    has_submodules: bool,
    named_fetch_all: bool,
    verbose: bool,
    opt_key: String,
    settings: RefCell<Settings>,
    is_fetch: bool,
}

fn error(d: &PullFetchDialog, text: &str) {
    d.set_notice_text(text.into());
    d.set_notice_buttons(strings::<&str>(&[]));
    d.set_notice_error(true);
}

/// `CPullFetchDlg::OnBnClickedOk` and building the git command.
fn on_ok(d: &PullFetchDialog, i: &Inputs) -> Option<Decision> {
    let repo = Repo::discover(&i.workdir).ok()?;
    let use_url = d.get_use_url();
    let choice = i
        .choices
        .get(d.get_remote_index().max(0) as usize)
        .cloned()
        .unwrap_or_default();
    let remote = if use_url {
        d.get_url().trim().to_owned()
    } else {
        choice.clone()
    };
    if remote.is_empty() {
        error(
            d,
            if use_url {
                "Remote URL must not be empty."
            } else {
                "Remote name must not be empty."
            },
        );
        return None;
    }
    let all_remotes = i.is_fetch && !use_url && remote == ALL_REMOTES;
    let typed_branch = d.get_remote_branch().trim().to_owned();
    let rebase = d.get_rebase() && !use_url;
    if !i.is_fetch && rebase && typed_branch.is_empty() {
        error(d, "You asked to pull, but did not specify a remote branch.");
        return None;
    }
    // With a named remote, an empty branch lets git use the configured refspecs
    // and update the tracking refs.
    let mut remote_branch = typed_branch.clone();
    if !use_url && i.named_fetch_all {
        let is_tracked = i
            .tracked
            .as_ref()
            .is_some_and(|(r, b)| *r == remote && *b == typed_branch);
        if i.is_fetch || is_tracked {
            remote_branch.clear();
        }
    }
    let depth = if d.get_show_depth() && d.get_use_depth() {
        match d.get_depth().trim().parse::<u32>() {
            Ok(n) => Some(n),
            Err(_) => {
                error(d, "Depth must be a number.");
                return None;
            }
        }
    } else {
        None
    };

    {
        let mut s = i.settings.borrow_mut();
        if use_url {
            s.push_history(r"History\PullURLS", "url", &remote, 25);
        } else {
            s.set(&wd_key(r"History\PullRemote", &repo), &remote);
        }
        s.push_history(r"History\PullRemoteBranch", "br", &typed_branch, 25);
        s.set_bool(&format!(r"{}\ffonly", i.opt_key), d.get_ff_only());
        s.set_bool(&format!(r"{}\rebase", i.opt_key), d.get_rebase());
        save(&mut s);
    }

    let o = PullFetchOptions {
        remote: remote.clone(),
        remote_branch: remote_branch.clone(),
        squash: d.get_squash(),
        no_commit: d.get_no_commit(),
        no_ff: d.get_no_ff(),
        ff_only: d.get_ff_only(),
        depth,
        tags: tri(d.get_tags()),
        prune: tri(d.get_prune()),
        allow_unrelated_histories: false,
        all_remotes,
        verbose: i.verbose,
    };
    let launch = |c: &str| Invocation::new(c).with_paths([i.workdir.clone()]);
    let fetch_like = i.is_fetch || rebase;
    let (cmd, post) = if fetch_like {
        let post = fetch_post_actions(
            &launch,
            i.is_fetch,
            rebase,
            all_remotes,
            i.bare,
            &i.reset_rev,
        );
        (commands::fetch(&o), post)
    } else {
        let post = pull_post_actions(
            &launch,
            i.old_head.as_deref(),
            i.has_submodules,
            &i.workdir,
            &i.reset_rev,
        );
        (commands::pull(&o), post)
    };
    // `DoPull`: a configured pull.rebase gives `runRebase = 2`, the checkbox 1.
    let after = rebase.then(|| {
        let configured = !i.is_fetch && i.pull_cfg != PullRebase::Off;
        let tracked = i.tracked.as_ref().map(|(r, b)| (r.as_str(), b.as_str()));
        let upstream = after_fetch_upstream(&remote, !use_url, &remote_branch, tracked);
        AfterFetch {
            workdir: i.workdir.clone(),
            old_hash: upstream.as_deref().and_then(|u| repo.resolve_commit(u)),
            upstream,
            checks: if configured {
                Checks::None
            } else {
                Checks::PullFetch
            },
            autostart: configured,
            preserve_merges: configured && i.pull_cfg == PullRebase::Merges,
        }
    });
    Some(Decision {
        job: ProgressJob {
            end: EndRules::default(),
            prepare: None,
            title: i.title.clone(),
            git: repo.git(),
            commands: vec![cmd],
            post_actions: post,
            close_on_end: crate::progress::default_close_on_end(),
        },
        after,
        pull: !fetch_like,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::git_cli::Git;

    fn launch(c: &str) -> Invocation {
        Invocation::new(c)
    }

    /// The labels a run that ended `ok` with `output` shows.
    fn shown(post: &[PostAction], ok: bool, output: &str) -> Vec<String> {
        post.iter()
            .filter(|a| a.when.matches(ok, output))
            .map(|a| a.label.clone())
            .collect()
    }

    #[test]
    fn fetch_post_buttons() {
        let post = fetch_post_actions(&launch, true, false, false, false, "remotes/origin/main");
        assert_eq!(
            shown(&post, true, ""),
            [
                "Show log",
                "Reset",
                "Fetch...",
                "Rebase...",
                "Switch/Checkout..."
            ]
        );
        assert_eq!(shown(&post, false, ""), ["Retry"]);
        let reset = post.iter().find(|a| a.label == "Reset").unwrap();
        assert_eq!(
            reset.local,
            Some(LocalAction::Reset {
                rev: "remotes/origin/main".into(),
                reset_type: ResetType::Hard
            })
        );
        // A fetch that rebases keeps its buttons but "Rebase...".
        let rebase = fetch_post_actions(&launch, true, true, false, false, "");
        assert_eq!(
            shown(&rebase, true, ""),
            ["Show log", "Reset", "Fetch...", "Switch/Checkout..."]
        );
        let bare = fetch_post_actions(&launch, true, false, false, true, "");
        assert!(!shown(&bare, true, "").contains(&"Rebase...".to_owned()));
        let all = fetch_post_actions(&launch, true, false, true, false, "");
        assert_eq!(shown(&all, false, ""), ["Retry", "Show log"]);
        // A pull turned into fetch + rebase retries the pull.
        let pull = fetch_post_actions(&launch, false, true, false, false, "");
        assert_eq!(pull[0].invocation.command, "pull");
    }

    #[test]
    fn pull_failure_buttons() {
        let post = pull_post_actions(&launch, Some("abc"), false, Path::new("/w"), "");
        assert_eq!(
            shown(&post, false, "fatal: unable to access"),
            ["Pull...", "Stash Save...", "Reset"]
        );
        assert_eq!(
            shown(&post, false, "CONFLICT (content): Merge conflict in a"),
            ["Resolve...", "Commit..."]
        );
        assert_eq!(shown(&post, true, ""), ["Pulled Diff", "Pulled Log"]);
    }

    use std::path::Path;

    fn init(path: &Path) -> Git {
        let git = Git::new(path);
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(path.join("a"), "a").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "a"]).unwrap();
        git
    }

    #[test]
    fn submodule_default_remote_branch() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        let top = dir.path().join("top");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&top).unwrap();
        init(&lib);
        let tg = init(&top);
        tg.run([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            lib.to_str().unwrap(),
            "libs/lib",
        ])
        .unwrap();
        let sub = Repo::discover(top.join("libs/lib")).unwrap();
        // The clone tracks origin/main: the tracked branch comes first.
        let tracked = sub.tracking_branch("main");
        assert_eq!(
            default_remote_branch(&sub, Some("main"), tracked.as_ref()),
            "main"
        );
        // No tracking: the current branch, until the parent names a branch.
        assert_eq!(default_remote_branch(&sub, Some("main"), None), "main");
        tg.run([
            "config",
            "-f",
            ".gitmodules",
            "submodule.libs/lib.branch",
            "dev",
        ])
        .unwrap();
        assert_eq!(default_remote_branch(&sub, Some("main"), None), "dev");
        // The parent's own config wins over its .gitmodules.
        tg.run(["config", "submodule.libs/lib.branch", "stable"])
            .unwrap();
        assert_eq!(default_remote_branch(&sub, Some("main"), None), "stable");
        // A repository that is no submodule.
        let plain = Repo::discover(&top).unwrap();
        assert_eq!(default_remote_branch(&plain, Some("main"), None), "main");
    }

    #[test]
    fn configured_pull_rebase_reads_branch_then_pull() {
        let dir = tempfile::tempdir().unwrap();
        let git = init(dir.path());
        let repo = Repo::discover(dir.path()).unwrap();
        assert_eq!(configured_pull_rebase(&repo, Some("main")), PullRebase::Off);
        git.run(["config", "pull.rebase", "merges"]).unwrap();
        assert_eq!(
            configured_pull_rebase(&repo, Some("main")),
            PullRebase::Merges
        );
        assert_eq!(configured_pull_rebase(&repo, None), PullRebase::Off);
        git.run(["config", "branch.main.rebase", "interactive"])
            .unwrap();
        assert_eq!(configured_pull_rebase(&repo, Some("main")), PullRebase::Off);
    }
}
