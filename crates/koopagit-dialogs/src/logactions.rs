//! Executes log-list context-menu actions (`CGitLogList::ContextMenuAction`,
//! spec-menus.md §2.3). Shared by the Log dialog and the Sync dialog's
//! In/Out Commits lists.
//!
//! Everything here runs inside another dialog's event loop, so confirmations,
//! progress windows and the notes editor are non-blocking windows.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use koopagit_core::Repo;
use koopagit_core::git_cli::{Git, chunk_args, decode};
use koopagit_core::history::{WORKING_TREE_REV, parse_name_status_z};
use koopagit_core::launcher::Invocation;
use koopagit_core::log::LogEntry;
use slint::ComponentHandle;

use crate::log_menu::{
    ALL_PARENTS, CopyCommit, DELETE_ALL, EXTRA_AFTER_MERGE, LogAction, ONLY_MERGED, copy_text,
};
use crate::progress::{EndRules, PostAction, ProgressJob};
use crate::{NotesDialog, keep_alive, spawn_launcher};

/// The empty tree, used as "previous revision" of a root commit.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The working-tree pseudo-row has an empty id.
pub fn is_wc(e: &LogEntry) -> bool {
    e.id.is_empty()
}

/// Parent `k` (1-based) of `e`, or the empty tree for a root commit.
pub fn parent(e: &LogEntry, k: usize) -> String {
    e.parents
        .get(k.saturating_sub(1))
        .cloned()
        .unwrap_or_else(|| EMPTY_TREE.to_owned())
}

/// Full ref names of a commit's labels.
pub fn full_refs(e: &LogEntry) -> Vec<String> {
    use koopagit_core::log::RefKind;
    e.refs
        .iter()
        .map(|r| match r.kind {
            RefKind::CurrentBranch | RefKind::LocalBranch => format!("refs/heads/{}", r.name),
            RefKind::RemoteBranch => format!("refs/remotes/{}", r.name),
            RefKind::Tag => format!("refs/tags/{}", r.name),
            RefKind::Stash => "refs/stash".to_owned(),
            RefKind::Other => r.name.clone(),
        })
        .collect()
}

/// `StripRefName`: drops `refs/heads/`, otherwise `refs/`.
fn strip_ref(r: &str) -> String {
    r.strip_prefix("refs/heads/")
        .or_else(|| r.strip_prefix("refs/"))
        .unwrap_or(r)
        .to_owned()
}

/// Where a log-list action runs.
#[derive(Clone)]
pub struct LogActions {
    pub workdir: PathBuf,
    /// The single file the log is for (Blame entries).
    pub file: Option<PathBuf>,
    /// The path the log was opened for (`/path`), for range logs.
    pub log_path: PathBuf,
    /// The list's date format, so the clipboard "Date:" matches the list;
    /// `None` gives the short date in the commit's own offset.
    pub date: Option<crate::format::DateFormat>,
    /// Reloads the list after git changed something.
    pub reload: Rc<dyn Fn()>,
    /// Focuses the filter box ("Search log messages...").
    pub find: Rc<dyn Fn()>,
    /// Shows text the clipboard could not take.
    pub show_text: Rc<dyn Fn(String)>,
    /// The list is the reflog (clipboard formats differ).
    pub reflog: bool,
    /// Counts the copies started; only the newest one reaches the clipboard.
    pub copy_generation: Rc<Cell<u64>>,
}

/// Commits per batched `git` run of a copy.
const COPY_CHUNK: usize = 1000;

/// What a copy format prints beyond the loaded entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CopyNeeds {
    notes: bool,
    tags: bool,
    paths: bool,
}

impl CopyNeeds {
    /// The fields `copy_text` reads for `action`.
    fn of(action: LogAction, reflog: bool) -> Self {
        let full = !reflog && matches!(action, LogAction::CopyFull | LogAction::CopyNoPaths);
        CopyNeeds {
            notes: full,
            tags: full,
            paths: full && action == LogAction::CopyFull,
        }
    }

    fn any(self) -> bool {
        self.notes || self.tags || self.paths
    }
}

/// One commit's notes, tag info and changed-path lines for a copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CopyExtra {
    notes: String,
    tag_info: String,
    paths: Vec<String>,
}

/// Fetches what `needs` asks for, for `ids` (tag info only for `tagged`),
/// with a fixed number of `git` runs per [`COPY_CHUNK`] commits. A commit
/// missing from the result has empty fields.
fn fetch_copy_extra(
    workdir: &Path,
    ids: &[String],
    tagged: &[String],
    needs: CopyNeeds,
) -> HashMap<String, CopyExtra> {
    fetch_copy_extra_in(workdir, ids, tagged, needs, COPY_CHUNK)
}

fn fetch_copy_extra_in(
    workdir: &Path,
    ids: &[String],
    tagged: &[String],
    needs: CopyNeeds,
    chunk: usize,
) -> HashMap<String, CopyExtra> {
    let git = Git::new(workdir);
    let chunk = chunk.max(1);
    let mut out: HashMap<String, CopyExtra> = HashMap::new();
    if needs.notes {
        // `<note blob> <commit>` for every note of the default notes ref, as
        // `git notes show` resolves it.
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let blobs: Vec<(String, String)> = match git.output(["notes", "list"]) {
            Ok(o) if o.success() => o
                .stdout
                .lines()
                .filter_map(|l| l.split_once(' '))
                .filter(|(_, c)| wanted.contains(c))
                .map(|(b, c)| (b.to_owned(), c.to_owned()))
                .collect(),
            _ => Vec::new(),
        };
        for part in blobs.chunks(chunk) {
            let input: String = part.iter().map(|(b, _)| format!("{b}\n")).collect();
            let Ok(o) = git.output_bytes_with_input(["cat-file", "--batch"], input.as_bytes())
            else {
                continue;
            };
            for ((_, commit), blob) in part.iter().zip(parse_cat_file_batch(&o.stdout)) {
                if let Some(bytes) = blob {
                    out.entry(commit.clone()).or_default().notes =
                        decode(bytes).trim_end().to_owned();
                }
            }
        }
    }
    if needs.tags {
        let prefix: Vec<String> = [
            "for-each-ref",
            "--format=%(objectname)%00%(*objectname)%00%(refname:short)%0a%(contents)%00",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        for part in tagged.chunks(chunk) {
            let points: Vec<String> = part.iter().map(|id| format!("--points-at={id}")).collect();
            let set: HashSet<&str> = part.iter().map(String::as_str).collect();
            for mut args in chunk_args(&prefix, &points) {
                args.push("refs/tags".to_owned());
                let Ok(o) = git.output(&args) else { continue };
                if !o.success() {
                    continue;
                }
                // Records: objectname, peeled objectname, then the text
                // today's per-commit call prints for one ref.
                let fields: Vec<&str> = o.stdout.split('\0').collect();
                for [object, peeled, text] in fields.as_chunks::<3>().0 {
                    let object = object.trim_start_matches('\n');
                    let mut owners = vec![object];
                    if *peeled != object {
                        owners.push(peeled);
                    }
                    for id in owners.into_iter().filter(|id| set.contains(id)) {
                        let info = &mut out.entry(id.to_owned()).or_default().tag_info;
                        info.push_str(text);
                        info.push('\n');
                    }
                }
            }
        }
        for x in out.values_mut() {
            x.tag_info.truncate(x.tag_info.trim_end().len());
        }
    }
    if needs.paths {
        for part in ids.chunks(chunk) {
            let input: String = part.iter().map(|id| format!("{id}\n")).collect();
            let Ok(o) = git.output_with_input(
                [
                    "diff-tree",
                    "--stdin",
                    "-r",
                    "--root",
                    "--name-status",
                    "-M",
                    "-z",
                    "-m",
                    "--first-parent",
                ],
                input.as_bytes(),
            ) else {
                continue;
            };
            if !o.success() {
                continue;
            }
            for (id, segment) in split_diff_tree(&o.stdout) {
                out.entry(id).or_default().paths = parse_name_status_z(&segment)
                    .iter()
                    .map(|f| match &f.old_path {
                        Some(old) => format!("{}: {} (from {old})", f.action().name(), f.path),
                        None => format!("{}: {}", f.action().name(), f.path),
                    })
                    .collect();
            }
        }
    }
    out
}

/// The objects of `git cat-file --batch` output, in input order; `None`
/// for a missing one. Each object is read by the size in its header.
fn parse_cat_file_batch(mut out: &[u8]) -> Vec<Option<Vec<u8>>> {
    let mut objects = Vec::new();
    while let Some(nl) = out.iter().position(|&b| b == b'\n') {
        let header = String::from_utf8_lossy(&out[..nl]).into_owned();
        out = &out[nl + 1..];
        let size = header
            .split(' ')
            .nth(2)
            .and_then(|n| n.parse::<usize>().ok());
        match size {
            Some(n) if n <= out.len() => {
                objects.push(Some(out[..n].to_vec()));
                // The content is followed by a newline.
                out = out.get(n + 1..).unwrap_or_default();
            }
            Some(_) => break,
            None => objects.push(None),
        }
    }
    objects
}

/// A full object id at the start of a `diff-tree --stdin` header token,
/// ignoring a trailing newline or ` (from <parent>)`.
fn header_id(token: &str) -> Option<&str> {
    let word = token.split([' ', '\n']).next()?;
    (matches!(word.len(), 40 | 64) && word.bytes().all(|b| b.is_ascii_hexdigit())).then_some(word)
}

/// Splits `git diff-tree --stdin -z --name-status` output into each
/// commit's records, NUL-separated as `parse_name_status_z` reads them. A
/// merge's header repeats per parent; its records join the same commit.
fn split_diff_tree(out: &str) -> Vec<(String, String)> {
    let mut commits: Vec<(String, Vec<&str>)> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut current: Option<usize> = None;
    let mut tokens = out.split('\0').filter(|t| !t.is_empty());
    while let Some(token) = tokens.next() {
        if let Some(id) = header_id(token) {
            let next = commits.len();
            let i = *index.entry(id).or_insert(next);
            if i == next {
                commits.push((id.to_owned(), Vec::new()));
            }
            current = Some(i);
            continue;
        }
        let Some(c) = current else { continue };
        let paths = if token.starts_with(['R', 'C']) { 2 } else { 1 };
        commits[c].1.push(token);
        for _ in 0..paths {
            if let Some(p) = tokens.next() {
                commits[c].1.push(p);
            }
        }
    }
    commits
        .into_iter()
        .map(|(id, fields)| (id, fields.join("\0")))
        .collect()
}

impl LogActions {
    fn launch(&self, command: &str) -> Invocation {
        Invocation::new(command).with_paths([self.workdir.clone()])
    }

    fn git(&self) -> Git {
        Git::new(&self.workdir)
    }

    /// Runs git commands in a non-blocking progress window, then reloads.
    pub fn git_job(&self, title: &str, commands: Vec<Vec<String>>, post: Vec<PostAction>) {
        if let Err(e) = git_job(&self.workdir, title, commands, post, self.reload.clone()) {
            eprintln!("koopagit: {e}");
        }
    }

    /// Executes `action` (with sub-entry `k`) for the selected rows (top to bottom).
    pub fn run(&self, action: LogAction, k: u32, sel: &[LogEntry]) {
        let Some(e) = sel.first() else { return };
        let id = |e: &LogEntry| {
            if is_wc(e) {
                WORKING_TREE_REV.to_owned()
            } else {
                e.id.clone()
            }
        };
        let pk = (k as usize).max(1);
        match action {
            LogAction::Commit => spawn_launcher(&self.launch("commit")),
            LogAction::MergeAbort => spawn_launcher(&self.launch("merge").with_switch("abort")),
            LogAction::Compare => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", e.id.clone())
                    .with("revision2", WORKING_TREE_REV),
            ),
            LogAction::CompareWithPrevious => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", parent(e, pk))
                    .with("revision2", id(e)),
            ),
            LogAction::GnuDiff1 => match k {
                ALL_PARENTS | ONLY_MERGED | EXTRA_AFTER_MERGE => self.combined_diff(e, k),
                _ => spawn_launcher(
                    &self
                        .launch("showcompare")
                        .with("revision1", parent(e, pk))
                        .with("revision2", id(e))
                        .with_switch("unified"),
                ),
            },
            LogAction::GnuDiff2 if sel.len() >= 2 => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", id(&sel[sel.len() - 1]))
                    .with("revision2", id(&sel[0]))
                    .with_switch("unified"),
            ),
            LogAction::CompareTwo if sel.len() >= 2 => spawn_launcher(
                &self
                    .launch("showcompare")
                    .with("revision1", id(&sel[sel.len() - 1]))
                    .with("revision2", id(&sel[0])),
            ),
            LogAction::CompareTwoCommitChanges if sel.len() >= 2 => {
                self.compare_change_sets(&sel[0], &sel[sel.len() - 1])
            }
            LogAction::Blame | LogAction::BlamePrevious => {
                if let Some(f) = &self.file {
                    let rev = if action == LogAction::Blame {
                        e.id.clone()
                    } else {
                        parent(e, pk)
                    };
                    spawn_launcher(
                        &Invocation::new("blame")
                            .with_paths([f.clone()])
                            .with("endrev", rev),
                    );
                }
            }
            LogAction::StashSave => spawn_launcher(&self.launch("stashsave")),
            LogAction::StashPop => spawn_launcher(&stash_pop_invocation(&self.workdir)),
            LogAction::StashList => spawn_launcher(&stash_list_invocation(&self.workdir)),
            LogAction::ReflogStashApply => {
                if let Some(r) = reflog_selector(e) {
                    self.git_job(
                        "Stash Apply",
                        vec![koopagit_core::commands::stash_apply(&r)],
                        vec![],
                    );
                }
            }
            LogAction::BisectGood | LogAction::BisectBad => {
                let good = action == LogAction::BisectGood;
                let (title, cmd) = bisect_mark(good, (!is_wc(e)).then_some(e.id.as_str()));
                self.git_job(title, vec![cmd], vec![]);
            }
            LogAction::BisectSkip => {
                let ids: Vec<String> = sel
                    .iter()
                    .filter(|e| !is_wc(e))
                    .map(|e| e.id.clone())
                    .collect();
                self.git_job("Bisect skip", bisect_skip_commands(&ids), vec![]);
            }
            LogAction::BisectReset => self.git_job(
                "Bisect reset",
                vec![vec!["bisect".into(), "reset".into()]],
                vec![],
            ),
            LogAction::BisectStart if sel.len() == 2 => self.git_job(
                "Bisect start",
                vec![bisect_start_command(&sel[0].id, &sel[1].id)],
                vec![],
            ),
            LogAction::Pull | LogAction::PullHead => {
                spawn_launcher(&pull_invocation(&self.workdir))
            }
            LogAction::Fetch => spawn_launcher(&self.launch("fetch")),
            LogAction::SubmoduleUpdate => spawn_launcher(
                &self
                    .launch("subupdate")
                    .with("bkpath", self.workdir.to_string_lossy().into_owned()),
            ),
            LogAction::Cleanup => spawn_launcher(&self.launch("cleanup")),
            LogAction::Log => spawn_launcher(
                &Invocation::new("log")
                    .with_paths([self.workdir.clone()])
                    .with("endrev", e.id.clone())
                    .with("rev", e.id.clone()),
            ),
            LogAction::RepoBrowse => {
                spawn_launcher(&self.launch("repobrowser").with("rev", e.id.clone()))
            }
            LogAction::MergeRev => {
                spawn_launcher(&self.launch("merge").with("rev", preferred_ref(e, false)))
            }
            LogAction::Reset => {
                let reload = self.reload.clone();
                if let Err(err) = crate::reset::show(self.workdir.clone(), &e.id, move |_| reload())
                {
                    eprintln!("koopagit: {err}");
                }
            }
            LogAction::SwitchBranch => {
                let refs = full_refs(e);
                if let Some(r) = refs.get(k as usize) {
                    let branch = strip_ref(r);
                    self.git_job(
                        "Switch/Checkout",
                        vec![vec![
                            "checkout".into(),
                            "--end-of-options".into(),
                            branch,
                            "--".into(),
                        ]],
                        vec![],
                    );
                }
            }
            LogAction::SwitchToRev => {
                spawn_launcher(&self.launch("switch").with("rev", preferred_ref(e, true)))
            }
            LogAction::CreateBranch => {
                spawn_launcher(&self.launch("branch").with("rev", preferred_ref(e, true)))
            }
            LogAction::CreateTag => {
                spawn_launcher(&self.launch("tag").with("rev", preferred_ref(e, true)))
            }
            LogAction::RebaseToVersion => {
                let upstream = full_refs(e)
                    .iter()
                    .find(|r| r.starts_with("refs/heads/"))
                    .map(|r| strip_ref(r))
                    .or_else(|| full_refs(e).first().map(|r| strip_ref(r)))
                    .unwrap_or_else(|| e.id.clone());
                spawn_launcher(&self.launch("rebase").with("upstream", upstream));
            }
            LogAction::Export => {
                let rev = e
                    .refs
                    .iter()
                    .find(|r| r.kind == koopagit_core::log::RefKind::Tag)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| e.id.clone());
                spawn_launcher(&self.launch("export").with("rev", rev));
            }
            LogAction::RevertRev => self.revert(sel, k),
            LogAction::EditNote => self.edit_notes(e),
            LogAction::ReflogDel => self.delete_reflog(sel),
            LogAction::LogViewRange
            | LogAction::LogViewRangeReverse
            | LogAction::LogViewRangeReachable
                if sel.len() == 2 =>
            {
                let (first, last) = (&sel[0].id, &sel[1].id);
                let range = match action {
                    LogAction::LogViewRange => format!("{last}..{first}"),
                    LogAction::LogViewRangeReverse => format!("{first}..{last}"),
                    _ => format!("{last}...{first}"),
                };
                spawn_launcher(
                    &Invocation::new("log")
                        .with_paths([self.log_path.clone()])
                        .with("range", range),
                );
            }
            LogAction::CombineCommit => self.combine(sel),
            LogAction::CherryPick => {
                // Oldest first, as the cherry-pick dialog applies them in order.
                let revs: Vec<String> = sel
                    .iter()
                    .rev()
                    .filter(|e| !is_wc(e))
                    .map(|e| e.id.clone())
                    .collect();
                spawn_launcher(
                    &self
                        .launch("rebase")
                        .with_switch("cherrypick")
                        .with("revs", revs.join(",")),
                );
            }
            LogAction::CreatePatch => {
                let newest = &sel[0].id;
                let oldest = &sel[sel.len() - 1].id;
                spawn_launcher(
                    &self
                        .launch("formatpatch")
                        .with("range", format!("{oldest}~1..{newest}")),
                );
            }
            LogAction::Push => {
                let refs = full_refs(e);
                let local = refs
                    .iter()
                    .find(|r| r.starts_with("refs/heads/"))
                    .or_else(|| refs.iter().find(|r| r.starts_with("refs/tags/")))
                    .map(|r| r.trim_end_matches("^{}").to_owned());
                let mut inv = self.launch("push");
                if let Some(l) = local {
                    inv = inv.with("branch", l);
                }
                spawn_launcher(&inv);
            }
            LogAction::SvnDCommit => spawn_launcher(&self.launch("svndcommit")),
            LogAction::Delete => self.delete_refs(e, k),
            // `CCommitIsOnRefsDlg` (GitLogListAction.cpp:1023).
            LogAction::ShowBranches => {
                spawn_launcher(&self.launch("commitisonrefs").with("rev", e.id.clone()))
            }
            LogAction::FindEntry => (self.find)(),
            LogAction::CopyFull
            | LogAction::CopyNoPaths
            | LogAction::CopySha
            | LogAction::CopyAuthorsFull
            | LogAction::CopyAuthorNames
            | LogAction::CopyAuthorEmails
            | LogAction::CopySubjects
            | LogAction::CopyMessages
            | LogAction::CopyRefNames => {
                self.copy(action, sel);
            }
            _ => {}
        }
    }

    /// Copies `sel` in `action`'s format. Formats that print notes, tag
    /// info or paths fetch them in a background job; only the newest copy
    /// reaches the clipboard.
    fn copy(&self, action: LogAction, sel: &[LogEntry]) {
        let generation = self.copy_generation.get() + 1;
        self.copy_generation.set(generation);
        let needs = CopyNeeds::of(action, self.reflog);
        if !needs.any() {
            let commits: Vec<CopyCommit> = sel.iter().map(|e| self.copy_commit(e, None)).collect();
            self.put_on_clipboard(action, &commits);
            return;
        }
        let ids: Vec<String> = sel
            .iter()
            .filter(|e| !is_wc(e))
            .map(|e| e.id.clone())
            .collect();
        let tagged: Vec<String> = if needs.tags {
            sel.iter()
                .filter(|e| {
                    !is_wc(e)
                        && e.refs
                            .iter()
                            .any(|r| r.kind == koopagit_core::log::RefKind::Tag)
                })
                .map(|e| e.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        let workdir = self.workdir.clone();
        // The commits' own fields now; `done` adds what git fetched. The
        // selected entries themselves are not cloned again.
        let mut commits: Vec<CopyCommit> = sel.iter().map(|e| self.copy_commit(e, None)).collect();
        let this = self.clone();
        crate::worker::background(
            move || fetch_copy_extra(&workdir, &ids, &tagged, needs),
            move |mut extra| {
                if this.copy_generation.get() != generation {
                    return;
                }
                for c in &mut commits {
                    // The working-tree row has no id and so no extra.
                    if let Some(x) = extra.remove(&c.id).filter(|_| !c.id.is_empty()) {
                        c.notes = x.notes;
                        c.tag_info = x.tag_info;
                        c.paths = x.paths;
                    }
                }
                this.put_on_clipboard(action, &commits);
            },
        );
    }

    fn put_on_clipboard(&self, action: LogAction, commits: &[CopyCommit]) {
        let text = copy_text(action, commits, self.reflog);
        if !crate::clipboard::copy(&text) {
            (self.show_text)(text);
        }
    }

    /// One commit's clipboard fields; `extra` holds what `git` fetched.
    fn copy_commit(&self, e: &LogEntry, extra: Option<&CopyExtra>) -> CopyCommit {
        copy_commit(e, extra, self.date.as_ref())
    }

    /// Unified diff of a merge against all parents (`-m`), the combined diff
    /// (`--cc`), or the changes the merge itself introduced.
    fn combined_diff(&self, e: &LogEntry, k: u32) {
        show_combined_diff(&self.workdir, &e.id, k);
    }

    /// "Comp&are change sets": a `format-patch` of each commit, then the two
    /// patch files in the diff tool (the first row is the base side).
    fn compare_change_sets(&self, first: &LogEntry, last: &LogEntry) {
        use std::io::Write;
        let workdir = self.workdir.clone();
        let ids = [first.id.clone(), last.id.clone()];
        let names = ids.clone();
        crate::worker::background(
            move || -> Result<[PathBuf; 2], String> {
                let git = Git::new(&workdir);
                let mut files = Vec::new();
                for id in &ids {
                    let patch = git.run(change_set_patch_args(id)).map_err(|e| {
                        format!(
                            "Could not generate patch for commit {id}.\n{}",
                            git_error_text(&e)
                        )
                    })?;
                    let made = koopagit_core::tempfiles::new_file(&id[..id.len().min(8)], ".patch")
                        .and_then(|(path, mut f)| f.write_all(patch.as_bytes()).map(|_| path));
                    files.push(made.map_err(|_| "Could not create temp file.".to_owned())?);
                }
                let last = files.pop().unwrap_or_default();
                let first = files.pop().unwrap_or_default();
                Ok([first, last])
            },
            move |result| match result {
                Ok([a, b]) => crate::diffcmd::start_diff(
                    &koopagit_core::settings::Settings::load_default(),
                    &a,
                    &b,
                    &names[0],
                    &names[1],
                    false,
                    None,
                ),
                Err(text) => confirm("KoopaGit", &text, &["OK"], |_| {}),
            },
        );
    }

    /// "Revert change(s) by this/these commit(s)": asks, then runs
    /// `git revert --no-edit --no-commit [-m k] <hash>` for one commit at a
    /// time on a worker (`RevertSelectedCommits`, GitLogListAction.cpp:50-117).
    /// The message each revert leaves in `MERGE_MSG` is collected and written
    /// back at the end, then a box offers the Commit dialog.
    fn revert(&self, sel: &[LogEntry], k: u32) {
        let commits: VecDeque<String> = sel
            .iter()
            .filter(|e| !is_wc(e))
            .map(|e| e.id.clone())
            .collect();
        if commits.is_empty() {
            return;
        }
        let run = Rc::new(RefCell::new(RevertRun {
            parent: revert_parent(sel.len(), k),
            single: sel.len() == 1,
            queue: commits,
            collected: String::new(),
            reverted: false,
        }));
        let this = self.clone();
        // GitLogListAction.cpp:55: MB_YESNO | MB_DEFBUTTON2.
        confirm_default(
            "KoopaGit",
            "Revert the selected commit(s)?",
            &["Yes", "No"],
            1,
            move |choice| {
                if choice == 0 {
                    this.revert_next(run);
                }
            },
        );
    }

    /// Reverts the next queued commit, or ends the run.
    fn revert_next(&self, run: Rc<RefCell<RevertRun>>) {
        let (id, parent) = {
            let mut r = run.borrow_mut();
            match r.queue.pop_front() {
                Some(id) => (id, r.parent),
                None => {
                    drop(r);
                    self.revert_finish(&run);
                    return;
                }
            }
        };
        let workdir = self.workdir.clone();
        let this = self.clone();
        crate::worker::background(
            move || -> Result<String, String> {
                let git = Git::new(&workdir);
                git.run(revert_args(&id, parent))
                    .map_err(|e| git_error_text(&e))?;
                let msg_file = Repo::discover(&workdir)
                    .map(|r| r.git_dir().join("MERGE_MSG"))
                    .map_err(|e| e.to_string())?;
                Ok(std::fs::read(msg_file).map(decode).unwrap_or_default())
            },
            move |result| match result {
                Ok(text) => {
                    {
                        let mut r = run.borrow_mut();
                        append_revert_message(&mut r.collected, &text);
                        r.reverted = true;
                    }
                    this.revert_next(run);
                }
                Err(error) => this.revert_failed(run, &error),
            },
        );
    }

    /// A revert failed: one commit ends the run, several ask Skip or Abort.
    fn revert_failed(&self, run: Rc<RefCell<RevertRun>>, error: &str) {
        let text = format!("Failed revert\n{error}");
        let this = self.clone();
        if run.borrow().single {
            confirm("KoopaGit", &text, &["OK"], move |_| {
                this.revert_finish(&run)
            });
            return;
        }
        confirm("KoopaGit", &text, &["&Skip", "A&bort"], move |choice| {
            if choice == 0 {
                this.revert_next(run);
            } else {
                // Abort writes no MERGE_MSG; git changed the working tree, though.
                (this.reload)();
            }
        });
    }

    /// Writes the collected message and offers the Commit dialog.
    fn revert_finish(&self, run: &Rc<RefCell<RevertRun>>) {
        let (collected, reverted) = {
            let r = run.borrow();
            (r.collected.clone(), r.reverted)
        };
        if !collected.is_empty()
            && let Ok(repo) = Repo::discover(&self.workdir)
            && let Err(e) = std::fs::write(repo.git_dir().join("MERGE_MSG"), &collected)
        {
            eprintln!("koopagit: MERGE_MSG: {e}");
        }
        if !reverted {
            (self.reload)();
            return;
        }
        let this = self.clone();
        confirm(
            "KoopaGit",
            "Revision(s) reverted. All changes are integrated into your working tree now.",
            &["&OK", "Commit"],
            move |choice| {
                if choice == 1 {
                    spawn_launcher(&this.launch("commit").with_paths([this.log_path.clone()]));
                }
                (this.reload)();
            },
        );
    }

    /// "Combine to one commit" for HEAD..HEAD~n: `git reset --soft <oldest>^`
    /// then commit with the concatenated messages (oldest first).
    fn combine(&self, sel: &[LogEntry]) {
        let Some(oldest) = sel.last() else { return };
        let dirty = Repo::discover(&self.workdir)
            .ok()
            .and_then(|r| r.status(Default::default(), &[]).ok())
            .is_some_and(|s| !s.is_empty());
        if dirty {
            confirm(
                "KoopaGit",
                "The working tree must be clean to combine commits. Commit or stash your changes first.",
                &["OK"],
                |_| {},
            );
            return;
        }
        let message: String = sel
            .iter()
            .rev()
            .map(|e| e.message.trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n\n");
        let base = format!("{}^", oldest.id);
        let n = sel.len();
        let this = self.clone();
        confirm(
            "KoopaGit",
            &format!(
                "Combine the {n} selected commits into one commit?\nThe new commit uses their concatenated messages; amend it afterwards to edit the message."
            ),
            &["Combine", "Abort"],
            move |choice| {
                if choice != 0 {
                    return;
                }
                let file = match crate::temp_message_file(&message) {
                    Ok(f) => f,
                    Err(e) => {
                        eprintln!("koopagit: {e}");
                        return;
                    }
                };
                this.git_job(
                    "Combine to one commit",
                    vec![
                        vec![
                            "reset".into(),
                            "--soft".into(),
                            "--end-of-options".into(),
                            base.clone(),
                            "--".into(),
                        ],
                        vec![
                            "commit".into(),
                            "-F".into(),
                            file.to_string_lossy().into_owned(),
                        ],
                    ],
                    vec![PostAction::on_success("&Commit...", this.launch("commit"))],
                );
            },
        );
    }

    fn edit_notes(&self, e: &LogEntry) {
        if is_wc(e) {
            return;
        }
        let current = self.git().run(["notes", "show", &e.id]).unwrap_or_default();
        let Ok(dlg) = NotesDialog::new() else { return };
        dlg.set_dialog_title(format!("Edit Notes - {}", &e.id[..e.id.len().min(8)]).into());
        dlg.set_text(current.trim_end().into());
        let this = self.clone();
        let id = e.id.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let text = d.get_text().to_string();
            let cmd = if text.trim().is_empty() {
                vec![
                    "notes".into(),
                    "remove".into(),
                    "--ignore-missing".into(),
                    id.clone(),
                ]
            } else {
                match crate::temp_message_file(&text) {
                    Ok(f) => vec![
                        "notes".into(),
                        "add".into(),
                        "-f".into(),
                        "-F".into(),
                        f.to_string_lossy().into_owned(),
                        id.clone(),
                    ],
                    Err(_) => return,
                }
            };
            match this.git().output(&cmd) {
                Ok(o) if o.success() => {
                    let _ = d.hide();
                    (this.reload)();
                }
                Ok(o) => d.set_error(o.stderr.trim().into()),
                Err(e) => d.set_error(e.to_string().into()),
            }
        });
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
        crate::window::prepare(&dlg);
        let _ = dlg.show();
        keep_alive(dlg);
    }

    /// "Delete Ref..." in the reflog: confirm, then drop stash entries or
    /// delete reflog entries, last to first.
    fn delete_reflog(&self, sel: &[LogEntry]) {
        let refs: Vec<String> = sel.iter().filter_map(reflog_selector).collect();
        if refs.is_empty() {
            return;
        }
        let text = if refs.len() == 1 {
            format!(
                "\"{}\" will be permanently deleted. It can NOT be recovered!\n\nDo you really want to continue?",
                refs[0]
            )
        } else {
            format!(
                "Do you really want to permanently delete the {} selected refs? It can NOT be recovered!",
                refs.len()
            )
        };
        let this = self.clone();
        confirm("KoopaGit", &text, &["Delete", "Abort"], move |c| {
            if c != 0 {
                return;
            }
            let commands = refs
                .iter()
                .rev()
                .map(|r| {
                    if r.starts_with("stash") {
                        koopagit_core::commands::stash_drop(r)
                    } else {
                        vec!["reflog".into(), "delete".into(), "--".into(), r.clone()]
                    }
                })
                .collect();
            this.git_job("Delete Ref", commands, vec![]);
        });
    }

    fn delete_refs(&self, e: &LogEntry, k: u32) {
        let current = Repo::discover_including_bare(&self.workdir)
            .ok()
            .and_then(|r| r.current_branch().ok().flatten())
            .map(|b| format!("refs/heads/{b}"));
        let refs = full_refs(e);
        let targets: Vec<String> = if k == DELETE_ALL {
            refs.into_iter()
                .filter(|r| Some(r) != current.as_ref())
                .collect()
        } else {
            refs.get(k as usize).cloned().into_iter().collect()
        };
        if targets.is_empty() {
            return;
        }
        let text = if targets.len() == 1 {
            format!("Do you really want to delete \"{}\"?", targets[0])
        } else {
            format!(
                "Do you really want to delete these {} refs?\n{}",
                targets.len(),
                targets.join("\n")
            )
        };
        let this = self.clone();
        // `CAppUtils::DeleteRef` (AppUtils.cpp:3860): "Abort" is the default.
        confirm_default("KoopaGit", &text, &["Delete", "Abort"], 1, move |c| {
            if c != 0 {
                return;
            }
            let commands = targets
                .iter()
                .filter_map(|r| delete_ref_command(r))
                .collect();
            this.git_job("Delete", commands, vec![]);
        });
    }
}

/// State of one "Revert changes by these commits" run.
struct RevertRun {
    /// `-m` parent for every commit, or 0.
    parent: u32,
    /// Exactly one commit was selected: a failure ends the run.
    single: bool,
    queue: VecDeque<String>,
    /// The `MERGE_MSG` text of every commit reverted so far.
    collected: String,
    reverted: bool,
}

/// `git revert --no-edit --no-commit [-m <parent>] <id>`.
pub fn revert_args(id: &str, parent: u32) -> Vec<String> {
    let mut args: Vec<String> = ["revert", "--no-edit", "--no-commit"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if parent >= 1 {
        args.extend(["-m".to_owned(), parent.to_string()]);
    }
    args.push(id.to_owned());
    args
}

/// The `-m` parent of a revert: the "Parent n" sub-entry `k` for exactly one
/// selected commit, none (0) otherwise.
pub fn revert_parent(selected_commits: usize, k: u32) -> u32 {
    if selected_commits == 1 { k } else { 0 }
}

/// Adds the `MERGE_MSG` text of one revert to the collected message: line
/// ends become `\n`, trailing newlines go, messages are one blank line apart
/// and the text ends with one newline.
pub fn append_revert_message(collected: &mut String, file_text: &str) {
    let text = file_text.replace("\r\n", "\n");
    let text = text.trim_end_matches('\n');
    if text.is_empty() {
        return;
    }
    if !collected.is_empty() {
        collected.push('\n');
    }
    collected.push_str(text);
    collected.push('\n');
}

/// The `git` arguments that make the patch of one commit (`<id>~1..<id>`),
/// as "Compare change sets" does (GitLogListAction.cpp:429-452).
pub fn change_set_patch_args(id: &str) -> Vec<String> {
    vec![
        "format-patch".into(),
        "--stdout".into(),
        format!("{id}~1..{id}"),
    ]
}

/// The `git diff-tree` line of "Unified diff with" a merge (`GetUnifiedDiffCmd`).
/// `k` is `ALL_PARENTS`, `ONLY_MERGED` or `EXTRA_AFTER_MERGE`; `context` is
/// the `diff.context` value, which `diff-tree` does not read itself.
pub fn merge_diff_args(id: &str, k: u32, context: Option<u32>) -> Vec<String> {
    let s = |v: &str| v.to_owned();
    if k == EXTRA_AFTER_MERGE {
        return vec![s("diff-tree"), s("--cc"), s(id)];
    }
    let mut args = vec![
        s("diff-tree"),
        s("-r"),
        s("-p"),
        s(if k == ALL_PARENTS { "-m" } else { "-c" }),
    ];
    if let Some(n) = context {
        args.push(format!("--unified={n}"));
    }
    args.extend([s("--stat"), s("--end-of-options"), s(id), s("--")]);
    args
}

/// Whether `git diff-tree --cc <id>` printed a diff: the first line is the
/// commit's hash and a second, non-empty line follows. A clean merge prints
/// only the hash.
pub fn has_extra_changes(id: &str, output: &str) -> bool {
    let mut lines = output.lines();
    lines.next() == Some(id) && lines.next().is_some_and(|l| !l.is_empty())
}

/// git's own error text of a failed run, without our command echo.
fn git_error_text(e: &koopagit_core::Error) -> String {
    match e {
        koopagit_core::Error::GitFailed { stderr, .. } if !stderr.trim().is_empty() => {
            stderr.trim().to_owned()
        }
        e => e.to_string(),
    }
}

/// One commit's clipboard fields (§2.4); `extra` holds what `git` fetched,
/// `date` the Log's date format (`None`: the short local date and time).
fn copy_commit(
    e: &LogEntry,
    extra: Option<&CopyExtra>,
    date: Option<&crate::format::DateFormat>,
) -> CopyCommit {
    let body = e
        .message
        .split_once('\n')
        .map(|(_, b)| b.trim_start_matches('\n').to_owned())
        .unwrap_or_default();
    let extra = extra.cloned().unwrap_or_default();
    let paths = if is_wc(e) { Vec::new() } else { extra.paths };
    let (notes, tag_info) = (extra.notes, extra.tag_info);
    let date = match date {
        Some(f) => f.format_local(e.author.time),
        None => crate::format::short_datetime(e.author.time, e.author.offset),
    };
    CopyCommit {
        id: e.id.clone(),
        author_name: e.author.name.clone(),
        author_email: e.author.email.clone(),
        date,
        subject: e.subject.clone(),
        body,
        notes,
        tag_info,
        paths,
        refs: full_refs(e),
        reflog_action: String::new(),
    }
}

/// One commit in the §2.4 "Full data" clipboard form, with its changed
/// paths, notes and tag text, read now (Blame's "Copy log to clipboard").
pub fn full_copy_commit(workdir: &Path, e: &LogEntry) -> CopyCommit {
    let needs = CopyNeeds::of(LogAction::CopyFull, false);
    let tagged: Vec<String> = if e
        .refs
        .iter()
        .any(|r| r.kind == koopagit_core::log::RefKind::Tag)
    {
        vec![e.id.clone()]
    } else {
        Vec::new()
    };
    let extra = if is_wc(e) {
        HashMap::new()
    } else {
        fetch_copy_extra(workdir, std::slice::from_ref(&e.id), &tagged, needs)
    };
    copy_commit(e, extra.get(&e.id), None)
}

/// Runs git commands in `workdir` in a non-blocking progress window, then calls
/// `reload`. Used by the Log's and the RefLog's actions.
pub fn git_job(
    workdir: &Path,
    title: &str,
    commands: Vec<Vec<String>>,
    post: Vec<PostAction>,
    reload: Rc<dyn Fn()>,
) -> Result<(), String> {
    let job = ProgressJob {
        end: EndRules::default(),
        prepare: None,
        title: crate::window_title(workdir, title),
        git: Git::new(workdir),
        commands,
        post_actions: post,
        close_on_end: crate::progress::default_close_on_end(),
    };
    let p = crate::progress::start(job, move |_| reload()).map_err(|e| e.to_string())?;
    keep_alive(p);
    Ok(())
}

/// "Bisect good" / "Bisect bad": the window title and `git bisect good|bad [<id>]`.
pub fn bisect_mark(good: bool, id: Option<&str>) -> (&'static str, Vec<String>) {
    let (title, verb) = if good {
        ("Bisect good", "good")
    } else {
        ("Bisect bad", "bad")
    };
    let mut cmd = vec!["bisect".to_owned(), verb.to_owned()];
    cmd.extend(id.map(str::to_owned));
    (title, cmd)
}

/// "Bisect skip": `git bisect skip <id...>`, split into chunks of a safe length.
/// Without ids, `git bisect skip` skips HEAD.
pub fn bisect_skip_commands(ids: &[String]) -> Vec<Vec<String>> {
    let prefix = ["bisect".to_owned(), "skip".to_owned()];
    if ids.is_empty() {
        vec![prefix.to_vec()]
    } else {
        chunk_args(&prefix, ids)
    }
}

/// "Bisect start" on two rows: good = the older (last) row, bad = the newer (first).
pub fn bisect_start_command(first: &str, last: &str) -> Vec<String> {
    ["bisect", "start", first, last, "--"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// "&Pull...": `/command:pull`.
pub fn pull_invocation(workdir: &Path) -> Invocation {
    Invocation::new("pull").with_paths([workdir.to_owned()])
}

/// "Stash Pop": `/command:stashpop`.
pub fn stash_pop_invocation(workdir: &Path) -> Invocation {
    Invocation::new("stashpop").with_paths([workdir.to_owned()])
}

/// "Stash List": `/command:reflog /ref:refs/stash`.
pub fn stash_list_invocation(workdir: &Path) -> Invocation {
    Invocation::new("reflog")
        .with_paths([workdir.to_owned()])
        .with("ref", "refs/stash")
}

/// "Unified diff with" a merge's All Parents / Only Merged Files / extra
/// changes after the merge (`k` is `ALL_PARENTS`, `ONLY_MERGED` or
/// `EXTRA_AFTER_MERGE`).
pub fn show_combined_diff(workdir: &Path, id: &str, k: u32) {
    let workdir = workdir.to_owned();
    let id = id.to_owned();
    let job_id = id.clone();
    crate::worker::background(
        move || -> Result<String, String> {
            let git = Git::new(&workdir);
            let context = git
                .run(["config", "--type=int", "--get", "diff.context"])
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok());
            git.run(merge_diff_args(&job_id, k, context))
                .map_err(|e| git_error_text(&e))
        },
        move |result| match result {
            Err(text) => confirm("KoopaGit", &text, &["OK"], |_| {}),
            Ok(text) if k == EXTRA_AFTER_MERGE && !has_extra_changes(&id, &text) => {
                confirm("KoopaGit", "No extra changes after merge", &["OK"], |_| {})
            }
            Ok(text) => show_patch_text(&id, &text),
        },
    );
}

/// Shows a patch in the unified-diff viewer (the external `DiffViewer`, or
/// KoopaGitUDiff), in its own process so the calling dialog keeps running.
/// The title is the short commit id.
fn show_patch_text(id: &str, text: &str) {
    crate::diffcmd::show_patch(&id[..id.len().min(8)], text, None);
}

/// The git command that deletes a ref (`CAppUtils::DeleteRef`).
pub fn delete_ref_command(full: &str) -> Option<Vec<String>> {
    let s = |v: &str| v.to_owned();
    if let Some(b) = full.strip_prefix("refs/heads/") {
        Some(vec![s("branch"), s("-D"), s("--"), s(b)])
    } else if let Some(t) = full.strip_prefix("refs/tags/") {
        Some(vec![s("tag"), s("-d"), s("--"), s(t)])
    } else if let Some(rb) = full.strip_prefix("refs/remotes/") {
        let (remote, branch) = rb.split_once('/')?;
        Some(vec![
            s("push"),
            s(remote),
            s("--delete"),
            format!("refs/heads/{branch}"),
        ])
    } else if full == "refs/stash" {
        Some(vec![s("stash"), s("drop")])
    } else {
        Some(vec![s("update-ref"), s("-d"), s(full)])
    }
}

/// The ref a "switch/branch/tag at this version" dialog is preset to: the
/// first remote ref (for tracking) when `prefer_remote`, else the first ref,
/// else the hash.
fn preferred_ref(e: &LogEntry, prefer_remote: bool) -> String {
    let refs = full_refs(e);
    if prefer_remote {
        if let Some(r) = refs.iter().find(|r| r.starts_with("refs/remotes/")) {
            return r.trim_start_matches("refs/").to_owned();
        }
        return e.id.clone();
    }
    refs.first()
        .map(|r| strip_ref(r))
        .unwrap_or_else(|| e.id.clone())
}

/// Reflog rows carry their selector (`stash@{0}`) in the first ref label of
/// kind `Other` prefixed with `reflog:`.
fn reflog_selector(e: &LogEntry) -> Option<String> {
    e.refs
        .iter()
        .find_map(|r| r.name.strip_prefix("reflog:").map(str::to_owned))
}

/// A non-blocking message box; `on_choice` gets the clicked button index.
pub fn confirm(title: &str, text: &str, buttons: &[&str], on_choice: impl FnOnce(usize) + 'static) {
    confirm_default(title, text, buttons, 0, on_choice);
}

/// [`confirm`] with `default` (0-based) as the Enter button.
pub fn confirm_default(
    title: &str,
    text: &str,
    buttons: &[&str],
    default: usize,
    on_choice: impl FnOnce(usize) + 'static,
) {
    crate::msgbox::ask_async_default(title, text, buttons, default, move |c| {
        if let Some(c) = c {
            on_choice(c);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::log::{RefKind, RefLabel, Signature};

    #[test]
    fn bisect_commands() {
        assert_eq!(
            bisect_mark(true, Some("aa")),
            (
                "Bisect good",
                vec!["bisect".into(), "good".into(), "aa".into()]
            )
        );
        assert_eq!(bisect_mark(false, None).1, ["bisect", "bad"]);
        assert_eq!(bisect_skip_commands(&[]), [vec!["bisect", "skip"]]);
        assert_eq!(
            bisect_skip_commands(&["a".into(), "b".into()]),
            [vec!["bisect", "skip", "a", "b"]]
        );
        assert_eq!(
            bisect_start_command("new", "old"),
            ["bisect", "start", "new", "old", "--"]
        );
        let list = stash_list_invocation(Path::new("/r"));
        assert_eq!(
            (list.command.as_str(), list.get("ref")),
            ("reflog", Some("refs/stash"))
        );
    }

    fn entry(refs: Vec<RefLabel>) -> LogEntry {
        let sig = Signature {
            name: "A".into(),
            email: "a@x".into(),
            time: 0,
            offset: 0,
        };
        LogEntry {
            id: "abc".into(),
            parents: vec!["p1".into()],
            author: sig.clone(),
            committer: sig,
            subject: "s".into(),
            message: "s\n".into(),
            refs,
        }
    }

    #[test]
    fn refs_and_delete_commands() {
        let e = entry(vec![
            RefLabel {
                kind: RefKind::LocalBranch,
                name: "topic".into(),
            },
            RefLabel {
                kind: RefKind::RemoteBranch,
                name: "origin/topic".into(),
            },
            RefLabel {
                kind: RefKind::Tag,
                name: "v1".into(),
            },
        ]);
        assert_eq!(
            full_refs(&e),
            [
                "refs/heads/topic",
                "refs/remotes/origin/topic",
                "refs/tags/v1"
            ]
        );
        assert_eq!(preferred_ref(&e, true), "remotes/origin/topic");
        assert_eq!(preferred_ref(&e, false), "topic");
        assert_eq!(
            delete_ref_command("refs/remotes/origin/topic")
                .unwrap()
                .join(" "),
            "push origin --delete refs/heads/topic"
        );
        assert_eq!(
            delete_ref_command("refs/tags/v1").unwrap().join(" "),
            "tag -d -- v1"
        );
        assert_eq!(parent(&e, 1), "p1");
        assert_eq!(parent(&e, 2), EMPTY_TREE);
        assert!(!is_wc(&e));
    }

    const COPY_ACTIONS: [LogAction; 9] = [
        LogAction::CopyFull,
        LogAction::CopyNoPaths,
        LogAction::CopySha,
        LogAction::CopyAuthorsFull,
        LogAction::CopyAuthorNames,
        LogAction::CopyAuthorEmails,
        LogAction::CopySubjects,
        LogAction::CopyMessages,
        LogAction::CopyRefNames,
    ];

    #[test]
    fn copy_needs_follow_the_formats() {
        for reflog in [false, true] {
            for action in COPY_ACTIONS {
                let n = CopyNeeds::of(action, reflog);
                let expected = match (action, reflog) {
                    (LogAction::CopyFull, false) => (true, true, true),
                    (LogAction::CopyNoPaths, false) => (true, true, false),
                    _ => (false, false, false),
                };
                assert_eq!((n.notes, n.tags, n.paths), expected, "{action:?} {reflog}");
                // An action with no need copies at once, with no background job.
                assert_eq!(n.any(), expected.0);
            }
        }
    }

    fn actions(dir: &Path) -> LogActions {
        LogActions {
            workdir: dir.to_owned(),
            file: None,
            log_path: dir.to_owned(),
            date: None,
            reload: Rc::new(|| {}),
            find: Rc::new(|| {}),
            show_text: Rc::new(|_| {}),
            reflog: false,
            copy_generation: Rc::default(),
        }
    }

    /// Today's per-commit `copy_commit`, the reference for the batched one.
    fn reference_commit(a: &LogActions, e: &LogEntry, with_paths: bool) -> CopyCommit {
        let repo = Repo::discover_including_bare(&a.workdir).ok();
        let paths = if with_paths && !is_wc(e) {
            repo.as_ref()
                .and_then(|r| r.commit_changes(&e.id).ok())
                .unwrap_or_default()
                .iter()
                .map(|f| match &f.old_path {
                    Some(old) => format!("{}: {} (from {old})", f.action().name(), f.path),
                    None => format!("{}: {}", f.action().name(), f.path),
                })
                .collect()
        } else {
            Vec::new()
        };
        let git = a.git();
        let notes = git
            .run(["notes", "show", &e.id])
            .map(|n| n.trim_end().to_owned())
            .unwrap_or_default();
        let tag_info = if e.refs.iter().any(|r| r.kind == RefKind::Tag) {
            git.run([
                "for-each-ref",
                "--points-at",
                &e.id,
                "--format=%(refname:short)%0a%(contents)",
                "refs/tags",
            ])
            .map(|t| t.trim_end().to_owned())
            .unwrap_or_default()
        } else {
            String::new()
        };
        CopyCommit {
            notes,
            tag_info,
            paths,
            ..a.copy_commit(e, None)
        }
    }

    fn copy_repo() -> (tempfile::TempDir, Vec<LogEntry>) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        let run = |args: &[&str]| git.run(args).unwrap().trim().to_owned();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "T"]);
        run(&["config", "user.email", "t@x"]);
        let lines: String = (0..20).map(|i| format!("line {i}\n")).collect();
        write("a.txt", "one\n");
        write("r.txt", &lines);
        run(&["add", "."]);
        run(&["commit", "-qm", "root"]);
        let root = run(&["rev-parse", "HEAD"]);
        write("b.txt", "b\n");
        run(&["add", "."]);
        run(&["commit", "-qm", "add\n\nbody text"]);
        let added = run(&["rev-parse", "HEAD"]);
        write("a.txt", "two\n");
        run(&["commit", "-qam", "modify"]);
        let modified = run(&["rev-parse", "HEAD"]);
        run(&["mv", "r.txt", "s.txt"]);
        write("s.txt", &lines.replace("line 3", "line three"));
        run(&["add", "."]);
        run(&["commit", "-qm", "rename"]);
        run(&["commit", "-q", "--allow-empty", "-m", "empty"]);
        run(&["checkout", "-q", "-b", "side", &modified]);
        write("side.txt", "s\n");
        run(&["add", "."]);
        run(&["commit", "-qm", "side"]);
        run(&["checkout", "-q", "main"]);
        run(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
        run(&["notes", "add", "-m", "note one", &added]);
        write("note.txt", "note two\n\n");
        let blob = run(&["hash-object", "-w", "note.txt"]);
        std::fs::remove_file(dir.path().join("note.txt")).unwrap();
        run(&["notes", "add", "-C", &blob, &modified]);
        run(&["tag", "light", &modified]);
        run(&[
            "tag",
            "-a",
            "-m",
            "annotated one\n\nmore",
            "ann1",
            &modified,
        ]);
        run(&["tag", "-a", "-m", "annotated two", "ann2", &root]);
        let repo = Repo::discover(dir.path()).unwrap();
        let mut entries = repo
            .log(&koopagit_core::log::LogOptions {
                all_branches: true,
                ..Default::default()
            })
            .unwrap();
        // The working-tree row, as the Log lists it.
        let mut wc = entries[0].clone();
        wc.id = String::new();
        wc.refs.clear();
        entries.insert(0, wc);
        (dir, entries)
    }

    #[test]
    fn batched_copy_equals_the_per_commit_copy() {
        let (dir, entries) = copy_repo();
        assert!(
            entries
                .iter()
                .any(|e| e.refs.iter().any(|r| r.kind == RefKind::Tag))
        );
        let ids: Vec<String> = entries
            .iter()
            .filter(|e| !is_wc(e))
            .map(|e| e.id.clone())
            .collect();
        let tagged: Vec<String> = entries
            .iter()
            .filter(|e| !is_wc(e) && e.refs.iter().any(|r| r.kind == RefKind::Tag))
            .map(|e| e.id.clone())
            .collect();
        let mut a = actions(dir.path());
        for reflog in [false, true] {
            a.reflog = reflog;
            for action in COPY_ACTIONS {
                let reference: Vec<CopyCommit> = entries
                    .iter()
                    .map(|e| reference_commit(&a, e, action == LogAction::CopyFull))
                    .collect();
                let expected = copy_text(action, &reference, reflog);
                if action == LogAction::CopyFull && !reflog {
                    for part in [
                        "note one",
                        "note two",
                        "ann1",
                        "annotated two",
                        "(from r.txt)",
                        "side.txt",
                    ] {
                        assert!(expected.contains(part), "{part} in {expected}");
                    }
                }
                for chunk in [COPY_CHUNK, 2] {
                    let needs = CopyNeeds::of(action, reflog);
                    let extra = fetch_copy_extra_in(dir.path(), &ids, &tagged, needs, chunk);
                    let commits: Vec<CopyCommit> = entries
                        .iter()
                        .map(|e| a.copy_commit(e, extra.get(&e.id)))
                        .collect();
                    assert_eq!(
                        copy_text(action, &commits, reflog),
                        expected,
                        "{action:?} reflog {reflog} chunk {chunk}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod menu_fix_tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn change_set_patch_is_format_patch_of_one_commit() {
        assert_eq!(
            change_set_patch_args("abc"),
            v(&["format-patch", "--stdout", "abc~1..abc"])
        );
        // The working-tree row has an empty id, as upstream.
        assert_eq!(
            change_set_patch_args("")[2],
            "~1..",
            "fails in git like upstream"
        );
    }

    #[test]
    fn merge_diff_lines_follow_upstream() {
        assert_eq!(
            merge_diff_args("E", ALL_PARENTS, None),
            v(&[
                "diff-tree",
                "-r",
                "-p",
                "-m",
                "--stat",
                "--end-of-options",
                "E",
                "--"
            ])
        );
        assert_eq!(
            merge_diff_args("E", ONLY_MERGED, None),
            v(&[
                "diff-tree",
                "-r",
                "-p",
                "-c",
                "--stat",
                "--end-of-options",
                "E",
                "--"
            ])
        );
        assert_eq!(
            merge_diff_args("E", ALL_PARENTS, Some(5)),
            v(&[
                "diff-tree",
                "-r",
                "-p",
                "-m",
                "--unified=5",
                "--stat",
                "--end-of-options",
                "E",
                "--"
            ])
        );
        assert_eq!(merge_diff_args("E", ONLY_MERGED, Some(0))[4], "--unified=0");
        let extra = merge_diff_args("E", EXTRA_AFTER_MERGE, None);
        assert_eq!(extra, v(&["diff-tree", "--cc", "E"]));
        assert_eq!(merge_diff_args("E", EXTRA_AFTER_MERGE, Some(4)), extra);
        assert_ne!(extra, merge_diff_args("E", ONLY_MERGED, None));
    }

    #[test]
    fn extra_changes_need_a_second_line() {
        assert!(has_extra_changes("abc", "abc\ndiff --cc f\n..."));
        assert!(!has_extra_changes("abc", "abc\n"));
        assert!(!has_extra_changes("abc", "abc"));
        assert!(!has_extra_changes("abc", ""));
        assert!(!has_extra_changes("abc", "def\ndiff --cc f\n"));
        assert!(!has_extra_changes("abc", "abc\n\ndiff --cc f\n"));
    }

    #[test]
    fn revert_lines_pass_m_only_for_a_chosen_parent() {
        assert_eq!(
            revert_args("abc", 0),
            v(&["revert", "--no-edit", "--no-commit", "abc"])
        );
        assert_eq!(
            revert_args("abc", 2),
            v(&["revert", "--no-edit", "--no-commit", "-m", "2", "abc"])
        );
    }

    #[test]
    fn revert_parent_only_for_a_single_commit() {
        assert_eq!(revert_parent(1, 2), 2);
        assert_eq!(revert_parent(1, 0), 0);
        assert_eq!(revert_parent(3, 2), 0);
    }

    #[test]
    fn revert_messages_are_trimmed_and_separated_by_a_blank_line() {
        let mut collected = String::new();
        append_revert_message(&mut collected, "first\r\n\r\nbody\r\n\r\n\r\n");
        append_revert_message(&mut collected, "second\n");
        append_revert_message(&mut collected, "");
        assert_eq!(collected, "first\n\nbody\n\nsecond\n");
    }

    #[test]
    fn reverts_in_a_repository_collect_every_message() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        let run = |args: &[&str]| git.run(args).unwrap().trim().to_owned();
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "T"]);
        run(&["config", "user.email", "t@x"]);
        std::fs::write(dir.path().join("a.txt"), "0\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "root"]);
        let mut ids = Vec::new();
        for (name, subject) in [("b.txt", "add b"), ("c.txt", "add c")] {
            std::fs::write(dir.path().join(name), "x\n").unwrap();
            run(&["add", "."]);
            run(&["commit", "-qm", subject]);
            ids.push(run(&["rev-parse", "HEAD"]));
        }
        let git_dir = Repo::discover(dir.path()).unwrap().git_dir().to_owned();
        let mut collected = String::new();
        for id in ids.iter().rev() {
            git.run(revert_args(id, 0)).unwrap();
            let text = std::fs::read_to_string(git_dir.join("MERGE_MSG")).unwrap();
            append_revert_message(&mut collected, &text);
        }
        let first = collected.find("Revert \"add c\"").expect("first message");
        let second = collected.find("Revert \"add b\"").expect("second message");
        assert!(first < second, "{collected}");
        assert!(collected.ends_with('\n') && !collected.ends_with("\n\n"));
        assert!(collected.contains("\n\nRevert \"add b\""), "{collected}");
    }

    #[test]
    fn git_errors_show_git_text() {
        let e = koopagit_core::Error::GitFailed {
            args: "revert x".into(),
            code: Some(1),
            stderr: "error: boom\n".into(),
        };
        assert_eq!(git_error_text(&e), "error: boom");
    }
}
