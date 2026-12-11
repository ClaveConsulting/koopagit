//! A text file as lines of bytes, for KoopaGitMerge's editors.
//!
//! Every line keeps its own bytes and terminator, so a save writes untouched
//! lines back exactly as they were loaded. The decoded text of a line is only
//! for display and diff (`CFileTextLines` in TortoiseGitMerge keeps one
//! ending per line in the same way).

use std::fmt;

/// The encoding a file's (or a line's) bytes are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    /// Valid UTF-8; pure ASCII counts as UTF-8.
    #[default]
    Utf8,
    /// Anything that is not valid UTF-8: every byte maps to its own character.
    Windows1252,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Windows1252 => "Windows-1252",
        }
    }
}

/// A line's terminator. Only the last line of a file can have none; a lone CR
/// is part of the line's content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Eol {
    #[default]
    Lf,
    CrLf,
    None,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::CrLf => "\r\n",
            Eol::None => "",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        self.as_str().as_bytes()
    }
}

/// Why a file cannot be written back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnly {
    Utf16,
    Utf32,
    Nul,
}

impl ReadOnly {
    pub fn reason(self) -> &'static str {
        match self {
            ReadOnly::Utf16 => "it is encoded as UTF-16",
            ReadOnly::Utf32 => "it is encoded as UTF-32",
            ReadOnly::Nul => "it contains NUL bytes",
        }
    }
}

/// One line: its content bytes (in `encoding`), its terminator and its
/// decoded text without the terminator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub bytes: Vec<u8>,
    pub encoding: Encoding,
    pub eol: Eol,
}

/// Why a save failed. Nothing is written when it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    ReadOnly(ReadOnly),
    /// `line` (1-based) holds a character `encoding` cannot hold.
    Unencodable {
        line: usize,
        encoding: Encoding,
    },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::ReadOnly(r) => write!(f, "the file cannot be saved: {}", r.reason()),
            SaveError::Unencodable { line, encoding } => {
                write!(f, "line {line} cannot be written in {}", encoding.name())
            }
        }
    }
}

impl std::error::Error for SaveError {}

/// A loaded file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextFile {
    /// A UTF-8 BOM, written back first.
    pub prefix: Vec<u8>,
    pub encoding: Encoding,
    pub lines: Vec<Line>,
    /// The file ended with a terminator as loaded.
    pub final_newline: bool,
    /// The terminator most lines end with (a tie counts as LF); `None` when
    /// the file has no terminator at all.
    pub usual_eol: Option<Eol>,
    pub read_only: Option<ReadOnly>,
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

impl TextFile {
    /// Splits `bytes` into lines and detects the encoding.
    pub fn load(bytes: &[u8]) -> TextFile {
        if let Some(le) = if bytes.starts_with(b"\xFF\xFE\x00\x00") {
            Some(true)
        } else if bytes.starts_with(b"\x00\x00\xFE\xFF") {
            Some(false)
        } else {
            None
        } {
            let text = decode_utf32(&bytes[4..], le);
            return read_only_lossy(text.as_bytes(), ReadOnly::Utf32);
        }
        if let Some(enc) = if bytes.starts_with(b"\xFF\xFE") {
            Some(encoding_rs::UTF_16LE)
        } else if bytes.starts_with(b"\xFE\xFF") {
            Some(encoding_rs::UTF_16BE)
        } else {
            None
        } {
            let (text, _) = enc.decode_without_bom_handling(&bytes[2..]);
            return read_only_lossy(text.as_bytes(), ReadOnly::Utf16);
        }
        if bytes.contains(&0) {
            return read_only_lossy(bytes, ReadOnly::Nul);
        }
        let (prefix, body) = match bytes.strip_prefix(UTF8_BOM) {
            Some(rest) => (UTF8_BOM.to_vec(), rest),
            None => (Vec::new(), bytes),
        };
        let encoding = if std::str::from_utf8(body).is_ok() {
            Encoding::Utf8
        } else {
            Encoding::Windows1252
        };
        let mut file = from_lines(split(body, |b| decode(b, encoding), encoding));
        file.prefix = prefix;
        file.encoding = encoding;
        file
    }

    /// The encoding's name in KoopaGitMerge's status line: "UTF-8" ("UTF-8
    /// BOM" with a BOM), "Windows-1252", or "UTF-16" / "UTF-32" for a file
    /// read as those.
    pub fn encoding_name(&self) -> &'static str {
        match (self.read_only, self.encoding) {
            (Some(ReadOnly::Utf16), _) => "UTF-16",
            (Some(ReadOnly::Utf32), _) => "UTF-32",
            (_, Encoding::Utf8) if !self.prefix.is_empty() => "UTF-8 BOM",
            (_, e) => e.name(),
        }
    }

    /// The usual line ending's name, "CRLF" or "LF"; `None` when the file
    /// has no terminator.
    pub fn eol_name(&self) -> Option<&'static str> {
        self.usual_eol.map(|e| match e {
            Eol::CrLf => "CRLF",
            Eol::Lf | Eol::None => "LF",
        })
    }

    /// The file's form as upstream's status bar shows it: the encoding name,
    /// then the line-ending name ("UTF-8 BOM CRLF", "Windows-1252 LF",
    /// "UTF-8").
    pub fn form_name(&self) -> String {
        match self.eol_name() {
            Some(eol) => format!("{} {eol}", self.encoding_name()),
            None => self.encoding_name().to_owned(),
        }
    }

    /// The decoded text of every line, for diff and display.
    pub fn texts(&self) -> Vec<&str> {
        self.lines.iter().map(|l| l.text.as_str()).collect()
    }

    /// The file's bytes: the prefix, then each line's bytes and terminator.
    /// Lines in another encoding are converted to this file's.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SaveError> {
        if let Some(r) = self.read_only {
            return Err(SaveError::ReadOnly(r));
        }
        let mut out = self.prefix.clone();
        for (i, l) in self.lines.iter().enumerate() {
            if l.encoding == self.encoding {
                out.extend_from_slice(&l.bytes);
            } else {
                let bytes = encode(&l.text, self.encoding).ok_or(SaveError::Unencodable {
                    line: i + 1,
                    encoding: self.encoding,
                })?;
                out.extend_from_slice(&bytes);
            }
            out.extend_from_slice(l.eol.bytes());
        }
        Ok(out)
    }
}

fn decode(bytes: &[u8], encoding: Encoding) -> String {
    match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Windows1252 => encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
    }
}

/// UTF-32 (little- or big-endian) without its BOM; a code point out of range
/// and a tail shorter than four bytes become U+FFFD.
fn decode_utf32(bytes: &[u8], le: bool) -> String {
    let (chunks, rest) = bytes.as_chunks::<4>();
    let tail = !rest.is_empty();
    let mut text: String = chunks
        .iter()
        .map(|&b| {
            let v = if le {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            };
            char::from_u32(v).unwrap_or('\u{FFFD}')
        })
        .collect();
    if tail {
        text.push('\u{FFFD}');
    }
    text
}

/// `text` in `encoding`, or `None` when a character does not fit.
fn encode(text: &str, encoding: Encoding) -> Option<Vec<u8>> {
    match encoding {
        Encoding::Utf8 => Some(text.as_bytes().to_vec()),
        Encoding::Windows1252 => {
            let (bytes, _, unmappable) = encoding_rs::WINDOWS_1252.encode(text);
            (!unmappable).then(|| bytes.into_owned())
        }
    }
}

/// Splits `bytes` into lines as they are, for a patch: no BOM handling and no
/// read-only fallback. A line ends after each LF, a CR right before the LF
/// makes the terminator CRLF, and a lone CR is part of the line. Each line's
/// `text` is for display only: UTF-8 when its bytes are valid UTF-8, else
/// Windows-1252 (its `encoding` says which).
pub fn split_lines(bytes: &[u8]) -> Vec<Line> {
    split(bytes, |b| decode(b, Encoding::Utf8), Encoding::Utf8)
        .into_iter()
        .map(|mut l| {
            if std::str::from_utf8(&l.bytes).is_err() {
                l.encoding = Encoding::Windows1252;
                l.text = decode(&l.bytes, Encoding::Windows1252);
            }
            l
        })
        .collect()
}

/// Splits after each LF; a `0D` right before it makes the terminator CRLF.
fn split(body: &[u8], decode: impl Fn(&[u8]) -> String, encoding: Encoding) -> Vec<Line> {
    body.split_inclusive(|&b| b == b'\n')
        .map(|chunk| {
            let (content, eol) = if let Some(c) = chunk.strip_suffix(b"\r\n") {
                (c, Eol::CrLf)
            } else if let Some(c) = chunk.strip_suffix(b"\n") {
                (c, Eol::Lf)
            } else {
                (chunk, Eol::None)
            };
            Line {
                text: decode(content),
                bytes: content.to_vec(),
                encoding,
                eol,
            }
        })
        .collect()
}

fn from_lines(lines: Vec<Line>) -> TextFile {
    let count = |e: Eol| lines.iter().filter(|l| l.eol == e).count();
    let (lf, crlf) = (count(Eol::Lf), count(Eol::CrLf));
    TextFile {
        final_newline: lines.last().is_some_and(|l| l.eol != Eol::None),
        usual_eol: match (lf, crlf) {
            (0, 0) => None,
            _ if crlf > lf => Some(Eol::CrLf),
            _ => Some(Eol::Lf),
        },
        lines,
        ..Default::default()
    }
}

/// A read-only file decoded as UTF-8 with replacement characters (shown only).
/// A UTF-16 or UTF-32 file arrives here already decoded.
fn read_only_lossy(bytes: &[u8], why: ReadOnly) -> TextFile {
    let mut file = from_lines(split(
        bytes,
        |b| String::from_utf8_lossy(b).into_owned(),
        Encoding::Utf8,
    ));
    file.read_only = Some(why);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(bytes: &[u8]) {
        let f = TextFile::load(bytes);
        assert_eq!(f.read_only, None, "{bytes:?}");
        assert_eq!(f.to_bytes().unwrap(), bytes, "{bytes:?}");
    }

    #[test]
    fn round_trips_every_editable_file() {
        round_trip(b"caf\xE9 \x80 5\nna\xEFve\r\n");
        // Shift-JIS "日本語" over two lines.
        round_trip(b"\x93\xFA\x96\x7B\n\x8C\xEA\r\n");
        round_trip(b"a\nb\r\nc\nd\r\n");
        round_trip(b"a\nb");
        round_trip(b"a\rb\nc\r");
        round_trip(b"\xEF\xBB\xBFfirst\r\nsecond");
        round_trip(b"");
        round_trip(b"\n\r\n\n");
    }

    #[test]
    fn split_lines_round_trips_any_bytes() {
        let cases: [&[u8]; 6] = [
            b"a\r\nb\r\n",
            b"a\rb\nc\r",
            b"caf\xE9 \x80\nok\n",
            b"a\x00b\n\x00\n",
            b"no final newline",
            b"",
        ];
        for bytes in cases {
            let lines = split_lines(bytes);
            let joined: Vec<u8> = lines
                .iter()
                .flat_map(|l| l.bytes.iter().chain(l.eol.bytes()).copied())
                .collect();
            assert_eq!(joined, bytes, "{bytes:?}");
        }
        let l = split_lines(b"x\r\ny\rz\ncaf\xE9\n\xEF\xBB\xBFw");
        assert_eq!(
            l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["x", "y\rz", "café", "\u{FEFF}w"]
        );
        assert_eq!(
            l.iter().map(|l| l.eol).collect::<Vec<_>>(),
            [Eol::CrLf, Eol::Lf, Eol::Lf, Eol::None]
        );
        assert_eq!(l[2].encoding, Encoding::Windows1252);
        assert_eq!(l[0].encoding, Encoding::Utf8);
        assert_eq!(split_lines(b"a\x00b")[0].text, "a\0b");
    }

    #[test]
    fn splits_lines_with_their_terminators() {
        let f = TextFile::load(b"a\nb\r\nc\rd\ne");
        assert_eq!(f.texts(), ["a", "b", "c\rd", "e"]);
        assert_eq!(
            f.lines.iter().map(|l| l.eol).collect::<Vec<_>>(),
            [Eol::Lf, Eol::CrLf, Eol::Lf, Eol::None]
        );
        assert!(!f.final_newline);
        assert_eq!(f.usual_eol, Some(Eol::Lf));
        assert!(TextFile::load(b"x\r\ny\r\nz\n").final_newline);
        assert_eq!(TextFile::load(b"x\r\ny\r\nz\n").usual_eol, Some(Eol::CrLf));
        // A tie counts as LF; no terminator at all gives none.
        assert_eq!(TextFile::load(b"x\r\ny\n").usual_eol, Some(Eol::Lf));
        assert_eq!(TextFile::load(b"x").usual_eol, None);
        assert_eq!(TextFile::load(b"").usual_eol, None);
        assert!(TextFile::load(b"").lines.is_empty());
    }

    #[test]
    fn detects_encoding_and_decodes_for_display() {
        let f = TextFile::load(b"caf\xE9 \x80\n");
        assert_eq!(f.encoding, Encoding::Windows1252);
        assert_eq!(f.texts(), ["café €"]);
        let f = TextFile::load("café\n".as_bytes());
        assert_eq!(f.encoding, Encoding::Utf8);
        assert_eq!(f.texts(), ["café"]);
        let f = TextFile::load(b"\xEF\xBB\xBFx\n");
        assert_eq!((f.prefix.as_slice(), f.texts()), (UTF8_BOM, vec!["x"]));
        // Bytes that differ never decode to the same text.
        let a = TextFile::load(b"\x81\x8D\n");
        let b = TextFile::load(b"\x8F\x90\n");
        assert_ne!(a.texts(), b.texts());
    }

    #[test]
    fn converts_lines_from_another_encoding_or_refuses() {
        let mut f = TextFile::load(b"caf\xE9\n");
        let utf8 = TextFile::load("é €\n→\n".as_bytes());
        f.lines.push(utf8.lines[0].clone());
        assert_eq!(f.to_bytes().unwrap(), b"caf\xE9\n\xE9 \x80\n");
        f.lines.push(utf8.lines[1].clone());
        let err = f.to_bytes().unwrap_err();
        assert_eq!(
            err,
            SaveError::Unencodable {
                line: 3,
                encoding: Encoding::Windows1252
            }
        );
        assert_eq!(err.to_string(), "line 3 cannot be written in Windows-1252");
        // Windows-1252 into UTF-8 always fits.
        let mut g = TextFile::load(b"x\n");
        g.lines.push(TextFile::load(b"\xE9\x80\n").lines[0].clone());
        assert_eq!(g.to_bytes().unwrap(), "x\né€\n".as_bytes());
    }

    #[test]
    fn utf16_utf32_and_nul_files_are_read_only() {
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "héllo\r\nworld\n".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        let f = TextFile::load(&utf16);
        assert_eq!(f.read_only, Some(ReadOnly::Utf16));
        assert_eq!(f.texts(), ["héllo", "world"]);
        assert_eq!(f.to_bytes(), Err(SaveError::ReadOnly(ReadOnly::Utf16)));
        let mut be = vec![0xFE, 0xFF];
        for u in "ok\n".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(TextFile::load(&be).texts(), ["ok"]);

        let f = TextFile::load(b"\xFF\xFE\x00\x00a\x00\x00\x00");
        assert_eq!(f.read_only, Some(ReadOnly::Utf32));
        assert!(f.to_bytes().is_err());
        assert!(TextFile::load(b"\x00\x00\xFE\xFF").read_only == Some(ReadOnly::Utf32));

        let f = TextFile::load(b"a\x00b\n");
        assert_eq!(f.read_only, Some(ReadOnly::Nul));
        assert_eq!(f.read_only.unwrap().reason(), "it contains NUL bytes");
        assert_eq!(
            SaveError::ReadOnly(ReadOnly::Utf16).to_string(),
            "the file cannot be saved: it is encoded as UTF-16"
        );
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    fn form(bytes: &[u8]) -> String {
        TextFile::load(bytes).form_name()
    }

    #[test]
    fn form_names_the_encoding_then_the_line_ending() {
        assert_eq!(form(b"a\nb\n"), "UTF-8 LF");
        assert_eq!(form(b"\xEF\xBB\xBFa\r\nb\r\n"), "UTF-8 BOM CRLF");
        assert_eq!(form(b"caf\xE9\n"), "Windows-1252 LF");
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "a\r\n".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(form(&utf16), "UTF-16 CRLF");
        assert_eq!(form(b"\xFF\xFE\x00\x00a\x00\x00\x00"), "UTF-32");
        assert_eq!(form(b"a\x00b\n"), "UTF-8 LF");
        // No terminator at all: the encoding alone.
        assert_eq!(form(b"just text"), "UTF-8");
        assert_eq!(form(b""), "UTF-8");
        // Mixed endings: the ending most lines have.
        assert_eq!(form(b"a\r\nb\r\nc\n"), "UTF-8 CRLF");
        assert_eq!(form(b"a\r\nb\nc\n"), "UTF-8 LF");
        let f = TextFile::load(b"\xEF\xBB\xBFx");
        assert_eq!((f.encoding_name(), f.eol_name()), ("UTF-8 BOM", None));
    }
}

#[cfg(test)]
mod utf32_tests {
    use super::*;

    #[test]
    fn utf32_files_are_decoded_with_their_line_endings() {
        let mut le = vec![0xFF, 0xFE, 0x00, 0x00];
        for c in "a\r\nb\r\n".chars() {
            le.extend_from_slice(&(c as u32).to_le_bytes());
        }
        let f = TextFile::load(&le);
        assert_eq!(f.read_only, Some(ReadOnly::Utf32));
        assert_eq!(f.texts(), ["a", "b"]);
        assert_eq!(f.form_name(), "UTF-32 CRLF");
        let mut be = vec![0x00, 0x00, 0xFE, 0xFF];
        for c in "é\n".chars() {
            be.extend_from_slice(&(c as u32).to_be_bytes());
        }
        let f = TextFile::load(&be);
        assert_eq!((f.texts(), f.form_name()), (vec!["é"], "UTF-32 LF".into()));
        // A code point out of range or a short tail shows as U+FFFD.
        let f = TextFile::load(b"\xFF\xFE\x00\x00\x00\xD8\x00\x00x");
        assert_eq!(f.texts(), ["\u{FFFD}\u{FFFD}"]);
    }
}
