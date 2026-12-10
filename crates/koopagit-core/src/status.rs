//! Working-tree status, modelled on TortoiseGit's `git_wc_status_kind` and
//! `CTGitPath::LOGACTIONS_*`.

use std::collections::BTreeMap;

use gix::bstr::ByteSlice;
use gix::status::index_worktree;
use gix_diff_index::ChangeRef;

use crate::{Error, Repo, Result};

// `gix` re-exports `gix_diff`; alias the index-diff module for readability.
mod gix_diff_index {
    pub use gix::diff::index::ChangeRef;
}

/// Status of a single path, ordered by priority exactly like TortoiseGit's
/// `git_wc_status_kind`: when statuses are folded (e.g. a folder's overlay is the
/// "worst" status of its children), the greater value wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum WcStatus {
    #[default]
    None,
    Unversioned,
    Ignored,
    Normal,
    Deleted,
    Modified,
    Added,
    Conflicted,
    Unknown,
}

/// What happened to a path, mirroring `CTGitPath::LOGACTIONS_*` as shown in the
/// status column of TortoiseGit's file lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Unmerged,
    /// Tracked file deleted from the working tree but not from the index.
    Missing,
    Unversioned,
    Ignored,
    /// A file of a merge commit that differs from every parent
    /// (`LOGACTIONS_MERGED`).
    Merged,
    /// An unchanged tracked file whose index entry has assume-valid set.
    AssumeValid,
    /// An unchanged tracked file whose index entry has skip-worktree set.
    SkipWorktree,
}

impl Action {
    /// The text TortoiseGit shows in the "Status" column (`CTGitPath::GetActionName`).
    /// Upstream shows "Unknown" for unversioned files; we keep that.
    pub fn name(self) -> &'static str {
        match self {
            Action::Unmerged => "Conflict",
            Action::Added => "Added",
            Action::Missing => "Missing",
            Action::Deleted => "Deleted",
            Action::Modified => "Modified",
            Action::Renamed => "Rename",
            Action::Copied => "Copy",
            Action::Ignored => "Ignored",
            Action::Unversioned => "Unknown",
            Action::Merged => "Merged",
            Action::AssumeValid => "Assume valid/unchanged",
            Action::SkipWorktree => "Skip worktree",
        }
    }

    pub fn wc_status(self) -> WcStatus {
        match self {
            Action::Added | Action::Copied => WcStatus::Added,
            Action::Modified | Action::Renamed | Action::Merged => WcStatus::Modified,
            Action::AssumeValid | Action::SkipWorktree => WcStatus::Normal,
            Action::Deleted | Action::Missing => WcStatus::Deleted,
            Action::Unmerged => WcStatus::Conflicted,
            Action::Unversioned => WcStatus::Unversioned,
            Action::Ignored => WcStatus::Ignored,
        }
    }
}

/// One changed path in the working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Source path of a rename/copy.
    pub old_path: Option<String>,
    /// Change between `HEAD` and the index ("staged").
    pub staged: Option<Action>,
    /// Change between the index and the working tree ("unstaged"), including
    /// untracked/ignored files and conflicts.
    pub unstaged: Option<Action>,
}

impl StatusEntry {
    /// The single action TortoiseGit displays for this path when it does not
    /// distinguish staged and unstaged changes (the classic commit dialog).
    pub fn action(&self) -> Action {
        match (self.staged, self.unstaged) {
            (_, Some(Action::Unmerged)) => Action::Unmerged,
            (Some(Action::Added), Some(Action::Missing | Action::Deleted)) => Action::Missing,
            (Some(s @ (Action::Added | Action::Renamed | Action::Copied)), _) => s,
            (_, Some(Action::Missing)) => Action::Deleted,
            (Some(s), None) => s,
            (Some(Action::Deleted), Some(u)) => u,
            (Some(_), Some(Action::Modified)) => Action::Modified,
            (Some(s), Some(_)) => s,
            (None, Some(u)) => u,
            (None, None) => Action::Modified,
        }
    }

    pub fn wc_status(&self) -> WcStatus {
        self.action().wc_status()
    }
}

/// Which untracked/ignored files to report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatusOptions {
    /// Report each unversioned file (TortoiseGit's "Show Unversioned Files").
    pub unversioned: bool,
    /// Report ignored files (TortoiseGit's "Show Ignored Files").
    pub ignored: bool,
}

impl StatusOptions {
    pub fn with_unversioned() -> Self {
        StatusOptions {
            unversioned: true,
            ignored: false,
        }
    }
}

/// The state of one path as overlays need it ([`Repo::path_states`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PathState {
    pub status: WcStatus,
    /// The index entry has assume-valid set (files only).
    pub assume_valid: bool,
    /// The index entry has skip-worktree set (files only).
    pub skip_worktree: bool,
}

/// What one status run found: the changed paths, sorted. In a collapsed run, a
/// collapsed untracked or ignored folder's path ends in `/`, so it never shares
/// a key with a tracked file of the same name (a file replaced by a folder).
struct Collected {
    entries: Vec<StatusEntry>,
}

impl Collected {
    fn find(&self, rel: &str) -> Option<&StatusEntry> {
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(rel))
            .ok()
            .map(|i| &self.entries[i])
    }

    /// The entries that decide `rel`'s status: `rel` itself, everything under
    /// it, and a collapsed folder that contains it. Empty `rel` is the root.
    fn relevant<'a>(&'a self, rel: &'a str) -> Box<dyn Iterator<Item = &'a StatusEntry> + 'a> {
        if rel.is_empty() {
            return Box::new(self.entries.iter());
        }
        let under = move |p: &str| {
            p.len() > rel.len() && p.as_bytes()[rel.len()] == b'/' && p.starts_with(rel)
        };
        // Sorted by bytes, the paths under `rel/` form one contiguous run.
        let first_under = self.entries.partition_point(|e| {
            let p = e.path.as_str();
            match p.get(..rel.len()) {
                Some(head) if head == rel => p.len() == rel.len() || p.as_bytes()[rel.len()] < b'/',
                Some(head) => head < rel,
                None => p < rel,
            }
        });
        let below = self.entries[first_under..]
            .iter()
            .take_while(move |e| under(&e.path));
        // A collapsed folder that contains `rel`: `a/`, `a/b/`, … (with the `/`).
        let containing = rel
            .match_indices('/')
            .filter_map(|(i, _)| self.find(&rel[..=i]));
        Box::new(self.find(rel).into_iter().chain(below).chain(containing))
    }
}

/// Whether an index path equals `rel` or lies under `rel/`, with non-UTF-8
/// names compared by their lossy form, which is what `rel` holds for them.
fn lossy_index_has(index: &gix::index::State, rel: &str, under_only: bool) -> bool {
    let prefix = format!("{rel}/");
    index.entries().iter().any(|e| {
        let path = e.path(index).to_str_lossy();
        path.starts_with(&prefix) || (!under_only && path == rel)
    })
}

/// Whether the index tracks a file under the folder `rel` (empty: the root).
fn has_tracked_under(index: &gix::index::State, rel: &str) -> bool {
    rel.is_empty()
        || index
            .prefixed_entries(format!("{rel}/").as_str().into())
            .is_some()
        || (rel.contains('\u{FFFD}') && lossy_index_has(index, rel, true))
}

/// Whether the index has an entry at `rel` (a file, or a submodule's folder),
/// at any stage, or under `rel/`.
fn index_knows(index: &gix::index::State, rel: &str) -> bool {
    // `entry_range` finds every stage; a conflict can hold only stages 1 and 3.
    index.entry_range(rel.into()).is_some()
        || has_tracked_under(index, rel)
        || (rel.contains('\u{FFFD}') && lossy_index_has(index, rel, false))
}

impl Repo {
    /// Whether the ignore rules match the folder `rel` or a folder above it
    /// inside the work tree (the root itself is never ignored). The exclude
    /// stack is built on the first call and kept in `stack`.
    fn folder_is_ignored<'a>(
        &'a self,
        index: &gix::index::State,
        stack: &mut Option<gix::AttributeStack<'a>>,
        rel: &str,
    ) -> Result<bool> {
        if rel.is_empty() {
            return Ok(false);
        }
        if stack.is_none() {
            *stack = Some(
                self.gix()
                    .excludes(
                        index,
                        None,
                        gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped,
                    )
                    .map_err(Error::gix)?,
            );
        }
        let stack = stack.as_mut().expect("built above");
        let mut end = 0;
        while end < rel.len() {
            end = rel[end..].find('/').map_or(rel.len(), |i| end + i);
            let platform = stack
                .at_path(&rel[..end], Some(gix::index::entry::Mode::DIR))
                .map_err(Error::gix)?;
            if platform.is_excluded() {
                return Ok(true);
            }
            end += 1;
        }
        Ok(false)
    }

    /// Computes the status of every changed path in the working tree, sorted by path.
    ///
    /// `pathspecs` limits the result to the given repository-relative paths
    /// (directories match recursively); empty means the whole tree.
    pub fn status(&self, options: StatusOptions, pathspecs: &[String]) -> Result<Vec<StatusEntry>> {
        let patterns = pathspecs
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| p.as_str().into())
            .collect();
        Ok(self.collect(options, false, patterns, None, None)?.entries)
    }

    /// One status run. With `collapsed`, untracked and ignored folders come
    /// back as one entry whose path ends in `/`, plus the entries inside them
    /// whose status differs from the folder's. `index` is the index to compare
    /// with (`None`: load it).
    fn collect(
        &self,
        options: StatusOptions,
        collapsed: bool,
        patterns: Vec<gix::bstr::BString>,
        index: Option<gix::worktree::Index>,
        dirty_submodules: Option<bool>,
    ) -> Result<Collected> {
        use gix::dir::walk::{CollapsedEntriesEmissionMode, EmissionMode};
        let repo = self.gix();
        let mut platform = repo
            .status(gix::progress::Discard)
            .map_err(Error::gix)?
            .untracked_files(match (options.unversioned, collapsed) {
                (false, _) => gix::status::UntrackedFiles::None,
                (true, false) => gix::status::UntrackedFiles::Files,
                (true, true) => gix::status::UntrackedFiles::Collapsed,
            });
        if options.ignored {
            let mode = if collapsed {
                EmissionMode::CollapseDirectory
            } else {
                EmissionMode::Matching
            };
            platform = platform.dirwalk_options(|o| o.emit_ignored(Some(mode)));
        }
        if collapsed {
            platform = platform.dirwalk_options(|o| {
                o.emit_collapsed(Some(CollapsedEntriesEmissionMode::OnStatusMismatch))
            });
        }
        // Overlays: a submodule with uncommitted changes counts as modified only
        // with `TGitCacheRecurseSubmodules`; otherwise only its checked-out commit
        // (filtered below, so `submodule.<name>.ignore` still applies).
        if dirty_submodules == Some(true) {
            platform = platform.index_worktree_submodules(gix::status::Submodule::AsConfigured {
                check_dirty: true,
            });
        }
        if let Some(index) = index {
            platform = platform.index(gix::worktree::IndexPersistedOrInMemory::Persisted(index));
        }
        let iter = platform.into_iter(patterns).map_err(Error::gix)?;

        let mut entries: BTreeMap<String, StatusEntry> = BTreeMap::new();
        fn entry<'a>(
            entries: &'a mut BTreeMap<String, StatusEntry>,
            path: &str,
        ) -> &'a mut StatusEntry {
            entries
                .entry(path.to_owned())
                .or_insert_with(|| StatusEntry {
                    path: path.to_owned(),
                    old_path: None,
                    staged: None,
                    unstaged: None,
                })
        }
        for item in iter {
            let item = item.map_err(Error::gix)?;
            match item {
                gix::status::Item::TreeIndex(change) => match &change {
                    ChangeRef::Addition { location, .. } => {
                        entry(&mut entries, &location.to_str_lossy()).staged = Some(Action::Added)
                    }
                    ChangeRef::Deletion { location, .. } => {
                        entry(&mut entries, &location.to_str_lossy()).staged = Some(Action::Deleted)
                    }
                    ChangeRef::Modification { location, .. } => {
                        entry(&mut entries, &location.to_str_lossy()).staged =
                            Some(Action::Modified)
                    }
                    ChangeRef::Rewrite {
                        source_location,
                        location,
                        copy,
                        ..
                    } => {
                        let e = entry(&mut entries, &location.to_str_lossy());
                        e.staged = Some(if *copy {
                            Action::Copied
                        } else {
                            Action::Renamed
                        });
                        e.old_path = Some(source_location.to_str_lossy().into_owned());
                    }
                },
                gix::status::Item::IndexWorktree(item) => {
                    let mut path = item.rela_path().to_str_lossy().into_owned();
                    let action = match &item {
                        index_worktree::Item::Modification { status, .. } => {
                            use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
                            match status {
                                EntryStatus::Conflict { .. } => Some(Action::Unmerged),
                                EntryStatus::Change(Change::Removed) => Some(Action::Missing),
                                EntryStatus::Change(Change::SubmoduleModification(sm))
                                    if dirty_submodules == Some(false)
                                        && sm.checked_out_head_id == sm.index_id =>
                                {
                                    None
                                }
                                EntryStatus::Change(_) => Some(Action::Modified),
                                EntryStatus::IntentToAdd => Some(Action::Added),
                                EntryStatus::NeedsUpdate(_) => None,
                            }
                        }
                        index_worktree::Item::DirectoryContents { entry, .. } => {
                            if collapsed
                                && entry.disk_kind == Some(gix::dir::entry::Kind::Directory)
                            {
                                path.push('/');
                            }
                            match entry.status {
                                gix::dir::entry::Status::Untracked => Some(Action::Unversioned),
                                gix::dir::entry::Status::Ignored(_) => Some(Action::Ignored),
                                _ => None,
                            }
                        }
                        index_worktree::Item::Rewrite { .. } => Some(Action::Unversioned),
                    };
                    if let Some(action) = action {
                        entry(&mut entries, &path).unstaged = Some(action);
                    }
                }
            }
        }
        Ok(Collected {
            entries: entries.into_values().collect(),
        })
    }

    /// Index entries with assume-valid or skip-worktree set
    /// (`FillBasedOnIndexFlags`), sorted by path. Skip-worktree wins when both
    /// are set. `pathspecs` limits the result as in [`Repo::status`]: a folder
    /// matches the files under it, and an empty list means every file.
    pub fn index_flagged(&self, pathspecs: &[String]) -> Result<Vec<StatusEntry>> {
        use gix::index::entry::Flags;
        let index = self.gix().index_or_empty().map_err(Error::gix)?;
        let wanted = |p: &str| {
            pathspecs.is_empty()
                || pathspecs.iter().any(|s| {
                    s.is_empty()
                        || p == s
                        || p.starts_with(&format!("{}/", s.trim_end_matches('/')))
                })
        };
        let mut out: Vec<StatusEntry> = index
            .entries()
            .iter()
            .filter(|e| e.stage_raw() == 0)
            .filter_map(|e| {
                let action = if e.flags.contains(Flags::SKIP_WORKTREE) {
                    Action::SkipWorktree
                } else if e.flags.contains(Flags::ASSUME_VALID) {
                    Action::AssumeValid
                } else {
                    return None;
                };
                let path = e.path(&index).to_str_lossy().into_owned();
                wanted(&path).then_some(StatusEntry {
                    path,
                    old_path: None,
                    staged: None,
                    unstaged: Some(action),
                })
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// The files of `commit` that differ from each of its parents: the paths
    /// of a combined diff (`LOGACTIONS_MERGED`). Empty for a commit with
    /// fewer than two parents.
    pub fn merged_paths(&self, commit: &str) -> Result<std::collections::HashSet<String>> {
        use gix::object::tree::diff::ChangeDetached as C;
        use std::collections::HashSet;
        let repo = self.gix();
        let c = repo
            .rev_parse_single(commit)
            .map_err(Error::gix)?
            .object()
            .map_err(Error::gix)?
            .try_into_commit()
            .map_err(Error::gix)?;
        let parents: Vec<_> = c.parent_ids().map(|id| id.detach()).collect();
        if parents.len() < 2 {
            return Ok(HashSet::new());
        }
        let tree = c.tree().map_err(Error::gix)?;
        let mut common: Option<HashSet<String>> = None;
        for parent in parents {
            let ptree = repo
                .find_commit(parent)
                .map_err(Error::gix)?
                .tree()
                .map_err(Error::gix)?;
            let changes = repo
                .diff_tree_to_tree(Some(&ptree), Some(&tree), gix::diff::Options::default())
                .map_err(Error::gix)?;
            let paths: HashSet<String> = changes
                .iter()
                .filter_map(|ch| match ch {
                    C::Addition {
                        location,
                        entry_mode,
                        ..
                    }
                    | C::Deletion {
                        location,
                        entry_mode,
                        ..
                    }
                    | C::Modification {
                        location,
                        entry_mode,
                        ..
                    } => (!entry_mode.is_tree()).then(|| location.to_string()),
                    C::Rewrite {
                        location,
                        entry_mode,
                        ..
                    } => (!entry_mode.is_tree()).then(|| location.to_string()),
                })
                .collect();
            common = Some(match common {
                None => paths,
                Some(prev) => prev.intersection(&paths).cloned().collect(),
            });
        }
        Ok(common.unwrap_or_default())
    }

    /// The overlay state of each of `paths`, in input order, from one status
    /// run and one index load. Folders fold the statuses under them (highest
    /// [`WcStatus`] wins); a clean tracked path is [`WcStatus::Normal`]; a path
    /// outside this work tree, or inside `.git`, is [`WcStatus::None`], and so
    /// is a path that is not on disk and that the index does not know. A
    /// folder with nothing tracked under it is [`WcStatus::Ignored`] when an
    /// ignore rule matches it or a folder above it, and otherwise
    /// [`WcStatus::Unversioned`]: an empty folder, and a folder holding only
    /// untracked or ignored files, as in TortoiseGit's default cache mode. With
    /// `unversioned_as_modified` (TortoiseGit's `UnversionedAsModified`),
    /// unversioned files make a versioned folder modified.
    pub fn path_states(
        &self,
        paths: &[std::path::PathBuf],
        unversioned_as_modified: bool,
    ) -> Result<Vec<PathState>> {
        self.path_states_with(paths, unversioned_as_modified, false)
    }

    /// [`Repo::path_states`]; with `recurse_submodules`
    /// (`TGitCacheRecurseSubmodules`) a submodule with uncommitted changes is
    /// modified, and so are the folders above it.
    pub fn path_states_with(
        &self,
        paths: &[std::path::PathBuf],
        unversioned_as_modified: bool,
        recurse_submodules: bool,
    ) -> Result<Vec<PathState>> {
        // (relative path, pathspec, is folder) for every path this run answers.
        // The pathspec is the relative path, or for a name that is not UTF-8
        // its nearest UTF-8 ancestor folder; empty is the root.
        let targets: Vec<Option<(String, String, bool)>> = paths
            .iter()
            .map(|path| {
                let (rel, pathspec) = match self.relative_path(path) {
                    Ok(rel) => (rel.clone(), rel),
                    Err(Error::NonUtf8Path(_)) => self.lossy_lookup(path)?,
                    Err(_) => return None,
                };
                (rel != ".git" && !rel.starts_with(".git/"))
                    .then(|| (rel, pathspec, crate::repo::is_tree_dir(path)))
            })
            .collect();
        if targets.iter().all(Option::is_none) {
            return Ok(vec![PathState::default(); paths.len()]);
        }
        let index = self.gix().index_or_empty().map_err(Error::gix)?;
        let patterns = if targets.iter().flatten().any(|(_, spec, _)| spec.is_empty()) {
            Vec::new()
        } else {
            // `top`: relative to the root, never to the current folder.
            // `literal`: `[draft].txt` matches itself, not `d.txt`.
            targets
                .iter()
                .flatten()
                .map(|(_, spec, _)| format!(":(top,literal){spec}").into())
                .collect()
        };
        let all = StatusOptions {
            unversioned: true,
            ignored: true,
        };
        let collected = self.collect(
            all,
            true,
            patterns,
            Some(index.clone()),
            Some(recurse_submodules),
        )?;

        // Built on the first folder that needs it.
        let mut excludes = None;
        let mut states = Vec::with_capacity(paths.len());
        for (path, target) in paths.iter().zip(&targets) {
            let Some((rel, _, is_dir)) = target else {
                states.push(PathState::default());
                continue;
            };
            let tracked_under = *is_dir && has_tracked_under(&index, rel);
            let uam = unversioned_as_modified && tracked_under;
            let folded = collected
                .relevant(rel)
                .map(|e| match e.wc_status() {
                    WcStatus::Unversioned if uam => WcStatus::Modified,
                    st => st,
                })
                .max();
            if *is_dir {
                // A folder takes the worst status under it. With nothing
                // under it tracked, it is Ignored when an ignore rule
                // matches it, and otherwise Unversioned: empty, or
                // holding only untracked and ignored files, as upstream's
                // cache shows it.
                let status = match folded {
                    Some(s) if s > WcStatus::Normal => s,
                    // An index entry at the folder (a submodule that is not
                    // checked out) makes it versioned too.
                    _ if tracked_under || index_knows(&index, rel) => WcStatus::Normal,
                    _ if self.folder_is_ignored(&index, &mut excludes, rel)? => WcStatus::Ignored,
                    _ => WcStatus::Unversioned,
                };
                states.push(PathState {
                    status,
                    ..PathState::default()
                });
                continue;
            }
            // A name that is not on disk, and that the index does not know,
            // has no status.
            if std::fs::symlink_metadata(path).is_err() && !index_knows(&index, rel) {
                states.push(PathState::default());
                continue;
            }
            let flags = index
                .entry_by_path(rel.as_str().into())
                .map_or(gix::index::entry::Flags::empty(), |e| e.flags);
            states.push(PathState {
                status: folded.unwrap_or(WcStatus::Normal),
                assume_valid: flags.contains(gix::index::entry::Flags::ASSUME_VALID),
                skip_worktree: flags.contains(gix::index::entry::Flags::SKIP_WORKTREE),
            });
        }
        Ok(states)
    }

    /// A folder's status for the context menu, from the index rather than a
    /// recursive status. The work-tree root, or a folder with tracked files
    /// under it, is [`WcStatus::Conflicted`] when an index entry under it is
    /// unmerged and [`WcStatus::Normal`] otherwise; it is never Added, Deleted
    /// or Modified. A folder with no tracked files gets [`Repo::path_status`],
    /// which walks only that folder (Unversioned, or Ignored when an ignore
    /// rule matches it or a folder above it).
    pub fn folder_status(&self, path: impl AsRef<std::path::Path>) -> Result<WcStatus> {
        let path = path.as_ref();
        // Outside the tree, or not UTF-8: the single-path lookup handles both.
        let Ok(rel) = self.relative_path(path) else {
            return self.path_status(path);
        };
        if rel == ".git" || rel.starts_with(".git/") {
            return Ok(WcStatus::None);
        }
        let index = self.gix().index_or_empty().map_err(Error::gix)?;
        let under = if rel.is_empty() {
            Some(index.entries())
        } else {
            index.prefixed_entries(format!("{rel}/").as_str().into())
        };
        match under {
            Some(entries) if entries.iter().any(|e| e.stage_raw() > 0) => Ok(WcStatus::Conflicted),
            Some(_) => Ok(WcStatus::Normal),
            None => self.path_status(path),
        }
    }

    /// Status of a single path for overlay icons. Folders fold their children's
    /// statuses (highest [`WcStatus`] wins); a clean tracked path is
    /// [`WcStatus::Normal`].
    pub fn path_status(&self, path: impl AsRef<std::path::Path>) -> Result<WcStatus> {
        self.path_status_with(path, false)
    }

    /// Like [`Repo::path_status`]; with `unversioned_as_modified` (TortoiseGit's
    /// `UnversionedAsModified`), unversioned files make their parent folders modified.
    pub fn path_status_with(
        &self,
        path: impl AsRef<std::path::Path>,
        unversioned_as_modified: bool,
    ) -> Result<WcStatus> {
        let states = self.path_states(&[path.as_ref().to_owned()], unversioned_as_modified)?;
        Ok(states[0].status)
    }

    /// For a name that is not UTF-8: the lossy relative path to match status
    /// entries against, and the relative path of the nearest ancestor folder
    /// that is UTF-8, as the pathspec. The lossy path is only a lookup key; it
    /// never reaches git or gix as a pathspec.
    fn lossy_lookup(&self, path: &std::path::Path) -> Option<(String, String)> {
        let (ancestor, anc_rel) = path
            .ancestors()
            .skip(1)
            .find_map(|a| self.relative_path(a).ok().map(|r| (a, r)))?;
        let rest: Vec<_> = path
            .strip_prefix(ancestor)
            .ok()?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let rest = rest.join("/");
        Some(if anc_rel.is_empty() {
            (rest, anc_rel)
        } else {
            (format!("{anc_rel}/{rest}"), anc_rel)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    /// The single-path algorithm before batching (full status with every
    /// untracked and ignored file listed), kept as the reference result.
    fn reference_status(repo: &Repo, path: &std::path::Path, uam: bool) -> WcStatus {
        let Ok(rel) = repo.relative_path(path) else {
            return WcStatus::None;
        };
        if rel == ".git" || rel.starts_with(".git/") {
            return WcStatus::None;
        }
        let all = StatusOptions {
            unversioned: true,
            ignored: true,
        };
        let spec = if rel.is_empty() {
            vec![]
        } else {
            vec![rel.clone()]
        };
        let entries = repo.status(all, &spec).unwrap();
        let index = repo.gix().index_or_empty().unwrap();
        let prefix = format!("{rel}/");
        let tracked = rel.is_empty()
            || index
                .entries()
                .iter()
                .any(|e| e.path(&index).to_str_lossy().starts_with(&prefix));
        let is_dir = crate::repo::is_tree_dir(path);
        let in_index = index.entry_range(rel.as_str().into()).is_some();
        let uam = uam && is_dir && tracked;
        let folded = entries
            .iter()
            .filter(|e| e.path == rel || rel.is_empty() || e.path.starts_with(&prefix))
            .map(|e| match e.wc_status() {
                WcStatus::Unversioned if uam => WcStatus::Modified,
                st => st,
            })
            .max();
        if is_dir {
            return match folded {
                Some(s) if s > WcStatus::Normal => s,
                _ if tracked || in_index => WcStatus::Normal,
                // `git check-ignore` looks at the folder and every folder above it.
                _ if repo
                    .git()
                    .output(["check-ignore", "-q", "--", &rel])
                    .unwrap()
                    .success() =>
                {
                    WcStatus::Ignored
                }
                _ => WcStatus::Unversioned,
            };
        }
        if std::fs::symlink_metadata(path).is_err() && !in_index && !tracked {
            return WcStatus::None;
        }
        folded.unwrap_or(WcStatus::Normal)
    }

    /// `path_states` agrees with [`reference_status`] for every path, alone,
    /// all in one batch, and in one batch with the root.
    fn assert_matches_reference(repo: &Repo, root: &std::path::Path, rels: &[&str]) {
        let paths: Vec<_> = rels.iter().map(|r| root.join(r)).collect();
        let mut with_root = paths.clone();
        with_root.push(root.to_owned());
        for uam in [false, true] {
            let batch = repo.path_states(&paths, uam).unwrap();
            let batch_root = repo.path_states(&with_root, uam).unwrap();
            for (i, (rel, path)) in rels.iter().zip(&paths).enumerate() {
                let expected = reference_status(repo, path, uam);
                let alone = repo.path_states(std::slice::from_ref(path), uam).unwrap();
                assert_eq!(alone[0].status, expected, "{rel:?} alone, uam={uam}");
                assert_eq!(batch[i].status, expected, "{rel:?} in batch, uam={uam}");
                assert_eq!(
                    batch_root[i].status, expected,
                    "{rel:?} with root, uam={uam}"
                );
            }
            let root_expected = reference_status(repo, root, uam);
            assert_eq!(
                batch_root[rels.len()].status,
                root_expected,
                "root uam={uam}"
            );
        }
    }

    fn find<'a>(entries: &'a [StatusEntry], path: &str) -> &'a StatusEntry {
        entries
            .iter()
            .find(|e| e.path == path)
            .unwrap_or_else(|| panic!("{path} not in {entries:?}"))
    }

    #[test]
    fn reports_staged_unstaged_and_untracked() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.path().join("new.txt"), "n\n").unwrap();
        std::fs::write(dir.path().join("staged.txt"), "s\n").unwrap();
        std::fs::create_dir(dir.path().join("dir")).unwrap();
        std::fs::write(dir.path().join("dir/u.txt"), "u\n").unwrap();
        git.run(["add", "staged.txt"]).unwrap();

        let clean = repo.status(StatusOptions::default(), &[]).unwrap();
        assert_eq!(clean.len(), 2, "{clean:?}");
        assert_eq!(find(&clean, "a.txt").action(), Action::Modified);
        assert_eq!(find(&clean, "staged.txt").staged, Some(Action::Added));

        let all = repo.status(StatusOptions::with_unversioned(), &[]).unwrap();
        assert_eq!(find(&all, "new.txt").action(), Action::Unversioned);
        assert_eq!(find(&all, "dir/u.txt").action(), Action::Unversioned);
    }

    #[test]
    fn deleted_and_conflicted() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-q", "-b", "other"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "other\n").unwrap();
        git.run(["commit", "-qam", "other"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "main\n").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(!git.output(["merge", "other"]).unwrap().success());
        let entries = repo.status(StatusOptions::default(), &[]).unwrap();
        assert_eq!(find(&entries, "a.txt").action(), Action::Unmerged);
        assert_eq!(repo.path_status(dir.path()).unwrap(), WcStatus::Conflicted);

        git.run(["merge", "--abort"]).unwrap();
        std::fs::remove_file(dir.path().join("a.txt")).unwrap();
        let entries = repo.status(StatusOptions::default(), &[]).unwrap();
        assert_eq!(find(&entries, "a.txt").action(), Action::Deleted);
    }

    #[test]
    fn a_missing_conflicted_path_stays_conflicted() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p("b.txt"), "b\n").unwrap();
        git.run(["add", "b.txt"]).unwrap();
        git.run(["commit", "-qm", "b"]).unwrap();
        // Deleted by us: stages 1 and 3 only, and the file is then removed.
        git.run(["checkout", "-q", "-b", "other"]).unwrap();
        std::fs::write(p("a.txt"), "other\n").unwrap();
        git.run(["commit", "-qam", "other"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        git.run(["rm", "-q", "a.txt"]).unwrap();
        git.run(["commit", "-qm", "main"]).unwrap();
        assert!(!git.output(["merge", "other"]).unwrap().success());
        let _ = std::fs::remove_file(p("a.txt"));
        // Both deleted: only a stage 1 entry, and nothing on disk.
        let sha = git.run(["rev-parse", "HEAD:b.txt"]).unwrap();
        let info = format!(
            "0 {} 0\tb.txt\n100644 {} 1\tb.txt\n",
            "0".repeat(40),
            sha.trim()
        );
        assert!(
            git.output_with_input(["update-index", "--index-info"], info.as_bytes())
                .unwrap()
                .success()
        );
        std::fs::remove_file(p("b.txt")).unwrap();
        for rel in ["a.txt", "b.txt"] {
            for uam in [false, true] {
                assert_eq!(
                    repo.path_status_with(p(rel), uam).unwrap(),
                    WcStatus::Conflicted,
                    "{rel} uam={uam}"
                );
            }
        }
        assert_matches_reference(&repo, dir.path(), &["a.txt", "b.txt"]);
    }

    #[test]
    fn overlay_status_of_paths() {
        let (dir, repo) = fixture();
        std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(dir.path().join("x.log"), "").unwrap();
        std::fs::write(dir.path().join("n.txt"), "").unwrap();
        std::fs::create_dir(dir.path().join("untracked")).unwrap();
        std::fs::write(dir.path().join("untracked/f"), "").unwrap();
        let p = |s: &str| dir.path().join(s);
        assert_eq!(repo.path_status(p("a.txt")).unwrap(), WcStatus::Normal);
        assert_eq!(repo.path_status(p("x.log")).unwrap(), WcStatus::Ignored);
        assert_eq!(repo.path_status(p("n.txt")).unwrap(), WcStatus::Unversioned);
        assert_eq!(
            repo.path_status(p("untracked")).unwrap(),
            WcStatus::Unversioned
        );
        assert_eq!(repo.path_status(dir.path()).unwrap(), WcStatus::Normal);
        assert_eq!(
            repo.path_status_with(dir.path(), true).unwrap(),
            WcStatus::Modified
        );
        assert_eq!(
            repo.path_status_with(p("untracked"), true).unwrap(),
            WcStatus::Unversioned
        );
        std::fs::write(p("a.txt"), "x").unwrap();
        assert_eq!(repo.path_status(p("a.txt")).unwrap(), WcStatus::Modified);
        assert_eq!(repo.path_status(dir.path()).unwrap(), WcStatus::Modified);
    }

    /// Creates `name` (raw bytes) in `dir`, or returns `None` when the file
    /// system refuses a name that is not UTF-8 (macOS APFS: `EILSEQ`).
    #[cfg(unix)]
    pub(crate) fn create_non_utf8(
        dir: &std::path::Path,
        name: &[u8],
    ) -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        let path = dir.join(std::ffi::OsStr::from_bytes(name));
        match std::fs::write(&path, "one\n") {
            Ok(()) => Some(path),
            Err(e) => {
                eprintln!("skipped: this file system refuses a non-UTF-8 name ({e})");
                None
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_lossy_path_never_reaches_git() {
        let (dir, repo) = fixture();
        let Some(file) = create_non_utf8(dir.path(), b"caf\xe9.txt") else {
            return;
        };
        let git = repo.git();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "cafe"]).unwrap();
        std::fs::write(&file, "two\n").unwrap();
        let entries = repo.status(StatusOptions::default(), &[]).unwrap();
        let lossy = find(&entries, "caf\u{FFFD}.txt");
        assert_eq!(lossy.wc_status(), WcStatus::Modified);
        let err = git.run(["add", "--", &lossy.path]).unwrap_err();
        assert!(
            matches!(&err, Error::UnrepresentablePath { arg } if arg == "caf\u{FFFD}.txt"),
            "{err}"
        );
        assert!(err.to_string().starts_with(
            "KoopaGit cannot pass 'caf\u{FFFD}.txt' to git, because the file name is not valid UTF-8"
        ));
        let porcelain = git.run(["status", "--porcelain", "-z"]).unwrap();
        assert_eq!(porcelain, " M caf\u{FFFD}.txt\0");
        assert!(matches!(
            repo.relative_path(&file),
            Err(Error::NonUtf8Path(p)) if p == file
        ));
        // The overlay still finds the file's status.
        assert_eq!(repo.path_status(&file).unwrap(), WcStatus::Modified);
        assert_eq!(repo.index_flags(&file), (false, false));
        // In a batch, and in a subfolder, where only that folder is walked.
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/t.txt"), "t\n").unwrap();
        git.run(["add", "sub/t.txt"]).unwrap();
        git.run(["commit", "-qm", "sub"]).unwrap();
        let Some(new) = create_non_utf8(&dir.path().join("sub"), b"n\xe9.txt") else {
            return;
        };
        let states = repo
            .path_states(
                &[
                    file.clone(),
                    new.clone(),
                    dir.path().join("sub/t.txt"),
                    dir.path().join("sub"),
                ],
                true,
            )
            .unwrap();
        let statuses: Vec<_> = states.iter().map(|s| s.status).collect();
        assert_eq!(
            statuses,
            [
                WcStatus::Modified,
                WcStatus::Unversioned,
                WcStatus::Normal,
                WcStatus::Modified,
            ]
        );
        assert_eq!(repo.path_status(&new).unwrap(), WcStatus::Unversioned);
        std::fs::remove_file(&new).unwrap();
        // The exact bytes still pass.
        git.run([std::ffi::OsStr::new("add"), file.as_os_str()])
            .unwrap();
        let porcelain = git.run(["status", "--porcelain", "-z"]).unwrap();
        assert_eq!(porcelain, "M  caf\u{FFFD}.txt\0");
    }

    #[test]
    fn path_states_match_single_path_status() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p(".gitignore"), "*.log\ntarget/\n").unwrap();
        std::fs::create_dir_all(p("src")).unwrap();
        std::fs::write(p("src/m.rs"), "m").unwrap();
        std::fs::write(p("src/clean.rs"), "c").unwrap();
        std::fs::write(p("skip.txt"), "s").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "more"]).unwrap();
        git.run(["update-index", "--skip-worktree", "skip.txt"])
            .unwrap();
        std::fs::write(p("src/m.rs"), "changed").unwrap();
        std::fs::write(p("new.txt"), "n").unwrap();
        std::fs::write(p("x.log"), "").unwrap();
        std::fs::create_dir_all(p("untracked/deep")).unwrap();
        std::fs::write(p("untracked/f"), "").unwrap();
        std::fs::write(p("untracked/deep/g"), "").unwrap();
        std::fs::create_dir_all(p("target/debug")).unwrap();
        std::fs::write(p("target/debug/bin"), "").unwrap();

        let cases = [
            ("a.txt", WcStatus::Normal, WcStatus::Normal),
            ("src/m.rs", WcStatus::Modified, WcStatus::Modified),
            ("new.txt", WcStatus::Unversioned, WcStatus::Unversioned),
            ("x.log", WcStatus::Ignored, WcStatus::Ignored),
            ("untracked/f", WcStatus::Unversioned, WcStatus::Unversioned),
            (
                "untracked/deep/g",
                WcStatus::Unversioned,
                WcStatus::Unversioned,
            ),
            ("untracked", WcStatus::Unversioned, WcStatus::Unversioned),
            ("target", WcStatus::Ignored, WcStatus::Ignored),
            ("target/debug/bin", WcStatus::Ignored, WcStatus::Ignored),
            ("src", WcStatus::Modified, WcStatus::Modified),
            ("skip.txt", WcStatus::Normal, WcStatus::Normal),
            ("", WcStatus::Modified, WcStatus::Modified),
        ];
        let paths: Vec<_> = cases.iter().map(|(rel, ..)| p(rel)).collect();
        for uam in [false, true] {
            let states = repo.path_states(&paths, uam).unwrap();
            for ((rel, plain, with_uam), (path, state)) in
                cases.iter().zip(paths.iter().zip(&states))
            {
                let expected = if uam { with_uam } else { plain };
                assert_eq!(state.status, *expected, "{rel:?} uam={uam}");
                assert_eq!(
                    repo.path_status_with(path, uam).unwrap(),
                    state.status,
                    "{rel:?} uam={uam} alone"
                );
            }
            let rels: Vec<&str> = cases.iter().map(|(rel, ..)| *rel).collect();
            assert_matches_reference(&repo, dir.path(), &rels);
            let skip = &states[10];
            assert!(skip.skip_worktree && !skip.assume_valid, "{skip:?}");
            assert!(!states[0].skip_worktree);
        }

        // A clean root with only untracked files is Modified with the setting.
        std::fs::write(p("src/m.rs"), "m").unwrap();
        let root = repo.path_states(&[p(""), p("src")], false).unwrap();
        assert_eq!(root[0].status, WcStatus::Normal);
        assert_eq!(root[1].status, WcStatus::Normal);
        let root = repo.path_states(&[p(""), p("src")], true).unwrap();
        assert_eq!(root[0].status, WcStatus::Modified);
        assert_eq!(root[1].status, WcStatus::Normal);
    }

    #[test]
    fn path_states_outside_and_git_dir() {
        let (dir, repo) = fixture();
        let other = tempfile::tempdir().unwrap();
        let states = repo
            .path_states(
                &[
                    other.path().to_owned(),
                    dir.path().join(".git"),
                    dir.path().join(".git/HEAD"),
                ],
                false,
            )
            .unwrap();
        assert!(states.iter().all(|s| *s == PathState::default()));
    }

    #[test]
    fn path_states_use_literal_pathspecs() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("d.txt"), "d").unwrap();
        git.run(["add", "d.txt"]).unwrap();
        git.run(["commit", "-qm", "d"]).unwrap();
        std::fs::write(dir.path().join("[draft].txt"), "x").unwrap();
        let states = repo
            .path_states(
                &[dir.path().join("[draft].txt"), dir.path().join("d.txt")],
                false,
            )
            .unwrap();
        assert_eq!(states[0].status, WcStatus::Unversioned);
        assert_eq!(states[1].status, WcStatus::Normal);
        assert_eq!(
            repo.path_status(dir.path().join("d.txt")).unwrap(),
            WcStatus::Normal
        );
    }

    #[test]
    fn folder_status_from_index() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p(".gitignore"), "ign/\n").unwrap();
        for d in ["added", "u", "ign", "m"] {
            std::fs::create_dir(p(d)).unwrap();
        }
        std::fs::write(p("m/f"), "f").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "m"]).unwrap();
        std::fs::write(p("m/f"), "changed").unwrap();
        std::fs::write(p("added/n"), "n").unwrap();
        git.run(["add", "added/n"]).unwrap();
        std::fs::write(p("u/f"), "").unwrap();
        std::fs::write(p("ign/f"), "").unwrap();

        assert_eq!(repo.folder_status(p("added")).unwrap(), WcStatus::Normal);
        assert_eq!(repo.folder_status(p("m")).unwrap(), WcStatus::Normal);
        assert_eq!(repo.folder_status(p("u")).unwrap(), WcStatus::Unversioned);
        assert_eq!(repo.folder_status(p("ign")).unwrap(), WcStatus::Ignored);
        assert_eq!(repo.folder_status(dir.path()).unwrap(), WcStatus::Normal);
        assert_eq!(repo.folder_status(p(".git")).unwrap(), WcStatus::None);
    }

    #[test]
    fn path_states_keep_mixed_folders_like_before() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p(".gitignore"), "*.log\n").unwrap();
        for f in ["s", "x"] {
            std::fs::write(p(f), f).unwrap();
        }
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "files"]).unwrap();
        // An untracked folder holding an ignored file.
        std::fs::create_dir(p("u")).unwrap();
        std::fs::write(p("u/f"), "").unwrap();
        std::fs::write(p("u/x.log"), "").unwrap();
        // A tracked file replaced on disk by an untracked folder.
        std::fs::remove_file(p("s")).unwrap();
        std::fs::create_dir(p("s")).unwrap();
        std::fs::write(p("s/new"), "").unwrap();
        // A file staged as deleted, with an added file under the same name.
        git.run(["rm", "-q", "x"]).unwrap();
        std::fs::create_dir(p("x")).unwrap();
        std::fs::write(p("x/y"), "y").unwrap();
        git.run(["add", "x/y"]).unwrap();

        assert_eq!(repo.path_status(p("u")).unwrap(), WcStatus::Unversioned);
        assert_eq!(repo.path_status(p("u/x.log")).unwrap(), WcStatus::Ignored);
        assert_eq!(repo.path_status(p("x")).unwrap(), WcStatus::Added);
        let rels = ["u", "u/f", "u/x.log", "s", "s/new", "x", "x/y", "a.txt"];
        for _ in 0..3 {
            assert_matches_reference(&repo, dir.path(), &rels);
        }
    }

    /// A fixture with `*.log`, `e-ign/` and `target/` ignored and a tracked
    /// folder `tracked`.
    fn unknown_paths_fixture() -> (tempfile::TempDir, Repo) {
        let (dir, repo) = fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p(".gitignore"), "*.log\ne-ign/\ntarget/\n").unwrap();
        std::fs::create_dir(p("tracked")).unwrap();
        std::fs::write(p("tracked/f"), "f").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "tracked"]).unwrap();
        (dir, repo)
    }

    #[test]
    fn empty_folders_are_unversioned() {
        let (dir, repo) = unknown_paths_fixture();
        let p = |s: &str| dir.path().join(s);
        for d in [
            "empty",
            "tracked/empty",
            "e-ign",
            "target/sub",
            "only-empty/inner",
        ] {
            std::fs::create_dir_all(p(d)).unwrap();
        }
        let cases = [
            ("empty", WcStatus::Unversioned),
            ("tracked/empty", WcStatus::Unversioned),
            ("e-ign", WcStatus::Ignored),
            ("target/sub", WcStatus::Ignored),
            ("only-empty", WcStatus::Unversioned),
            ("only-empty/inner", WcStatus::Unversioned),
            ("tracked", WcStatus::Normal),
        ];
        for (rel, expected) in cases {
            for uam in [false, true] {
                assert_eq!(
                    repo.path_status_with(p(rel), uam).unwrap(),
                    expected,
                    "{rel} uam={uam}"
                );
            }
        }
        assert_eq!(
            repo.folder_status(p("empty")).unwrap(),
            WcStatus::Unversioned
        );
        assert_eq!(
            repo.folder_status(p("tracked/empty")).unwrap(),
            WcStatus::Unversioned
        );
        assert_eq!(repo.folder_status(p("e-ign")).unwrap(), WcStatus::Ignored);
        let rels: Vec<&str> = cases.iter().map(|(rel, _)| *rel).collect();
        assert_matches_reference(&repo, dir.path(), &rels);
    }

    #[test]
    fn a_folder_of_only_ignored_content_is_unversioned() {
        let (dir, repo) = unknown_paths_fixture();
        let p = |s: &str| dir.path().join(s);
        std::fs::create_dir_all(p("o/deep")).unwrap();
        std::fs::write(p("o/x.log"), "").unwrap();
        std::fs::write(p("o/deep/y.log"), "").unwrap();
        assert_eq!(repo.path_status(p("o")).unwrap(), WcStatus::Unversioned);
        assert_eq!(
            repo.path_status(p("o/deep")).unwrap(),
            WcStatus::Unversioned
        );
        assert_eq!(repo.path_status(p("o/x.log")).unwrap(), WcStatus::Ignored);
        assert_eq!(repo.folder_status(p("o")).unwrap(), WcStatus::Unversioned);
        // A file in an ignored folder stays ignored.
        std::fs::create_dir_all(p("target/debug")).unwrap();
        std::fs::write(p("target/debug/bin"), "").unwrap();
        assert_eq!(repo.path_status(p("target")).unwrap(), WcStatus::Ignored);
        assert_eq!(
            repo.path_status(p("target/debug")).unwrap(),
            WcStatus::Ignored
        );
        assert_matches_reference(
            &repo,
            dir.path(),
            &["o", "o/deep", "o/x.log", "target", "target/debug"],
        );
    }

    #[test]
    fn a_nonexistent_path_has_no_status() {
        let (dir, repo) = unknown_paths_fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        std::fs::write(p("skip.txt"), "s").unwrap();
        git.run(["add", "skip.txt"]).unwrap();
        git.run(["commit", "-qm", "skip"]).unwrap();
        git.run(["update-index", "--skip-worktree", "skip.txt"])
            .unwrap();
        std::fs::create_dir(p("untracked")).unwrap();
        std::fs::write(p("untracked/f"), "").unwrap();
        std::fs::create_dir(p("target")).unwrap();
        std::fs::write(p("target/f"), "").unwrap();

        let missing = [
            "missing",
            "tracked/missing",
            "untracked/missing",
            "target/missing",
            "no-dir/missing",
        ];
        let paths: Vec<_> = missing.iter().map(|m| p(m)).collect();
        for uam in [false, true] {
            for state in repo.path_states(&paths, uam).unwrap() {
                assert_eq!(state, PathState::default(), "uam={uam}");
                assert_eq!(state.status, WcStatus::None);
            }
        }
        for path in &paths {
            assert_eq!(repo.path_status(path).unwrap(), WcStatus::None);
        }

        // The index knows these, so they are still reported.
        std::fs::remove_file(p("tracked/f")).unwrap();
        std::fs::remove_file(p("a.txt")).unwrap();
        std::fs::remove_file(p("skip.txt")).unwrap();
        assert_eq!(repo.path_status(p("a.txt")).unwrap(), WcStatus::Deleted);
        assert_eq!(repo.path_status(p("tracked/f")).unwrap(), WcStatus::Deleted);
        std::fs::remove_dir(p("tracked")).unwrap();
        assert_eq!(repo.path_status(p("tracked")).unwrap(), WcStatus::Deleted);
        // A file staged as deleted has no index entry and is not on disk.
        git.run(["rm", "-q", "--cached", "a.txt"]).unwrap();
        assert_eq!(repo.path_status(p("a.txt")).unwrap(), WcStatus::None);
        git.run(["reset", "-q", "--", "a.txt"]).unwrap();
        let skip = repo.path_states(&[p("skip.txt")], false).unwrap();
        assert_eq!(skip[0].status, WcStatus::Normal);
        assert!(skip[0].skip_worktree);

        let mut rels: Vec<&str> = missing.to_vec();
        rels.extend(["a.txt", "tracked/f", "tracked", "skip.txt"]);
        assert_matches_reference(&repo, dir.path(), &rels);
    }

    #[test]
    fn a_submodule_folder_that_is_not_checked_out_stays_normal() {
        let (dir, repo) = unknown_paths_fixture();
        let git = repo.git();
        let p = |s: &str| dir.path().join(s);
        let sha = "1".repeat(40);
        git.run([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sha},sm"),
        ])
        .unwrap();
        git.run(["commit", "-qm", "gitlink"]).unwrap();
        std::fs::create_dir(p("sm")).unwrap();
        for uam in [false, true] {
            assert_eq!(
                repo.path_status_with(p("sm"), uam).unwrap(),
                WcStatus::Normal
            );
        }
        assert_eq!(repo.folder_status(p("sm")).unwrap(), WcStatus::Normal);
        assert_matches_reference(&repo, dir.path(), &["sm"]);
    }

    #[test]
    fn a_dirty_submodule_marks_its_parent_only_when_recursing() {
        let dir = tempfile::tempdir().unwrap();
        let run = |cwd: &std::path::Path, args: &[&str]| {
            let mut all = vec![
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@x",
                "-c",
                "protocol.file.allow=always",
            ];
            all.extend_from_slice(args);
            crate::git_cli::Git::new(cwd).run(all).unwrap();
        };
        let sub = dir.path().join("sub");
        let top = dir.path().join("top");
        for d in [&sub, &top] {
            std::fs::create_dir(d).unwrap();
            run(d, &["init", "-q"]);
        }
        std::fs::write(sub.join("f"), "1").unwrap();
        run(&sub, &["add", "f"]);
        run(&sub, &["commit", "-qm", "s"]);
        std::fs::create_dir(top.join("d")).unwrap();
        run(
            &top,
            &[
                "submodule",
                "add",
                "-q",
                &crate::git_cli::path_arg(&sub),
                "d/sm",
            ],
        );
        run(&top, &["commit", "-qm", "t"]);
        std::fs::write(top.join("d/sm/f"), "2").unwrap();
        let repo = Repo::discover(&top).unwrap();
        let d = [top.join("d")];
        let state = |recurse| repo.path_states_with(&d, false, recurse).unwrap()[0].status;
        assert_eq!(state(false), WcStatus::Normal);
        assert_eq!(state(true), WcStatus::Modified);

        // A moved commit marks the parent with the option off too.
        run(&top.join("d/sm"), &["commit", "-qam", "s2"]);
        assert_eq!(state(false), WcStatus::Modified);

        // ... unless `submodule.<name>.ignore` says otherwise.
        run(
            &top,
            &[
                "config",
                "-f",
                ".gitmodules",
                "submodule.d/sm.ignore",
                "all",
            ],
        );
        run(&top, &["commit", "-qm", "ignore", "--", ".gitmodules"]);
        let repo = Repo::discover(&top).unwrap();
        let state = |recurse| repo.path_states_with(&d, false, recurse).unwrap()[0].status;
        assert_eq!(state(false), WcStatus::Normal);
        assert_eq!(state(true), WcStatus::Normal);
    }

    #[cfg(unix)]
    #[test]
    fn a_tracked_folder_with_a_non_utf8_name_stays_normal() {
        let (dir, repo) = unknown_paths_fixture();
        let git = repo.git();
        use std::os::unix::ffi::OsStrExt;
        let folder = dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        if let Err(e) = std::fs::create_dir(&folder) {
            eprintln!("skipped: this file system refuses a non-UTF-8 name ({e})");
            return;
        }
        std::fs::write(folder.join("f"), "f").unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "cafe"]).unwrap();
        assert_eq!(repo.path_status(&folder).unwrap(), WcStatus::Normal);
        std::fs::create_dir(folder.join("empty")).unwrap();
        assert_eq!(
            repo.path_status(folder.join("empty")).unwrap(),
            WcStatus::Unversioned
        );
    }

    #[test]
    fn new_action_names() {
        assert_eq!(Action::Merged.name(), "Merged");
        assert_eq!(Action::AssumeValid.name(), "Assume valid/unchanged");
        assert_eq!(Action::SkipWorktree.name(), "Skip worktree");
        assert_eq!(Action::Merged.wc_status(), WcStatus::Modified);
        assert_eq!(Action::SkipWorktree.wc_status(), WcStatus::Normal);
    }

    #[test]
    fn index_flagged_lists_flagged_files() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        for f in ["assume.txt", "skip.txt", "both.txt", "sub/s.txt"] {
            std::fs::write(dir.path().join(f), "x\n").unwrap();
        }
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-q", "-m", "files"]).unwrap();
        git.run([
            "update-index",
            "--assume-unchanged",
            "assume.txt",
            "both.txt",
        ])
        .unwrap();
        git.run([
            "update-index",
            "--skip-worktree",
            "skip.txt",
            "both.txt",
            "sub/s.txt",
        ])
        .unwrap();
        let repo = Repo::discover(repo.workdir()).unwrap();
        let all = repo.index_flagged(&[]).unwrap();
        let got: Vec<(&str, Option<Action>)> =
            all.iter().map(|e| (e.path.as_str(), e.unstaged)).collect();
        assert_eq!(
            got,
            [
                ("assume.txt", Some(Action::AssumeValid)),
                ("both.txt", Some(Action::SkipWorktree)),
                ("skip.txt", Some(Action::SkipWorktree)),
                ("sub/s.txt", Some(Action::SkipWorktree)),
            ]
        );
        assert!(all.iter().all(|e| e.staged.is_none()));
        let sub = repo.index_flagged(&["sub".into()]).unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].path, "sub/s.txt");
    }

    #[test]
    fn merged_paths_differ_from_every_parent() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let w = |f: &str, t: &str| std::fs::write(dir.path().join(f), t).unwrap();
        w("both.txt", "base\n");
        w("one.txt", "base\n");
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-q", "-m", "base"]).unwrap();
        git.run(["checkout", "-q", "-b", "side"]).unwrap();
        w("one.txt", "side\n");
        w("both.txt", "side\n");
        git.run(["commit", "-q", "-am", "side"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        w("a.txt", "main\n");
        git.run(["commit", "-q", "-am", "main"]).unwrap();
        git.run(["merge", "-q", "--no-commit", "side"]).unwrap();
        // Resolve both.txt to something neither parent has.
        w("both.txt", "merged\n");
        git.run(["commit", "-q", "-am", "merge"]).unwrap();
        let merged = repo.merged_paths("HEAD").unwrap();
        assert_eq!(
            merged.into_iter().collect::<Vec<_>>(),
            ["both.txt".to_owned()]
        );
        assert!(repo.merged_paths("HEAD~1").unwrap().is_empty());
    }
}
