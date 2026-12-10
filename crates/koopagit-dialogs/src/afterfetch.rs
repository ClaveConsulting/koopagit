//! The questions after a fetch, then Merge or the Rebase dialog: the post-exec
//! callback of `CAppUtils::DoFetch` and `CSyncDlg::FetchComplete`. The
//! Pull/Fetch dialog and Sync both call [`run`] inside their event loop.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::afterfetch::{Answer, Checks, Facts, Question, Step, next_step};
use koopagit_core::launcher::{CloseOnEnd, Invocation};

use crate::msgbox::{Remembered, ask_remembered};
use crate::progress::{PostAction, ProgressJob, When};
use crate::spawn_launcher;

/// What the fetch leaves for the flow.
#[derive(Debug, Clone)]
pub struct AfterFetch {
    pub workdir: PathBuf,
    /// The ref to rebase onto; `None` opens Rebase without one.
    pub upstream: Option<String>,
    /// The upstream's hash before the fetch, when it was known.
    pub old_hash: Option<String>,
    pub checks: Checks,
    /// Start the rebase at once (a configured `pull.rebase`).
    pub autostart: bool,
    pub preserve_merges: bool,
}

/// HEAD, the upstream's new hash and the two ancestry results.
pub fn read_facts(repo: &Repo, upstream: Option<&str>, old_hash: Option<&str>) -> Facts {
    let head = repo.head_id().ok().flatten();
    let new_hash = upstream.and_then(|u| repo.resolve_commit(u));
    let ancestor = |a: &str, b: &str| repo.is_ancestor(a, b).unwrap_or(false);
    let (upstream_in_head, head_in_upstream) = match (&new_hash, &head) {
        (Some(u), Some(h)) => (ancestor(u, h), ancestor(h, u)),
        _ => (false, false),
    };
    Facts {
        upstream: upstream.map(str::to_owned),
        head,
        old_hash: old_hash.map(str::to_owned),
        new_hash,
        upstream_in_head,
        head_in_upstream,
    }
}

/// `/command:rebase` as `RebaseAfterFetch` opens it.
pub fn rebase_invocation(
    workdir: &Path,
    upstream: Option<&str>,
    autostart: bool,
    preserve_merges: bool,
) -> Invocation {
    let mut inv = Invocation::new("rebase").with_paths([workdir.to_owned()]);
    if let Some(u) = upstream {
        inv = inv.with("upstream", u);
    }
    inv = inv.with_switch("afterfetch");
    if autostart {
        inv = inv.with_switch("autostart");
    }
    if preserve_merges {
        inv = inv.with_switch("preservemerges");
    }
    inv
}

/// The "Merge" answer: `git merge --ff-only -- <upstream>`, closing when there
/// are no errors; a conflict offers "Resolve...", which opens Commit.
pub fn merge_job(workdir: &Path, upstream: &str) -> ProgressJob {
    ProgressJob {
        prepare: None,
        title: "Merge".to_owned(),
        git: koopagit_core::git_cli::Git::new(workdir),
        commands: vec![vec![
            "merge".into(),
            "--ff-only".into(),
            "--".into(),
            upstream.to_owned(),
        ]],
        post_actions: vec![PostAction {
            label: "Resolve...".into(),
            when: When::FailureWith("CONFLICT"),
            invocation: Invocation::new("commit").with_paths([workdir.to_owned()]),
            git: Vec::new(),
            prepare: None,
        }],
        close_on_end: CloseOnEnd::IfNoErrors,
    }
}

type OnEnd = Box<dyn FnOnce(Step)>;

struct Flow {
    a: AfterFetch,
    facts: Facts,
    answers: RefCell<Vec<(Question, Option<Answer>)>>,
    on_end: RefCell<Option<OnEnd>>,
}

/// Runs the flow; call it inside a running event loop. `on_end` gets the last
/// step: for `Merge` once the merge's git has ended.
pub fn run(a: AfterFetch, on_end: impl FnOnce(Step) + 'static) {
    let facts = match Repo::discover(&a.workdir) {
        Ok(repo) => read_facts(&repo, a.upstream.as_deref(), a.old_hash.as_deref()),
        Err(_) => Facts {
            upstream: a.upstream.clone(),
            ..Facts::default()
        },
    };
    let flow = Rc::new(Flow {
        a,
        facts,
        answers: RefCell::new(Vec::new()),
        on_end: RefCell::new(Some(Box::new(on_end))),
    });
    advance(flow);
}

fn end(flow: &Flow, step: Step) {
    if let Some(f) = flow.on_end.borrow_mut().take() {
        f(step);
    }
}

fn advance(flow: Rc<Flow>) {
    let step = next_step(flow.a.checks, &flow.facts, &flow.answers.borrow());
    match step {
        Step::Ask(q) => {
            let next = flow.clone();
            ask_remembered(
                Remembered {
                    key: q.key(),
                    text: q.text(),
                    buttons: q.buttons(),
                    values: q.values(),
                    default: q.default_button(),
                },
                move |button| {
                    next.answers.borrow_mut().push((q, Some(q.answer(button))));
                    advance(next);
                },
            );
        }
        Step::Merge => {
            let upstream = flow.a.upstream.clone().unwrap_or_default();
            let done = flow.clone();
            match crate::progress::start(merge_job(&flow.a.workdir, &upstream), move |_| {
                end(&done, Step::Merge)
            }) {
                Ok(p) => crate::keep_alive(p),
                Err(e) => {
                    eprintln!("koopagit: {e}");
                    end(&flow, Step::Merge);
                }
            }
        }
        Step::Rebase => {
            spawn_launcher(&rebase_invocation(
                &flow.a.workdir,
                flow.a.upstream.as_deref(),
                flow.a.autostart,
                flow.a.preserve_merges,
            ));
            end(&flow, Step::Rebase);
        }
        Step::Stop | Step::ShowIncoming => end(&flow, step),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::git_cli::Git;

    #[test]
    fn rebase_launcher_arguments() {
        let wd = Path::new("/w");
        let args = |inv: Invocation| inv.to_args();
        assert_eq!(
            args(rebase_invocation(
                wd,
                Some("remotes/origin/main"),
                false,
                false
            )),
            args(
                Invocation::new("rebase")
                    .with_paths([wd.to_owned()])
                    .with("upstream", "remotes/origin/main")
                    .with_switch("afterfetch")
            )
        );
        let auto = rebase_invocation(wd, Some("FETCH_HEAD"), true, true);
        assert!(auto.has("autostart") && auto.has("preservemerges") && auto.has("afterfetch"));
        assert_eq!(auto.get("upstream"), Some("FETCH_HEAD"));
        let none = rebase_invocation(wd, None, true, false);
        assert_eq!(none.get("upstream"), None);
        assert!(none.has("autostart") && !none.has("preservemerges"));
    }

    #[test]
    fn merge_job_is_ff_only() {
        let job = merge_job(Path::new("/w"), "remotes/origin/main");
        assert_eq!(
            job.commands,
            [vec!["merge", "--ff-only", "--", "remotes/origin/main"]]
        );
        assert_eq!(job.close_on_end, CloseOnEnd::IfNoErrors);
        assert_eq!(job.post_actions[0].when, When::FailureWith("CONFLICT"));
        assert_eq!(job.post_actions[0].invocation.command, "commit");
    }

    #[test]
    fn facts_from_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(dir.path().join("a"), "a").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "a"]).unwrap();
        git.run(["update-ref", "refs/remotes/origin/main", "HEAD"])
            .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let head = repo.head_id().unwrap();
        let f = read_facts(&repo, Some("remotes/origin/main"), head.as_deref());
        assert_eq!(f.new_hash, head);
        assert!(f.upstream_in_head && f.head_in_upstream);
        std::fs::write(dir.path().join("b"), "b").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "b"]).unwrap();
        let f = read_facts(&repo, Some("remotes/origin/main"), None);
        assert!(f.upstream_in_head && !f.head_in_upstream);
        assert_eq!(
            next_step(Checks::PullFetch, &f, &[]),
            Step::Ask(Question::UpToDate)
        );
        let f = read_facts(&repo, Some("remotes/origin/missing"), None);
        assert_eq!(f.new_hash, None);
        assert!(!f.upstream_in_head && !f.head_in_upstream);
    }
}
