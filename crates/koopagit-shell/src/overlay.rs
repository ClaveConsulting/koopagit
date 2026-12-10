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

/// A set of overlay slots (bit i = [`Overlay::ALL`]`[i]`). On Windows, the
/// slots whose handler Explorer loaded (it loads only 15 handlers in all).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlaySet(u16);

impl OverlaySet {
    /// All nine slots.
    pub const ALL: OverlaySet = OverlaySet((1 << Overlay::ALL.len()) - 1);
    pub const EMPTY: OverlaySet = OverlaySet(0);

    /// Builds a set from its bits (bit i = [`Overlay::ALL`]`[i]`).
    pub const fn from_bits(bits: u16) -> OverlaySet {
        OverlaySet(bits & OverlaySet::ALL.0)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    /// The bit of `o`. The enum's declaration order is `Overlay::ALL` order.
    pub const fn bit(o: Overlay) -> u16 {
        1 << o as u16
    }

    pub fn contains(self, o: Overlay) -> bool {
        self.0 & OverlaySet::bit(o) != 0
    }

    pub fn with(self, o: Overlay) -> OverlaySet {
        OverlaySet(self.0 | OverlaySet::bit(o))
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
    /// `TGitCacheRecurseSubmodules`, honoured only in the Default cache.
    pub recurse_submodules: bool,
    /// `ShowOverlaysOnlyNonElevated` (Windows): no overlays in an elevated process.
    pub only_non_elevated: bool,
    pub filter: PathFilter,
    /// The slots that can show (spec §2.2's fallback chain). Nautilus and
    /// Finder have no slot limit: [`OverlaySet::ALL`].
    pub loaded: OverlaySet,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        OverlaySettings {
            cache_type: 1,
            show_unversioned: true,
            show_ignored: true,
            show_excluded_as_normal: true,
            unversioned_as_modified: false,
            recurse_submodules: false,
            only_non_elevated: false,
            filter: PathFilter::default(),
            loaded: OverlaySet::ALL,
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
            recurse_submodules: s.dword(keys::CACHE_TYPE, 1) == 1
                && s.bool("TGitCacheRecurseSubmodules", false),
            only_non_elevated: s.bool("ShowOverlaysOnlyNonElevated", false),
            filter: PathFilter::new(
                &s.string(keys::OVERLAY_INCLUDE_LIST, ""),
                &s.string(keys::OVERLAY_EXCLUDE_LIST, ""),
            ),
            loaded: OverlaySet::ALL,
        }
    }
}

/// Maps a status to the overlay shown (spec §2.2). Folders never show
/// Added/Deleted (`AdjustFolderStatus`): those become Modified.
///
/// A slot missing from `s.loaded` falls back one step, as upstream: Deleted,
/// Added and Conflict to Modified, Modified to Normal, Locked to ReadOnly to
/// Normal. The fallback may not be loaded either; then nothing shows.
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
    let or = |slot: Overlay, fallback: Overlay| {
        Some(if s.loaded.contains(slot) {
            slot
        } else {
            fallback
        })
    };
    match status {
        WcStatus::None | WcStatus::Unknown => None,
        WcStatus::Unversioned => s.show_unversioned.then_some(Overlay::Unversioned),
        WcStatus::Ignored => s.show_ignored.then_some(Overlay::Ignored),
        WcStatus::Normal if skip_worktree && s.loaded.contains(Overlay::Locked) => {
            Some(Overlay::Locked)
        }
        WcStatus::Normal if assume_valid && s.loaded.contains(Overlay::ReadOnly) => {
            Some(Overlay::ReadOnly)
        }
        WcStatus::Normal => Some(Overlay::Normal),
        WcStatus::Deleted => or(Overlay::Deleted, Overlay::Modified),
        WcStatus::Modified => or(Overlay::Modified, Overlay::Normal),
        WcStatus::Added => or(Overlay::Added, Overlay::Modified),
        WcStatus::Conflicted => or(Overlay::Conflict, Overlay::Modified),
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
        let Ok(states) = repo.path_states_with(
            &pending_paths,
            s.unversioned_as_modified,
            s.recurse_submodules,
        ) else {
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

    fn without(missing: &[Overlay]) -> OverlaySettings {
        let mut loaded = OverlaySet::EMPTY;
        for o in Overlay::ALL {
            if !missing.contains(&o) {
                loaded = loaded.with(o);
            }
        }
        OverlaySettings {
            loaded,
            ..Default::default()
        }
    }

    #[test]
    fn overlay_set_basics() {
        for o in Overlay::ALL {
            assert!(OverlaySet::ALL.contains(o));
            assert!(!OverlaySet::EMPTY.contains(o));
            let index = Overlay::ALL.iter().position(|&x| x == o).unwrap();
            assert_eq!(OverlaySet::bit(o), 1 << index);
            let one = OverlaySet::EMPTY.with(o);
            assert!(one.contains(o));
            assert_eq!(Overlay::ALL.iter().filter(|&&x| one.contains(x)).count(), 1);
        }
        let all = Overlay::ALL
            .iter()
            .fold(OverlaySet::EMPTY, |set, &o| set.with(o));
        assert_eq!(all, OverlaySet::ALL);
        assert_eq!(OverlaySettings::default().loaded, OverlaySet::ALL);
    }

    #[test]
    fn unloaded_slots_fall_back_one_step() {
        let f = |st, s: &OverlaySettings| overlay_for(st, false, false, false, s);
        let s = without(&[Overlay::Deleted]);
        assert_eq!(f(WcStatus::Deleted, &s), Some(Overlay::Modified));
        let s = without(&[Overlay::Modified]);
        assert_eq!(f(WcStatus::Modified, &s), Some(Overlay::Normal));
        let s = without(&[Overlay::Added]);
        assert_eq!(f(WcStatus::Added, &s), Some(Overlay::Modified));
        let s = without(&[Overlay::Conflict]);
        assert_eq!(f(WcStatus::Conflicted, &s), Some(Overlay::Modified));
        // One step only: Modified is not loaded either, so nothing answers.
        let s = without(&[Overlay::Added, Overlay::Modified]);
        assert_eq!(f(WcStatus::Added, &s), Some(Overlay::Modified));
    }

    #[test]
    fn normal_falls_back_from_locked_to_readonly_to_normal() {
        let f = |s: &OverlaySettings| overlay_for(WcStatus::Normal, false, true, true, s);
        assert_eq!(f(&OverlaySettings::default()), Some(Overlay::Locked));
        assert_eq!(f(&without(&[Overlay::Locked])), Some(Overlay::ReadOnly));
        let neither = without(&[Overlay::Locked, Overlay::ReadOnly]);
        assert_eq!(f(&neither), Some(Overlay::Normal));
    }

    #[test]
    fn unversioned_and_ignored_have_no_fallback() {
        let s = without(&[Overlay::Unversioned, Overlay::Ignored]);
        assert_eq!(
            overlay_for(WcStatus::Unversioned, false, false, false, &s),
            Some(Overlay::Unversioned)
        );
        assert_eq!(
            overlay_for(WcStatus::Ignored, false, false, false, &s),
            Some(Overlay::Ignored)
        );
    }

    #[test]
    fn an_added_folder_counts_as_modified_before_the_fallback() {
        let s = without(&[Overlay::Modified]);
        assert_eq!(
            overlay_for(WcStatus::Added, true, false, false, &s),
            Some(Overlay::Normal)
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
