//! LFS lock and unlock jobs and the LFS Locks dialog.

use std::path::Path;

use koopagit_core::git_cli::Git;
use koopagit_core::launcher::{CloseOnEnd, Invocation};
use koopagit_core::listops;

use crate::progress::{EndRules, PostAction, ProgressJob};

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

#[cfg(test)]
mod tests {
    use super::*;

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
