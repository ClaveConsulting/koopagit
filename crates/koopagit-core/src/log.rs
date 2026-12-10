//! Commit history for the Log dialog (TortoiseGit's `CGitLogListBase`).

use std::collections::{BinaryHeap, HashMap, HashSet};

use gix::bstr::ByteSlice;

use crate::{Error, Repo, Result};

/// A person and timestamp from a commit header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub email: String,
    /// Seconds since the Unix epoch (UTC).
    pub time: i64,
    /// Offset from UTC in seconds.
    pub offset: i32,
}

/// One row of the Log dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: String,
    pub parents: Vec<String>,
    pub author: Signature,
    pub committer: Signature,
    /// First line of the message (the "Message" column).
    pub subject: String,
    /// The full message.
    pub message: String,
    /// Ref labels pointing at this commit, e.g. `main`, `origin/main`, `v1.0`.
    pub refs: Vec<RefLabel>,
}

impl LogEntry {
    /// The abbreviated hash shown in the "Hash" column.
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(8)]
    }
}

/// The kind of a ref label drawn next to a commit in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefKind {
    /// The checked-out branch (drawn highlighted).
    CurrentBranch,
    LocalBranch,
    RemoteBranch,
    Tag,
    Stash,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RefLabel {
    pub kind: RefKind,
    pub name: String,
}

/// Mirrors the Log dialog's "All Branches" / path filter / count controls.
#[derive(Debug, Clone, Default)]
pub struct LogOptions {
    /// Start from every branch and tag instead of HEAD ("All Branches").
    pub all_branches: bool,
    /// Follow only the first parent ("Show only first parent").
    pub first_parent: bool,
    /// Only commits touching these repository-relative paths.
    pub paths: Vec<String>,
    /// Stop after this many commits ("Show only N" / default `NumberOfLogs`).
    pub limit: Option<usize>,
    /// Walk Behavior "No merges" (`--no-merges`).
    pub no_merges: bool,
    /// Explicit revision range (`/range`, `/startrev..endrev`); ignored with
    /// `all_branches`, like upstream.
    pub range: Option<String>,
    /// Only commits newer than this Unix time (`--max-age`, date limits).
    pub since: Option<i64>,
    /// Only commits older than this Unix time (`--min-age`, the "To" date).
    pub until: Option<i64>,
    /// Revision arguments replacing HEAD/range, e.g. `--branches --tags
    /// --remotes --glob=stash` ("All basic refs") or `--branches` ("All local
    /// branches"). Ignored with `all_branches`.
    pub revs: Vec<String>,
    /// Walk Behavior "Follow renames" (`--follow`). Ignored unless `paths`
    /// holds one path.
    pub follow: bool,
    /// Walk Behavior "Full history" (`--full-history` instead of `--parents`).
    pub full_history: bool,
    /// `LogOrderBy`.
    pub order: LogOrder,
    /// `UseMailmap`: names and emails mapped through the repository's
    /// mailmap (`.mailmap`, `mailmap.file`, `mailmap.blob`).
    pub mailmap: bool,
}

/// The order of the Log (`LogOrderBy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogOrder {
    /// No order option: git's default, newest first by commit date.
    Default,
    #[default]
    Topo,
    Date,
    AuthorDate,
}

impl LogOrder {
    /// `LogOrderBy`: 1 topo, 2 date, 3 author date, any other value git's
    /// default.
    pub fn from_setting(value: u32) -> LogOrder {
        match value {
            1 => LogOrder::Topo,
            2 => LogOrder::Date,
            3 => LogOrder::AuthorDate,
            _ => LogOrder::Default,
        }
    }

    fn arg(self) -> Option<&'static str> {
        match self {
            LogOrder::Default => None,
            LogOrder::Topo => Some("--topo-order"),
            LogOrder::Date => Some("--date-order"),
            LogOrder::AuthorDate => Some("--author-date-order"),
        }
    }
}

/// How [`Repo::log_cancellable`] walks for some options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalkCommand {
    /// The incremental gix walk (`Repo::topo_walk`).
    Plain,
    /// `git <args>`: one commit per output line, the id first, then the
    /// parents git lists when `args` holds `--parents`.
    Git(Vec<String>),
}

/// Whether a walk for `options` follows renames: only with one path.
fn follows(options: &LogOptions) -> bool {
    options.follow && options.paths.len() == 1
}

/// The walk for `options`, with the arguments upstream's `CGit::GetLogCmd`
/// builds. A following walk drops every all-branch mode, as upstream does.
pub fn walk_command(options: &LogOptions) -> WalkCommand {
    let follow = follows(options);
    let all = options.all_branches && !follow;
    let revs: &[String] = if follow { &[] } else { &options.revs };
    if options.paths.is_empty()
        && !options.no_merges
        && options.range.is_none()
        && revs.is_empty()
        && options.until.is_none()
        && options.order == LogOrder::Topo
        && !follow
    {
        return WalkCommand::Plain;
    }
    let mut args: Vec<String> = Vec::new();
    if follow {
        // `git rev-list` rejects `--follow`.
        args.push("log".to_owned());
        args.push("--no-show-signature".to_owned());
        args.push(
            if options.full_history {
                "--format=%H"
            } else {
                "--format=%H %P"
            }
            .to_owned(),
        );
    } else {
        args.push("rev-list".to_owned());
    }
    if all {
        args.push("--all".to_owned());
    } else {
        args.extend(revs.iter().cloned());
    }
    if options.first_parent {
        args.push("--first-parent".to_owned());
    }
    if options.no_merges {
        args.push("--no-merges".to_owned());
    }
    args.push(
        if options.full_history {
            "--full-history"
        } else {
            "--parents"
        }
        .to_owned(),
    );
    if follow {
        args.push("--follow".to_owned());
    }
    if let Some(since) = options.since {
        args.push(format!("--max-age={since}"));
    }
    if let Some(until) = options.until {
        args.push(format!("--min-age={until}"));
    }
    if let Some(n) = options.limit {
        args.push(format!("-n{n}"));
    }
    args.extend(options.order.arg().map(str::to_owned));
    if !all && revs.is_empty() {
        args.push("--end-of-options".to_owned());
        args.push(options.range.clone().unwrap_or_else(|| "HEAD".to_owned()));
    }
    args.push("--".to_owned());
    args.extend(options.paths.iter().cloned());
    WalkCommand::Git(args)
}

/// `id parent parent ...` lines; empty lines skipped.
pub(crate) fn parse_walk_output(out: &str) -> Vec<(String, Vec<String>)> {
    out.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let id = words.next()?.to_owned();
            Some((id, words.map(str::to_owned).collect()))
        })
        .collect()
}

impl Repo {
    /// Commit history for the Log dialog. The plain case walks with gix; every
    /// other walk asks git for the ids and parents ([`walk_command`]: it
    /// implements git's history simplification) and reads details with gix.
    pub fn log(&self, options: &LogOptions) -> Result<Vec<LogEntry>> {
        self.log_cancellable(options, &|| false)
    }

    /// [`Repo::log`] that gives up with [`Error::Cancelled`] as soon as
    /// `cancelled` returns true (checked per commit, and about every 20 ms
    /// while `git rev-list` runs).
    pub fn log_cancellable(
        &self,
        options: &LogOptions,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<LogEntry>> {
        let args = match walk_command(options) {
            WalkCommand::Plain => return self.log_plain(options, cancelled),
            WalkCommand::Git(args) => args,
        };
        let follow = follows(options);
        let from_head = !(options.all_branches && !follow)
            && (follow || options.revs.is_empty())
            && options.range.is_none();
        if from_head && self.head_id()?.is_none() {
            return Ok(Vec::new());
        }
        // `walk_command` passes `--parents` (or `%P`) unless Full history is
        // on; the arguments themselves may hold a path named `--parents`.
        let listed_parents = !options.full_history;
        let out = run_cancellable(&self.git(), &args, cancelled)?;
        let labels = self.ref_labels()?;
        let repo = self.gix();
        let mailmap = options.mailmap.then(|| repo.open_mailmap());
        let mut entries = Vec::new();
        for (id, listed) in parse_walk_output(&out) {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(Error::gix)?;
            let commit = repo.find_commit(oid).map_err(Error::gix)?;
            let decoded = commit.decode().map_err(Error::gix)?;
            // `--parents` lists the rewritten parents of a path-limited walk;
            // with Full history the commit object's parents are the list.
            let mut parents = if listed_parents {
                listed
            } else {
                decoded.parents().map(|p| p.to_string()).collect()
            };
            // Git prints every parent even with `--first-parent`.
            if options.first_parent {
                parents.truncate(1);
            }
            entries.push(LogEntry {
                parents,
                author: signature(decoded.author().map_err(Error::gix)?, mailmap.as_ref())?,
                committer: signature(decoded.committer().map_err(Error::gix)?, mailmap.as_ref())?,
                subject: decoded.message_summary().to_str_lossy().into_owned(),
                message: decoded.message.to_str_lossy().into_owned(),
                refs: labels.get(&id).cloned().unwrap_or_default(),
                id,
            });
        }
        Ok(entries)
    }

    /// The commits `ids` (full hashes), in this order, with their ref labels
    /// and the commit objects' parents (gix).
    pub fn log_entries(&self, ids: &[String]) -> Result<Vec<LogEntry>> {
        let labels = self.ref_labels()?;
        let repo = self.gix();
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(Error::gix)?;
            let commit = repo.find_commit(oid).map_err(Error::gix)?;
            let decoded = commit.decode().map_err(Error::gix)?;
            entries.push(LogEntry {
                parents: decoded.parents().map(|p| p.to_string()).collect(),
                author: signature(decoded.author().map_err(Error::gix)?, None)?,
                committer: signature(decoded.committer().map_err(Error::gix)?, None)?,
                subject: decoded.message_summary().to_str_lossy().into_owned(),
                message: decoded.message.to_str_lossy().into_owned(),
                refs: labels.get(id).cloned().unwrap_or_default(),
                id: id.clone(),
            });
        }
        Ok(entries)
    }
}

/// The kinds of change a commit makes (the Log's Actions column), as bits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Actions(pub u8);

impl Actions {
    /// `M`, and type changes (`T`).
    pub const MODIFIED: u8 = 1;
    /// `A`, and copies (`C`).
    pub const ADDED: u8 = 2;
    pub const DELETED: u8 = 4;
    pub const RENAMED: u8 = 8;
    /// `U`.
    pub const CONFLICTED: u8 = 16;

    /// The bit of a `--name-status` letter.
    pub fn of_letter(c: char) -> u8 {
        match c {
            'M' | 'T' => Self::MODIFIED,
            'A' | 'C' => Self::ADDED,
            'D' => Self::DELETED,
            'R' => Self::RENAMED,
            'U' => Self::CONFLICTED,
            _ => 0,
        }
    }
}

/// `git diff-tree --stdin -r -m --root --always --name-status -M<t>% -C<t>%`;
/// with `threshold` 0, no `-M` and `-C`. `--always` names a commit that
/// changes nothing, so it gets an empty set rather than none.
pub fn actions_args(threshold: u32) -> Vec<String> {
    let mut args: Vec<String> = [
        "diff-tree",
        "--stdin",
        "-r",
        "-m",
        "--root",
        "--always",
        "--name-status",
    ]
    .map(str::to_owned)
    .into();
    if threshold > 0 {
        args.push(format!("-M{threshold}%"));
        args.push(format!("-C{threshold}%"));
    }
    args
}

/// Whether `s` is a full commit id (40 or 64 hex digits).
fn is_commit_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The actions of each commit in `diff-tree --stdin` output: a line that is
/// a commit id (optionally followed by ` (from <id>)`) starts a commit, and
/// each status line ORs its letter into it. Merges get the union over all
/// parents.
pub fn parse_actions(out: &str) -> HashMap<String, Actions> {
    let mut map: HashMap<String, Actions> = HashMap::new();
    let mut current: Option<String> = None;
    for line in out.lines() {
        let head = line.split(" (from ").next().unwrap_or(line);
        if !line.contains('\t') && is_commit_id(head) {
            map.entry(head.to_owned()).or_default();
            current = Some(head.to_owned());
            continue;
        }
        let (Some(id), Some(letter)) = (&current, line.chars().next()) else {
            continue;
        };
        if let Some(a) = map.get_mut(id) {
            a.0 |= Actions::of_letter(letter);
        }
    }
    map
}

impl Repo {
    /// The actions of `ids`, one `git diff-tree` run, ids on stdin.
    pub fn commit_actions(&self, ids: &[&str]) -> Result<HashMap<String, Actions>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut input = ids.join("\n");
        input.push('\n');
        let out = self
            .git()
            .output_with_input(actions_args(crate::extras::SIMILARITY), input.as_bytes())?;
        if !out.success() {
            return Err(Error::GitFailed {
                args: actions_args(crate::extras::SIMILARITY).join(" "),
                code: out.code,
                stderr: out.stderr,
            });
        }
        Ok(parse_actions(&out.stdout))
    }
}

impl Repo {
    /// Ref labels keyed by the full id of the commit they point at.
    pub fn ref_labels(&self) -> Result<HashMap<String, Vec<RefLabel>>> {
        let current = self.current_branch()?;
        let mut map: HashMap<String, Vec<RefLabel>> = HashMap::new();
        let platform = self.gix().references().map_err(Error::gix)?;
        for r in platform.all().map_err(Error::gix)?.flatten() {
            let full = r.name().as_bstr().to_string();
            let mut r = r;
            let Ok(id) = r.peel_to_id() else { continue };
            let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
                let kind = if current.as_deref() == Some(n) {
                    RefKind::CurrentBranch
                } else {
                    RefKind::LocalBranch
                };
                (kind, n.to_owned())
            } else if let Some(n) = full.strip_prefix("refs/remotes/") {
                if n.ends_with("/HEAD") {
                    continue;
                }
                (RefKind::RemoteBranch, n.to_owned())
            } else if let Some(n) = full.strip_prefix("refs/tags/") {
                (RefKind::Tag, n.to_owned())
            } else if full == "refs/stash" {
                (RefKind::Stash, "stash".to_owned())
            } else {
                (RefKind::Other, full.clone())
            };
            map.entry(id.to_string())
                .or_default()
                .push(RefLabel { kind, name });
        }
        Ok(map)
    }
}

impl Repo {
    /// The plain Log: [`Repo::topo_walk`] picks the commits, then their
    /// details are read for those commits only.
    fn log_plain(
        &self,
        options: &LogOptions,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<LogEntry>> {
        let (walked, _) = self.topo_walk(options, cancelled)?;
        if walked.is_empty() {
            return Ok(Vec::new());
        }
        let labels = self.ref_labels()?;
        let repo = self.gix();
        let mailmap = options.mailmap.then(|| repo.open_mailmap());
        let mut entries = Vec::with_capacity(walked.len());
        for w in walked {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let commit = repo.find_commit(w.id).map_err(Error::gix)?;
            let decoded = commit.decode().map_err(Error::gix)?;
            let id = w.id.to_string();
            entries.push(LogEntry {
                parents: w.parents.iter().map(|p| p.to_string()).collect(),
                author: signature(decoded.author().map_err(Error::gix)?, mailmap.as_ref())?,
                committer: signature(decoded.committer().map_err(Error::gix)?, mailmap.as_ref())?,
                subject: decoded.message_summary().to_str_lossy().into_owned(),
                message: decoded.message.to_str_lossy().into_owned(),
                refs: labels.get(&id).cloned().unwrap_or_default(),
                id,
            });
        }
        Ok(entries)
    }

    /// The commits of the plain Log in `git log --topo-order` order (the
    /// order [`topo_order`] gives over a newest-first walk), cut at the
    /// limit. Walks incrementally on commit-graph generation numbers, as git
    /// does for `--topo-order`, so with a commit-graph only the commits near
    /// the returned ones are read.
    pub(crate) fn topo_walk(
        &self,
        options: &LogOptions,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vec<Walked>, WalkStats)> {
        let repo = self.gix();
        let mut tips: Vec<gix::ObjectId> = Vec::new();
        if options.all_branches {
            // Every ref naming a commit, like the `--all` upstream passes.
            let platform = repo.references().map_err(Error::gix)?;
            for r in platform.all().map_err(Error::gix)?.flatten() {
                let mut r = r;
                if let Ok(id) = r.peel_to_id()
                    && repo.find_commit(id).is_ok()
                {
                    tips.push(id.detach());
                }
            }
        }
        if let Some(head) = self.head_id()? {
            tips.push(gix::ObjectId::from_hex(head.as_bytes()).map_err(Error::gix)?);
        }
        tips.sort();
        tips.dedup();
        // An unreadable commit-graph is no commit-graph.
        let graph = repo.commit_graph_if_enabled().ok().flatten();
        // A shallow clone's boundary commits list parents it does not have.
        let mut shallow: Vec<gix::ObjectId> = repo
            .shallow_commits()
            .map_err(Error::gix)?
            .map(|c| c.iter().copied().collect())
            .unwrap_or_default();
        shallow.sort();
        let mut walk = TopoWalk {
            repo,
            graph: graph.as_ref(),
            first_parent: options.first_parent,
            since: options.since,
            shallow,
            cancelled,
            nodes: Vec::new(),
            index: HashMap::new(),
            too_old: HashSet::new(),
            explore: BinaryHeap::new(),
            stats: WalkStats::default(),
        };
        let mut start = Vec::new();
        for tip in tips {
            if let Some(i) = walk.discover(tip)? {
                start.push(i);
            }
        }
        let order = walk.run(start, options.limit)?;
        let walked = order
            .into_iter()
            .map(|i| {
                let n = &mut walk.nodes[i];
                Walked {
                    id: n.id,
                    parents: std::mem::take(&mut n.parents),
                }
            })
            .collect();
        Ok((walked, walk.stats))
    }
}

/// A commit chosen by [`Repo::topo_walk`] with the parents its entry lists.
#[derive(Debug)]
pub(crate) struct Walked {
    pub id: gix::ObjectId,
    pub parents: Vec<gix::ObjectId>,
}

/// What a walk cost.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct WalkStats {
    /// Commits whose parent edges were recorded.
    pub expanded: usize,
}

/// Generation of commits newer than the commit-graph, or without one.
const INFINITE: u32 = u32::MAX;

/// Per-commit walk state; no message or signature is kept.
struct Node {
    id: gix::ObjectId,
    /// The parents the entry lists (only the first with `first_parent`).
    parents: Vec<gix::ObjectId>,
    /// Parents in the walk (not older than `since`), set when expanded.
    edges: Vec<usize>,
    generation: u32,
    time: i64,
    /// Children expanded and not yet emitted.
    indegree: usize,
    expanded: bool,
    emitted: bool,
}

struct TopoWalk<'a> {
    repo: &'a gix::Repository,
    graph: Option<&'a gix::commitgraph::Graph>,
    first_parent: bool,
    since: Option<i64>,
    /// Shallow boundary commits (sorted): their parents are not walked.
    shallow: Vec<gix::ObjectId>,
    cancelled: &'a dyn Fn() -> bool,
    nodes: Vec<Node>,
    index: HashMap<gix::ObjectId, usize>,
    /// Commits older than `since`: never part of the walk.
    too_old: HashSet<gix::ObjectId>,
    /// Discovered commits not yet expanded, highest generation on top.
    explore: BinaryHeap<(u32, usize)>,
    stats: WalkStats,
}

impl TopoWalk<'_> {
    /// Parents, generation and committer time, from the commit-graph when it
    /// has the commit, else from the commit object (without its message).
    fn read(&self, id: gix::ObjectId) -> Result<(Vec<gix::ObjectId>, u32, i64)> {
        if let Some(graph) = self.graph
            && let Some(c) = graph.commit_by_id(id)
        {
            let generation = c.generation();
            let time = c.committer_timestamp() as i64;
            let parents = c
                .iter_parents()
                .map(|p| p.map(|pos| graph.id_at(pos).to_owned()))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(Error::gix)?;
            return Ok((parents, generation, time));
        }
        let commit = self.repo.find_commit(id).map_err(Error::gix)?;
        let parents = commit.parent_ids().map(|p| p.detach()).collect();
        let time = commit.time().map_err(Error::gix)?.seconds;
        Ok((parents, INFINITE, time))
    }

    /// The walk index of `id`, adding it to the explore queue when new;
    /// `None` when it is older than `since`.
    fn discover(&mut self, id: gix::ObjectId) -> Result<Option<usize>> {
        if let Some(&i) = self.index.get(&id) {
            return Ok(Some(i));
        }
        if self.too_old.contains(&id) {
            return Ok(None);
        }
        let (mut parents, generation, time) = self.read(id)?;
        if self.since.is_some_and(|s| time < s) {
            self.too_old.insert(id);
            return Ok(None);
        }
        if self.first_parent {
            parents.truncate(1);
        }
        let i = self.nodes.len();
        self.nodes.push(Node {
            id,
            parents,
            edges: Vec::new(),
            generation,
            time,
            indegree: 0,
            expanded: false,
            emitted: false,
        });
        self.index.insert(id, i);
        self.explore.push((generation, i));
        Ok(Some(i))
    }

    /// Records `i`'s parent edges.
    fn expand(&mut self, i: usize) -> Result<()> {
        if self.nodes[i].expanded {
            return Ok(());
        }
        if (self.cancelled)() {
            return Err(Error::Cancelled);
        }
        self.nodes[i].expanded = true;
        self.stats.expanded += 1;
        if self.shallow.binary_search(&self.nodes[i].id).is_ok() {
            return Ok(());
        }
        for n in 0..self.nodes[i].parents.len() {
            let p = self.nodes[i].parents[n];
            if let Some(pi) = self.discover(p)? {
                self.nodes[pi].indegree += 1;
                self.nodes[i].edges.push(pi);
            }
        }
        Ok(())
    }

    /// Expands until every child of `i` has been expanded: an unexpanded
    /// commit is an ancestor of one in the queue, and children have a higher
    /// generation than their parents.
    fn finalise(&mut self, i: usize) -> Result<()> {
        let generation = self.nodes[i].generation;
        while let Some(&(g, top)) = self.explore.peek() {
            if g != INFINITE && g <= generation {
                break;
            }
            self.explore.pop();
            self.expand(top)?;
        }
        Ok(())
    }

    /// Emits commits from `tips` in topological order: a LIFO of ready
    /// commits, as [`topo_order`], cut at `limit`.
    fn run(&mut self, mut tips: Vec<usize>, limit: Option<usize>) -> Result<Vec<usize>> {
        let mut order = Vec::new();
        if limit == Some(0) {
            return Ok(order);
        }
        // Newest last so it is popped first; equal times by lowest id first.
        tips.sort_by(|&a, &b| {
            let (a, b) = (&self.nodes[a], &self.nodes[b]);
            a.time.cmp(&b.time).then(b.id.cmp(&a.id))
        });
        let mut stack: Vec<(usize, bool)> = tips.into_iter().map(|i| (i, true)).collect();
        while let Some((c, tip)) = stack.pop() {
            if self.nodes[c].emitted {
                continue;
            }
            if tip {
                self.finalise(c)?;
                if self.nodes[c].indegree > 0 {
                    // A child pushes it once all children are out.
                    continue;
                }
            }
            self.nodes[c].emitted = true;
            order.push(c);
            if limit.is_some_and(|l| order.len() >= l) {
                break;
            }
            self.expand(c)?;
            for n in 0..self.nodes[c].edges.len() {
                let p = self.nodes[c].edges[n];
                self.finalise(p)?;
                self.nodes[p].indegree -= 1;
                if self.nodes[p].indegree == 0 {
                    stack.push((p, false));
                }
            }
        }
        Ok(order)
    }
}

/// Reorders newest-first entries like `git log --topo-order`: no parent before
/// all of its children, and each line of history kept together (a LIFO of
/// ready commits, so a merge's side branch follows the merge).
pub fn topo_order(entries: Vec<LogEntry>) -> Vec<LogEntry> {
    let index: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut children = vec![0usize; entries.len()];
    for e in &entries {
        for p in &e.parents {
            if let Some(&i) = index.get(p.as_str()) {
                children[i] += 1;
            }
        }
    }
    // Tips in reverse date order so the newest ends up on top of the stack.
    let mut stack: Vec<usize> = (0..entries.len())
        .rev()
        .filter(|&i| children[i] == 0)
        .collect();
    let mut order = Vec::with_capacity(entries.len());
    while let Some(i) = stack.pop() {
        order.push(i);
        for p in &entries[i].parents {
            if let Some(&pi) = index.get(p.as_str()) {
                children[pi] -= 1;
                if children[pi] == 0 {
                    stack.push(pi);
                }
            }
        }
    }
    let mut slots: Vec<Option<LogEntry>> = entries.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// Runs `git <args>` and returns stdout like [`crate::git_cli::Git::run`],
/// polling `cancelled` about every 20 ms; on cancel the child is killed and
/// reaped.
fn run_cancellable(
    git: &crate::git_cli::Git,
    args: &[String],
    cancelled: &dyn Fn() -> bool,
) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;

    let mut child = git
        .command(args)?
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        })
    };
    let stdout = read(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = read(child.stderr.take().map(|p| Box::new(p) as _));
    let status = loop {
        if cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    } else {
        Err(Error::GitFailed {
            args: args.join(" "),
            code: status.code(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }
}

/// `sig`, with its name and email mapped through `mailmap` when given.
fn signature(
    sig: gix::actor::SignatureRef<'_>,
    mailmap: Option<&gix::mailmap::Snapshot>,
) -> Result<Signature> {
    let time = sig.time().map_err(Error::gix)?;
    let mapped = mailmap.and_then(|m| m.try_resolve_ref(sig));
    let name = mapped.as_ref().and_then(|m| m.name).unwrap_or(sig.name);
    let email = mapped.as_ref().and_then(|m| m.email).unwrap_or(sig.email);
    Ok(Signature {
        name: name.to_str_lossy().into_owned(),
        email: email.to_str_lossy().into_owned(),
        time: time.seconds,
        offset: time.offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::tests::fixture;

    #[test]
    fn walks_history_with_refs_and_filters() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        git.run(["add", "b.txt"]).unwrap();
        git.run(["commit", "-qm", "add b\n\nbody text"]).unwrap();
        git.run(["tag", "v1"]).unwrap();
        git.run(["checkout", "-qb", "side", "HEAD~1"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "side\n").unwrap();
        git.run(["commit", "-qam", "side change"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();

        let repo = crate::Repo::discover(dir.path()).unwrap();
        let log = repo.log(&LogOptions::default()).unwrap();
        assert_eq!(
            log.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(),
            ["add b", "initial"]
        );
        assert_eq!(log[0].message.trim_end(), "add b\n\nbody text");
        assert_eq!(log[0].author.name, "Test");
        assert_eq!(log[0].short_id().len(), 8);
        assert!(log[0].refs.contains(&RefLabel {
            kind: RefKind::CurrentBranch,
            name: "main".into()
        }));
        assert!(log[0].refs.contains(&RefLabel {
            kind: RefKind::Tag,
            name: "v1".into()
        }));

        let all = repo
            .log(&LogOptions {
                all_branches: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(all.len(), 3);

        let only_b = repo
            .log(&LogOptions {
                all_branches: true,
                paths: vec!["b.txt".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(only_b.len(), 1);
        assert_eq!(only_b[0].subject, "add b");

        let limited = repo
            .log(&LogOptions {
                all_branches: true,
                limit: Some(1),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(limited.len(), 1);
    }

    #[test]
    fn log_entries_keeps_order_and_labels() {
        let (dir, repo) = fixture();
        let git = repo.git();
        std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        git.run(["add", "b.txt"]).unwrap();
        git.run(["commit", "-qm", "add b"]).unwrap();
        let tip = repo.rev_parse("HEAD").unwrap();
        let first = repo.rev_parse("HEAD~1").unwrap();
        let entries = repo.log_entries(&[first.clone(), tip.clone()]).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [first.as_str(), tip.as_str()]
        );
        assert_eq!(entries[0].subject, "initial");
        assert_eq!(entries[1].parents, std::slice::from_ref(&first));
        assert!(entries[1].refs.contains(&RefLabel {
            kind: RefKind::CurrentBranch,
            name: "main".into()
        }));
        assert!(entries[0].refs.is_empty());
    }
}

#[cfg(test)]
mod walk_tests {
    use std::collections::{HashMap, HashSet};
    use std::io::Write as _;
    use std::process::Stdio;

    use super::*;
    use crate::git_cli::Git;

    const T0: i64 = 1_700_000_000;

    /// A commit for [`Hist::add`]: name, branch, minutes after `T0`, parents.
    type Spec<'a> = (&'a str, &'a str, i64, &'a [&'a str]);

    /// A repository whose history is built with `git fast-import`, with
    /// commits addressed by name.
    struct Hist {
        dir: tempfile::TempDir,
        ids: HashMap<String, String>,
    }

    impl Hist {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let git = Git::new(dir.path());
            git.run(["init", "-q", "-b", "main"]).unwrap();
            Hist {
                dir,
                ids: HashMap::new(),
            }
        }

        fn git(&self) -> Git {
            Git::new(self.dir.path())
        }

        fn repo(&self) -> Repo {
            Repo::discover(self.dir.path()).unwrap()
        }

        /// Imports `commits` and lightweight `tags` (name, commit) and
        /// `annotated` tags (name, commit).
        fn add(&mut self, commits: &[Spec<'_>], tags: &[(&str, &str)], annotated: &[(&str, &str)]) {
            let mut marks: HashMap<&str, usize> = HashMap::new();
            let refer =
                |marks: &HashMap<&str, usize>, ids: &HashMap<String, String>, name: &str| {
                    marks
                        .get(name)
                        .map(|m| format!(":{m}"))
                        .unwrap_or_else(|| ids[name].clone())
                };
            let mut s = String::new();
            for (n, (name, branch, minutes, parents)) in commits.iter().enumerate() {
                let mark = n + 1;
                let time = T0 + minutes * 60;
                s.push_str(&format!(
                    "commit refs/heads/{branch}\nmark :{mark}\n\
                     author T <t@example.com> {time} +0000\n\
                     committer T <t@example.com> {time} +0000\n\
                     data {}\n{name}\n",
                    name.len() + 1
                ));
                for (i, p) in parents.iter().enumerate() {
                    let kw = if i == 0 { "from" } else { "merge" };
                    s.push_str(&format!("{kw} {}\n", refer(&marks, &self.ids, p)));
                }
                s.push('\n');
                marks.insert(name, mark);
            }
            for (tag, target) in tags {
                s.push_str(&format!(
                    "reset refs/tags/{tag}\nfrom {}\n\n",
                    refer(&marks, &self.ids, target)
                ));
            }
            for (tag, target) in annotated {
                s.push_str(&format!(
                    "tag {tag}\nfrom {}\ntagger T <t@example.com> {T0} +0000\ndata 2\nt\n\n",
                    refer(&marks, &self.ids, target)
                ));
            }
            let marks_file = self.dir.path().join(".git/marks");
            let mut child = self
                .git()
                .command([
                    "fast-import".to_owned(),
                    "--quiet".to_owned(),
                    format!("--export-marks={}", marks_file.display()),
                ])
                .unwrap()
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
            assert!(child.wait().unwrap().success());
            let exported = std::fs::read_to_string(&marks_file).unwrap();
            let by_mark: HashMap<usize, String> = exported
                .lines()
                .filter_map(|l| {
                    let (m, id) = l.split_once(' ')?;
                    Some((m.trim_start_matches(':').parse().ok()?, id.to_owned()))
                })
                .collect();
            for (name, mark) in marks {
                self.ids.insert(name.to_owned(), by_mark[&mark].clone());
            }
        }

        fn write_graph(&self) {
            self.git()
                .run(["commit-graph", "write", "--reachable"])
                .unwrap();
            assert!(
                self.dir
                    .path()
                    .join(".git/objects/info/commit-graph")
                    .exists()
            );
        }

        fn name(&self, id: &str) -> String {
            self.ids
                .iter()
                .find(|(_, v)| v.as_str() == id)
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| id.to_owned())
        }
    }

    /// Today's order: every reachable commit newest-first by committer time
    /// (ties by id), then [`topo_order`], then the `since` filter.
    fn reference(repo: &Repo, options: &LogOptions) -> Vec<String> {
        let g = repo.gix();
        let mut tips: Vec<gix::ObjectId> = Vec::new();
        if options.all_branches {
            for r in g.references().unwrap().all().unwrap().flatten() {
                let mut r = r;
                if let Ok(id) = r.peel_to_id()
                    && g.find_commit(id).is_ok()
                {
                    tips.push(id.detach());
                }
            }
        }
        if let Some(h) = repo.head_id().unwrap() {
            tips.push(gix::ObjectId::from_hex(h.as_bytes()).unwrap());
        }
        let mut seen: HashSet<gix::ObjectId> = HashSet::new();
        let mut todo = tips;
        let mut commits = Vec::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            let c = g.find_commit(id).unwrap();
            let mut parents: Vec<gix::ObjectId> = c.parent_ids().map(|p| p.detach()).collect();
            if options.first_parent {
                parents.truncate(1);
            }
            let time = c.time().unwrap().seconds;
            todo.extend(parents.iter().copied());
            commits.push((time, id, parents));
        }
        commits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let sig = |time| Signature {
            name: String::new(),
            email: String::new(),
            time,
            offset: 0,
        };
        let entries = commits
            .into_iter()
            .map(|(time, id, parents)| LogEntry {
                id: id.to_string(),
                parents: parents.iter().map(|p| p.to_string()).collect(),
                author: sig(time),
                committer: sig(time),
                subject: String::new(),
                message: String::new(),
                refs: Vec::new(),
            })
            .collect();
        topo_order(entries)
            .into_iter()
            .filter(|e| options.since.is_none_or(|s| e.committer.time >= s))
            .map(|e| e.id)
            .collect()
    }

    /// Every option combination and every limit gives today's order.
    fn assert_same_order(h: &Hist, what: &str) {
        let repo = h.repo();
        for all_branches in [false, true] {
            for first_parent in [false, true] {
                let base = LogOptions {
                    all_branches,
                    first_parent,
                    ..Default::default()
                };
                let want = reference(&repo, &base);
                let names = |ids: &[String]| ids.iter().map(|i| h.name(i)).collect::<Vec<_>>();
                let got: Vec<String> = repo.log(&base).unwrap().into_iter().map(|e| e.id).collect();
                assert_eq!(
                    names(&got),
                    names(&want),
                    "{what}: all={all_branches} first={first_parent}"
                );
                for n in 1..=want.len() + 1 {
                    let got: Vec<String> = repo
                        .log(&LogOptions {
                            limit: Some(n),
                            ..base.clone()
                        })
                        .unwrap()
                        .into_iter()
                        .map(|e| e.id)
                        .collect();
                    assert_eq!(
                        names(&got),
                        names(&want[..n.min(want.len())]),
                        "{what}: all={all_branches} first={first_parent} limit={n}"
                    );
                }
            }
        }
    }

    /// Without a commit-graph, with one, and with commits on top of one.
    fn check(build: impl Fn(&mut Hist), on_top: &[Spec<'_>]) {
        let mut h = Hist::new();
        build(&mut h);
        assert_same_order(&h, "no graph");
        h.write_graph();
        assert_same_order(&h, "graph");
        h.add(on_top, &[], &[]);
        assert_same_order(&h, "partly in graph");
    }

    #[test]
    fn linear_history_keeps_its_order() {
        check(
            |h| {
                h.add(
                    &[
                        ("c1", "main", 1, &[]),
                        ("c2", "main", 2, &["c1"]),
                        ("c3", "main", 3, &["c2"]),
                        ("c4", "main", 4, &["c3"]),
                        ("c5", "main", 5, &["c4"]),
                    ],
                    &[],
                    &[],
                )
            },
            &[("c6", "main", 6, &["c5"]), ("c7", "main", 7, &["c6"])],
        );
    }

    #[test]
    fn merged_side_branch_keeps_its_order() {
        check(
            |h| {
                h.add(
                    &[
                        ("a1", "main", 1, &[]),
                        ("s1", "side", 2, &["a1"]),
                        ("a2", "main", 3, &["a1"]),
                        ("s2", "side", 4, &["s1"]),
                        ("a3", "main", 5, &["a2"]),
                        ("m", "main", 6, &["a3", "s2"]),
                        ("s3", "side", 7, &["s2"]),
                        ("a4", "main", 8, &["m"]),
                    ],
                    &[],
                    &[],
                )
            },
            &[
                ("a5", "main", 9, &["a4"]),
                ("s4", "side", 10, &["s3"]),
                ("m2", "main", 11, &["a5", "s4"]),
            ],
        );
    }

    #[test]
    fn criss_cross_merges_keep_their_order() {
        check(
            |h| {
                h.add(
                    &[
                        ("b", "main", 1, &[]),
                        ("x1", "main", 2, &["b"]),
                        ("y1", "side", 3, &["b"]),
                        ("x2", "main", 4, &["x1", "y1"]),
                        ("y2", "side", 5, &["y1", "x1"]),
                        ("x3", "main", 6, &["x2", "y2"]),
                        ("y3", "side", 7, &["y2", "x2"]),
                    ],
                    &[],
                    &[],
                )
            },
            &[
                ("x4", "main", 8, &["x3", "y3"]),
                ("y4", "side", 9, &["y3", "x3"]),
            ],
        );
    }

    #[test]
    fn several_branches_and_tags_keep_their_order() {
        check(
            |h| {
                h.add(
                    &[
                        ("r", "main", 1, &[]),
                        ("m1", "main", 2, &["r"]),
                        ("f1", "feature", 3, &["m1"]),
                        ("t1", "topic", 4, &["r"]),
                        ("m2", "main", 5, &["m1"]),
                        ("f2", "feature", 6, &["f1"]),
                        ("old", "dangling", 7, &["t1"]),
                        ("t2", "topic", 8, &["t1"]),
                        ("m3", "main", 9, &["m2", "t2"]),
                        ("f3", "feature", 10, &["f2", "m2"]),
                    ],
                    &[("v1", "m1"), ("loose", "old")],
                    &[("v2", "f2")],
                );
                h.git().run(["branch", "-D", "dangling"]).unwrap();
            },
            &[
                ("m4", "main", 11, &["m3"]),
                ("t3", "topic", 12, &["t2", "f3"]),
                ("f4", "feature", 13, &["f3"]),
            ],
        );
    }

    fn linear(n: usize) -> Hist {
        let names: Vec<String> = (1..=n).map(|i| format!("c{i}")).collect();
        let parents: Vec<[&str; 1]> = (0..n)
            .map(|i| [if i == 0 { "" } else { names[i - 1].as_str() }])
            .collect();
        let specs: Vec<Spec<'_>> = (0..n)
            .map(|i| {
                let p: &[&str] = if i == 0 { &[] } else { &parents[i] };
                (names[i].as_str(), "main", i as i64, p)
            })
            .collect();
        let mut h = Hist::new();
        h.add(&specs, &[], &[]);
        h
    }

    fn expanded(repo: &Repo, options: &LogOptions) -> usize {
        repo.topo_walk(options, &|| false).unwrap().1.expanded
    }

    #[test]
    fn the_limit_stops_the_walk_with_a_commit_graph() {
        let h = linear(300);
        let options = LogOptions {
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(expanded(&h.repo(), &options), 300, "no graph: walk all");
        h.write_graph();
        let repo = h.repo();
        let n = expanded(&repo, &options);
        assert!(n <= 20, "graph: expanded {n}");
        let log = repo.log(&options).unwrap();
        assert_eq!(log.len(), 10);
        assert_eq!(log[0].subject, "c300");
        assert_eq!(log[9].subject, "c291");
    }

    #[test]
    fn shallow_clone_stops_at_its_boundary() {
        let src = linear(5);
        let dst = tempfile::tempdir().unwrap();
        let url = format!("file://{}", src.dir.path().display());
        Git::new(dst.path())
            .run(["clone", "-q", "--depth", "2", &url, "."])
            .unwrap();
        let repo = Repo::discover(dst.path()).unwrap();
        for limit in [None, Some(1), Some(2), Some(3)] {
            let log = repo
                .log(&LogOptions {
                    limit,
                    ..Default::default()
                })
                .unwrap();
            let subjects: Vec<&str> = log.iter().map(|e| e.subject.as_str()).collect();
            let want = ["c5", "c4"];
            assert_eq!(
                subjects,
                want[..limit.unwrap_or(2).min(2)],
                "limit {limit:?}"
            );
        }
        // The boundary commit still lists its parent, as before.
        let log = repo.log(&LogOptions::default()).unwrap();
        assert_eq!(log[1].parents, [src.ids["c3"].clone()]);
    }

    #[test]
    fn since_keeps_newer_commits_in_order() {
        let mut h = Hist::new();
        h.add(
            &[
                ("a1", "main", 1, &[]),
                ("s1", "side", 2, &["a1"]),
                ("a2", "main", 3, &["a1"]),
                ("s2", "side", 4, &["s1"]),
                ("a3", "main", 5, &["a2"]),
                ("m", "main", 6, &["a3", "s2"]),
                ("a4", "main", 7, &["m"]),
            ],
            &[],
            &[],
        );
        for graph in [false, true] {
            if graph {
                h.write_graph();
            }
            let repo = h.repo();
            for all_branches in [false, true] {
                let options = LogOptions {
                    all_branches,
                    since: Some(T0 + 3 * 60),
                    ..Default::default()
                };
                let want = reference(&repo, &options);
                let got: Vec<String> = repo
                    .log(&options)
                    .unwrap()
                    .into_iter()
                    .map(|e| e.id)
                    .collect();
                assert_eq!(got, want, "graph={graph} all={all_branches}");
                let names: Vec<String> = got.iter().map(|i| h.name(i)).collect();
                assert_eq!(names, ["a4", "m", "s2", "a3", "a2"]);
            }
        }
    }

    #[test]
    fn a_commit_older_than_since_stops_the_walk_below_it() {
        let mut h = Hist::new();
        // `skewed` claims a newer time than its child `old`.
        h.add(
            &[
                ("root", "main", 1, &[]),
                ("skewed", "main", 9, &["root"]),
                ("old", "main", 2, &["skewed"]),
                ("new", "main", 10, &["old"]),
            ],
            &[],
            &[],
        );
        let repo = h.repo();
        let got: Vec<String> = repo
            .log(&LogOptions {
                since: Some(T0 + 5 * 60),
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|e| h.name(&e.id))
            .collect();
        assert_eq!(got, ["new"]);
    }
}

#[cfg(test)]
mod cancel_tests {
    use std::cell::Cell;

    use super::*;
    use crate::repo::tests::fixture;

    /// A cancel check that turns true on its sixth call.
    fn after_five() -> impl Fn() -> bool {
        let calls = Cell::new(0);
        move || {
            calls.set(calls.get() + 1);
            calls.get() > 5
        }
    }

    fn history(commits: usize) -> (tempfile::TempDir, Repo) {
        let (dir, repo) = fixture();
        let git = repo.git();
        for i in 0..commits {
            std::fs::write(dir.path().join("a.txt"), format!("{i}\n")).unwrap();
            git.run(["commit", "-qam", &format!("c{i}")]).unwrap();
        }
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn plain_walk_stops_when_cancelled() {
        let (_dir, repo) = history(10);
        let r = repo.log_cancellable(&LogOptions::default(), &after_five());
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        assert_eq!(
            repo.log_cancellable(&LogOptions::default(), &|| false)
                .unwrap()
                .len(),
            11
        );
    }

    #[test]
    fn rev_list_stops_when_cancelled() {
        let (_dir, repo) = history(10);
        let options = LogOptions {
            paths: vec!["a.txt".into()],
            no_merges: true,
            ..Default::default()
        };
        let r = repo.log_cancellable(&options, &after_five());
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        // Cancelled while git runs: the child is killed.
        let r = repo.log_cancellable(&options, &|| true);
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        assert_eq!(repo.log_cancellable(&options, &|| false).unwrap().len(), 11);
        let all = LogOptions {
            no_merges: true,
            ..Default::default()
        };
        let r = repo.log_cancellable(&all, &after_five());
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        assert_eq!(repo.log_cancellable(&all, &|| false).unwrap().len(), 11);
    }

    #[test]
    fn rev_list_failure_keeps_the_git_error() {
        let (_dir, repo) = history(1);
        let r = repo.log_cancellable(
            &LogOptions {
                range: Some("no-such-ref".into()),
                ..Default::default()
            },
            &|| false,
        );
        match r {
            Err(Error::GitFailed { args, code, stderr }) => {
                assert!(args.starts_with("rev-list "), "{args}");
                assert!(args.contains(" --topo-order "), "{args}");
                assert_ne!(code, Some(0));
                assert!(!stderr.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }
}

#[cfg(test)]
mod mapping_tests {
    use super::*;

    fn git(args: &[&str]) -> WalkCommand {
        WalkCommand::Git(args.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn the_plain_case_stays_plain() {
        assert_eq!(walk_command(&LogOptions::default()), WalkCommand::Plain);
        let o = LogOptions {
            all_branches: true,
            first_parent: true,
            limit: Some(5),
            since: Some(10),
            full_history: true,
            ..Default::default()
        };
        assert_eq!(walk_command(&o), WalkCommand::Plain);
    }

    #[test]
    fn each_option_adds_its_argument_in_upstreams_order() {
        let o = LogOptions {
            first_parent: true,
            no_merges: true,
            paths: vec!["a.txt".into()],
            limit: Some(7),
            range: Some("v1..v2".into()),
            since: Some(100),
            until: Some(200),
            ..Default::default()
        };
        assert_eq!(
            walk_command(&o),
            git(&[
                "rev-list",
                "--first-parent",
                "--no-merges",
                "--parents",
                "--max-age=100",
                "--min-age=200",
                "-n7",
                "--topo-order",
                "--end-of-options",
                "v1..v2",
                "--",
                "a.txt",
            ])
        );
        let all = LogOptions {
            all_branches: true,
            no_merges: true,
            revs: vec!["--branches".into()],
            range: Some("x".into()),
            ..Default::default()
        };
        assert_eq!(
            walk_command(&all),
            git(&[
                "rev-list",
                "--all",
                "--no-merges",
                "--parents",
                "--topo-order",
                "--"
            ])
        );
        let revs = LogOptions {
            no_merges: true,
            revs: vec!["--branches".into(), "--tags".into()],
            ..Default::default()
        };
        assert_eq!(
            walk_command(&revs),
            git(&[
                "rev-list",
                "--branches",
                "--tags",
                "--no-merges",
                "--parents",
                "--topo-order",
                "--",
            ])
        );
    }

    #[test]
    fn full_history_replaces_parents() {
        let o = LogOptions {
            paths: vec!["a".into()],
            full_history: true,
            ..Default::default()
        };
        assert_eq!(
            walk_command(&o),
            git(&[
                "rev-list",
                "--full-history",
                "--topo-order",
                "--end-of-options",
                "HEAD",
                "--",
                "a",
            ])
        );
    }

    #[test]
    fn each_order_gives_its_option_and_is_never_plain() {
        for (order, arg) in [
            (LogOrder::Date, Some("--date-order")),
            (LogOrder::AuthorDate, Some("--author-date-order")),
            (LogOrder::Default, None),
        ] {
            let WalkCommand::Git(args) = walk_command(&LogOptions {
                order,
                ..Default::default()
            }) else {
                panic!("{order:?} is plain");
            };
            let mut want: Vec<&str> = vec!["rev-list", "--parents"];
            want.extend(arg);
            want.extend(["--end-of-options", "HEAD", "--"]);
            assert_eq!(args, want, "{order:?}");
        }
    }

    #[test]
    fn follow_with_one_path_runs_git_log() {
        let o = LogOptions {
            follow: true,
            all_branches: true,
            revs: vec!["--branches".into()],
            paths: vec!["new.txt".into()],
            range: Some("v1..v2".into()),
            ..Default::default()
        };
        assert_eq!(
            walk_command(&o),
            git(&[
                "log",
                "--no-show-signature",
                "--format=%H %P",
                "--parents",
                "--follow",
                "--topo-order",
                "--end-of-options",
                "v1..v2",
                "--",
                "new.txt",
            ])
        );
        let full = LogOptions {
            follow: true,
            full_history: true,
            paths: vec!["new.txt".into()],
            ..Default::default()
        };
        assert_eq!(
            walk_command(&full),
            git(&[
                "log",
                "--no-show-signature",
                "--format=%H",
                "--full-history",
                "--follow",
                "--topo-order",
                "--end-of-options",
                "HEAD",
                "--",
                "new.txt",
            ])
        );
    }

    #[test]
    fn follow_without_exactly_one_path_is_ignored() {
        let none = LogOptions {
            follow: true,
            ..Default::default()
        };
        assert_eq!(walk_command(&none), WalkCommand::Plain);
        let two = LogOptions {
            follow: true,
            all_branches: true,
            paths: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        assert_eq!(
            walk_command(&two),
            git(&[
                "rev-list",
                "--all",
                "--parents",
                "--topo-order",
                "--",
                "a",
                "b"
            ])
        );
    }

    #[test]
    fn order_from_the_setting() {
        assert_eq!(LogOrder::from_setting(1), LogOrder::Topo);
        assert_eq!(LogOrder::from_setting(2), LogOrder::Date);
        assert_eq!(LogOrder::from_setting(3), LogOrder::AuthorDate);
        assert_eq!(LogOrder::from_setting(0), LogOrder::Default);
        assert_eq!(LogOrder::from_setting(4), LogOrder::Default);
        assert_eq!(LogOrder::default(), LogOrder::Topo);
    }

    #[test]
    fn walk_output_lines() {
        assert_eq!(
            parse_walk_output("a\n\nb\n"),
            [("a".to_owned(), vec![]), ("b".to_owned(), vec![])]
        );
        assert_eq!(
            parse_walk_output("m p1 p2\nr \n"),
            [
                ("m".to_owned(), vec!["p1".to_owned(), "p2".to_owned()]),
                ("r".to_owned(), vec![]),
            ]
        );
        assert!(parse_walk_output("").is_empty());
    }
}

#[cfg(test)]
mod walk_option_tests {
    use super::*;
    use crate::repo::tests::fixture;

    fn commit(dir: &std::path::Path, repo: &Repo, file: &str, text: &str, msg: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        repo.git().run(["add", "-A"]).unwrap();
        repo.git().run(["commit", "-qm", msg]).unwrap();
    }

    fn subjects(log: &[LogEntry]) -> Vec<&str> {
        log.iter().map(|e| e.subject.as_str()).collect()
    }

    #[test]
    fn follow_lists_commits_before_a_rename() {
        let (dir, repo) = fixture();
        let text = "one\ntwo\nthree\nfour\nfive\nsix\n";
        commit(dir.path(), &repo, "old.txt", text, "create");
        repo.git().run(["mv", "old.txt", "new.txt"]).unwrap();
        repo.git().run(["commit", "-qm", "rename"]).unwrap();
        commit(
            dir.path(),
            &repo,
            "new.txt",
            &format!("{text}seven\n"),
            "change",
        );
        let repo = Repo::discover(dir.path()).unwrap();
        let base = LogOptions {
            paths: vec!["new.txt".into()],
            ..Default::default()
        };
        let plain = repo.log(&base).unwrap();
        assert_eq!(subjects(&plain), ["change", "rename"]);
        let followed = repo
            .log(&LogOptions {
                follow: true,
                ..base.clone()
            })
            .unwrap();
        assert_eq!(subjects(&followed), ["change", "rename", "create"]);
        let full = repo
            .log(&LogOptions {
                follow: true,
                full_history: true,
                ..base
            })
            .unwrap();
        assert_eq!(subjects(&full), ["change", "rename", "create"]);
    }

    #[test]
    fn parents_are_the_ones_git_lists_unless_full_history() {
        let (dir, repo) = fixture();
        commit(dir.path(), &repo, "b.txt", "1\n", "b1");
        commit(dir.path(), &repo, "a.txt", "2\n", "a2");
        commit(dir.path(), &repo, "b.txt", "3\n", "b3");
        commit(dir.path(), &repo, "a.txt", "4\n", "a4");
        let repo = Repo::discover(dir.path()).unwrap();
        let base = LogOptions {
            paths: vec!["a.txt".into()],
            ..Default::default()
        };
        let log = repo.log(&base).unwrap();
        assert_eq!(subjects(&log), ["a4", "a2", "initial"]);
        let ids: Vec<&str> = log.iter().map(|e| e.id.as_str()).collect();
        for e in &log {
            for p in &e.parents {
                assert!(ids.contains(&p.as_str()), "{} lists {p}", e.subject);
            }
        }
        assert_eq!(log[0].parents, [log[1].id.clone()]);
        let full = repo
            .log(&LogOptions {
                full_history: true,
                ..base
            })
            .unwrap();
        assert_eq!(subjects(&full), ["a4", "a2", "initial"]);
        let g = repo.gix();
        for e in &full {
            let oid = gix::ObjectId::from_hex(e.id.as_bytes()).unwrap();
            let real: Vec<String> = g
                .find_commit(oid)
                .unwrap()
                .parent_ids()
                .map(|p| p.to_string())
                .collect();
            assert_eq!(e.parents, real, "{}", e.subject);
        }
    }

    #[test]
    fn full_history_reads_parents_for_a_path_named_like_the_option() {
        let (dir, repo) = fixture();
        commit(dir.path(), &repo, "--parents", "1\n", "p1");
        commit(dir.path(), &repo, "--parents", "2\n", "p2");
        let repo = Repo::discover(dir.path()).unwrap();
        let full = repo
            .log(&LogOptions {
                paths: vec!["--parents".into()],
                full_history: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(subjects(&full), ["p2", "p1"]);
        assert_eq!(full[0].parents, [full[1].id.clone()]);
        assert_eq!(
            full[1].parents.len(),
            1,
            "p1's parent is the initial commit"
        );
    }

    #[test]
    fn date_order_matches_git() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let at = |n: i64| format!("@{} +0000", 1_700_000_000 + n * 60);
        let commit_at = |file: &str, n: i64| {
            std::fs::write(dir.path().join(file), format!("{n}\n")).unwrap();
            git.run(["add", "-A"]).unwrap();
            let date = at(n);
            let mut cmd = git.command(["commit", "-qm", &format!("c{n}")]).unwrap();
            cmd.env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date);
            assert!(cmd.status().unwrap().success());
        };
        git.run(["checkout", "-qb", "side"]).unwrap();
        commit_at("s.txt", 1);
        git.run(["checkout", "-q", "main"]).unwrap();
        commit_at("m.txt", 2);
        git.run(["checkout", "-q", "side"]).unwrap();
        commit_at("s.txt", 3);
        git.run(["checkout", "-q", "main"]).unwrap();
        commit_at("m.txt", 4);
        git.run(["merge", "-q", "--no-ff", "-m", "merge", "side"])
            .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let want: Vec<String> = git
            .run(["log", "--date-order", "--format=%H"])
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let got: Vec<String> = repo
            .log(&LogOptions {
                order: LogOrder::Date,
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(got, want);
        let topo: Vec<String> = repo
            .log(&LogOptions::default())
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_ne!(got, topo, "the fixture interleaves the branches");
    }

    #[test]
    fn first_parent_on_the_rev_list_path_lists_one_parent() {
        let (dir, repo) = fixture();
        let git = repo.git();
        git.run(["checkout", "-qb", "side"]).unwrap();
        commit(dir.path(), &repo, "s.txt", "s\n", "side");
        git.run(["checkout", "-q", "main"]).unwrap();
        commit(dir.path(), &repo, "m.txt", "m\n", "main");
        git.run(["merge", "-q", "--no-ff", "-m", "merge", "side"])
            .unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let log = repo
            .log(&LogOptions {
                first_parent: true,
                order: LogOrder::Date,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(subjects(&log), ["merge", "main", "initial"]);
        assert!(log.iter().all(|e| e.parents.len() <= 1));
        assert_eq!(log[0].parents, [log[1].id.clone()]);
    }

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const P: &str = "3333333333333333333333333333333333333333";

    #[test]
    fn actions_from_diff_tree_output() {
        let out = format!(
            "{A}\nA\tnew.txt\nM\tchanged.txt\nD\tgone.txt\nR087\told.txt\trenamed.txt\n\
             {B} (from {P})\nC075\tsrc.txt\tcopy.txt\nT\tlink\n\
             {B} (from {A})\nU\tconflict.txt\n{P}\n"
        );
        let map = parse_actions(&out);
        assert_eq!(
            map[A].0,
            Actions::ADDED | Actions::MODIFIED | Actions::DELETED | Actions::RENAMED
        );
        // A merge: the union over both parents.
        assert_eq!(
            map[B].0,
            Actions::ADDED | Actions::MODIFIED | Actions::CONFLICTED
        );
        // Named without changes: an empty set.
        assert_eq!(map[P], Actions::default());
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn actions_arguments() {
        assert_eq!(
            actions_args(50),
            [
                "diff-tree",
                "--stdin",
                "-r",
                "-m",
                "--root",
                "--always",
                "--name-status",
                "-M50%",
                "-C50%"
            ]
        );
        let none = actions_args(0);
        assert!(
            !none
                .iter()
                .any(|a| a.starts_with("-M") || a.starts_with("-C"))
        );
    }

    #[test]
    fn commit_actions_of_a_history() {
        let (dir, repo) = fixture();
        let git = repo.git();
        let wd = dir.path();
        let commit = |msg: &str| {
            git.run(["add", "-A"]).unwrap();
            git.run(["commit", "-q", "--allow-empty", "-m", msg])
                .unwrap();
            git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned()
        };
        let root = git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned();
        std::fs::write(wd.join("b.txt"), "b\n").unwrap();
        let added = commit("add");
        std::fs::write(wd.join("a.txt"), "a2\n").unwrap();
        let changed = commit("change");
        std::fs::remove_file(wd.join("b.txt")).unwrap();
        let deleted = commit("delete");
        std::fs::write(wd.join("long.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        commit("long");
        git.run(["mv", "long.txt", "moved.txt"]).unwrap();
        let renamed = commit("rename");
        let empty = commit("empty");
        git.run(["checkout", "-q", "-b", "side", &deleted]).unwrap();
        std::fs::write(wd.join("a.txt"), "side\n").unwrap();
        commit("side");
        git.run(["checkout", "-q", "main"]).unwrap();
        git.run(["merge", "-q", "--no-ff", "-m", "merge", "side"])
            .unwrap();
        let merge = git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned();
        let ids = [&root, &added, &changed, &deleted, &renamed, &empty, &merge];
        let map = repo.commit_actions(&ids.map(String::as_str)).unwrap();
        assert_eq!(map[&root].0, Actions::ADDED, "root");
        assert_eq!(map[&added].0, Actions::ADDED);
        assert_eq!(map[&changed].0, Actions::MODIFIED);
        assert_eq!(map[&deleted].0, Actions::DELETED);
        assert_eq!(map[&renamed].0, Actions::RENAMED);
        assert_eq!(map[&empty].0, 0);
        // Against the first parent a.txt is modified; against the second,
        // main's moved.txt is added: the union of both.
        assert_eq!(map[&merge].0, Actions::MODIFIED | Actions::ADDED);
        assert!(repo.commit_actions(&[]).unwrap().is_empty());
    }

    #[test]
    fn mailmap_maps_author_and_committer() {
        let (dir, repo) = fixture();
        std::fs::write(
            dir.path().join(".mailmap"),
            "Real Name <real@example.com> <test@example.com>\n",
        )
        .unwrap();
        let plain = repo.log(&LogOptions::default()).unwrap();
        assert_eq!(plain[0].author.name, "Test");
        assert_eq!(plain[0].committer.email, "test@example.com");
        for options in [
            LogOptions {
                mailmap: true,
                ..Default::default()
            },
            // The git-driven walk maps too.
            LogOptions {
                mailmap: true,
                paths: vec!["a.txt".into()],
                ..Default::default()
            },
        ] {
            let log = repo.log(&options).unwrap();
            assert_eq!(log[0].author.name, "Real Name");
            assert_eq!(log[0].author.email, "real@example.com");
            assert_eq!(log[0].committer.name, "Real Name");
            assert_eq!(log[0].committer.email, "real@example.com");
        }
    }
}
