//! Git LFS locks (`git lfs locks --json`): the file list's "LFS Lock Owner"
//! column, and the LFS Locks dialog (`CTGitPathList::FillLFSLocks`).

use std::collections::HashMap;

use crate::git_cli::Git;
use crate::{Error, Repo, Result};

/// Maps each locked path to its owner's name. Records without an `id` are
/// skipped, as upstream does.
pub fn parse_lfs_locks(json: &str) -> Result<HashMap<String, String>> {
    let value: serde_json::Value =
        serde_json::from_str(json.trim()).map_err(|e| Error::Gix(format!("git lfs locks: {e}")))?;
    let Some(records) = value.as_array() else {
        return Ok(HashMap::new());
    };
    Ok(records
        .iter()
        .filter(|r| r.get("id").is_some_and(|id| !id.is_null()))
        .filter_map(|r| {
            let path = r.get("path")?.as_str()?;
            let owner = r
                .get("owner")
                .and_then(|o| o.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or_default();
            Some((path.to_owned(), owner.to_owned()))
        })
        .collect())
}


/// One lock of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsLock {
    pub id: String,
    /// Repository-relative, with `/`.
    pub path: String,
    /// `owner.name`; empty when git-lfs gives none.
    pub owner: String,
}

/// Parses the output of `git lfs locks --json`.
///
/// Empty output is an empty list. An entry without an `id` is skipped
/// (`ParserFromLFSLocks`). Unlike upstream, a missing field is not a crash.
pub fn parse_locks(json: &str) -> std::result::Result<Vec<LfsLock>, String> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let serde_json::Value::Array(entries) = value else {
        return Err("expected a JSON array of locks".to_owned());
    };
    let text = |v: Option<&serde_json::Value>| {
        v.and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(entries
        .iter()
        .filter_map(|e| {
            let id = text(e.get("id"));
            (!id.is_empty()).then(|| LfsLock {
                id,
                path: text(e.get("path")),
                owner: text(e.get("owner").and_then(|o| o.get("name"))),
            })
        })
        .collect())
}


impl Repo {
    /// The LFS lock owners of the repository, by path (`git lfs locks --json`).
    /// This asks the LFS server, so only call it when the column is shown.
    pub fn lfs_lock_owners(&self) -> Result<HashMap<String, String>> {
        let out = self.git().run(["lfs", "locks", "--json"])?;
        parse_lfs_locks(&out)
    }

    /// The locked paths, for LFS Lock / LFS Unlock with the column hidden
    /// (`FillLFSLocks`). A background read on each refresh: it never asks for
    /// credentials (no askpass, and git's own prompt is off).
    pub fn lfs_locked_paths(&self) -> Result<std::collections::HashSet<String>> {
        let out = self
            .git()
            .with_askpass(None)
            .run(["lfs", "locks", "--json"])?;
        Ok(parse_lfs_locks(&out)?.into_keys().collect())
    }
}

/// The message for a failed `git lfs locks`: upstream's text, a new line and
/// git's error output.
pub fn lfs_locks_failure(e: &Error) -> String {
    let detail = match e {
        Error::GitFailed { stderr, .. } => stderr.trim().to_owned(),
        other => other.to_string(),
    };
    format!("Failed to get LFS locks file list\n{detail}")
}

/// Runs `git lfs locks --json` in `git`'s working tree and parses it. An `Err`
/// holds git's message.
pub fn read_locks(git: &Git) -> std::result::Result<Vec<LfsLock>, String> {
    let out = git
        .output(["lfs", "locks", "--json"])
        .map_err(|e| e.to_string())?;
    if out.code != Some(0) {
        let err = out.stderr.trim();
        return Err(if err.is_empty() {
            out.stdout.trim()
        } else {
            err
        }
        .to_owned());
    }
    parse_locks(&out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locks_and_skips_records_without_id() {
        let json = r#"[
            {"id":"1","path":"big.bin","owner":{"name":"Ada"},"locked_at":"2026-01-01T00:00:00Z"},
            {"id":"2","path":"dir/x.psd","owner":{"name":"Bob"}},
            {"path":"noid.bin","owner":{"name":"Eve"}}
        ]"#;
        let m = parse_lfs_locks(json).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m["big.bin"], "Ada");
        assert_eq!(m["dir/x.psd"], "Bob");
        assert!(parse_lfs_locks("[]").unwrap().is_empty());
        assert!(parse_lfs_locks("not json").is_err());
        let failed = Error::GitFailed {
            args: "lfs locks --json".into(),
            code: Some(2),
            stderr: "no server\n".into(),
        };
        assert_eq!(
            lfs_locks_failure(&failed),
            "Failed to get LFS locks file list\nno server"
        );
    }

    #[test]
    fn parses_git_lfs_output() {
        let json = r#"[
            {"id":"1","path":"a/b.bin","owner":{"name":"Ann"},"locked_at":"2024-01-01T10:00:00Z"},
            {"id":"2","path":"c.psd","owner":{"name":"Bob"},"locked_at":"2024-01-02T10:00:00Z"}
        ]"#;
        let locks = parse_locks(json).unwrap();
        assert_eq!(
            locks,
            [
                LfsLock {
                    id: "1".into(),
                    path: "a/b.bin".into(),
                    owner: "Ann".into()
                },
                LfsLock {
                    id: "2".into(),
                    path: "c.psd".into(),
                    owner: "Bob".into()
                },
            ]
        );
    }

    #[test]
    fn empty_outputs_are_empty_lists() {
        assert!(parse_locks("[]").unwrap().is_empty());
        assert!(parse_locks("").unwrap().is_empty());
        assert!(parse_locks(" \n\t").unwrap().is_empty());
    }

    #[test]
    fn skips_entries_without_an_id_and_tolerates_missing_owner() {
        let json = r#"[{"id":"","path":"x"},{"path":"y"},{"id":"3","path":"z"}]"#;
        let locks = parse_locks(json).unwrap();
        assert_eq!(locks.len(), 1);
        assert_eq!((locks[0].path.as_str(), locks[0].owner.as_str()), ("z", ""));
    }

    #[test]
    fn invalid_json_and_non_arrays_are_errors() {
        assert!(parse_locks("not json").is_err());
        assert!(parse_locks(r#"{"id":"1"}"#).is_err());
    }
}
