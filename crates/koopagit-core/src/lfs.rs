//! Git LFS locks (`git lfs locks --json`), for the file list's
//! "LFS Lock Owner" column.

use std::collections::HashMap;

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
}
