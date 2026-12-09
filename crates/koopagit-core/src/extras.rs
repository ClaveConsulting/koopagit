//! Command lines and parsers for the additional dialogs: File Diff, Export,
//! Format Patch, Apply Patches, worktrees, Submodule Add, Request pull and
//! the Repository Browser (see `docs/spec/spec-dialogs-2.md`).

use std::collections::HashMap;
use std::path::Path;

use crate::status::Action;
use crate::{Error, Repo, Result};

fn s(v: &str) -> String {
    v.to_owned()
}

/// The similarity threshold TortoiseGit passes to `-C`/`-M`
/// (`DiffSimilarityIndexThreshold`, default 50).
pub const SIMILARITY: u32 = 50;

/// Whether `rev` denotes the working tree (empty or all zeros).
pub fn is_working_tree(rev: &str) -> bool {
    rev.is_empty() || rev.bytes().all(|b| b == b'0')
}

// ------------------------------------------------------------ File Diff

/// "Diff Options" of the File Diff dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffOptions {
    pub ignore_space_at_eol: bool,
    pub ignore_space_change: bool,
    pub ignore_all_space: bool,
    pub ignore_blank_lines: bool,
}

impl DiffOptions {
    pub fn any(&self) -> bool {
        self.ignore_space_at_eol
            || self.ignore_space_change
            || self.ignore_all_space
            || self.ignore_blank_lines
    }

    /// The `git diff` flags of the checked options.
    pub fn args(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.ignore_space_at_eol {
            v.push(s("--ignore-space-at-eol"));
        }
        if self.ignore_space_change {
            v.push(s("--ignore-space-change"));
        }
        if self.ignore_all_space {
            v.push(s("--ignore-all-space"));
        }
        if self.ignore_blank_lines {
            v.push(s("--ignore-blank-lines"));
        }
        v
    }
}

/// `CGit::GetCommitDiffList`: the changed files between `rev1` (base) and
/// `rev2`; either may be the working tree ([`is_working_tree`]).
pub fn commit_diff_args(rev1: &str, rev2: &str, o: &DiffOptions) -> Vec<String> {
    let similarity = [format!("-C{SIMILARITY}%"), format!("-M{SIMILARITY}%")];
    let mut a;
    if is_working_tree(rev1) || is_working_tree(rev2) {
        a = vec![s("diff"), s("-r")];
        if is_working_tree(rev1) {
            a.push(s("-R"));
        }
        a.push(s("--raw"));
        a.extend(similarity);
        a.extend([s("--numstat"), s("-z")]);
        a.extend(o.args());
        let rev = if is_working_tree(rev1) { rev2 } else { rev1 };
        a.extend([s("--end-of-options"), s(rev), s("--")]);
    } else {
        a = vec![s("diff-tree"), s("-r"), s("--raw")];
        a.extend(similarity);
        a.extend([s("--numstat"), s("-z")]);
        a.extend(o.args());
        a.extend([s("--end-of-options"), s(rev1), s(rev2), s("--")]);
    }
    a
}

/// One row of the File Diff list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub action: Action,
    /// `None` for binary files (`-` in numstat).
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// A gitlink (submodule) entry.
    pub is_submodule: bool,
    /// Whether numstat reported the file at all; files with only ignored
    /// changes (with ignore options) are missing and hidden upstream.
    pub has_stat: bool,
}

impl From<&ChangedFile> for crate::status::StatusEntry {
    /// A committed change as a file-list row (shown as "staged").
    fn from(f: &ChangedFile) -> Self {
        crate::status::StatusEntry {
            path: f.path.clone(),
            old_path: f.old_path.clone(),
            staged: Some(f.action),
            unstaged: None,
        }
    }
}

fn raw_action(code: u8) -> Action {
    match code {
        b'A' => Action::Added,
        b'D' => Action::Deleted,
        b'R' => Action::Renamed,
        b'C' => Action::Copied,
        b'U' => Action::Unmerged,
        _ => Action::Modified,
    }
}

/// Parses `--raw --numstat -z` output (raw records first, then numstat).
pub fn parse_raw_numstat(out: &str) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut it = out.split('\0').peekable();
    while let Some(tok) = it.next() {
        if tok.is_empty() {
            continue;
        }
        let tok = tok.trim_start_matches('\n');
        if let Some(raw) = tok.strip_prefix(':') {
            // :<srcmode> <dstmode> <src> <dst> <status>
            let fields: Vec<&str> = raw.split(' ').collect();
            let status = fields.get(4).copied().unwrap_or("M");
            let code = status.bytes().next().unwrap_or(b'M');
            let dst_mode = fields.get(1).copied().unwrap_or("");
            let src_mode = fields.first().copied().unwrap_or("");
            let first = it.next().unwrap_or_default().to_owned();
            let (path, old) = if matches!(code, b'R' | b'C') {
                (it.next().unwrap_or_default().to_owned(), Some(first))
            } else {
                (first, None)
            };
            index.insert(path.clone(), files.len());
            files.push(ChangedFile {
                path,
                old_path: old,
                action: raw_action(code),
                added: None,
                removed: None,
                is_submodule: dst_mode == "160000" || src_mode == "160000",
                has_stat: false,
            });
        } else {
            let mut parts = tok.splitn(3, '\t');
            let (Some(a), Some(d), Some(p)) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let path = if p.is_empty() {
                let _old = it.next();
                it.next().unwrap_or_default().to_owned()
            } else {
                p.to_owned()
            };
            if let Some(&i) = index.get(&path) {
                let f = &mut files[i];
                f.added = a.parse().ok();
                f.removed = d.parse().ok();
                f.has_stat = true;
            }
        }
    }
    files
}

impl Repo {
    /// The File Diff list between `rev1` (base) and `rev2`. With
    /// `common_ancestor`, `rev1` is replaced by `merge-base(rev1, rev2)`.
    pub fn changed_files(
        &self,
        rev1: &str,
        rev2: &str,
        o: &DiffOptions,
        common_ancestor: bool,
    ) -> Result<Vec<ChangedFile>> {
        let mut base = rev1.to_owned();
        if common_ancestor
            && !is_working_tree(rev1)
            && !is_working_tree(rev2)
            && let Ok(mb) = self
                .git()
                .run(["merge-base", "--end-of-options", rev1, rev2])
        {
            let mb = mb.trim();
            if !mb.is_empty() {
                base = mb.to_owned();
            }
        }
        if is_working_tree(&base) || is_working_tree(rev2) {
            // Refresh stat info so unchanged files don't show up (RefreshGitIndex).
            // `--unmerged` keeps a conflicted index from failing the refresh. Any other
            // failure (such as another process holding `index.lock`) is returned: the list
            // may show files as changed that are not.
            self.git()
                .run(["update-index", "-q", "--unmerged", "--refresh"])?;
        }
        let out = self.git().run(commit_diff_args(&base, rev2, o))?;
        let mut files = parse_raw_numstat(&out);
        if o.any() {
            files.retain(|f| f.is_submodule || f.has_stat);
        }
        Ok(files)
    }

    /// `<short hash>: <subject>` of a revision, as shown under each version box.
    pub fn rev_summary(&self, rev: &str) -> Option<(String, String, i64)> {
        if is_working_tree(rev) {
            return None;
        }
        let out = self
            .git()
            .run([
                "log",
                "-1",
                "--format=%h%x00%s%x00%ct",
                "--end-of-options",
                rev,
                "--",
            ])
            .ok()?;
        let mut p = out.trim_end().split('\0');
        Some((
            p.next()?.to_owned(),
            p.next().unwrap_or_default().to_owned(),
            p.next().and_then(|t| t.parse().ok()).unwrap_or(0),
        ))
    }

    /// Each parent of commit `rev`, in parent order: its full id and its
    /// subject line. Read in-process, for the RefLog's merge menus and Revert.
    pub fn parent_summaries(&self, rev: &str) -> Result<Vec<(String, String)>> {
        let commit = self
            .gix()
            .rev_parse_single(rev)
            .map_err(Error::gix)?
            .object()
            .map_err(Error::gix)?
            .peel_to_commit()
            .map_err(Error::gix)?;
        commit
            .parent_ids()
            .map(|id| {
                let parent = id
                    .object()
                    .map_err(Error::gix)?
                    .try_into_commit()
                    .map_err(Error::gix)?;
                let subject = parent.message().map_err(Error::gix)?.summary().to_string();
                Ok((id.to_string(), subject))
            })
            .collect()
    }

    /// Resolves `rev` to a commit id, or `None` if it isn't a valid revision.
    pub fn resolve_commit(&self, rev: &str) -> Option<String> {
        self.git()
            .run([
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ])
            .ok()
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
    }
}

// ------------------------------------------------------------ Export

/// Adds `.zip` when the file name has no extension (`CExportDlg::OnOK`).
pub fn export_file_name(file: &str) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    if name.contains('.') {
        file.to_owned()
    } else {
        format!("{file}.zip")
    }
}

/// `git archive --output=<file> --verbose --end-of-options <version>`.
pub fn export_args(file: &str, version: &str) -> Vec<String> {
    vec![
        s("archive"),
        format!("--output={file}"),
        s("--verbose"),
        s("--end-of-options"),
        s(version),
    ]
}

// ------------------------------------------------------------ Format Patch

/// The Version group of the Format Patch dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchRange {
    Since(String),
    Number(u32),
    Range(String, String),
}

/// `git format-patch[ --no-prefix] -o <dir> <range> --`.
pub fn format_patch_args(no_prefix: bool, dir: &str, range: &PatchRange) -> Vec<String> {
    let mut a = vec![s("format-patch")];
    if no_prefix {
        a.push(s("--no-prefix"));
    }
    a.extend([s("-o"), s(dir)]);
    match range {
        PatchRange::Since(r) => a.extend([s("--end-of-options"), r.clone()]),
        PatchRange::Number(n) => a.push(format!("-{n}")),
        PatchRange::Range(f, t) => a.extend([s("--end-of-options"), format!("{f}..{t}")]),
    }
    a.push(s("--"));
    a
}

// ------------------------------------------------------------ Apply Patches

/// Options of the Apply Patches dialog (defaults as upstream).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmOptions {
    pub three_way: bool,
    pub ignore_space_change: bool,
    pub sign_off: bool,
    pub keep_cr: bool,
}

impl Default for AmOptions {
    fn default() -> Self {
        AmOptions {
            three_way: true,
            ignore_space_change: true,
            sign_off: false,
            keep_cr: true,
        }
    }
}

/// `git am [--signoff ][--3way ][--ignore-space-change ][--keep-cr ]-- <patch>`.
pub fn am_args(o: &AmOptions, patch: &str) -> Vec<String> {
    let mut a = vec![s("am")];
    if o.sign_off {
        a.push(s("--signoff"));
    }
    if o.three_way {
        a.push(s("--3way"));
    }
    if o.ignore_space_change {
        a.push(s("--ignore-space-change"));
    }
    if o.keep_cr {
        a.push(s("--keep-cr"));
    }
    a.extend([s("--"), s(patch)]);
    a
}

/// Answers to "previous rebase directory rebase-apply still exists".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmControl {
    Abort,
    Skip,
    Resolved,
}

pub fn am_control_args(c: AmControl) -> Vec<String> {
    let flag = match c {
        AmControl::Abort => "--abort",
        AmControl::Skip => "--skip",
        AmControl::Resolved => "--resolved",
    };
    vec![s("am"), s(flag)]
}

impl Repo {
    /// `CTGitPath::HasRebaseApply`: a `git am` / rebase-apply session is active.
    pub fn am_in_progress(&self) -> bool {
        self.git_dir().join("rebase-apply").exists()
    }
}

// ------------------------------------------------------------ Worktrees

/// Options of the New Worktree dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeAdd {
    pub path: String,
    /// Empty or `HEAD` means "current HEAD" (no commit-ish passed).
    pub version: String,
    pub checkout: bool,
    pub force: bool,
    pub detach: bool,
    pub new_branch: Option<String>,
}

/// `git worktree add[ --no-checkout][ --force][ --detach | -b <name>] -- <dir> [<version>]`.
pub fn worktree_add_args(o: &WorktreeAdd) -> Vec<String> {
    let mut a = vec![s("worktree"), s("add")];
    if !o.checkout {
        a.push(s("--no-checkout"));
    }
    if o.force {
        a.push(s("--force"));
    }
    if o.detach {
        a.push(s("--detach"));
    } else if let Some(b) = &o.new_branch {
        a.extend([s("-b"), b.clone()]);
    }
    a.extend([s("--"), o.path.clone()]);
    if !o.version.is_empty() && o.version != "HEAD" {
        a.push(o.version.clone());
    }
    a
}

/// `git worktree remove[ --force] -- <path>`.
pub fn worktree_remove_args(path: &str, force: bool) -> Vec<String> {
    let mut a = vec![s("worktree"), s("remove")];
    if force {
        a.push(s("--force"));
    }
    a.extend([s("--"), s(path)]);
    a
}

/// Default directory of a new worktree: `<repo>-worktree`, or the bare
/// repository path without `.git`.
pub fn default_worktree_dir(repo_dir: &str) -> String {
    let trimmed = repo_dir.trim_end_matches(['/', '\\']);
    match trimmed.strip_suffix(".git") {
        Some(base) if !base.is_empty() && !base.ends_with(['/', '\\']) => base.to_owned(),
        _ => format!("{trimmed}-worktree"),
    }
}

/// Target of `dropnewworktree`: `<target>/<repo name without .git>`, unless
/// that is the repository itself.
pub fn drop_worktree_dir(target: &str, repo_dir: &str) -> String {
    let name = repo_dir
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let name = name.strip_suffix(".git").unwrap_or(name);
    let sep = if target.contains('\\') && !target.contains('/') {
        '\\'
    } else {
        '/'
    };
    let mut t = target.trim_end_matches(['/', '\\']).to_owned();
    t.push(sep);
    let candidate = format!("{t}{name}");
    if same_path(&candidate, repo_dir) {
        t
    } else {
        candidate
    }
}

fn same_path(a: &str, b: &str) -> bool {
    let n = |p: &str| p.trim_end_matches(['/', '\\']).replace('\\', "/");
    n(a) == n(b)
}

/// New-branch proposal when the version changes (`OnVersionChanged`):
/// returns `(name, create_branch)`. `mode`: 0 HEAD, 1 Branch, 2 Tag, 3 Commit.
pub fn worktree_branch_proposal(mode: i32, version: &str, dir: &str) -> (String, bool) {
    let after = |prefix: &str| -> Option<String> {
        let rest = version.strip_prefix(prefix)?;
        let i = rest.find('/')?;
        Some(rest[i + 1..].to_owned())
    };
    let (name, mut branch) = if mode == 0 {
        let leaf = dir
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned();
        (leaf, false)
    } else if let Some(rest) = version.strip_prefix("origin/") {
        (rest.to_owned(), true)
    } else if let Some(n) = after("remotes/") {
        (n, true)
    } else {
        let v = if let Some(h) = version.strip_prefix("refs/heads/") {
            h.to_owned()
        } else if mode == 3 {
            version.chars().take(8).collect()
        } else {
            version.to_owned()
        };
        (format!("Branch_{v}"), false)
    };
    if mode == 2 || mode == 3 {
        branch = true;
    }
    (name, branch)
}

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub head: String,
    /// Short branch name, or `detached HEAD` like upstream.
    pub branch: String,
    pub is_main: bool,
    pub bare: bool,
    pub locked: bool,
    pub lock_reason: String,
    pub prunable: bool,
}

pub fn parse_worktree_list(out: &str) -> Vec<Worktree> {
    let mut list = Vec::new();
    for (i, block) in out
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .enumerate()
    {
        let mut w = Worktree {
            is_main: i == 0,
            ..Default::default()
        };
        for line in block.lines() {
            let (k, v) = line.split_once(' ').unwrap_or((line, ""));
            match k {
                "worktree" => w.path = v.to_owned(),
                "HEAD" => w.head = v.to_owned(),
                "branch" => w.branch = v.strip_prefix("refs/heads/").unwrap_or(v).to_owned(),
                "detached" => w.branch = s("detached HEAD"),
                "bare" => w.bare = true,
                "locked" => {
                    w.locked = true;
                    w.lock_reason = v.to_owned();
                }
                "prunable" => w.prunable = true,
                _ => {}
            }
        }
        list.push(w);
    }
    list
}

impl Repo {
    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        Ok(parse_worktree_list(&self.git().run([
            "worktree",
            "list",
            "--porcelain",
        ])?))
    }
}

// ------------------------------------------------------------ Submodule Add / Request pull

/// `git submodule add[ -b <branch>| --force] -- <repo> <path>`. Upstream
/// quirk kept: `--force` replaces `-b <branch>` (`SubmoduleCommand.cpp:47-51`).
pub fn submodule_add_args(
    repo: &str,
    path: &str,
    branch: Option<&str>,
    force: bool,
) -> Vec<String> {
    let mut a = vec![s("submodule"), s("add")];
    if force {
        a.push(s("--force"));
    } else if let Some(b) = branch {
        a.extend([s("-b"), s(b)]);
    }
    a.extend([s("--"), s(repo), s(path)]);
    a
}

/// Path proposal after editing the URL: the repo name (without `.git`)
/// appended to the path the dialog started with (`OnRepoEndEdit`).
pub fn submodule_path_for_url(base_path: &str, url: &str) -> String {
    let name = url
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or_default();
    let name = name.strip_suffix(".git").unwrap_or(name);
    if base_path.is_empty() {
        name.to_owned()
    } else {
        format!("{}/{name}", base_path.trim_end_matches(['/', '\\']))
    }
}

/// `git request-pull -- <start> <url> <end>`.
pub fn request_pull_args(start: &str, url: &str, end: &str) -> Vec<String> {
    vec![s("request-pull"), s("--"), s(start), s(url), s(end)]
}

// ------------------------------------------------------------ Repository Browser

/// Kind of a tree entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    Submodule,
}

/// One entry of a tree at a revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Full repository-relative path.
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
    pub oid: String,
    pub size: Option<u64>,
    pub executable: bool,
    pub symlink: bool,
    /// A folder whose own tree holds at least one folder.
    pub has_subfolders: bool,
}

impl Repo {
    /// The root tree id of `rev`, for the Repository Browser.
    pub fn tree_id(&self, rev: &str) -> Result<String> {
        let tree = self
            .gix()
            .rev_parse_single(rev)
            .map_err(Error::gix)?
            .object()
            .map_err(Error::gix)?
            .peel_to_tree()
            .map_err(Error::gix)?;
        Ok(tree.id.to_string())
    }

    /// The direct children of `dir` (`""` is the root) in the tree `tree`,
    /// folders first, then by lowercase name, like the browser's default sort.
    pub fn tree_level(&self, tree: &str, dir: &str) -> Result<Vec<TreeEntry>> {
        let repo = self.gix();
        let id = gix::ObjectId::from_hex(tree.as_bytes()).map_err(Error::gix)?;
        let mut level = repo.find_tree(id).map_err(Error::gix)?;
        if !dir.is_empty() {
            let entry = level
                .lookup_entry(dir.split('/'))
                .map_err(Error::gix)?
                .filter(|e| e.mode().is_tree())
                .ok_or_else(|| Error::Gix(format!("'{dir}' is not a folder in tree {tree}")))?;
            level = repo.find_tree(entry.object_id()).map_err(Error::gix)?;
        }
        let decoded = level.decode().map_err(Error::gix)?;
        let mut entries = Vec::with_capacity(decoded.entries.len());
        for e in &decoded.entries {
            let name = e.filename.to_string();
            let kind = if e.mode.is_tree() {
                EntryKind::Folder
            } else if e.mode.is_commit() {
                EntryKind::Submodule
            } else {
                EntryKind::File
            };
            let (size, has_subfolders) = match kind {
                EntryKind::File => (
                    Some(repo.find_header(e.oid).map_err(Error::gix)?.size()),
                    false,
                ),
                EntryKind::Folder => {
                    let sub = repo.find_tree(e.oid).map_err(Error::gix)?;
                    let sub = sub.decode().map_err(Error::gix)?;
                    (None, sub.entries.iter().any(|c| c.mode.is_tree()))
                }
                EntryKind::Submodule => (None, false),
            };
            entries.push(TreeEntry {
                path: if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                },
                name,
                kind,
                oid: e.oid.to_string(),
                size,
                executable: e.mode.is_executable(),
                symlink: e.mode.is_link(),
                has_subfolders,
            });
        }
        entries.sort_by_cached_key(|e| (e.kind != EntryKind::Folder, e.name.to_lowercase()));
        Ok(entries)
    }
}

/// "Revert to this revision" for many items in one call: the paths go to
/// standard input ([`revert_input`]), so no command line grows with them.
pub fn revert_args(rev: &str) -> Vec<String> {
    [
        "checkout",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
        "--end-of-options",
        rev,
        "--",
    ]
    .map(s)
    .to_vec()
}

/// The standard input for [`revert_args`]: each path ended by a NUL byte.
pub fn revert_input<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    input
}

impl Repo {
    /// Writes `path` at `rev` to `dest` (`git show <rev>:<path>`), streaming
    /// git's output into a temporary file beside `dest` that replaces it only
    /// when git succeeds. On failure `dest` is untouched and the temporary
    /// file is removed; a failed `git show` is [`Error::GitFailed`].
    pub fn save_blob(&self, rev: &str, path: &str, dest: &Path) -> Result<()> {
        let name = dest
            .file_name()
            .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
        let tmp = dest.with_file_name(format!(".{name}.koopagit-{}.tmp", std::process::id()));
        let spec = format!("{rev}:{path}");
        let run = || -> Result<()> {
            let file = std::fs::File::create(&tmp)?;
            let out = self
                .git()
                .command(["show", "--end-of-options", spec.as_str()])?
                .stdout(file)
                .stderr(std::process::Stdio::piped())
                .output()?;
            if !out.status.success() {
                return Err(Error::GitFailed {
                    args: format!("show {spec}"),
                    code: out.status.code(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                });
            }
            std::fs::rename(&tmp, dest)?;
            Ok(())
        };
        let res = run();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }
}

/// `StrFormatByteSize64`-like size text (`12 bytes`, `1.5 KB`, ...).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.2} {}", UNITS[u])
    } else if v < 100.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    fn line(v: &[String]) -> String {
        v.join(" ")
    }

    #[test]
    fn builders() {
        assert_eq!(export_file_name("/tmp/out"), "/tmp/out.zip");
        assert_eq!(export_file_name("/tmp/a.b/out.tar"), "/tmp/a.b/out.tar");
        assert_eq!(
            line(&export_args("/x.zip", "v1")),
            "archive --output=/x.zip --verbose --end-of-options v1"
        );
        assert_eq!(
            line(&format_patch_args(true, "/p", &PatchRange::Number(3))),
            "format-patch --no-prefix -o /p -3 --"
        );
        assert_eq!(
            line(&format_patch_args(
                false,
                "/p",
                &PatchRange::Range("a".into(), "b".into())
            )),
            "format-patch -o /p --end-of-options a..b --"
        );
        assert_eq!(
            line(&am_args(&AmOptions::default(), "x.patch")),
            "am --3way --ignore-space-change --keep-cr -- x.patch"
        );
        assert_eq!(line(&am_control_args(AmControl::Resolved)), "am --resolved");
        assert_eq!(
            line(&submodule_add_args("u", "p", Some("dev"), true)),
            "submodule add --force -- u p"
        );
        assert_eq!(
            line(&submodule_add_args("u", "p", Some("dev"), false)),
            "submodule add -b dev -- u p"
        );
        assert_eq!(
            submodule_path_for_url("libs", "https://h/x/foo.git"),
            "libs/foo"
        );
        assert_eq!(submodule_path_for_url("", "git@h:foo.git"), "foo");
        assert_eq!(
            line(&request_pull_args("a", "u", "HEAD")),
            "request-pull -- a u HEAD"
        );
        assert_eq!(format_size(12), "12 bytes");
        assert_eq!(format_size(1536), "1.50 KB");
    }

    #[test]
    fn worktree_helpers() {
        assert_eq!(default_worktree_dir("/r/proj"), "/r/proj-worktree");
        assert_eq!(default_worktree_dir("/r/proj.git"), "/r/proj");
        assert_eq!(drop_worktree_dir("/t/", "/r/proj.git"), "/t/proj");
        assert_eq!(drop_worktree_dir("/r", "/r/proj"), "/r/");
        assert_eq!(
            worktree_branch_proposal(1, "remotes/origin/dev", "/w"),
            ("dev".to_owned(), true)
        );
        assert_eq!(
            worktree_branch_proposal(0, "HEAD", "/a/b-wt"),
            ("b-wt".to_owned(), false)
        );
        assert_eq!(
            worktree_branch_proposal(3, "0123456789abcdef", "/w"),
            ("Branch_01234567".to_owned(), true)
        );
        let o = WorktreeAdd {
            path: "/w".into(),
            version: "HEAD".into(),
            checkout: false,
            force: true,
            detach: false,
            new_branch: Some("b".into()),
        };
        assert_eq!(
            line(&worktree_add_args(&o)),
            "worktree add --no-checkout --force -b b -- /w"
        );
        assert_eq!(
            line(&worktree_remove_args("/w", true)),
            "worktree remove --force -- /w"
        );
        let list = parse_worktree_list(
            "worktree /r\nHEAD abc\nbranch refs/heads/main\n\nworktree /w\nHEAD def\ndetached\nlocked moving\n\n",
        );
        assert_eq!(list.len(), 2);
        assert!(list[0].is_main && list[0].branch == "main");
        assert_eq!(list[1].branch, "detached HEAD");
        assert!(list[1].locked && list[1].lock_reason == "moving");
    }

    #[test]
    fn changed_files_between_revisions_and_worktree() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("b.txt"), "b\nb2\n").unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\nmore\n").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "two"]).unwrap();
        git.run(["mv", "b.txt", "c.txt"]).unwrap();
        git.run(["commit", "-qm", "rename"]).unwrap();

        let files = repo
            .changed_files("HEAD~2", "HEAD~1", &DiffOptions::default(), false)
            .unwrap();
        let a = files.iter().find(|f| f.path == "a.txt").unwrap();
        assert_eq!(
            (a.action, a.added, a.removed),
            (Action::Modified, Some(1), Some(0))
        );
        assert_eq!(
            files.iter().find(|f| f.path == "b.txt").unwrap().action,
            Action::Added
        );

        let renamed = repo
            .changed_files("HEAD~1", "HEAD", &DiffOptions::default(), false)
            .unwrap();
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].action, Action::Renamed);
        assert_eq!(renamed[0].old_path.as_deref(), Some("b.txt"));
        assert_eq!(renamed[0].path, "c.txt");

        std::fs::write(dir.path().join("a.txt"), "a\nmore\n \n").unwrap();
        let wt = repo
            .changed_files("HEAD", "", &DiffOptions::default(), false)
            .unwrap();
        assert_eq!(wt.len(), 1);
        let ignoring = DiffOptions {
            ignore_all_space: true,
            ignore_blank_lines: true,
            ..Default::default()
        };
        assert!(
            repo.changed_files("HEAD", "", &ignoring, false)
                .unwrap()
                .is_empty()
        );
        let (short, subject, _) = repo.rev_summary("HEAD").unwrap();
        assert_eq!(subject, "rename");
        assert!(!short.is_empty());
        assert!(repo.resolve_commit("nope").is_none());
    }

    #[test]
    fn changed_files_reports_a_failed_index_refresh() {
        let (dir, repo) = fixture();
        let o = DiffOptions::default();
        // `update-index --refresh` takes `index.lock` only when it has to rewrite the
        // index, which needs a tracked file whose stat data is stale but whose content
        // is the same. Without this, a slow machine never needs the lock and the call
        // succeeds.
        let file = std::fs::File::options()
            .write(true)
            .open(dir.path().join("a.txt"))
            .unwrap();
        file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        drop(file);
        std::fs::write(dir.path().join(".git/index.lock"), "").unwrap();
        assert!(repo.changed_files("HEAD", "", &o, false).is_err());
        std::fs::remove_file(dir.path().join(".git/index.lock")).unwrap();
        assert!(
            repo.changed_files("HEAD", "", &o, false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn changed_files_survives_a_merge_conflict() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "side"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "side\n").unwrap();
        git.run(["commit", "-qam", "side"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "main\n").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(git.run(["merge", "side"]).is_err(), "expected a conflict");
        let files = repo
            .changed_files("HEAD", "", &DiffOptions::default(), false)
            .unwrap();
        assert!(files.iter().any(|f| f.path == "a.txt"), "{files:?}");
    }

    #[test]
    fn a_revision_that_looks_like_an_option_is_not_one() {
        let (dir, repo) = fixture();
        let out = dir.path().join("x");
        let rev = format!("--output={}", out.display());
        assert!(repo.rev_summary(&rev).is_none());
        assert!(repo.resolve_commit(&rev).is_none());
        assert!(repo.tree_id(&rev).is_err());
        assert!(!out.exists(), "git read the revision as --output");
    }

    #[test]
    fn tree_levels() {
        let (dir, repo) = fixture();
        let root = dir.path();
        for (path, text) in [
            ("src/main.rs", "fn main() {}\n"),
            ("src/lib/x.rs", "x\n"),
            ("src/lib/deep/y.rs", "y\n"),
            ("Zeta/z.txt", "zz\n"),
            ("run.sh", "#!/bin/sh\n"),
            ("B.txt", "b\n"),
        ] {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let git = repo.git();
        git.run(["add", "."]).unwrap();
        git.run(["update-index", "--chmod=+x", "run.sh"]).unwrap();
        let head = git.run(["rev-parse", "HEAD"]).unwrap();
        git.run([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},vendor", head.trim()),
        ])
        .unwrap();
        git.run(["commit", "-qm", "tree"]).unwrap();

        let tree = repo.tree_id("HEAD").unwrap();
        assert_eq!(tree, git.run(["rev-parse", "HEAD^{tree}"]).unwrap().trim());
        let top = repo.tree_level(&tree, "").unwrap();
        let view: Vec<_> = top
            .iter()
            .map(|e| {
                (
                    e.path.as_str(),
                    e.name.as_str(),
                    e.kind,
                    e.size,
                    e.has_subfolders,
                    e.executable,
                )
            })
            .collect();
        assert_eq!(
            view,
            [
                ("src", "src", EntryKind::Folder, None, true, false),
                ("Zeta", "Zeta", EntryKind::Folder, None, false, false),
                ("a.txt", "a.txt", EntryKind::File, Some(2), false, false),
                ("B.txt", "B.txt", EntryKind::File, Some(2), false, false),
                ("run.sh", "run.sh", EntryKind::File, Some(10), false, true),
                ("vendor", "vendor", EntryKind::Submodule, None, false, false),
            ]
        );
        assert_eq!(top[5].oid, head.trim());
        assert!(top.iter().all(|e| !e.symlink));

        let src = repo.tree_level(&tree, "src").unwrap();
        let names: Vec<(&str, bool, Option<u64>)> = src
            .iter()
            .map(|e| (e.path.as_str(), e.has_subfolders, e.size))
            .collect();
        assert_eq!(
            names,
            [("src/lib", true, None), ("src/main.rs", false, Some(13))]
        );
        let lib = repo.tree_level(&tree, "src/lib").unwrap();
        let names: Vec<(&str, bool)> = lib
            .iter()
            .map(|e| (e.path.as_str(), e.has_subfolders))
            .collect();
        assert_eq!(names, [("src/lib/deep", false), ("src/lib/x.rs", false)]);

        assert!(repo.tree_level(&tree, "nope").is_err());
        assert!(repo.tree_level(&tree, "a.txt").is_err());
        assert!(repo.tree_id("no-such-rev").is_err());
    }

    #[test]
    fn save_blob_replaces_only_on_success() {
        let (dir, repo) = fixture();
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("saved.txt");
        repo.save_blob("HEAD", "a.txt", &dest).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "a\n");

        std::fs::write(&dest, "keep me").unwrap();
        let err = repo.save_blob("HEAD", "missing.txt", &dest).unwrap_err();
        assert!(matches!(err, crate::Error::GitFailed { ref stderr, .. } if !stderr.is_empty()));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "keep me");
        let names: Vec<_> = std::fs::read_dir(out.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["saved.txt"]);
        drop(dir);
    }

    #[test]
    fn revert_many_paths_in_one_call() {
        let (dir, repo) = fixture();
        let root = dir.path();
        for f in ["b.txt", "c d.txt"] {
            std::fs::write(root.join(f), "orig\n").unwrap();
        }
        let git = repo.git();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "three"]).unwrap();
        for f in ["a.txt", "b.txt", "c d.txt"] {
            std::fs::write(root.join(f), "changed\n").unwrap();
        }
        let out = git
            .output_with_input(revert_args("HEAD"), &revert_input(["a.txt", "c d.txt"]))
            .unwrap();
        assert!(out.success(), "{}", out.stderr);
        let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap();
        assert_eq!(read("a.txt"), "a\n");
        assert_eq!(read("c d.txt"), "orig\n");
        assert_eq!(read("b.txt"), "changed\n");

        // A path missing from the revision fails before any file is written.
        std::fs::write(root.join("a.txt"), "changed\n").unwrap();
        let out = git
            .output_with_input(revert_args("HEAD"), &revert_input(["a.txt", "nope.txt"]))
            .unwrap();
        assert!(!out.success());
        assert_eq!(read("a.txt"), "changed\n");
    }

    #[test]
    fn parent_summaries_in_order() {
        let (_dir, repo) = fixture();
        let git = repo.git();
        for args in [
            &["checkout", "-q", "-b", "side"][..],
            &["commit", "-q", "--allow-empty", "-m", "side work\n\nbody"],
            &["checkout", "-q", "main"],
            &["commit", "-q", "--allow-empty", "-m", "main work"],
            &["merge", "-q", "--no-ff", "-m", "merge", "side"],
        ] {
            git.run(args.iter().copied()).unwrap();
        }
        let id = |r: &str| git.run(["rev-parse", r]).unwrap().trim().to_owned();
        assert_eq!(
            repo.parent_summaries("HEAD").unwrap(),
            [
                (id("HEAD^1"), "main work".to_owned()),
                (id("HEAD^2"), "side work".to_owned())
            ]
        );
        assert_eq!(
            repo.parent_summaries("HEAD^1").unwrap(),
            [(id("HEAD~2"), "initial".to_owned())]
        );
        assert!(repo.parent_summaries("HEAD~2").unwrap().is_empty());
        assert!(repo.parent_summaries("no-such-rev").is_err());
    }

    #[test]
    fn export_format_patch_am_and_worktree_run() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let out = tempfile::tempdir().unwrap();
        let zip = out.path().join("x.zip");
        git.run(export_args(&zip.to_string_lossy(), "HEAD"))
            .unwrap();
        assert!(zip.exists());

        std::fs::write(dir.path().join("a.txt"), "patched\n").unwrap();
        git.run(["commit", "-qam", "patch me"]).unwrap();
        let pdir = out.path().join("patches");
        git.run(format_patch_args(
            false,
            &pdir.to_string_lossy(),
            &PatchRange::Number(1),
        ))
        .unwrap();
        let patch = std::fs::read_dir(&pdir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        git.run(["reset", "-q", "--hard", "HEAD~1"]).unwrap();
        git.run(am_args(&AmOptions::default(), &patch.to_string_lossy()))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "patched\n"
        );
        assert!(!repo.am_in_progress());

        let wt = out.path().join("wt");
        git.run(worktree_add_args(&WorktreeAdd {
            path: wt.to_string_lossy().into_owned(),
            version: String::new(),
            checkout: true,
            new_branch: Some("wtb".into()),
            ..Default::default()
        }))
        .unwrap();
        let list = repo.worktrees().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].branch, "wtb");
        git.run(worktree_remove_args(&wt.to_string_lossy(), false))
            .unwrap();
        assert_eq!(repo.worktrees().unwrap().len(), 1);
    }
}
