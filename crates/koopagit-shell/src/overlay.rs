//! Overlay icons / badges (`CShellExt::IsMemberOf`, `IconOverlay.cpp`).

use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::settings::{Settings, keys};
use koopagit_core::status::WcStatus;

use crate::pathfilter::PathFilter;

/// The nine TortoiseOverlays slots, in handler priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Overlay {
    Conflict,
    Modified,
    Deleted,
    /// assume-valid ("needs lock" in TortoiseSVN).
    ReadOnly,
    /// skip-worktree ("locked" in TortoiseSVN).
    Locked,
    Added,
    Normal,
    Ignored,
    Unversioned,
}

impl Overlay {
    pub const ALL: [Overlay; 9] = [
        Overlay::Conflict,
        Overlay::Modified,
        Overlay::Deleted,
        Overlay::ReadOnly,
        Overlay::Locked,
        Overlay::Added,
        Overlay::Normal,
        Overlay::Ignored,
        Overlay::Unversioned,
    ];

    /// Stable identifier used by platform extensions (badge / emblem names).
    pub fn id(self) -> &'static str {
        match self {
            Overlay::Conflict => "conflict",
            Overlay::Modified => "modified",
            Overlay::Deleted => "deleted",
            Overlay::ReadOnly => "readonly",
            Overlay::Locked => "locked",
            Overlay::Added => "added",
            Overlay::Normal => "normal",
            Overlay::Ignored => "ignored",
            Overlay::Unversioned => "unversioned",
        }
    }

    /// The `TortoiseOverlays` icon file stem (`<Name>Icon.ico`).
    pub fn icon_name(self) -> &'static str {
        match self {
            Overlay::Conflict => "Conflict",
            Overlay::Modified => "Modified",
            Overlay::Deleted => "Deleted",
            Overlay::ReadOnly => "ReadOnly",
            Overlay::Locked => "Locked",
            Overlay::Added => "Added",
            Overlay::Normal => "Normal",
            Overlay::Ignored => "Ignored",
            Overlay::Unversioned => "Unversioned",
        }
    }
}

/// Overlay-related settings (`ShellCache`).
#[derive(Debug, Clone)]
pub struct OverlaySettings {
    /// 0 none, 1 default (recursive), 2 shell, 3 shell extended.
    pub cache_type: u32,
    pub show_unversioned: bool,
    pub show_ignored: bool,
    pub show_excluded_as_normal: bool,
    pub unversioned_as_modified: bool,
    pub filter: PathFilter,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        OverlaySettings {
            cache_type: 1,
            show_unversioned: true,
            show_ignored: true,
            show_excluded_as_normal: true,
            unversioned_as_modified: false,
            filter: PathFilter::default(),
        }
    }
}

impl OverlaySettings {
    pub fn from_settings(s: &Settings) -> Self {
        OverlaySettings {
            cache_type: s.dword(keys::CACHE_TYPE, 1),
            show_unversioned: s.bool("ShowUnversionedOverlay", true),
            show_ignored: s.bool("ShowIgnoredOverlay", true),
            show_excluded_as_normal: s.bool(keys::SHOW_EXCLUDED_AS_NORMAL, true),
            unversioned_as_modified: s.bool(keys::UNVERSIONED_AS_MODIFIED, false),
            filter: PathFilter::new(
                &s.string(keys::OVERLAY_INCLUDE_LIST, ""),
                &s.string(keys::OVERLAY_EXCLUDE_LIST, ""),
            ),
        }
    }
}

/// Maps a status to the overlay shown (spec §2.2). Folders never show
/// Added/Deleted (`AdjustFolderStatus`): those become Modified.
pub fn overlay_for(
    status: WcStatus,
    is_dir: bool,
    assume_valid: bool,
    skip_worktree: bool,
    s: &OverlaySettings,
) -> Option<Overlay> {
    let status = match status {
        WcStatus::Added | WcStatus::Deleted if is_dir => WcStatus::Modified,
        other => other,
    };
    match status {
        WcStatus::None | WcStatus::Unknown => None,
        WcStatus::Unversioned => s.show_unversioned.then_some(Overlay::Unversioned),
        WcStatus::Ignored => s.show_ignored.then_some(Overlay::Ignored),
        WcStatus::Normal if skip_worktree => Some(Overlay::Locked),
        WcStatus::Normal if assume_valid => Some(Overlay::ReadOnly),
        WcStatus::Normal => Some(Overlay::Normal),
        WcStatus::Deleted => Some(Overlay::Deleted),
        WcStatus::Modified => Some(Overlay::Modified),
        WcStatus::Added => Some(Overlay::Added),
        WcStatus::Conflicted => Some(Overlay::Conflict),
    }
}

/// Full overlay lookup for one path, including the path filter and cache type.
pub fn overlay_for_path(path: &Path, s: &OverlaySettings) -> Option<Overlay> {
    overlays_for_paths(&[path.to_owned()], s).pop().flatten()
}

/// Full overlay lookup for many paths, one result per path in input order.
/// Each repository involved runs one status, for the paths that need it.
pub fn overlays_for_paths(paths: &[PathBuf], s: &OverlaySettings) -> Vec<Option<Overlay>> {
    let mut result = vec![None; paths.len()];
    // Paths inside `.git` get no overlay and need no repository.
    let candidates: Vec<usize> = (0..paths.len())
        .filter(|&i| !paths[i].components().any(|c| c.as_os_str() == ".git"))
        .collect();
    let candidate_paths: Vec<PathBuf> = candidates.iter().map(|&i| paths[i].clone()).collect();
    for (repo, members) in Repo::discover_grouped(&candidate_paths).repos {
        let mut pending: Vec<(usize, bool)> = Vec::new();
        for i in members.into_iter().map(|m| candidates[m]) {
            let path = &paths[i];
            let is_dir = koopagit_core::repo::is_tree_dir(path);
            if !s.filter.is_allowed(path) {
                result[i] = (s.show_excluded_as_normal && is_dir).then_some(Overlay::Normal);
            } else if s.cache_type == 0 {
                // "None": only versioned folders get an overlay.
                result[i] = is_dir.then_some(Overlay::Normal);
            } else {
                pending.push((i, is_dir));
            }
        }
        if pending.is_empty() {
            continue;
        }
        let pending_paths: Vec<PathBuf> = pending.iter().map(|&(i, _)| paths[i].clone()).collect();
        let Ok(states) = repo.path_states(&pending_paths, s.unversioned_as_modified) else {
            continue;
        };
        for ((i, is_dir), st) in pending.into_iter().zip(states) {
            result[i] = overlay_for(st.status, is_dir, st.assume_valid, st.skip_worktree, s);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_mapping() {
        let s = OverlaySettings::default();
        assert_eq!(
            overlay_for(WcStatus::Added, true, false, false, &s),
            Some(Overlay::Modified)
        );
        assert_eq!(
            overlay_for(WcStatus::Added, false, false, false, &s),
            Some(Overlay::Added)
        );
        assert_eq!(
            overlay_for(WcStatus::Normal, false, true, true, &s),
            Some(Overlay::Locked)
        );
        assert_eq!(
            overlay_for(WcStatus::Normal, false, true, false, &s),
            Some(Overlay::ReadOnly)
        );
        let hide = OverlaySettings {
            show_ignored: false,
            ..Default::default()
        };
        assert_eq!(
            overlay_for(WcStatus::Ignored, false, false, false, &hide),
            None
        );
    }

    /// An overlay on a tracked symlink shows the link's own status.
    #[cfg(unix)]
    #[test]
    fn a_tracked_symlink_has_its_own_overlay() {
        use koopagit_core::git_cli::Git;
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
            git.run(["config", k, v]).unwrap();
        }
        let v2 = dir.path().join("releases/v2");
        std::fs::create_dir_all(&v2).unwrap();
        std::fs::write(v2.join("f.txt"), "f\n").unwrap();
        let link = dir.path().join("current");
        symlink("releases/v2", &link).unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "link"]).unwrap();
        let s = OverlaySettings::default();
        assert_eq!(overlay_for_path(&link, &s), Some(Overlay::Normal));
        std::fs::remove_file(&link).unwrap();
        symlink("releases", &link).unwrap();
        assert_eq!(overlay_for_path(&link, &s), Some(Overlay::Modified));
        assert_eq!(overlay_for_path(&v2, &s), Some(Overlay::Normal));
    }

    fn repo_with_a_file() -> (tempfile::TempDir, PathBuf) {
        use koopagit_core::git_cli::Git;
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "i"]).unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, root)
    }

    #[test]
    fn an_empty_folder_is_unversioned_and_a_missing_path_has_no_overlay() {
        let (_dir, root) = repo_with_a_file();
        std::fs::create_dir(root.join("empty")).unwrap();
        let s = OverlaySettings::default();
        let paths = [root.join("empty"), root.join("missing"), root.join("a.txt")];
        assert_eq!(
            overlays_for_paths(&paths, &s),
            [Some(Overlay::Unversioned), None, Some(Overlay::Normal)]
        );
    }

    #[test]
    fn a_failed_status_gives_no_overlay() {
        let (_dir, root) = repo_with_a_file();
        std::fs::create_dir(root.join("empty")).unwrap();
        std::fs::write(root.join(".git/index"), b"these bytes are not an index").unwrap();
        let paths = [root.join("a.txt"), root.join("empty"), root.clone()];
        assert_eq!(
            overlays_for_paths(&paths, &OverlaySettings::default()),
            [None, None, None]
        );
    }
}
