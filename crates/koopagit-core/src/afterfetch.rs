//! What happens after a fetch: `CAppUtils::DoFetch`'s post-exec checks,
//! `CSyncDlg::FetchComplete`, `RebaseAfterFetch`, and the remembered
//! answers of `CMessageBox::ShowCheck`. No git, no settings and no UI.

use crate::gitconfig::{ConfigMap, parse_bool};

/// Whether `pull.rebase` / `branch.<name>.rebase` asks Pull to rebase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullRebase {
    Off,
    On,
    /// `merges`: rebase with "Preserve merges".
    Merges,
}

/// TortoiseGit's reading of the rebase config (`CPullFetchDlg::OnInitDialog`).
/// A set `branch_value` decides alone; `pull_value` counts only when it is
/// unset. A detached HEAD never rebases.
pub fn pull_rebase(
    branch_value: Option<&str>,
    pull_value: Option<&str>,
    detached: bool,
) -> PullRebase {
    if detached {
        return PullRebase::Off;
    }
    let Some(v) = branch_value.or(pull_value) else {
        return PullRebase::Off;
    };
    let v = v.trim();
    if v.eq_ignore_ascii_case("merges") {
        PullRebase::Merges
    } else if v.is_empty() || parse_bool(v) == Some(true) {
        PullRebase::On
    } else {
        PullRebase::Off
    }
}

/// The upstream to rebase onto after a fetch. `tracked` is the current
/// branch's `(remote, branch)`.
pub fn after_fetch_upstream(
    remote: &str,
    is_named: bool,
    branch: &str,
    tracked: Option<(&str, &str)>,
) -> Option<String> {
    if !is_named {
        return Some("FETCH_HEAD".to_owned());
    }
    if !branch.is_empty() {
        return Some(format!("remotes/{remote}/{branch}"));
    }
    match tracked {
        Some((r, b)) if r == remote && !b.is_empty() => Some(format!("remotes/{remote}/{b}")),
        _ => None,
    }
}

/// Which questions run before the Rebase dialog opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    /// The Pull/Fetch dialog's checkbox (`DoFetch` with `runRebase == 1`).
    PullFetch,
    /// Sync's "Fetch & Rebase" (`CSyncDlg::FetchComplete`).
    Sync,
    /// A configured `pull.rebase`: straight to the rebase.
    None,
}

/// What the flow knows after the fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub upstream: Option<String>,
    pub head: Option<String>,
    /// The upstream's hash before the fetch, when it was known.
    pub old_hash: Option<String>,
    pub new_hash: Option<String>,
    /// The upstream is an ancestor of HEAD, or equal to it.
    pub upstream_in_head: bool,
    /// HEAD is an ancestor of the upstream, or equal to it.
    pub head_in_upstream: bool,
}

/// A question of the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    UpToDate,
    Unchanged,
    FastForward,
}

/// An answer to a [`Question`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    Merge,
    Rebase,
    Abort,
}

const YES_NO: [Answer; 2] = [Answer::Yes, Answer::No];
const FAST_FORWARD: [Answer; 3] = [Answer::Merge, Answer::Rebase, Answer::Abort];

impl Question {
    /// The settings key its "Don't show this message again" answer is stored under.
    pub fn key(self) -> &'static str {
        match self {
            Question::UpToDate => "OpenRebaseRemoteBranchEqualsHEAD",
            Question::Unchanged => "OpenRebaseRemoteBranchUnchanged",
            Question::FastForward => "OpenRebaseRemoteBranchFastForwards",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Question::UpToDate => {
                "Current branch is up to date or newer than the fetched branch. Open rebase anyway?"
            }
            Question::Unchanged => {
                "The remote branch has not changed.\n\nOpen the rebase dialog anyway?"
            }
            Question::FastForward => {
                "The fetched branch fast-forwards upon the current branch.\n\nMerge or open the rebase dialog anyway?"
            }
        }
    }

    /// Button captions, with their access keys.
    pub fn buttons(self) -> &'static [&'static str] {
        match self {
            Question::UpToDate | Question::Unchanged => &["&Yes", "&No"],
            Question::FastForward => &["&Merge", "&Rebase", "A&bort"],
        }
    }

    /// The 0-based button Enter answers: No, or Rebase.
    pub fn default_button(self) -> usize {
        1
    }

    fn answers(self) -> &'static [Answer] {
        match self {
            Question::UpToDate | Question::Unchanged => &YES_NO,
            Question::FastForward => &FAST_FORWARD,
        }
    }

    /// The value TortoiseGit stores for each button: `IDYES`/`IDNO`, or 1 to 3.
    pub fn values(self) -> &'static [u32] {
        match self {
            Question::UpToDate | Question::Unchanged => &[6, 7],
            Question::FastForward => &[1, 2, 3],
        }
    }

    /// The answer of a clicked button; a closed box is No, or Abort.
    pub fn answer(self, button: Option<usize>) -> Answer {
        match button.and_then(|i| self.answers().get(i)) {
            Some(a) => *a,
            None => *self.answers().last().unwrap_or(&Answer::No),
        }
    }

    /// The button index of `answer`.
    pub fn button_of(self, answer: Answer) -> Option<usize> {
        self.answers().iter().position(|a| *a == answer)
    }
}

/// What the flow does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Ask(Question),
    /// `git merge --ff-only -- <upstream>`.
    Merge,
    /// Open the Rebase dialog.
    Rebase,
    Stop,
    /// Sync: show the In Commits of the upstream.
    ShowIncoming,
}

/// The next step, given the answers so far (`None` = the box was closed).
pub fn next_step(checks: Checks, facts: &Facts, answers: &[(Question, Option<Answer>)]) -> Step {
    if facts.upstream.is_none() {
        return Step::Rebase;
    }
    let known_and_unchanged =
        facts.old_hash.is_some() && facts.new_hash.is_some() && facts.old_hash == facts.new_hash;
    let questions: Vec<Question> = match checks {
        Checks::None => return Step::Rebase,
        Checks::PullFetch => {
            let mut q = Vec::new();
            if facts.upstream_in_head {
                q.push(Question::UpToDate);
            }
            if known_and_unchanged && facts.new_hash == facts.head {
                q.push(Question::Unchanged);
            }
            q
        }
        Checks::Sync => {
            if known_and_unchanged {
                vec![Question::Unchanged]
            } else {
                Vec::new()
            }
        }
    };
    let answer_of = |q: Question| {
        answers
            .iter()
            .find(|(asked, _)| *asked == q)
            .map(|(_, a)| a.unwrap_or_else(|| q.answer(None)))
    };
    for q in questions {
        match answer_of(q) {
            None => return Step::Ask(q),
            Some(Answer::Yes) => {}
            Some(_) if checks == Checks::Sync => return Step::ShowIncoming,
            Some(_) => return Step::Stop,
        }
    }
    if facts.head_in_upstream {
        match answer_of(Question::FastForward) {
            None => return Step::Ask(Question::FastForward),
            Some(Answer::Merge) => return Step::Merge,
            Some(Answer::Rebase) => {}
            Some(_) => return Step::Stop,
        }
    }
    Step::Rebase
}

/// The remembered answer of `question`; 0 means nothing is stored.
pub fn stored_answer(question: Question, value: u32) -> Option<Answer> {
    let i = question.values().iter().position(|v| *v == value)?;
    question.answers().get(i).copied()
}

/// The value stored for `answer` of `question` (0 when it is not one of its answers).
pub fn stored_value(question: Question, answer: Answer) -> u32 {
    question
        .button_of(answer)
        .and_then(|i| question.values().get(i).copied())
        .unwrap_or(0)
}

/// Whether "Do you really want to push all local branches?" was answered for good.
pub fn push_all_branches_stored(value: u32) -> bool {
    value == 6
}

/// What a ticked box stores: always `IDYES`, whatever the answer (`PushDlg.cpp:426-430`).
pub fn push_all_branches_store(checked: bool, _answer: Option<Answer>) -> Option<u32> {
    checked.then_some(6)
}

/// The submodule name whose `submodule.<name>.path` is `path` (relative to
/// the superproject, `/`-separated), in a parsed `git config --list -z`.
pub fn submodule_name_for_path<'a>(entries: &'a ConfigMap, path: &str) -> Option<&'a str> {
    let path = path.trim_end_matches('/');
    entries.entries().find_map(|(k, v)| {
        let name = k.strip_prefix("submodule.")?.strip_suffix(".path")?;
        (v.trim_end_matches('/') == path).then_some(name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_rebase_values() {
        use PullRebase::*;
        assert_eq!(pull_rebase(Some("false"), Some("true"), false), Off);
        assert_eq!(pull_rebase(Some("true"), Some("false"), false), On);
        assert_eq!(pull_rebase(None, Some("true"), false), On);
        assert_eq!(pull_rebase(None, None, false), Off);
        assert_eq!(pull_rebase(None, Some("merges"), false), Merges);
        assert_eq!(pull_rebase(Some("Merges"), None, false), Merges);
        for v in ["yes", "on", "1", "TRUE", "Yes", ""] {
            assert_eq!(pull_rebase(Some(v), None, false), On, "{v:?}");
        }
        for v in ["preserve", "interactive", "false", "no", "0", "off", "x"] {
            assert_eq!(pull_rebase(Some(v), Some("true"), false), Off, "{v:?}");
        }
        assert_eq!(pull_rebase(Some("true"), Some("true"), true), Off);
    }

    #[test]
    fn upstream_after_fetch() {
        assert_eq!(
            after_fetch_upstream("https://x/r.git", false, "main", None).as_deref(),
            Some("FETCH_HEAD")
        );
        assert_eq!(
            after_fetch_upstream("origin", true, "dev", Some(("origin", "main"))).as_deref(),
            Some("remotes/origin/dev")
        );
        assert_eq!(
            after_fetch_upstream("origin", true, "", Some(("origin", "main"))).as_deref(),
            Some("remotes/origin/main")
        );
        assert_eq!(
            after_fetch_upstream("origin", true, "", Some(("other", "main"))),
            None
        );
        assert_eq!(after_fetch_upstream("origin", true, "", None), None);
    }

    fn facts(
        head: &str,
        old: Option<&str>,
        new: &str,
        up_in_head: bool,
        head_in_up: bool,
    ) -> Facts {
        Facts {
            upstream: Some("remotes/origin/main".into()),
            head: Some(head.into()),
            old_hash: old.map(Into::into),
            new_hash: Some(new.into()),
            upstream_in_head: up_in_head,
            head_in_upstream: head_in_up,
        }
    }

    use Answer::*;
    use Question::*;

    #[test]
    fn pull_fetch_flow() {
        let c = Checks::PullFetch;
        // HEAD equals the upstream, unchanged by the fetch: all three questions in order.
        let eq = facts("a", Some("a"), "a", true, true);
        assert_eq!(next_step(c, &eq, &[]), Step::Ask(UpToDate));
        assert_eq!(
            next_step(c, &eq, &[(UpToDate, Some(Yes))]),
            Step::Ask(Unchanged)
        );
        let both = [(UpToDate, Some(Yes)), (Unchanged, Some(Yes))];
        assert_eq!(next_step(c, &eq, &both), Step::Ask(FastForward));
        let ff = |a| [both[0], both[1], (FastForward, a)];
        assert_eq!(next_step(c, &eq, &ff(Some(Merge))), Step::Merge);
        assert_eq!(next_step(c, &eq, &ff(Some(Rebase))), Step::Rebase);
        assert_eq!(next_step(c, &eq, &ff(Some(Abort))), Step::Stop);
        assert_eq!(next_step(c, &eq, &ff(None)), Step::Stop);
        // No, or a closed box, at each Yes/No question.
        assert_eq!(next_step(c, &eq, &[(UpToDate, Some(No))]), Step::Stop);
        assert_eq!(next_step(c, &eq, &[(UpToDate, None)]), Step::Stop);
        assert_eq!(
            next_step(c, &eq, &[(UpToDate, Some(Yes)), (Unchanged, Some(No))]),
            Step::Stop
        );
        // The upstream is behind HEAD.
        let behind = facts("h", Some("u0"), "u", true, false);
        assert_eq!(next_step(c, &behind, &[]), Step::Ask(UpToDate));
        assert_eq!(
            next_step(c, &behind, &[(UpToDate, Some(Yes))]),
            Step::Rebase
        );
        // A fast-forward.
        let fwd = facts("h", Some("u0"), "u", false, true);
        assert_eq!(next_step(c, &fwd, &[]), Step::Ask(FastForward));
        // Diverged: straight to the rebase.
        let div = facts("h", Some("u0"), "u", false, false);
        assert_eq!(next_step(c, &div, &[]), Step::Rebase);
        // Unchanged but not equal to HEAD: no unchanged question for the dialog.
        let same = facts("h", Some("u"), "u", false, false);
        assert_eq!(next_step(c, &same, &[]), Step::Rebase);
        // An unknown old hash is never "unchanged".
        let unknown = facts("a", None, "a", true, true);
        assert_eq!(
            next_step(c, &unknown, &[(UpToDate, Some(Yes))]),
            Step::Ask(FastForward)
        );
    }

    #[test]
    fn sync_flow() {
        let c = Checks::Sync;
        // HEAD equal to the upstream: no up-to-date question.
        let eq = facts("a", Some("a"), "a", true, true);
        assert_eq!(next_step(c, &eq, &[]), Step::Ask(Unchanged));
        assert_eq!(
            next_step(c, &eq, &[(Unchanged, Some(No))]),
            Step::ShowIncoming
        );
        assert_eq!(next_step(c, &eq, &[(Unchanged, None)]), Step::ShowIncoming);
        assert_eq!(
            next_step(c, &eq, &[(Unchanged, Some(Yes))]),
            Step::Ask(FastForward)
        );
        // Unchanged, HEAD not compared.
        let same = facts("h", Some("u"), "u", false, false);
        assert_eq!(next_step(c, &same, &[]), Step::Ask(Unchanged));
        let behind = facts("h", Some("u0"), "u", true, false);
        assert_eq!(next_step(c, &behind, &[]), Step::Rebase);
        let fwd = facts("h", Some("u0"), "u", false, true);
        assert_eq!(
            next_step(c, &fwd, &[(FastForward, Some(Merge))]),
            Step::Merge
        );
    }

    #[test]
    fn no_checks_or_no_upstream() {
        let eq = facts("a", Some("a"), "a", true, true);
        assert_eq!(next_step(Checks::None, &eq, &[]), Step::Rebase);
        let none = Facts {
            upstream: None,
            ..eq.clone()
        };
        assert_eq!(next_step(Checks::PullFetch, &none, &[]), Step::Rebase);
        assert_eq!(next_step(Checks::Sync, &none, &[]), Step::Rebase);
    }

    #[test]
    fn questions_and_answers() {
        assert_eq!(UpToDate.key(), "OpenRebaseRemoteBranchEqualsHEAD");
        assert_eq!(Unchanged.key(), "OpenRebaseRemoteBranchUnchanged");
        assert_eq!(FastForward.key(), "OpenRebaseRemoteBranchFastForwards");
        assert_eq!(FastForward.buttons(), ["&Merge", "&Rebase", "A&bort"]);
        assert_eq!(UpToDate.default_button(), 1);
        assert_eq!(FastForward.default_button(), 1);
        assert_eq!(UpToDate.answer(Some(0)), Yes);
        assert_eq!(UpToDate.answer(None), No);
        assert_eq!(FastForward.answer(Some(1)), Rebase);
        assert_eq!(FastForward.answer(None), Abort);
    }

    #[test]
    fn stored_values() {
        assert_eq!(stored_answer(UpToDate, 6), Some(Yes));
        assert_eq!(stored_answer(Unchanged, 7), Some(No));
        assert_eq!(stored_answer(FastForward, 1), Some(Merge));
        assert_eq!(stored_answer(FastForward, 2), Some(Rebase));
        assert_eq!(stored_answer(FastForward, 3), Some(Abort));
        for (q, v) in [
            (UpToDate, 0),
            (UpToDate, 1),
            (FastForward, 6),
            (FastForward, 0),
        ] {
            assert_eq!(stored_answer(q, v), None, "{q:?} {v}");
        }
        assert_eq!(stored_value(UpToDate, Yes), 6);
        assert_eq!(stored_value(Unchanged, No), 7);
        assert_eq!(stored_value(FastForward, Abort), 3);
        assert_eq!(stored_value(UpToDate, Merge), 0);
        assert!(push_all_branches_stored(6));
        assert!(!push_all_branches_stored(7) && !push_all_branches_stored(0));
        assert_eq!(push_all_branches_store(true, Some(No)), Some(6));
        assert_eq!(push_all_branches_store(true, Some(Yes)), Some(6));
        assert_eq!(push_all_branches_store(false, Some(Yes)), None);
    }

    #[test]
    fn submodule_names() {
        let cfg = ConfigMap::parse(
            "submodule.lib/x.path\nlibs/x\0submodule.lib/x.url\n../x\0submodule.y.path\ny\0core.bare\nfalse\0",
        );
        assert_eq!(submodule_name_for_path(&cfg, "libs/x"), Some("lib/x"));
        assert_eq!(submodule_name_for_path(&cfg, "y"), Some("y"));
        assert_eq!(submodule_name_for_path(&cfg, "z"), None);
    }
}
