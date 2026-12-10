//! Conflict-marker parsing and resolution for the three-way conflict editor.
//!
//! Lines are [`Line`]s from [`TextFile`], so a save writes every line back
//! with its own bytes and terminator.

use crate::textfile::{Encoding, Eol, Line, ReadOnly, TextFile};

/// One conflict block (`<<<<<<<` … `>>>>>>>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// "Mine" side (between `<<<<<<<` and `|||||||`/`=======`).
    pub ours: Vec<Line>,
    /// diff3 base section, if present.
    pub base: Option<Vec<Line>>,
    /// "Theirs" side (between `=======` and `>>>>>>>`).
    pub theirs: Vec<Line>,
    pub ours_label: String,
    pub theirs_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Unconflicted lines.
    Common(Vec<Line>),
    Conflict(Conflict),
}

/// A file with conflict markers, split into segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictFile {
    /// A UTF-8 BOM, written back first.
    pub prefix: Vec<u8>,
    /// The encoding of the file's bytes.
    pub encoding: Encoding,
    /// The terminator most lines end with (LF when there is none).
    pub usual_eol: Eol,
    /// Set when the file cannot be written back.
    pub read_only: Option<ReadOnly>,
    pub segments: Vec<Segment>,
}

/// How a conflict block is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    #[default]
    Unresolved,
    Mine,
    Theirs,
    MineThenTheirs,
    TheirsThenMine,
}

/// The marker's label when `line` is marker `m` (on the bytes).
fn marker(line: &Line, m: &str) -> Option<String> {
    let mut body = line.bytes.as_slice();
    while let Some(b) = body.strip_suffix(b"\r") {
        body = b;
    }
    let rest = body.strip_prefix(m.as_bytes())?;
    if rest.is_empty() {
        Some(String::new())
    } else {
        rest.strip_prefix(b" ")?;
        // The marker is ASCII, so the label is the decoded text after it.
        let label = line.text.get(m.len() + 1..).unwrap_or_default();
        Some(label.trim_end_matches('\r').to_owned())
    }
}

/// Parses git conflict markers. Unterminated blocks are kept as common text.
pub fn parse(bytes: &[u8]) -> ConflictFile {
    #[derive(PartialEq)]
    enum St {
        Out,
        Ours,
        Base,
        Theirs,
    }
    let file = TextFile::load(bytes);
    let mut segs = Vec::new();
    let mut common: Vec<Line> = Vec::new();
    let mut raw: Vec<Line> = Vec::new();
    let mut cur = Conflict {
        ours: vec![],
        base: None,
        theirs: vec![],
        ours_label: String::new(),
        theirs_label: String::new(),
    };
    let mut st = St::Out;
    for line in file.lines {
        match st {
            St::Out => {
                if let Some(label) = marker(&line, "<<<<<<<") {
                    st = St::Ours;
                    raw = vec![line];
                    cur = Conflict {
                        ours: vec![],
                        base: None,
                        theirs: vec![],
                        ours_label: label,
                        theirs_label: String::new(),
                    };
                } else {
                    common.push(line);
                }
            }
            _ => {
                raw.push(line.clone());
                if st == St::Ours && marker(&line, "|||||||").is_some() {
                    st = St::Base;
                    cur.base = Some(vec![]);
                } else if st != St::Theirs && marker(&line, "=======").is_some_and(|l| l.is_empty())
                {
                    st = St::Theirs;
                } else if st == St::Theirs
                    && let Some(label) = marker(&line, ">>>>>>>")
                {
                    cur.theirs_label = label;
                    if !common.is_empty() {
                        segs.push(Segment::Common(std::mem::take(&mut common)));
                    }
                    segs.push(Segment::Conflict(cur.clone()));
                    raw.clear();
                    st = St::Out;
                } else {
                    match st {
                        St::Ours => cur.ours.push(line),
                        St::Base => cur.base.get_or_insert_with(Vec::new).push(line),
                        St::Theirs => cur.theirs.push(line),
                        St::Out => {}
                    }
                }
            }
        }
    }
    common.extend(raw);
    if !common.is_empty() {
        segs.push(Segment::Common(common));
    }
    ConflictFile {
        prefix: file.prefix,
        encoding: file.encoding,
        usual_eol: file.usual_eol.unwrap_or(Eol::Lf),
        read_only: file.read_only,
        segments: segs,
    }
}

pub fn has_conflicts(segments: &[Segment]) -> bool {
    segments.iter().any(|s| matches!(s, Segment::Conflict(_)))
}

/// The lines a choice keeps, in order; `None` while unresolved.
pub fn chosen(c: &Conflict, choice: Choice) -> Option<Vec<&Line>> {
    let parts: [&[Line]; 2] = match choice {
        Choice::Unresolved => return None,
        Choice::Mine => [&c.ours, &[]],
        Choice::Theirs => [&c.theirs, &[]],
        Choice::MineThenTheirs => [&c.ours, &c.theirs],
        Choice::TheirsThenMine => [&c.theirs, &c.ours],
    };
    Some(parts.into_iter().flatten().collect())
}

/// Each output line with the terminator it gets: its own, or `usual` when it
/// has none and more lines follow (keeps the next block on its own line).
pub fn terminated<'a>(lines: &[&'a Line], usual: Eol) -> Vec<(&'a Line, Eol)> {
    let n = lines.len();
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let eol = if l.eol == Eol::None && i + 1 < n {
                usual
            } else {
                l.eol
            };
            (*l, eol)
        })
        .collect()
}

/// Renders the merged file's bytes; `None` while any block is unresolved.
/// `choices` has one entry per conflict block, in order.
pub fn render(file: &ConflictFile, choices: &[Choice]) -> Option<Vec<u8>> {
    let mut lines: Vec<&Line> = Vec::new();
    let mut k = 0;
    for s in &file.segments {
        match s {
            Segment::Common(common) => lines.extend(common),
            Segment::Conflict(c) => {
                lines.extend(chosen(c, choices.get(k).copied().unwrap_or_default())?);
                k += 1;
            }
        }
    }
    let mut out = file.prefix.clone();
    for (l, eol) in terminated(&lines, file.usual_eol) {
        out.extend_from_slice(&l.bytes);
        out.extend_from_slice(eol.bytes());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = b"a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nb\n<<<<<<< ours\nm2\n||||||| base\nb2\n=======\nt2\n>>>>>>> theirs\n";

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn parses_blocks_and_labels() {
        let f = parse(TEXT);
        let segs = &f.segments;
        assert_eq!(segs.len(), 4);
        let Segment::Conflict(c) = &segs[1] else {
            panic!()
        };
        assert_eq!(texts(&c.ours), ["mine"]);
        assert_eq!(c.ours[0].eol, Eol::Lf);
        assert_eq!(texts(&c.theirs), ["theirs"]);
        assert_eq!(
            (c.ours_label.as_str(), c.theirs_label.as_str()),
            ("HEAD", "feature")
        );
        let Segment::Conflict(c2) = &segs[3] else {
            panic!()
        };
        assert_eq!(c2.base.as_deref().map(texts), Some(vec!["b2"]));
    }

    #[test]
    fn renders_choices() {
        let f = parse(TEXT);
        assert!(render(&f, &[Choice::Mine]).is_none());
        assert_eq!(
            render(&f, &[Choice::Mine, Choice::TheirsThenMine]).unwrap(),
            b"a\nmine\nb\nt2\nm2\n"
        );
        assert_eq!(
            render(&f, &[Choice::Theirs, Choice::Theirs]).unwrap(),
            b"a\ntheirs\nb\nt2\n"
        );
    }

    #[test]
    fn unterminated_block_is_text() {
        let f = parse(b"x\n<<<<<<< a\ny");
        assert!(!has_conflicts(&f.segments));
        assert_eq!(render(&f, &[]).unwrap(), b"x\n<<<<<<< a\ny");
    }

    #[test]
    fn conflict_in_a_windows_1252_crlf_file_keeps_its_bytes() {
        let text: &[u8] = b"\xEF\xBB\xBFcaf\xE9\r\n<<<<<<< HEAD\r\nm\xEEne\r\n=======\r\nth\xEBirs \x80\r\n>>>>>>> b\xE4r\r\nmid\r\n<<<<<<< HEAD\r\nm2\r\n=======\r\nt\xFC2\r\n>>>>>>> other\r\nend";
        let f = parse(text);
        assert_eq!(f.usual_eol, Eol::CrLf);
        assert_eq!(f.encoding, Encoding::Windows1252);
        let Segment::Conflict(c) = &f.segments[1] else {
            panic!()
        };
        assert_eq!(c.theirs_label, "bär");
        let out = render(&f, &[Choice::Mine, Choice::TheirsThenMine]).unwrap();
        assert_eq!(
            out,
            b"\xEF\xBB\xBFcaf\xE9\r\nm\xEEne\r\nmid\r\nt\xFC2\r\nm2\r\nend"
        );
        assert!(!out.windows(3).any(|w| w == b"\xEF\xBF\xBD"));
        // A side without a final terminator gets the file's usual one.
        let mut g = f.clone();
        let Segment::Conflict(c) = &mut g.segments[3] else {
            panic!()
        };
        c.theirs.last_mut().unwrap().eol = Eol::None;
        let out = render(&g, &[Choice::Mine, Choice::TheirsThenMine]).unwrap();
        assert!(out.ends_with(b"mid\r\nt\xFC2\r\nm2\r\nend"), "{out:?}");
    }

    #[test]
    fn nul_and_utf16_files_are_read_only_but_parsed() {
        let f = parse(b"a\x00\n<<<<<<< x\nm\n=======\nt\n>>>>>>> y\n");
        assert_eq!(f.read_only, Some(ReadOnly::Nul));
        assert!(has_conflicts(&f.segments));
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "<<<<<<< x\r\nm\r\n=======\r\nt\r\n>>>>>>> y\r\n".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        let f = parse(&utf16);
        assert_eq!(f.read_only, Some(ReadOnly::Utf16));
        assert!(has_conflicts(&f.segments));
    }
}
