//! The conflict editor's document: the three-way merge of BASE / MINE /
//! THEIRS with its merged lines, the rows the three panes share, block
//! commands, text edits, undo / redo and saving.
//!
//! TortoiseGitMerge keeps the same model in its three views: every view has
//! the same rows, a conflict puts one "conflicted" line per row into the
//! merged view, and each action is one undo step.

use std::ops::Range;

use crate::conflict::{ConflictFile, Segment};
use crate::diff::DiffOptions;
use crate::merge3::{Chunk, ChunkKind, merge3_files};
use crate::textfile::{Encoding, Eol, Line, ReadOnly, SaveError, TextFile};

/// A line of the merged result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MLine {
    /// A line of text. `edited` is set when the user typed on it; its bytes
    /// are then the UTF-8 of `line.text`.
    Text { line: Line, edited: bool },
    /// A row of an unresolved conflict. It acts as an empty line. `row` is
    /// the chunk row it was made for: its mine and theirs lines are the ones
    /// written between conflict markers, wherever edits have moved it.
    Conflicted { row: usize },
}

impl MLine {
    /// The line's text; empty for a conflicted line.
    pub fn text(&self) -> &str {
        match self {
            MLine::Text { line, .. } => &line.text,
            MLine::Conflicted { .. } => "",
        }
    }

    pub fn is_conflicted(&self) -> bool {
        matches!(self, MLine::Conflicted { .. })
    }
}

/// A row of the three panes: the line each pane shows on it, `None` for
/// padding, and the chunk the row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub theirs: Option<usize>,
    pub mine: Option<usize>,
    pub merged: Option<usize>,
    pub chunk: usize,
}

/// A position in the merged lines: line index and char index in its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    pub ch: usize,
}

/// A block command: which side's lines replace the merged lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Theirs,
    Mine,
    MineBeforeTheirs,
    TheirsBeforeMine,
}

/// One side, for the whole-file commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Theirs,
    Mine,
}

/// The merged lines `old` at `at` in `chunk` were replaced by `new`.
#[derive(Debug, Clone)]
struct Splice {
    chunk: usize,
    at: usize,
    old: Vec<MLine>,
    new: Vec<MLine>,
}

/// One undo step.
#[derive(Debug, Clone)]
struct Step {
    id: u64,
    splices: Vec<Splice>,
    before: Pos,
    after: Pos,
}

/// The conflict editor's document.
#[derive(Debug, Clone)]
pub struct MergeDoc {
    pub base: TextFile,
    pub mine: TextFile,
    pub theirs: TextFile,
    has_base: bool,
    chunks: Vec<Chunk>,
    /// Each chunk's merged lines.
    merged: Vec<Vec<MLine>>,
    /// The first row and the first merged line of each chunk, and the totals
    /// at the end.
    row_starts: Vec<usize>,
    line_starts: Vec<usize>,
    prefix: Vec<u8>,
    encoding: Encoding,
    usual: Eol,
    read_only: Option<ReadOnly>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_id: u64,
    saved: u64,
}

impl MergeDoc {
    /// Merges the three files with the options. The document takes mine's
    /// BOM, encoding and read-only state.
    pub fn new(base: TextFile, mine: TextFile, theirs: TextFile, opts: &DiffOptions) -> MergeDoc {
        let chunks = merge3_files(&base, &mine, &theirs, opts);
        let usual = mine.usual_eol.or(theirs.usual_eol).unwrap_or(Eol::Lf);
        let (prefix, encoding, read_only) = (mine.prefix.clone(), mine.encoding, mine.read_only);
        MergeDoc::build(
            base, mine, theirs, true, chunks, prefix, encoding, usual, read_only,
        )
    }

    /// [`MergeDoc::new`] on the files' bytes.
    pub fn from_bytes(base: &[u8], mine: &[u8], theirs: &[u8], opts: &DiffOptions) -> MergeDoc {
        MergeDoc::new(
            TextFile::load(base),
            TextFile::load(mine),
            TextFile::load(theirs),
            opts,
        )
    }

    /// The document of a file with conflict markers: its common lines are
    /// unchanged chunks and each block a conflict. Mine and theirs are the
    /// common lines plus that side's sections; base also takes the diff3
    /// sections when the file has them.
    pub fn from_markers(file: &ConflictFile) -> MergeDoc {
        let (mut base, mut mine, mut theirs) = (Vec::new(), Vec::new(), Vec::new());
        let mut chunks = Vec::new();
        let mut has_base = false;
        for seg in &file.segments {
            let (b, m, t, kind) = match seg {
                Segment::Common(lines) => {
                    (&lines[..], &lines[..], &lines[..], ChunkKind::Unchanged)
                }
                Segment::Conflict(c) => {
                    has_base |= c.base.is_some();
                    let b = c.base.as_deref().unwrap_or_default();
                    (b, &c.ours[..], &c.theirs[..], ChunkKind::Conflict)
                }
            };
            chunks.push(Chunk {
                kind,
                base: base.len()..base.len() + b.len(),
                mine: mine.len()..mine.len() + m.len(),
                theirs: theirs.len()..theirs.len() + t.len(),
            });
            base.extend_from_slice(b);
            mine.extend_from_slice(m);
            theirs.extend_from_slice(t);
        }
        let as_file = |lines: Vec<Line>| TextFile {
            prefix: file.prefix.clone(),
            encoding: file.encoding,
            final_newline: lines.last().is_some_and(|l| l.eol != Eol::None),
            usual_eol: Some(file.usual_eol),
            read_only: file.read_only,
            lines,
        };
        MergeDoc::build(
            as_file(base),
            as_file(mine),
            as_file(theirs),
            has_base,
            chunks,
            file.prefix.clone(),
            file.encoding,
            file.usual_eol,
            file.read_only,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        base: TextFile,
        mine: TextFile,
        theirs: TextFile,
        has_base: bool,
        chunks: Vec<Chunk>,
        prefix: Vec<u8>,
        encoding: Encoding,
        usual: Eol,
        read_only: Option<ReadOnly>,
    ) -> MergeDoc {
        let n = chunks.len();
        let mut doc = MergeDoc {
            base,
            mine,
            theirs,
            has_base,
            chunks,
            merged: Vec::with_capacity(n),
            row_starts: vec![0; n + 1],
            line_starts: vec![0; n + 1],
            prefix,
            encoding,
            usual,
            read_only,
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            saved: 0,
        };
        for c in 0..n {
            let ch = &doc.chunks[c];
            let lines = match ch.kind {
                ChunkKind::Unchanged | ChunkKind::Mine | ChunkKind::Both => {
                    doc.side_lines(c, Side::Mine, 0..usize::MAX)
                }
                ChunkKind::Theirs => doc.side_lines(c, Side::Theirs, 0..usize::MAX),
                ChunkKind::Conflict => (0..ch.mine.len().max(ch.theirs.len()))
                    .map(|row| MLine::Conflicted { row })
                    .collect(),
            };
            doc.merged.push(lines);
        }
        doc.reindex(0);
        doc
    }

    /// Whether base is known: always for three files, and for a marker file
    /// with diff3 sections.
    pub fn has_base(&self) -> bool {
        self.has_base
    }

    pub fn chunks(&self) -> &[Chunk] {
        &self.chunks
    }

    /// The merged lines of `chunk`.
    pub fn merged(&self, chunk: usize) -> &[MLine] {
        &self.merged[chunk]
    }

    /// The number of merged lines.
    pub fn merged_len(&self) -> usize {
        self.line_starts[self.chunks.len()]
    }

    /// Merged line `i`.
    pub fn merged_line(&self, i: usize) -> &MLine {
        let c = self.chunk_of_line(i);
        &self.merged[c][i - self.line_starts[c]]
    }

    /// The text of merged line `i`; empty for a conflicted line.
    pub fn merged_text(&self, i: usize) -> &str {
        self.merged_line(i).text()
    }

    /// The chunk merged line `i` belongs to.
    pub fn chunk_of_line(&self, i: usize) -> usize {
        last_start_at_or_before(&self.line_starts, i)
    }

    /// The terminator new lines and marker lines get.
    pub fn usual_eol(&self) -> Eol {
        self.usual
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Why the result cannot be written, if it cannot.
    pub fn read_only(&self) -> Option<ReadOnly> {
        self.read_only
    }

    /// The number of rows the three panes share.
    pub fn row_count(&self) -> usize {
        self.row_starts[self.chunks.len()]
    }

    /// Row `i`: the line each pane shows on it.
    pub fn row(&self, i: usize) -> Row {
        let c = self.chunk_of_row(i);
        let k = i - self.row_starts[c];
        let ch = &self.chunks[c];
        let at = |r: &Range<usize>| (k < r.len()).then_some(r.start + k);
        Row {
            theirs: at(&ch.theirs),
            mine: at(&ch.mine),
            merged: (k < self.merged[c].len()).then_some(self.line_starts[c] + k),
            chunk: c,
        }
    }

    /// The chunk row `i` belongs to; chunks without rows are skipped.
    pub fn chunk_of_row(&self, i: usize) -> usize {
        last_start_at_or_before(&self.row_starts, i)
    }

    /// The rows of `chunk`.
    pub fn chunk_rows(&self, chunk: usize) -> Range<usize> {
        self.row_starts[chunk]..self.row_starts[chunk + 1]
    }

    /// No conflicted line is left in `chunk`.
    pub fn is_resolved(&self, chunk: usize) -> bool {
        !self.merged[chunk].iter().any(MLine::is_conflicted)
    }

    /// `chunk` is a difference: any chunk that is not unchanged.
    pub fn is_difference(&self, chunk: usize) -> bool {
        self.chunks[chunk].kind != ChunkKind::Unchanged
    }

    /// `chunk` is a conflict, resolved or not.
    pub fn is_conflict(&self, chunk: usize) -> bool {
        self.chunks[chunk].kind == ChunkKind::Conflict
    }

    /// A conflicted line is left.
    pub fn has_conflicts(&self) -> bool {
        (0..self.chunks.len()).any(|c| !self.is_resolved(c))
    }

    /// The 1-based merged line number of the first conflicted line.
    pub fn first_conflict(&self) -> Option<usize> {
        self.merged
            .iter()
            .flatten()
            .position(MLine::is_conflicted)
            .map(|i| i + 1)
    }

    /// The number of chars in merged line `i`.
    pub fn line_chars(&self, i: usize) -> usize {
        self.merged_text(i).chars().count()
    }

    /// Deletes the text between `from` and `to` (in either order) and
    /// inserts `text`, in which CRLF and LF both break lines. One undo step,
    /// which records `caret` as the caret before it. Gives the caret after
    /// the inserted text.
    ///
    /// A conflicted line acts as an empty line: typing on it makes it a text
    /// line, and deleting it removes it. A changed line is a UTF-8 line,
    /// marked edited. The line that holds the end of the replaced text keeps
    /// that end's terminator, and the lines before it get the usual one. A
    /// line whose text and terminator stay as they were keeps its bytes. All
    /// the lines go into the chunk of the first replaced line; the other
    /// chunks lose the replaced lines.
    pub fn replace(&mut self, from: Pos, to: Pos, text: &str, caret: Pos) -> Pos {
        let mut pieces: Vec<&str> = text.split('\n').collect();
        let last = pieces.len() - 1;
        for piece in &mut pieces[..last] {
            *piece = piece.strip_suffix('\r').unwrap_or(piece);
        }
        let n = self.merged_len();
        if n == 0 {
            // No line to type on: the lines go into the first chunk, and the
            // last of them has no terminator, as an empty file's only line.
            if text.is_empty() {
                return Pos::default();
            }
            if self.chunks.is_empty() {
                self.chunks.push(Chunk {
                    kind: ChunkKind::Unchanged,
                    base: 0..0,
                    mine: 0..0,
                    theirs: 0..0,
                });
                self.merged.push(Vec::new());
                self.row_starts.push(0);
                self.line_starts.push(0);
            }
            let new = pieces
                .iter()
                .enumerate()
                .map(|(i, t)| self.edited_line(t, if i == last { Eol::None } else { self.usual }))
                .collect();
            let after = Pos {
                line: last,
                ch: pieces[last].chars().count(),
            };
            let splice = Splice {
                chunk: 0,
                at: 0,
                old: Vec::new(),
                new,
            };
            self.push_step(vec![splice], caret, after);
            return after;
        }
        let clamp = |p: Pos| {
            let line = p.line.min(n - 1);
            Pos {
                line,
                ch: p.ch.min(self.line_chars(line)),
            }
        };
        let (from, to) = (clamp(from.min(to)), clamp(from.max(to)));
        if from == to && text.is_empty() {
            return from;
        }
        let head: String = self.merged_text(from.line).chars().take(from.ch).collect();
        let tail: String = self.merged_text(to.line).chars().skip(to.ch).collect();
        let mut texts: Vec<String> = pieces.iter().map(|t| (*t).to_owned()).collect();
        texts[0].insert_str(0, &head);
        let after = Pos {
            line: from.line + last,
            ch: texts[last].chars().count(),
        };
        texts[last].push_str(&tail);
        let first_old = self.merged_line(from.line).clone();
        let last_old = self.merged_line(to.line).clone();
        let end_eol = match &last_old {
            MLine::Text { line, .. } => line.eol,
            MLine::Conflicted { .. } => self.usual,
        };
        let keeps = |old: &MLine, text: &str, eol: Eol| matches!(old, MLine::Text { line, .. } if line.text == text && line.eol == eol);
        let mut first_kept = false;
        let new: Vec<MLine> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let eol = if i == last { end_eol } else { self.usual };
                if i == 0 && keeps(&first_old, t, eol) {
                    first_kept = true;
                    first_old.clone()
                } else if i == last
                    && !(first_kept && from.line == to.line)
                    && keeps(&last_old, t, eol)
                {
                    last_old.clone()
                } else {
                    self.edited_line(t, eol)
                }
            })
            .collect();
        let (ca, cb) = (self.chunk_of_line(from.line), self.chunk_of_line(to.line));
        let mut splices = Vec::new();
        let mut new = Some(new);
        for c in ca..=cb {
            let start = self.line_starts[c];
            let at = if c == ca { from.line - start } else { 0 };
            let end = if c == cb {
                to.line - start + 1
            } else {
                self.merged[c].len()
            };
            let old = self.merged[c][at..end].to_vec();
            let new = new.take().unwrap_or_default();
            if old != new {
                splices.push(Splice {
                    chunk: c,
                    at,
                    old,
                    new,
                });
            }
        }
        if !splices.is_empty() {
            self.push_step(splices, caret, after);
        }
        after
    }

    /// A line typed by the user: UTF-8 bytes of `text`, marked edited.
    fn edited_line(&self, text: &str, eol: Eol) -> MLine {
        MLine::Text {
            line: Line {
                text: text.to_owned(),
                bytes: text.as_bytes().to_vec(),
                encoding: Encoding::Utf8,
                eol,
            },
            edited: true,
        }
    }

    /// Replaces the merged lines of `chunk` by the side's lines. One undo
    /// step, which records `caret` as the caret before it.
    pub fn use_block(&mut self, chunk: usize, how: Use, caret: Pos) {
        let new = self.use_lines(chunk, how, 0..usize::MAX);
        let splices = self.whole(chunk, new).into_iter().collect();
        self.push_block_step(splices, caret);
    }

    /// For each chunk the rows touch, replaces the merged lines on the
    /// selected rows by the side's lines on the same rows. One undo step,
    /// which records `caret` as the caret before it.
    pub fn use_rows(&mut self, rows: Range<usize>, how: Use, caret: Pos) {
        let rows = rows.start..rows.end.min(self.row_count());
        if rows.is_empty() {
            return;
        }
        let mut splices = Vec::new();
        for c in self.chunk_of_row(rows.start)..=self.chunk_of_row(rows.end - 1) {
            let start = self.row_starts[c];
            let local = rows.start.max(start) - start..rows.end.min(self.row_starts[c + 1]) - start;
            let len = self.merged[c].len();
            let at = local.start.min(len);
            let old = self.merged[c][at..local.end.min(len)].to_vec();
            let new = self.use_lines(c, how, local);
            if old != new {
                splices.push(Splice {
                    chunk: c,
                    at,
                    old,
                    new,
                });
            }
        }
        self.push_block_step(splices, caret);
    }

    /// Takes one side's whole file: every chunk at once, one undo step,
    /// which records `caret` as the caret before it.
    pub fn use_file(&mut self, side: Side, caret: Pos) {
        let splices = (0..self.chunks.len())
            .filter_map(|c| {
                let new = self.side_lines(c, side, 0..usize::MAX);
                self.whole(c, new)
            })
            .collect();
        self.push_block_step(splices, caret);
    }

    /// Undoes the last step; gives the caret from before it.
    pub fn undo(&mut self) -> Option<Pos> {
        let step = self.undo.pop()?;
        for s in step.splices.iter().rev() {
            self.merged[s.chunk].splice(s.at..s.at + s.new.len(), s.old.iter().cloned());
        }
        self.reindex(step.splices.iter().map(|s| s.chunk).min().unwrap_or(0));
        let pos = step.before;
        self.redo.push(step);
        Some(pos)
    }

    /// Redoes the last undone step; gives the caret from after it.
    pub fn redo(&mut self) -> Option<Pos> {
        let step = self.redo.pop()?;
        self.apply(&step.splices);
        let pos = step.after;
        self.undo.push(step);
        Some(pos)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The document differs from the step it was last saved at.
    pub fn is_modified(&self) -> bool {
        self.current() != self.saved
    }

    /// Records the current step as saved.
    pub fn mark_saved(&mut self) {
        self.saved = self.current();
    }

    /// The bytes of the merged result. With `markers`, each run of
    /// conflicted lines is written as `<<<<<<< .mine`, mine's lines on those
    /// rows (the rows the lines were made for), `=======`, theirs' lines on
    /// those rows, `>>>>>>> .theirs`;
    /// without, a conflicted line is an empty line.
    pub fn to_bytes(&self, markers: bool) -> Result<Vec<u8>, SaveError> {
        if let Some(r) = self.read_only {
            return Err(SaveError::ReadOnly(r));
        }
        let marker = |text: &str| Line {
            text: text.to_owned(),
            bytes: text.as_bytes().to_vec(),
            encoding: self.encoding,
            eol: self.usual,
        };
        let mut lines: Vec<Line> = Vec::with_capacity(self.merged_len());
        // The 1-based merged line number each written line stands for; the
        // lines of a marker group stand for its first conflicted line.
        let mut origin: Vec<usize> = Vec::with_capacity(self.merged_len());
        for (c, merged) in self.merged.iter().enumerate() {
            let mut k = 0;
            while k < merged.len() {
                let number = self.line_starts[c] + k + 1;
                if let MLine::Text { line, .. } = &merged[k] {
                    lines.push(line.clone());
                    origin.push(number);
                    k += 1;
                    continue;
                }
                let end = k + merged[k..].iter().take_while(|l| l.is_conflicted()).count();
                if markers {
                    let text = |side| {
                        merged[k..end]
                            .iter()
                            .filter_map(|l| match l {
                                MLine::Conflicted { row } => Some(*row),
                                MLine::Text { .. } => None,
                            })
                            .flat_map(move |row| self.side_lines(c, side, row..row + 1))
                            .filter_map(|l| match l {
                                MLine::Text { line, .. } => Some(line),
                                MLine::Conflicted { .. } => None,
                            })
                    };
                    lines.push(marker("<<<<<<< .mine"));
                    lines.extend(text(Side::Mine));
                    lines.push(marker("======="));
                    lines.extend(text(Side::Theirs));
                    lines.push(marker(">>>>>>> .theirs"));
                } else {
                    lines.extend((k..end).map(|_| marker("")));
                }
                origin.resize(lines.len(), number);
                k = end;
            }
        }
        // Every line but the last ends with a terminator.
        let n = lines.len();
        for l in lines.iter_mut().take(n.saturating_sub(1)) {
            if l.eol == Eol::None {
                l.eol = self.usual;
            }
        }
        TextFile {
            prefix: self.prefix.clone(),
            encoding: self.encoding,
            lines,
            ..Default::default()
        }
        .to_bytes()
        .map_err(|e| match e {
            SaveError::Unencodable { line, encoding } => SaveError::Unencodable {
                line: origin[line - 1],
                encoding,
            },
            e => e,
        })
    }

    /// The id of the step the document is at; 0 before any step.
    fn current(&self) -> u64 {
        self.undo.last().map_or(0, |s| s.id)
    }

    /// The side's lines of `chunk` on the chunk's local rows `rows`. A line
    /// from theirs takes the usual terminator (it keeps none when it has none).
    fn side_lines(&self, chunk: usize, side: Side, rows: Range<usize>) -> Vec<MLine> {
        let (file, range) = match side {
            Side::Mine => (&self.mine, &self.chunks[chunk].mine),
            Side::Theirs => (&self.theirs, &self.chunks[chunk].theirs),
        };
        let from = range.start + rows.start.min(range.len());
        let to = range.start + rows.end.min(range.len());
        file.lines[from..to]
            .iter()
            .map(|l| {
                let mut line = l.clone();
                if side == Side::Theirs && line.eol != Eol::None {
                    line.eol = self.usual;
                }
                MLine::Text {
                    line,
                    edited: false,
                }
            })
            .collect()
    }

    /// The lines a block command puts on the chunk's local rows `rows`.
    fn use_lines(&self, chunk: usize, how: Use, rows: Range<usize>) -> Vec<MLine> {
        let sides: &[Side] = match how {
            Use::Theirs => &[Side::Theirs],
            Use::Mine => &[Side::Mine],
            Use::MineBeforeTheirs => &[Side::Mine, Side::Theirs],
            Use::TheirsBeforeMine => &[Side::Theirs, Side::Mine],
        };
        sides
            .iter()
            .flat_map(|&s| self.side_lines(chunk, s, rows.clone()))
            .collect()
    }

    /// The splice that replaces all of `chunk`'s merged lines by `new`, when
    /// that changes them.
    fn whole(&self, chunk: usize, new: Vec<MLine>) -> Option<Splice> {
        (self.merged[chunk] != new).then(|| Splice {
            chunk,
            at: 0,
            old: self.merged[chunk].clone(),
            new,
        })
    }

    /// Applies a block command's splices as one step; the caret after it is
    /// the start of the first splice.
    fn push_block_step(&mut self, splices: Vec<Splice>, caret: Pos) {
        let Some(first) = splices.first() else {
            return;
        };
        let after = Pos {
            line: self.line_starts[first.chunk] + first.at,
            ch: 0,
        };
        self.push_step(splices, caret, after);
    }

    /// Applies `splices` and records them as a new undo step.
    fn push_step(&mut self, splices: Vec<Splice>, before: Pos, after: Pos) {
        self.apply(&splices);
        self.undo.push(Step {
            id: self.next_id,
            splices,
            before,
            after,
        });
        self.next_id += 1;
        self.redo.clear();
    }

    fn apply(&mut self, splices: &[Splice]) {
        for s in splices {
            self.merged[s.chunk].splice(s.at..s.at + s.old.len(), s.new.iter().cloned());
        }
        self.reindex(splices.iter().map(|s| s.chunk).min().unwrap_or(0));
    }

    /// Recomputes the row and line starts from `chunk` on.
    fn reindex(&mut self, chunk: usize) {
        for c in chunk..self.chunks.len() {
            let ch = &self.chunks[c];
            let n = self.merged[c].len();
            self.row_starts[c + 1] = self.row_starts[c] + n.max(ch.mine.len()).max(ch.theirs.len());
            self.line_starts[c + 1] = self.line_starts[c] + n;
        }
    }
}

/// The index of the last start at or before `i`, in `starts` (one start per
/// chunk and the total at the end). Empty chunks are passed over.
fn last_start_at_or_before(starts: &[usize], i: usize) -> usize {
    let chunks = starts.len().saturating_sub(1);
    starts[..chunks]
        .partition_point(|&s| s <= i)
        .saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict;

    /// Mine changes b and f and d (to two lines); theirs changes d and f the
    /// same way as mine, and appends h.
    const BASE: &[u8] = b"a\nb\nc\nd\ne\nf\ng\n";
    const MINE: &[u8] = b"a\nB\nc\nD1\nD2\ne\nF\ng\n";
    const THEIRS: &[u8] = b"a\nb\nc\nX\ne\nF\ng\nh\n";

    fn doc() -> MergeDoc {
        MergeDoc::from_bytes(BASE, MINE, THEIRS, &DiffOptions::default())
    }

    /// The merged texts, a conflicted line as `"?"`.
    fn texts(d: &MergeDoc) -> Vec<String> {
        (0..d.merged_len())
            .map(|i| match d.merged_line(i) {
                MLine::Conflicted { .. } => "?".to_owned(),
                l => l.text().to_owned(),
            })
            .collect()
    }

    fn text(d: &MergeDoc, markers: bool) -> String {
        String::from_utf8(d.to_bytes(markers).unwrap()).unwrap()
    }

    #[test]
    fn initial_merged_lines_follow_each_chunk_kind() {
        let d = doc();
        let kinds: Vec<ChunkKind> = d.chunks().iter().map(|c| c.kind).collect();
        use ChunkKind::*;
        assert_eq!(
            kinds,
            [
                Unchanged, Mine, Unchanged, Conflict, Unchanged, Both, Unchanged, Theirs
            ]
        );
        assert_eq!(texts(&d), ["a", "B", "c", "?", "?", "e", "F", "g", "h"]);
        assert!(
            (0..d.merged_len())
                .all(|i| !matches!(d.merged_line(i), MLine::Text { edited: true, .. }))
        );
        assert!(d.is_conflict(3) && !d.is_resolved(3));
        assert!(d.is_resolved(1) && d.is_difference(1) && !d.is_conflict(1));
        assert!(!d.is_difference(0) && d.is_difference(5) && d.is_difference(7));
        assert!(d.has_conflicts());
        assert_eq!(d.first_conflict(), Some(4));
        assert!(d.has_base());
        assert!(!d.is_modified() && !d.can_undo() && !d.can_redo());
    }

    #[test]
    fn rows_pad_each_chunk_to_its_longest_pane() {
        let d = doc();
        assert_eq!(d.row_count(), 9);
        assert_eq!(d.chunk_rows(3), 3..5);
        assert_eq!(d.chunk_rows(7), 8..9);
        let r = |theirs, mine, merged, chunk| Row {
            theirs,
            mine,
            merged,
            chunk,
        };
        assert_eq!(d.row(3), r(Some(3), Some(3), Some(3), 3));
        // The conflict's second row: theirs has one line only.
        assert_eq!(d.row(4), r(None, Some(4), Some(4), 3));
        assert_eq!(d.row(5), r(Some(4), Some(5), Some(5), 4));
        // Theirs' appended line: padding in mine.
        assert_eq!(d.row(8), r(Some(7), None, Some(8), 7));
        assert_eq!(
            (0..9).map(|i| d.chunk_of_row(i)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 3, 4, 5, 6, 7]
        );
    }

    #[test]
    fn a_chunk_without_rows_is_skipped_by_row_lookup() {
        // Both delete b: a chunk with no lines in any pane.
        let d = MergeDoc::from_bytes(b"a\nb\nc\n", b"a\nc\n", b"a\nc\n", &DiffOptions::default());
        assert_eq!(d.chunks()[1].kind, ChunkKind::Both);
        assert_eq!(d.chunk_rows(1), 1..1);
        assert_eq!(d.row_count(), 2);
        assert_eq!(d.chunk_of_row(1), 2);
        assert_eq!(texts(&d), ["a", "c"]);
    }

    #[test]
    fn block_commands_on_a_whole_chunk() {
        let mut d = doc();
        for (how, want) in [
            (Use::Theirs, vec!["X"]),
            (Use::Mine, vec!["D1", "D2"]),
            (Use::MineBeforeTheirs, vec!["D1", "D2", "X"]),
            (Use::TheirsBeforeMine, vec!["X", "D1", "D2"]),
        ] {
            d.use_block(3, how, Pos::default());
            let got: Vec<&str> = d.merged(3).iter().map(|l| l.text()).collect();
            assert_eq!(got, want, "{how:?}");
            assert!(d.is_resolved(3) && !d.has_conflicts());
            assert_eq!(d.chunk_rows(3), 3..3 + want.len().max(2));
            assert_eq!(d.chunk_rows(4).start, 3 + want.len().max(2));
        }
        assert_eq!(text(&d, false), "a\nB\nc\nX\nD1\nD2\ne\nF\ng\nh\n");
        // Use theirs on a mine-only chunk.
        d.use_block(1, Use::Theirs, Pos::default());
        assert_eq!(d.merged(1)[0].text(), "b");
    }

    #[test]
    fn block_commands_on_rows_across_two_chunks() {
        let mut d = doc();
        // Rows 1..4: the mine chunk, c and the conflict's first row.
        d.use_rows(1..4, Use::Theirs, p(2, 1));
        assert_eq!(texts(&d), ["a", "b", "c", "X", "?", "e", "F", "g", "h"]);
        assert!(!d.is_resolved(3));
        // The conflicted line left is written with the lines of its own row.
        assert_eq!(
            text(&d, true),
            "a\nb\nc\nX\n<<<<<<< .mine\nD2\n=======\n>>>>>>> .theirs\ne\nF\ng\nh\n"
        );
        // One undo step for the whole selection; it restores the caret.
        assert_eq!(d.undo(), Some(p(2, 1)));
        assert_eq!(d.redo(), Some(p(1, 0)));
        assert_eq!(d.undo(), Some(p(2, 1)));
        assert_eq!(texts(&d), ["a", "B", "c", "?", "?", "e", "F", "g", "h"]);
        assert!(!d.can_undo());
        // Both sides, in order, on the conflict's rows and the row after.
        d.use_rows(3..6, Use::TheirsBeforeMine, Pos::default());
        assert_eq!(
            texts(&d),
            ["a", "B", "c", "X", "D1", "D2", "e", "e", "F", "g", "h"]
        );
        assert_eq!(d.chunk_rows(4), 6..8);
    }

    #[test]
    fn whole_file_commands_take_one_side() {
        let mut d = doc();
        d.use_file(Side::Theirs, p(6, 1));
        assert_eq!(d.to_bytes(false).unwrap(), THEIRS);
        assert!(!d.has_conflicts());
        d.use_file(Side::Mine, p(0, 1));
        assert_eq!(d.to_bytes(false).unwrap(), MINE);
        // Undo restores the caret from before; redo goes to the first chunk
        // the command changed.
        assert_eq!(d.undo(), Some(p(0, 1)));
        assert_eq!(d.to_bytes(false).unwrap(), THEIRS);
        assert_eq!(d.undo(), Some(p(6, 1)));
        assert_eq!(d.redo(), Some(p(1, 0)));
        d.undo();
        assert!(d.has_conflicts() && !d.can_undo());
    }

    #[test]
    fn undo_redo_and_modified() {
        let mut d = doc();
        d.use_block(3, Use::Mine, Pos::default());
        d.use_block(1, Use::Theirs, p(5, 0));
        assert!(d.is_modified());
        assert_eq!(d.undo(), Some(p(5, 0)));
        assert_eq!(d.merged(1)[0].text(), "B");
        assert!(d.can_redo());
        assert_eq!(d.redo(), Some(Pos { line: 1, ch: 0 }));
        assert_eq!(d.merged(1)[0].text(), "b");
        assert_eq!(d.redo(), None);
        // Saved after the first step: undoing back to it clears modified.
        d.undo();
        d.mark_saved();
        assert!(!d.is_modified());
        d.undo();
        assert!(d.is_modified() && d.has_conflicts());
        assert_eq!(d.undo(), None);
        d.redo();
        assert!(!d.is_modified());
        // A new step clears the redo steps, and is not the saved step.
        d.redo();
        d.undo();
        assert!(d.can_redo());
        d.use_block(1, Use::MineBeforeTheirs, Pos::default());
        assert!(!d.can_redo());
        assert!(d.is_modified());
        // A command that changes nothing is no step.
        let mut e = doc();
        e.use_block(0, Use::Mine, Pos::default());
        assert!(!e.can_undo() && !e.is_modified());
    }

    #[test]
    fn to_bytes_keeps_untouched_bytes_in_a_windows_1252_crlf_file() {
        let base = b"caf\xE9 \x80\r\nx\r\nend\r\n";
        let mine = b"\xEF\xBB\xBFcaf\xE9 \x80\r\nx\r\nend\r\n";
        let theirs = b"caf\xE9 \x80\ny\nend\n";
        let mut d = MergeDoc::from_bytes(base, mine, theirs, &DiffOptions::default());
        assert_eq!(d.usual_eol(), Eol::CrLf);
        assert_eq!(texts(&d), ["café €", "y", "end"]);
        // Theirs' line takes mine's terminator; mine's bytes and BOM stay.
        assert_eq!(
            d.to_bytes(false).unwrap(),
            b"\xEF\xBB\xBFcaf\xE9 \x80\r\ny\r\nend\r\n"
        );
        d.use_file(Side::Mine, Pos::default());
        assert_eq!(d.to_bytes(false).unwrap(), mine);
    }

    #[test]
    fn to_bytes_refuses_a_line_the_encoding_cannot_hold() {
        // Mine is Windows-1252; theirs' new line is UTF-8 with a character
        // Windows-1252 has no byte for.
        let d = MergeDoc::from_bytes(
            b"caf\xE9\nx\n",
            b"caf\xE9\nx\n",
            "café\nł\n".as_bytes(),
            &DiffOptions::default(),
        );
        assert_eq!(
            d.to_bytes(false),
            Err(SaveError::Unencodable {
                line: 2,
                encoding: Encoding::Windows1252
            })
        );
    }

    #[test]
    fn to_bytes_names_the_merged_line_when_markers_come_before_it() {
        // Mine is Windows-1252, with a conflict on line 2 and "ł" typed on
        // merged line 4: the marker lines do not count.
        let mut d = MergeDoc::from_bytes(
            b"caf\xE9\nb\nc\nd\n",
            b"caf\xE9\nM\nc\nd\n",
            "café\nT\nc\nd\n".as_bytes(),
            &DiffOptions::default(),
        );
        let at = Pos { line: 3, ch: 0 };
        d.replace(at, at, "ł", at);
        let err = SaveError::Unencodable {
            line: 4,
            encoding: Encoding::Windows1252,
        };
        assert_eq!(d.to_bytes(false), Err(err.clone()));
        assert_eq!(d.to_bytes(true), Err(err));
    }

    #[test]
    fn to_bytes_writes_markers_with_mines_terminator() {
        let d = doc();
        assert_eq!(
            text(&d, true),
            "a\nB\nc\n<<<<<<< .mine\nD1\nD2\n=======\nX\n>>>>>>> .theirs\ne\nF\ng\nh\n"
        );
        // Without markers a conflicted line is an empty line.
        assert_eq!(text(&d, false), "a\nB\nc\n\n\ne\nF\ng\nh\n");
        let d = MergeDoc::from_bytes(b"a\nb\n", b"a\r\nM\r\n", b"a\nT", &DiffOptions::default());
        assert_eq!(
            text(&d, true),
            "a\r\n<<<<<<< .mine\r\nM\r\n=======\r\nT\r\n>>>>>>> .theirs\r\n"
        );
        assert_eq!(d.first_conflict(), Some(2));
    }

    #[test]
    fn the_usual_terminator_falls_back_to_theirs_then_lf() {
        let d = MergeDoc::from_bytes(b"", b"", b"x\r\ny\r\n", &DiffOptions::default());
        assert_eq!(d.usual_eol(), Eol::CrLf);
        let d = MergeDoc::from_bytes(b"", b"", b"x", &DiffOptions::default());
        assert_eq!(d.usual_eol(), Eol::Lf);
    }

    #[test]
    fn a_read_only_mine_cannot_be_written() {
        let d = MergeDoc::from_bytes(b"a\n", b"a\x00\n", b"a\n", &DiffOptions::default());
        assert_eq!(d.read_only(), Some(ReadOnly::Nul));
        assert_eq!(d.to_bytes(false), Err(SaveError::ReadOnly(ReadOnly::Nul)));
    }

    #[test]
    fn from_markers_without_a_base_section() {
        let f = conflict::parse(b"a\n<<<<<<< HEAD\nm\n=======\nt1\nt2\n>>>>>>> b\nz\n");
        let d = MergeDoc::from_markers(&f);
        assert!(!d.has_base());
        assert_eq!(d.mine.texts(), ["a", "m", "z"]);
        assert_eq!(d.theirs.texts(), ["a", "t1", "t2", "z"]);
        assert_eq!(d.base.texts(), ["a", "z"]);
        assert_eq!(
            d.chunks()[1],
            Chunk {
                kind: ChunkKind::Conflict,
                base: 1..1,
                mine: 1..2,
                theirs: 1..3
            }
        );
        assert_eq!(texts(&d), ["a", "?", "?", "z"]);
        assert_eq!(
            text(&d, true),
            "a\n<<<<<<< .mine\nm\n=======\nt1\nt2\n>>>>>>> .theirs\nz\n"
        );
    }

    #[test]
    fn from_markers_with_diff3_sections_keeps_the_file_form() {
        let f = conflict::parse(
            b"\xEF\xBB\xBFa\xE9\r\n<<<<<<< ours\r\nm\r\n||||||| base\r\nb\r\n=======\r\nt\r\n>>>>>>> theirs\r\nz",
        );
        let mut d = MergeDoc::from_markers(&f);
        assert!(d.has_base());
        assert_eq!(d.base.texts(), ["aé", "b", "z"]);
        assert_eq!(d.chunks()[1].base, 1..2);
        assert_eq!(d.usual_eol(), Eol::CrLf);
        d.use_block(1, Use::TheirsBeforeMine, Pos::default());
        assert_eq!(
            d.to_bytes(false).unwrap(),
            b"\xEF\xBB\xBFa\xE9\r\nt\r\nm\r\nz"
        );
    }

    fn p(line: usize, ch: usize) -> Pos {
        Pos { line, ch }
    }

    fn chunk_texts(d: &MergeDoc, c: usize) -> Vec<&str> {
        d.merged(c).iter().map(MLine::text).collect()
    }

    fn edited(d: &MergeDoc, i: usize) -> bool {
        matches!(d.merged_line(i), MLine::Text { edited: true, .. })
    }

    #[test]
    fn typing_on_a_conflicted_line_makes_it_a_text_line() {
        let mut d = doc();
        assert_eq!(d.replace(p(3, 0), p(3, 0), "xy", p(3, 0)), p(3, 2));
        assert_eq!(texts(&d), ["a", "B", "c", "xy", "?", "e", "F", "g", "h"]);
        assert!(edited(&d, 3) && !d.is_resolved(3));
        assert_eq!(d.replace(p(4, 0), p(4, 0), "z", p(4, 0)), p(4, 1));
        assert!(d.is_resolved(3) && !d.has_conflicts());
        assert_eq!(text(&d, false), "a\nB\nc\nxy\nz\ne\nF\ng\nh\n");
        assert_eq!(d.undo(), Some(p(4, 0)));
        assert_eq!(d.first_conflict(), Some(5));
        assert_eq!(d.undo(), Some(p(3, 0)));
        assert_eq!(texts(&d), ["a", "B", "c", "?", "?", "e", "F", "g", "h"]);
        assert!(!d.is_modified());
        assert_eq!(d.redo(), Some(p(3, 2)));
        assert_eq!(d.merged_text(3), "xy");
    }

    #[test]
    fn deleting_conflicted_lines_removes_them() {
        let mut d = doc();
        // From the end of "c" to the second conflicted line: both go.
        assert_eq!(d.replace(p(2, 1), p(4, 0), "", p(4, 0)), p(2, 1));
        assert_eq!(texts(&d), ["a", "B", "c", "e", "F", "g", "h"]);
        assert!(d.is_resolved(3) && !edited(&d, 2));
        // The conflict keeps its rows on the sides.
        assert_eq!(d.chunk_rows(3), 3..5);
        assert_eq!(d.row(3).merged, None);
        assert_eq!(d.undo(), Some(p(4, 0)));
        assert_eq!(texts(&d), ["a", "B", "c", "?", "?", "e", "F", "g", "h"]);
        assert_eq!(d.redo(), Some(p(2, 1)));
        assert!(!d.has_conflicts());
    }

    #[test]
    fn a_deletion_across_chunks_keeps_the_joined_line_in_the_first() {
        let mut d = doc();
        // From the first conflicted line to the start of "e".
        assert_eq!(d.replace(p(3, 0), p(5, 0), "", p(3, 0)), p(3, 0));
        assert_eq!(texts(&d), ["a", "B", "c", "e", "F", "g", "h"]);
        assert_eq!(chunk_texts(&d, 3), ["e"]);
        assert!(chunk_texts(&d, 4).is_empty());
        // "e" kept its bytes: it is not edited.
        assert!(!edited(&d, 3));
        // Joining two lines in different chunks.
        assert_eq!(d.replace(p(2, 1), p(3, 0), "-", p(2, 1)), p(2, 2));
        assert_eq!(texts(&d), ["a", "B", "c-e", "F", "g", "h"]);
        assert_eq!(chunk_texts(&d, 2), ["c-e"]);
        assert!(chunk_texts(&d, 3).is_empty() && edited(&d, 2));
        d.undo();
        d.undo();
        assert_eq!(texts(&d), ["a", "B", "c", "?", "?", "e", "F", "g", "h"]);
    }

    #[test]
    fn a_line_break_splits_a_line_and_new_lines_get_the_usual_terminator() {
        let mut d = MergeDoc::from_bytes(b"x\n", b"abcd\r\nz", b"x\n", &DiffOptions::default());
        assert_eq!(d.replace(p(0, 2), p(0, 2), "\n", p(0, 2)), p(1, 0));
        assert_eq!(texts(&d), ["ab", "cd", "z"]);
        assert!(edited(&d, 0) && edited(&d, 1) && !edited(&d, 2));
        assert_eq!(d.to_bytes(false).unwrap(), b"ab\r\ncd\r\nz");
        // CRLF and LF in the text both break lines.
        assert_eq!(d.replace(p(1, 0), p(1, 0), "1\r\n2\n", p(1, 0)), p(3, 0));
        assert_eq!(texts(&d), ["ab", "1", "2", "cd", "z"]);
        // A line break at the end of the last line.
        assert_eq!(d.replace(p(4, 1), p(4, 1), "\n", p(4, 1)), p(5, 0));
        assert_eq!(d.to_bytes(false).unwrap(), b"ab\r\n1\r\n2\r\ncd\r\nz\r\n");
        // A line break at a line's end leaves that line untouched.
        let mut e = doc();
        assert_eq!(e.replace(p(0, 1), p(0, 1), "\n", p(0, 1)), p(1, 0));
        assert_eq!(texts(&e)[..3], ["a", "", "B"]);
        assert!(!edited(&e, 0) && edited(&e, 1));
        assert_eq!(e.undo(), Some(p(0, 1)));
        assert_eq!(e.redo(), Some(p(1, 0)));
    }

    #[test]
    fn a_deletion_inside_a_chunk_joins_lines() {
        let mut d = MergeDoc::from_bytes(b"", b"one\ntwo\nthree\n", b"", &DiffOptions::default());
        // Positions in either order; a char past the end is the end.
        assert_eq!(d.replace(p(2, 2), p(0, 1), "", p(2, 2)), p(0, 1));
        assert_eq!(texts(&d), ["oree"]);
        assert_eq!(d.line_chars(0), 4);
        assert_eq!(d.replace(p(0, 9), p(0, 9), "!", p(0, 4)), p(0, 5));
        assert_eq!(d.to_bytes(false).unwrap(), b"oree!\n");
        // Nothing to delete and nothing to insert: no step.
        let undo = d.can_undo();
        d.undo();
        assert_eq!(d.replace(p(0, 1), p(0, 1), "", p(0, 1)), p(0, 1));
        assert!(undo && d.can_redo());
    }

    #[test]
    fn typing_into_an_empty_document() {
        let mut d = MergeDoc::from_bytes(b"", b"", b"", &DiffOptions::default());
        assert_eq!(d.row_count(), 0);
        assert_eq!(d.replace(p(0, 0), p(0, 0), "a\nb", p(0, 0)), p(1, 1));
        assert_eq!(texts(&d), ["a", "b"]);
        assert_eq!(d.to_bytes(false).unwrap(), b"a\nb");
        assert_eq!(d.row_count(), 2);
        d.undo();
        assert_eq!(d.merged_len(), 0);
        assert_eq!(d.to_bytes(false).unwrap(), b"");
    }

    #[test]
    fn markers_keep_the_side_lines_of_a_conflicted_line_moved_by_an_edit() {
        let mut d = MergeDoc::from_bytes(b"x\n", b"M1\nM2\n", b"T\n", &DiffOptions::default());
        assert_eq!(texts(&d), ["?", "?"]);
        // A line break typed on the first row moves the second row's line down.
        d.replace(p(0, 0), p(0, 0), "x\n", p(0, 0));
        assert_eq!(texts(&d), ["x", "", "?"]);
        assert_eq!(
            text(&d, true),
            "x\n\n<<<<<<< .mine\nM2\n=======\n>>>>>>> .theirs\n"
        );
        // Deleting a typed line moves it back up; it still writes M2.
        d.replace(p(0, 0), p(1, 0), "", p(0, 0));
        assert_eq!(texts(&d), ["", "?"]);
        assert_eq!(
            text(&d, true),
            "\n<<<<<<< .mine\nM2\n=======\n>>>>>>> .theirs\n"
        );
    }

    #[test]
    fn an_edited_line_is_converted_to_the_files_encoding() {
        let mut d = MergeDoc::from_bytes(
            b"caf\xE9\nx\n",
            b"caf\xE9\nx\n",
            b"caf\xE9\nx\n",
            &DiffOptions::default(),
        );
        d.replace(p(1, 1), p(1, 1), "é", p(1, 1));
        assert_eq!(d.to_bytes(false).unwrap(), b"caf\xE9\nx\xE9\n");
        d.replace(p(1, 0), p(1, 0), "ł", p(1, 0));
        assert_eq!(
            d.to_bytes(false),
            Err(SaveError::Unencodable {
                line: 2,
                encoding: Encoding::Windows1252
            })
        );
    }
}
