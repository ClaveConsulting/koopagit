//! The Commit dialog's staging support: a patch read from its own bytes, the
//! hunks or lines of it to stage or unstage (`CDiffLinesForStaging`,
//! `StagingOperations.cpp`), and the git commands around them.
//!
//! Every line is written back as its own bytes and terminator: a lossy decode
//! here would put changed bytes into the index.

use std::collections::HashSet;

use crate::commit::CommitRow;
use crate::git_cli::chunk_args;
use crate::status::Action;
use crate::textfile::{self, Eol, Line};
use crate::{Repo, Result};

/// What a patch line is, by upstream's parser states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// `diff ...`: starts a file.
    Command,
    /// A file's extended header lines (`index`, `new file mode`, ...).
    Comment,
    /// `--- ` and `+++ `.
    Header,
    /// `@@ -a,b +c,d @@`: starts a hunk.
    Position,
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file` after a removed line.
    NoNewlineOld,
    /// The marker after an added line.
    NoNewlineNew,
    /// The marker after a context line.
    NoNewlineBoth,
    Other,
}

/// One hunk: its `Position` line, its last line (a trailing marker
/// included) and the counts of its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub start: usize,
    pub end: usize,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
}

/// A parsed patch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    pub lines: Vec<Line>,
    pub kinds: Vec<LineKind>,
    pub hunks: Vec<Hunk>,
}

/// Which way the patch is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Index to working tree, applied with `git apply --cached`.
    Stage,
    /// HEAD to index, applied with `git apply --cached -R`.
    Unstage,
}

/// `@@ -a[,b] +c[,d] @@...`: the four numbers (a missing count is 1).
fn parse_position(b: &[u8]) -> Option<(u32, u32, u32, u32)> {
    fn number(b: &[u8], at: &mut usize) -> Option<u32> {
        let from = *at;
        while b.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        std::str::from_utf8(&b[from..*at]).ok()?.parse().ok()
    }
    fn range(b: &[u8], at: &mut usize) -> Option<(u32, u32)> {
        let start = number(b, at)?;
        if b.get(*at) == Some(&b',') {
            *at += 1;
            Some((start, number(b, at)?))
        } else {
            Some((start, 1))
        }
    }
    let rest = b.strip_prefix(b"@@ -")?;
    let mut at = 0;
    let (a, c1) = range(rest, &mut at)?;
    if !rest[at..].starts_with(b" +") {
        return None;
    }
    at += 2;
    let (c, c2) = range(rest, &mut at)?;
    rest[at..].starts_with(b" @@").then_some((a, c1, c, c2))
}

#[derive(Clone, Copy)]
enum State {
    Outside,
    FileHeader,
    AfterMinus,
    AfterPlus,
    /// The hunk's index in `hunks`, the old and new lines still expected, and
    /// the kind of the last change or context line.
    InHunk(usize, u32, u32, LineKind),
}

impl Patch {
    /// Splits `bytes` with [`textfile::split_lines`] and gives each line a kind.
    pub fn parse(bytes: &[u8]) -> Patch {
        let lines = textfile::split_lines(bytes);
        let mut kinds = vec![LineKind::Other; lines.len()];
        let mut hunks: Vec<Hunk> = Vec::new();
        let mut state = State::Outside;
        let mut i = 0;
        // A hunk whose lines do not match its counts ends the parse there.
        let mut broken: Option<usize> = None;
        while i < lines.len() {
            let b = lines[i].bytes.as_slice();
            match state {
                State::Outside => {
                    if b.starts_with(b"diff ") {
                        kinds[i] = LineKind::Command;
                        state = State::FileHeader;
                    }
                }
                State::FileHeader => {
                    if b.starts_with(b"diff ") {
                        kinds[i] = LineKind::Command;
                    } else if b.starts_with(b"--- ") {
                        kinds[i] = LineKind::Header;
                        state = State::AfterMinus;
                    } else {
                        kinds[i] = LineKind::Comment;
                    }
                }
                State::AfterMinus => {
                    if b.starts_with(b"+++ ") {
                        kinds[i] = LineKind::Header;
                        state = State::AfterPlus;
                    } else {
                        state = State::FileHeader;
                        continue;
                    }
                }
                State::AfterPlus => {
                    if b.starts_with(b"@@ ") {
                        match parse_position(b) {
                            Some((old_start, old_count, new_start, new_count)) => {
                                kinds[i] = LineKind::Position;
                                hunks.push(Hunk {
                                    start: i,
                                    end: i,
                                    old_start,
                                    old_count,
                                    new_start,
                                    new_count,
                                });
                                state = State::InHunk(
                                    hunks.len() - 1,
                                    old_count,
                                    new_count,
                                    LineKind::Position,
                                );
                            }
                            None => state = State::Outside,
                        }
                    } else {
                        state = State::Outside;
                        continue;
                    }
                }
                State::InHunk(h, old, new, last) => {
                    let marker = b.starts_with(b"\\ ");
                    if old == 0 && new == 0 && !marker {
                        state = State::AfterPlus;
                        continue;
                    }
                    let next = match b.first() {
                        _ if marker => match last {
                            LineKind::Removed => Some((LineKind::NoNewlineOld, old, new)),
                            LineKind::Added => Some((LineKind::NoNewlineNew, old, new)),
                            LineKind::Context => Some((LineKind::NoNewlineBoth, old, new)),
                            _ => None,
                        },
                        Some(b'+') if new > 0 => Some((LineKind::Added, old, new - 1)),
                        Some(b'-') if old > 0 => Some((LineKind::Removed, old - 1, new)),
                        Some(b' ') if old > 0 && new > 0 => {
                            Some((LineKind::Context, old - 1, new - 1))
                        }
                        _ => None,
                    };
                    let Some((kind, old, new)) = next else {
                        broken = Some(h);
                        break;
                    };
                    kinds[i] = kind;
                    hunks[h].end = i;
                    let last = if marker { last } else { kind };
                    state = State::InHunk(h, old, new, last);
                }
            }
            i += 1;
        }
        if let State::InHunk(h, old, new, _) = state
            && broken.is_none()
            && (old > 0 || new > 0)
        {
            broken = Some(h);
        }
        if let Some(h) = broken {
            let from = hunks[h].start;
            hunks.truncate(h);
            for k in &mut kinds[from..] {
                *k = LineKind::Other;
            }
        }
        Patch {
            lines,
            kinds,
            hunks,
        }
    }

    /// The file header of the hunk `h`: its `Command` line to the line before
    /// the file's first hunk.
    fn file_header(&self, h: usize) -> std::ops::Range<usize> {
        let start = self.hunks[h].start;
        let command = (0..start)
            .rev()
            .find(|&i| self.kinds[i] == LineKind::Command)
            .unwrap_or(0);
        let first = self
            .hunks
            .iter()
            .find(|k| k.start > command)
            .map_or(start, |k| k.start);
        command..first
    }

    fn write_line(&self, out: &mut Vec<u8>, i: usize) {
        out.extend_from_slice(&self.lines[i].bytes);
        out.extend_from_slice(self.lines[i].eol.bytes());
    }
}

/// One written line: its index, the first byte to write in place of its
/// own and the line end to write in place of its own (`None` keeps them).
type Out = (usize, Option<u8>, Option<Eol>);

/// One hunk to write: its index and its lines after the `Position`.
struct Written {
    hunk: usize,
    lines: Vec<Out>,
    old_count: u32,
    new_count: u32,
}

fn touched(h: &Hunk, first: usize, last: usize) -> bool {
    h.start <= last && h.end >= first
}

/// Writes the files' headers and the hunks, with each hunk header's starts
/// recomputed for the hunks left out before it.
fn write(p: &Patch, written: Vec<Written>) -> Option<Vec<u8>> {
    if written.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut file: Option<std::ops::Range<usize>> = None;
    let mut offset: i64 = 0;
    for w in written {
        let h = &p.hunks[w.hunk];
        let header = p.file_header(w.hunk);
        if file.as_ref() != Some(&header) {
            for i in header.clone() {
                p.write_line(&mut out, i);
            }
            file = Some(header);
            offset = 0;
        }
        let old_before = i64::from(h.old_start) - i64::from(h.old_count > 0);
        let new_before = old_before + offset;
        let old_start = old_before + i64::from(w.old_count > 0);
        let new_start = new_before + i64::from(w.new_count > 0);
        offset += i64::from(w.new_count) - i64::from(w.old_count);
        if (old_start, w.old_count, new_start, w.new_count)
            == (
                i64::from(h.old_start),
                h.old_count,
                i64::from(h.new_start),
                h.new_count,
            )
        {
            p.write_line(&mut out, h.start);
        } else {
            let line = &p.lines[h.start];
            let b = line.bytes.as_slice();
            // The function context after the second `@@`.
            let tail = b[2..]
                .windows(2)
                .position(|w| w == b"@@")
                .map_or(&b[b.len()..], |at| &b[at + 4..]);
            out.extend_from_slice(
                format!(
                    "@@ -{old_start},{} +{new_start},{} @@",
                    w.old_count, w.new_count
                )
                .as_bytes(),
            );
            out.extend_from_slice(tail);
            out.extend_from_slice(line.eol.bytes());
        }
        for (i, first, eol) in w.lines {
            let line = &p.lines[i];
            match first {
                Some(c) => {
                    out.push(c);
                    out.extend_from_slice(line.bytes.get(1..).unwrap_or_default());
                }
                None => out.extend_from_slice(&line.bytes),
            }
            out.extend_from_slice(eol.unwrap_or(line.eol).bytes());
        }
    }
    Some(out)
}

/// The file headers and every hunk the lines `first..=last` touch, whole.
/// `None` when no hunk is touched. Unstaging applies the same text with `-R`.
pub fn hunks_patch(p: &Patch, first: usize, last: usize) -> Option<Vec<u8>> {
    let written = p
        .hunks
        .iter()
        .enumerate()
        .filter(|(_, h)| touched(h, first, last))
        .map(|(n, h)| Written {
            hunk: n,
            lines: (h.start + 1..=h.end).map(|i| (i, None, None)).collect(),
            old_count: h.old_count,
            new_count: h.new_count,
        })
        .collect();
    write(p, written)
}

/// The file headers and the hunks the lines `first..=last` touch, with only
/// the selected `+` and `-` lines as changes. Staging drops an unselected
/// `+` line and turns an unselected `-` line into context; unstaging does
/// the reverse. A marker goes with the line above it, except where that
/// line is no longer the last line of the side the patch changes (see
/// [`end_newlines`]). A hunk with no selected change is left out; `None`
/// when none is left.
pub fn lines_patch(p: &Patch, first: usize, last: usize, dir: Direction) -> Option<Vec<u8>> {
    let (keep_unselected, drop_unselected) = match dir {
        Direction::Stage => (LineKind::Removed, LineKind::Added),
        Direction::Unstage => (LineKind::Added, LineKind::Removed),
    };
    let mut written = Vec::new();
    for (n, h) in p.hunks.iter().enumerate() {
        if !touched(h, first, last) {
            continue;
        }
        let mut w = Written {
            hunk: n,
            lines: Vec::new(),
            old_count: 0,
            new_count: 0,
        };
        let mut any = false;
        let mut kept = true;
        for (i, &kind) in (h.start + 1..).zip(&p.kinds[h.start + 1..=h.end]) {
            let selected = (first..=last).contains(&i);
            match kind {
                LineKind::Context => {
                    w.lines.push((i, None, None));
                    w.old_count += 1;
                    w.new_count += 1;
                    kept = true;
                }
                LineKind::Added | LineKind::Removed if selected => {
                    w.lines.push((i, None, None));
                    if kind == LineKind::Added {
                        w.new_count += 1;
                    } else {
                        w.old_count += 1;
                    }
                    any = true;
                    kept = true;
                }
                k if k == keep_unselected => {
                    w.lines.push((i, Some(b' '), None));
                    w.old_count += 1;
                    w.new_count += 1;
                    kept = true;
                }
                k if k == drop_unselected => kept = false,
                _ => {
                    // A "no newline" marker.
                    if kept {
                        w.lines.push((i, None, None));
                    }
                }
            }
        }
        if any {
            w.lines = end_newlines(p, w.lines, dir);
            written.push(w);
        }
    }
    write(p, written)
}

fn is_marker(p: &Patch, o: &Out) -> bool {
    matches!(
        p.kinds[o.0],
        LineKind::NoNewlineOld | LineKind::NoNewlineNew | LineKind::NoNewlineBoth
    )
}

/// Only the last line of a file can lack its newline. Staging writes the
/// new side and unstaging the old one (applied with `-R`); a line of that
/// side that kept its "no newline" marker but is no longer its side's last
/// line gets its newline back, in the hunk's usual line end. A `+` (stage)
/// or `-` (unstage) line loses its marker and takes that line end. A context line becomes a `-` and
/// a `+` line, and only the other side keeps the marker. The counts stay.
fn end_newlines(p: &Patch, lines: Vec<Out>, dir: Direction) -> Vec<Out> {
    let side = match dir {
        Direction::Stage => b'+',
        Direction::Unstage => b'-',
    };
    let first = |o: &Out| o.1.or_else(|| p.lines[o.0].bytes.first().copied());
    let on_side =
        |o: &Out| !is_marker(p, o) && matches!(first(o), Some(b) if b == b' ' || b == side);
    let Some(last) = lines.iter().rposition(on_side) else {
        return lines;
    };
    let usual = if lines
        .iter()
        .any(|o| !is_marker(p, o) && p.lines[o.0].eol == Eol::CrLf)
    {
        Eol::CrLf
    } else {
        Eol::Lf
    };
    let mut out = Vec::with_capacity(lines.len() + 1);
    let mut n = 0;
    while n < lines.len() {
        let o = lines[n];
        let marker = lines.get(n + 1).copied().filter(|m| is_marker(p, m));
        match marker {
            Some(m) if n < last && on_side(&o) => {
                if first(&o) == Some(side) {
                    out.push((o.0, o.1, Some(usual)));
                } else if dir == Direction::Stage {
                    out.extend([(o.0, Some(b'-'), o.2), m, (o.0, Some(b'+'), Some(usual))]);
                } else {
                    out.extend([(o.0, Some(b'-'), Some(usual)), (o.0, Some(b'+'), o.2), m]);
                }
                n += 2;
            }
            _ => {
                out.push(o);
                n += 1;
            }
        }
    }
    out
}

/// A row's staging state: what its three-state check box shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staging {
    NotStaged,
    Partial,
    Staged,
}

/// `Git.cpp:3535-3577`: in both sets partially staged, only in `staged`
/// staged; a conflicted path, or one only in `unstaged` or in neither, is not
/// staged.
pub fn staging_state(
    path: &str,
    conflicted: bool,
    staged: &HashSet<String>,
    unstaged: &HashSet<String>,
) -> Staging {
    match (conflicted, staged.contains(path), unstaged.contains(path)) {
        (true, _, _) => Staging::NotStaged,
        (false, true, true) => Staging::Partial,
        (false, true, false) => Staging::Staged,
        _ => Staging::NotStaged,
    }
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|a| (*a).to_owned()).collect()
}

/// Parses `--name-only -z` output.
fn names(out: &str) -> impl Iterator<Item = String> + '_ {
    out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned)
}

impl Repo {
    /// The paths that differ between `base` and the index, and between the
    /// index and the working tree, limited to `paths` (none: the whole tree).
    /// `base` is the empty tree in a repository without a commit.
    pub fn staged_paths(
        &self,
        base: &str,
        paths: &[String],
    ) -> Result<(HashSet<String>, HashSet<String>)> {
        let git = self.git();
        let run = |prefix: Vec<String>| -> Result<HashSet<String>> {
            let mut set = HashSet::new();
            let lines = if paths.is_empty() {
                vec![prefix]
            } else {
                chunk_args(&prefix, paths)
            };
            for line in lines {
                set.extend(names(&git.run(line)?));
            }
            Ok(set)
        };
        let mut index = args(&[
            "diff-index",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
        ]);
        index.extend([base.to_owned(), "--".to_owned()]);
        let files = args(&["diff-files", "--name-only", "-z", "--no-renames", "--"]);
        Ok((run(index)?, run(files)?))
    }
}

/// The git command lines that stage (`GitStageEntry`) or unstage
/// (`GitUnstageEntry`) whole rows: one `git add` for staging; for
/// unstaging every `rm --cached` line, then every `reset <base>` line.
/// `base` is the dialog's base (`HEAD~1` while amending against it).
pub fn stage_commands(
    rows: &[CommitRow],
    stage: bool,
    base: &str,
    has_head: bool,
) -> Vec<Vec<String>> {
    if stage {
        let paths: Vec<String> = rows.iter().map(|r| r.entry.path.clone()).collect();
        return chunk_args(&args(&["add", "--"]), &paths);
    }
    let mut rm = Vec::new();
    let mut reset = Vec::new();
    for row in rows {
        let e = &row.entry;
        match e.action() {
            Action::Unversioned | Action::Ignored => {}
            _ if e.staged == Some(Action::Added) || !has_head => rm.push(e.path.clone()),
            Action::Renamed | Action::Copied => {
                rm.push(e.path.clone());
                if let Some(old) = &e.old_path {
                    reset.push(old.clone());
                }
            }
            _ => reset.push(e.path.clone()),
        }
    }
    let mut reset_prefix = args(&["reset", "-q"]);
    reset_prefix.extend([base.to_owned(), "--".to_owned()]);
    let mut out = chunk_args(&args(&["rm", "-q", "-f", "--cached", "--"]), &rm);
    out.extend(chunk_args(&reset_prefix, &reset));
    out
}

/// The `git diff` of the patch pane in a staging mode, without `--` and the
/// paths: a patch `git apply` takes back whatever the user's diff config
/// says. Staging shows the index against the working tree; unstaging
/// `base` against the index.
pub fn staging_diff_args(dir: Direction, base: &str) -> Vec<String> {
    let mut a = args(&[
        "-c",
        "diff.suppressBlankEmpty=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "-U3",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    if dir == Direction::Unstage {
        a.extend(["--cached".to_owned(), base.to_owned()]);
    }
    a
}

/// `git apply --cached` (`-R` to unstage); the patch goes to standard input.
pub fn apply_args(dir: Direction) -> Vec<String> {
    match dir {
        Direction::Stage => args(&["apply", "--cached"]),
        Direction::Unstage => args(&["apply", "--cached", "-R"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineKind::*;

    const TWO_FILES: &[u8] = b"diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,3 @@ fn top
 one
-two
+TWO
 three
@@ -10,2 +10,3 @@
 ten
+ten and a half
 eleven
diff --git a/b.txt b/b.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/b.txt
@@ -0,0 +1 @@
+only
\\ No newline at end of file
";

    fn s(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    #[test]
    fn parse_gives_every_line_its_kind() {
        let p = Patch::parse(TWO_FILES);
        assert_eq!(
            p.kinds,
            [
                Command,
                Comment,
                Header,
                Header,
                Position,
                Context,
                Removed,
                Added,
                Context,
                Position,
                Context,
                Added,
                Context,
                Command,
                Comment,
                Comment,
                Header,
                Header,
                Position,
                Added,
                NoNewlineNew,
            ]
        );
        assert_eq!(
            p.hunks,
            [
                Hunk {
                    start: 4,
                    end: 8,
                    old_start: 1,
                    old_count: 3,
                    new_start: 1,
                    new_count: 3
                },
                Hunk {
                    start: 9,
                    end: 12,
                    old_start: 10,
                    old_count: 2,
                    new_start: 10,
                    new_count: 3
                },
                Hunk {
                    start: 18,
                    end: 20,
                    old_start: 0,
                    old_count: 0,
                    new_start: 1,
                    new_count: 1
                },
            ]
        );
    }

    #[test]
    fn parse_markers_after_each_kind_and_counts_left_out() {
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n@@ -5,3 +5,3 @@\n c\n-d\n+e\n c\n\\ x\n",
        );
        assert_eq!(
            p.kinds,
            [
                Command,
                Header,
                Header,
                Position,
                Removed,
                NoNewlineOld,
                Added,
                NoNewlineNew,
                Position,
                Context,
                Removed,
                Added,
                Context,
                NoNewlineBoth
            ]
        );
        assert_eq!((p.hunks[0].old_count, p.hunks[0].new_count), (1, 1));
        assert_eq!(p.hunks[1].end, 13);
    }

    #[test]
    fn parse_binary_and_broken_patches() {
        let p = Patch::parse(
            b"diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n",
        );
        assert!(p.hunks.is_empty());
        assert_eq!(p.kinds, [Command, Comment, Comment]);
        // A hunk whose lines run short ends the parse; earlier hunks stay.
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n@@ -9,3 +9,3 @@\n x\n",
        );
        assert_eq!(p.hunks.len(), 1);
        assert_eq!(&p.kinds[6..], [Other, Other]);
        // Garbage inside a hunk too.
        let p = Patch::parse(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-a\nzz\n");
        assert!(p.hunks.is_empty());
        // A header that does not parse ends the file.
        let p = Patch::parse(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ nonsense @@\n+x\n");
        assert!(p.hunks.is_empty());
        assert_eq!(p.kinds[3], Other);
    }

    #[test]
    fn hunks_patch_writes_touched_hunks() {
        let p = Patch::parse(TWO_FILES);
        // Inside the second hunk: its new start moves by the first's change (0 here).
        let out = hunks_patch(&p, 11, 11).unwrap();
        assert_eq!(
            s(&out),
            "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -10,2 +10,3 @@\n ten\n+ten and a half\n eleven\n"
        );
        // Over everything: the patch unchanged.
        assert_eq!(hunks_patch(&p, 0, p.lines.len() - 1).unwrap(), TWO_FILES);
        // Only the file header: nothing.
        assert_eq!(hunks_patch(&p, 0, 3), None);
    }

    #[test]
    fn hunks_patch_moves_the_new_start_of_a_later_hunk() {
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n a\n+new\n b\n@@ -8,2 +9,2 @@ ctx\n c\n-d\n+D\n",
        );
        let out = hunks_patch(&p, 9, 9).unwrap();
        assert_eq!(
            s(&out),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -8,2 +8,2 @@ ctx\n c\n-d\n+D\n"
        );
    }

    #[test]
    fn lines_patch_keeps_context_and_rewrites_counts() {
        let text =
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,4 +1,4 @@ f\n a\n-b\n-c\n+B\n+C\n d\n";
        let p = Patch::parse(text);
        // Stage the first `-` and the first `+` only.
        assert_eq!(
            s(&lines_patch(&p, 5, 5, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,4 +1,3 @@ f\n a\n-b\n c\n d\n"
        );
        assert_eq!(
            s(&lines_patch(&p, 7, 7, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,4 +1,5 @@ f\n a\n b\n c\n+B\n d\n"
        );
        // Unstaging: unselected `-` lines are dropped, unselected `+` become context.
        assert_eq!(
            s(&lines_patch(&p, 5, 5, Direction::Unstage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,5 +1,4 @@ f\n a\n-b\n B\n C\n d\n"
        );
        assert_eq!(
            s(&lines_patch(&p, 8, 8, Direction::Unstage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,4 @@ f\n a\n B\n+C\n d\n"
        );
        // All lines selected: unchanged, in both directions.
        for dir in [Direction::Stage, Direction::Unstage] {
            assert_eq!(lines_patch(&p, 0, 9, dir).unwrap(), text);
        }
    }

    #[test]
    fn lines_patch_added_only_and_removed_only() {
        let added =
            Patch::parse(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2,0 +3,3 @@\n+a\n+b\n+c\n");
        assert_eq!(
            s(&lines_patch(&added, 5, 5, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2,0 +3,1 @@\n+b\n"
        );
        assert_eq!(
            s(&lines_patch(&added, 5, 5, Direction::Unstage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,2 +3,3 @@\n a\n+b\n c\n"
        );
        let removed =
            Patch::parse(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,3 +2,0 @@\n-a\n-b\n-c\n");
        assert_eq!(
            s(&lines_patch(&removed, 6, 6, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,3 +3,2 @@\n a\n b\n-c\n"
        );
        assert_eq!(
            s(&lines_patch(&removed, 6, 6, Direction::Unstage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,1 +2,0 @@\n-c\n"
        );
    }

    #[test]
    fn lines_patch_needs_a_selected_change() {
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n",
        );
        for dir in [Direction::Stage, Direction::Unstage] {
            assert_eq!(lines_patch(&p, 4, 4, dir), None);
            assert_eq!(lines_patch(&p, 7, 7, dir), None);
            assert_eq!(lines_patch(&p, 0, 3, dir), None);
            assert_eq!(hunks_patch(&p, 0, 2), None);
        }
    }

    #[test]
    fn lines_patch_moves_the_marker_with_its_line() {
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+B\n\\ No newline at end of file\n",
        );
        // The marker follows a kept line, also when it is outside the selection.
        assert_eq!(
            s(&lines_patch(&p, 5, 5, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,1 @@\n a\n-b\n\\ No newline at end of file\n"
        );
        // A line turned into context that is no longer the last line of
        // the side the patch writes gets its newline there: staging only
        // `+B` stages "a\nb\nB", not "a\nbB".
        assert_eq!(
            s(&lines_patch(&p, 7, 8, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n a\n-b\n\\ No newline at end of file\n+b\n+B\n\\ No newline at end of file\n"
        );
        // Unstaging only `-b` from an index "a\nB" gives "a\nb\nB": the `-b`
        // line loses its marker, the context line keeps its own.
        assert_eq!(
            s(&lines_patch(&p, 5, 5, Direction::Unstage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,2 @@\n a\n-b\n B\n\\ No newline at end of file\n"
        );
        // A context line that is still the last line keeps its marker.
        let last = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-a\n+A\n b\n\\ No newline at end of file\n",
        );
        assert_eq!(
            s(&lines_patch(&last, 5, 5, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n a\n+A\n b\n\\ No newline at end of file\n"
        );
    }

    #[test]
    fn lines_patch_keeps_crlf_and_other_bytes() {
        let text: &[u8] = b"diff --git a/x b/x\r\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@ f\xE9\r\n a\r\n-caf\xE9\r\n+CAF\xC9\r\n+more\r\n";
        let p = Patch::parse(text);
        let out = lines_patch(&p, 5, 6, Direction::Stage).unwrap();
        assert_eq!(
            out,
            b"diff --git a/x b/x\r\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ f\xE9\r\n a\r\n-caf\xE9\r\n+CAF\xC9\r\n"
        );
        for dir in [Direction::Stage, Direction::Unstage] {
            assert_eq!(lines_patch(&p, 0, 7, dir).unwrap(), text);
        }
        // The counts come out as the original ones: the header is kept as it is.
        let out = lines_patch(&p, 7, 7, Direction::Stage).unwrap();
        assert!(
            out.ends_with(b"@@ -1,2 +1,3 @@ f\xE9\r\n a\r\n caf\xE9\r\n+more\r\n"),
            "{}",
            s(&out)
        );
    }

    #[test]
    fn lines_patch_single_line_and_empty_old_file() {
        let one = Patch::parse(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(
            s(&lines_patch(&one, 4, 5, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n"
        );
        assert_eq!(
            s(&lines_patch(&one, 4, 4, Direction::Stage).unwrap()),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,1 +0,0 @@\n-a\n"
        );
        let empty = Patch::parse(
            b"diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n@@ -0,0 +1,2 @@\n+a\n+b\n",
        );
        assert_eq!(
            s(&lines_patch(&empty, 6, 6, Direction::Stage).unwrap()),
            "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n@@ -0,0 +1,1 @@\n+b\n"
        );
    }

    #[test]
    fn lines_patch_recomputes_the_start_after_a_skipped_hunk() {
        let p = Patch::parse(
            b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n a\n+new\n b\n@@ -8,2 +9,2 @@\n c\n-d\n+D\n",
        );
        // The selection starts in the first hunk on a context line only.
        let out = lines_patch(&p, 6, 9, Direction::Stage).unwrap();
        assert_eq!(
            s(&out),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -8,2 +8,1 @@\n c\n-d\n"
        );
    }

    fn row(
        path: &str,
        old: Option<&str>,
        staged: Option<Action>,
        unstaged: Option<Action>,
    ) -> CommitRow {
        CommitRow {
            entry: crate::status::StatusEntry {
                path: path.into(),
                old_path: old.map(Into::into),
                staged,
                unstaged,
            },
            checked: false,
            is_dir: false,
        }
    }

    fn strs(v: &[Vec<String>]) -> Vec<String> {
        v.iter().map(|l| l.join(" ")).collect()
    }

    #[test]
    fn staging_state_cases() {
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let (staged, unstaged) = (set(&["s", "p"]), set(&["u", "p"]));
        let st = |p: &str, c: bool| staging_state(p, c, &staged, &unstaged);
        assert_eq!(st("p", false), Staging::Partial);
        assert_eq!(st("s", false), Staging::Staged);
        assert_eq!(st("u", false), Staging::NotStaged);
        assert_eq!(st("none", false), Staging::NotStaged);
        assert_eq!(st("p", true), Staging::NotStaged);
        assert_eq!(st("s", true), Staging::NotStaged);
    }

    #[test]
    fn stage_commands_for_each_row_kind() {
        let rows = [
            row("added", None, Some(Action::Added), None),
            row("mod", None, None, Some(Action::Modified)),
            row("del", None, Some(Action::Deleted), None),
            row("new", Some("old"), Some(Action::Renamed), None),
            row("u", None, None, Some(Action::Unversioned)),
        ];
        assert_eq!(
            strs(&stage_commands(&rows, true, "HEAD", true)),
            ["add -- added mod del new u"]
        );
        assert_eq!(
            strs(&stage_commands(&rows, false, "HEAD", true)),
            [
                "rm -q -f --cached -- added new",
                "reset -q HEAD -- mod del old"
            ]
        );
        assert_eq!(
            strs(&stage_commands(&rows, false, "HEAD~1", true)),
            [
                "rm -q -f --cached -- added new",
                "reset -q HEAD~1 -- mod del old"
            ]
        );
        // Without a HEAD every versioned row leaves the index.
        assert_eq!(
            strs(&stage_commands(&rows, false, "HEAD", false)),
            ["rm -q -f --cached -- added mod del new"]
        );
        assert!(stage_commands(&rows[4..], false, "HEAD", true).is_empty());
    }

    #[test]
    fn diff_and_apply_args() {
        let stage = "-c diff.suppressBlankEmpty=false diff --no-color --no-ext-diff --no-textconv --no-relative -U3 --src-prefix=a/ --dst-prefix=b/";
        assert_eq!(staging_diff_args(Direction::Stage, "HEAD").join(" "), stage);
        assert_eq!(
            staging_diff_args(Direction::Unstage, "HEAD~1").join(" "),
            format!("{stage} --cached HEAD~1")
        );
        assert_eq!(apply_args(Direction::Stage).join(" "), "apply --cached");
        assert_eq!(
            apply_args(Direction::Unstage).join(" "),
            "apply --cached -R"
        );
    }

    /// Stages one of two hunks on a scratch repository, then unstages it.
    fn stage_one_of_two_hunks(eol: &str) {
        use crate::git_cli::Git;
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("core.autocrlf", "false"),
            ("diff.noprefix", "true"),
            ("diff.context", "0"),
        ] {
            git.run(["config", k, v]).unwrap();
        }
        let text = |a: &str, b: &str| -> String {
            (1..=30)
                .map(|i| match i {
                    2 => format!("{a}{eol}"),
                    28 => format!("{b}{eol}"),
                    _ => format!("line {i}{eol}"),
                })
                .collect()
        };
        let path = dir.path().join("f.txt");
        std::fs::write(&path, text("line 2", "line 28")).unwrap();
        git.run(["add", "--", "f.txt"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        std::fs::write(&path, text("first change", "second change")).unwrap();

        let diff = |dir: Direction| {
            let mut a = staging_diff_args(dir, "HEAD");
            a.extend(["--".to_owned(), "f.txt".to_owned()]);
            let out = git.output_bytes_with_input(a, b"").unwrap();
            assert!(out.status.success());
            Patch::parse(&out.stdout)
        };
        let apply = |dir: Direction, patch: &[u8]| {
            let out = git.output_bytes_with_input(apply_args(dir), patch).unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let p = diff(Direction::Stage);
        assert_eq!(p.hunks.len(), 2);
        let first_added = (0..p.kinds.len())
            .find(|&i| p.kinds[i] == LineKind::Added)
            .unwrap();
        apply(
            Direction::Stage,
            &hunks_patch(&p, first_added, first_added).unwrap(),
        );
        let cached = git.run(["diff", "--cached"]).unwrap();
        let unstaged = git.run(["diff"]).unwrap();
        assert!(cached.contains("first change") && !cached.contains("second change"));
        assert!(unstaged.contains("second change") && !unstaged.contains("first change"));
        let blob = git
            .output_bytes_with_input(["cat-file", "blob", ":f.txt"], b"")
            .unwrap()
            .stdout;
        assert_eq!(blob, text("first change", "line 28").as_bytes());
        let repo = Repo::discover(dir.path()).unwrap();
        let (s, u) = repo.staged_paths("HEAD", &["f.txt".to_owned()]).unwrap();
        assert!(s.contains("f.txt") && u.contains("f.txt"));
        assert_eq!(staging_state("f.txt", false, &s, &u), Staging::Partial);

        // Unstage it again, by its lines.
        let p = diff(Direction::Unstage);
        assert_eq!(p.hunks.len(), 1);
        apply(
            Direction::Unstage,
            &lines_patch(&p, 0, p.lines.len() - 1, Direction::Unstage).unwrap(),
        );
        assert_eq!(git.run(["diff", "--cached"]).unwrap(), "");
        let (s, u) = repo.staged_paths("HEAD", &[]).unwrap();
        assert!(s.is_empty() && u.contains("f.txt"));
    }

    #[test]
    fn stages_one_of_two_hunks_on_a_scratch_repository() {
        stage_one_of_two_hunks("\n");
    }

    #[test]
    fn stages_one_of_two_hunks_of_a_crlf_file() {
        stage_one_of_two_hunks("\r\n");
    }

    /// The last line has no newline: staging only the added line, then
    /// unstaging only the removed line, never joins two lines in the index.
    fn stage_lines_at_a_missing_final_newline(eol: &str) {
        use crate::git_cli::Git;
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("core.autocrlf", "false"),
        ] {
            git.run(["config", k, v]).unwrap();
        }
        let path = dir.path().join("f.txt");
        std::fs::write(&path, format!("x{eol}a")).unwrap();
        git.run(["add", "--", "f.txt"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        std::fs::write(&path, format!("x{eol}b")).unwrap();
        let blob = || {
            git.output_bytes_with_input(["cat-file", "blob", ":f.txt"], b"")
                .unwrap()
                .stdout
        };
        let run = |dir: Direction, kind: LineKind| {
            let mut a = staging_diff_args(dir, "HEAD");
            a.extend(["--".to_owned(), "f.txt".to_owned()]);
            let p = Patch::parse(&git.output_bytes_with_input(a, b"").unwrap().stdout);
            let line = p.kinds.iter().position(|&k| k == kind).unwrap();
            let patch = lines_patch(&p, line, line, dir).unwrap();
            let out = git
                .output_bytes_with_input(apply_args(dir), &patch)
                .unwrap();
            assert!(
                out.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&patch),
                String::from_utf8_lossy(&out.stderr)
            );
        };
        // Stage only `+b`: the index holds both lines, each whole.
        run(Direction::Stage, LineKind::Added);
        assert_eq!(blob(), format!("x{eol}a{eol}b").into_bytes());
        // Stage the rest, then unstage only `-a`: `a` comes back before `b`.
        git.run(["add", "--", "f.txt"]).unwrap();
        run(Direction::Unstage, LineKind::Removed);
        assert_eq!(blob(), format!("x{eol}a{eol}b").into_bytes());
    }

    #[test]
    fn stages_lines_at_a_missing_final_newline() {
        stage_lines_at_a_missing_final_newline("\n");
    }

    #[test]
    fn stages_lines_at_a_missing_final_newline_crlf() {
        stage_lines_at_a_missing_final_newline("\r\n");
    }
}
