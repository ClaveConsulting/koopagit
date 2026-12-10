//! Git output handling shared by the progress dialog and the Sync dialog.
//!
//! No Slint here: reader threads only change an [`OutputBuffer`]; each window
//! shows it from a timer (see `progress.rs` and `sync.rs`).

use std::io::Read;
use std::thread::JoinHandle;

use koopagit_core::settings::Settings;

/// `GitOutputLimitinKiB` default (TortoiseGit: 2 MiB).
const DEFAULT_LIMIT_KIB: u32 = 2 * 1024;
const MIN_LIMIT_KIB: u32 = 16;
const MAX_LIMIT_KIB: u32 = 100 * 1024;

/// The byte cap for git output: `GitOutputLimitinKiB` clamped to 16 KiB..=100 MiB
/// (`CProgressDlg::s_iSizeLimit`).
pub fn output_limit(settings: &Settings) -> usize {
    let kib = settings
        .dword("GitOutputLimitinKiB", DEFAULT_LIMIT_KIB)
        .clamp(MIN_LIMIT_KIB, MAX_LIMIT_KIB);
    kib as usize * 1024
}

/// What a git progress line says (`CProgressDlg::UpdateProgressFromLine`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineProgress {
    /// The text before the line's last `:`.
    pub label: String,
    /// The number right before the first `%`, capped at 100; `None` for 0 or none.
    pub percent: Option<u32>,
}

/// Reads a git progress line such as `Receiving objects:  45% (450/1000)`.
/// `None` when the line has no `:` or no `%`, or starts with either.
pub fn parse_progress(line: &str) -> Option<LineProgress> {
    let s1 = line.rfind(':').filter(|&i| i > 0)?;
    let s2 = line.find('%').filter(|&i| i > 0)?;
    let digits = line[..s2]
        .bytes()
        .rev()
        .take_while(u8::is_ascii_digit)
        .collect::<Vec<_>>();
    let value = digits.iter().rev().fold(0u32, |n, d| {
        n.saturating_mul(10).saturating_add(u32::from(d - b'0'))
    });
    Some(LineProgress {
        label: line[..s1].trim_end().to_owned(),
        percent: (value > 0).then(|| value.min(100)),
    })
}

/// Accumulates git output, honouring `\r` progress updates the way the
/// TortoiseGit progress log does (the line is overwritten in place), and
/// dropping git output past a byte cap.
#[derive(Debug, Clone)]
pub struct OutputBuffer {
    text: String,
    /// Byte offset where the last line starts.
    line_start: usize,
    /// A `\r` was seen and no text or `\n` has followed it yet.
    overwrite: bool,
    limit: usize,
    /// The cap was reached; later git output is dropped.
    truncated: bool,
    /// The text changed since the window last showed it.
    changed: bool,
    /// The last progress label and the last percentage seen.
    progress: Option<LineProgress>,
}

impl Default for OutputBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_LIMIT_KIB as usize * 1024)
    }
}

impl OutputBuffer {
    pub fn new(limit: usize) -> Self {
        OutputBuffer {
            text: String::new(),
            line_start: 0,
            overwrite: false,
            limit,
            truncated: false,
            changed: false,
            progress: None,
        }
    }

    /// Appends git output. A `\r` applies to the next text, also when that
    /// arrives in a later call; a `\n` right after it keeps the line.
    pub fn push_str(&mut self, chunk: &str) {
        let mut rest = chunk;
        while !rest.is_empty() && !self.truncated {
            match rest.find(['\n', '\r']) {
                Some(0) => {
                    // The line ends here: read its progress before a `\r`
                    // lets the next text erase it.
                    self.note_progress();
                    if rest.starts_with('\n') {
                        self.overwrite = false;
                        self.append("\n");
                        self.line_start = self.text.len();
                    } else {
                        self.overwrite = true;
                    }
                    rest = &rest[1..];
                }
                Some(i) => {
                    self.append_text(&rest[..i]);
                    rest = &rest[i..];
                }
                None => {
                    self.append_text(rest);
                    rest = "";
                }
            }
        }
    }

    /// A line the dialog writes itself. Always appended, also after truncation.
    pub fn push_line(&mut self, line: &str) {
        self.overwrite = false;
        if self.text.len() > self.line_start {
            self.text.push('\n');
        }
        self.text.push_str(line);
        self.text.push('\n');
        self.line_start = self.text.len();
        self.changed = true;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.line_start = 0;
        self.overwrite = false;
        self.truncated = false;
        self.changed = true;
        self.progress = None;
    }

    /// The last progress label and percentage, from lines git wrote.
    pub fn progress(&self) -> Option<(String, Option<u32>)> {
        self.progress.as_ref().map(|p| (p.label.clone(), p.percent))
    }

    /// Parses the current line as a progress line and keeps what it says.
    fn note_progress(&mut self) {
        let Some(found) = parse_progress(&self.text[self.line_start..]) else {
            return;
        };
        let percent = found
            .percent
            .or_else(|| self.progress.as_ref().and_then(|p| p.percent));
        self.progress = Some(LineProgress {
            label: found.label,
            percent,
        });
        self.changed = true;
    }

    pub fn text(&self) -> String {
        self.text.clone()
    }

    /// The text once after a change, `None` when nothing changed since.
    pub fn take_changed(&mut self) -> Option<String> {
        if std::mem::take(&mut self.changed) {
            Some(self.text.clone())
        } else {
            None
        }
    }

    /// Text that follows a `\r` first erases the last line.
    fn append_text(&mut self, text: &str) {
        if self.overwrite {
            self.overwrite = false;
            self.text.truncate(self.line_start);
        }
        self.append(text);
    }

    fn append(&mut self, text: &str) {
        self.changed = true;
        let room = self.limit.saturating_sub(self.text.len());
        if text.len() <= room {
            self.text.push_str(text);
            return;
        }
        let mut fit = room;
        while !text.is_char_boundary(fit) {
            fit -= 1;
        }
        self.text.push_str(&text[..fit]);
        let kib = self.text.len() / 1024;
        let marker = format!("[Output truncated at about {kib} KiB]");
        self.text.push_str("\n\n...\n");
        self.text.push_str(&marker);
        self.text.push('\n');
        self.progress = Some(LineProgress {
            label: marker,
            percent: self.progress.as_ref().and_then(|p| p.percent),
        });
        self.line_start = self.text.len();
        self.truncated = true;
    }
}

/// Decodes a byte stream as UTF-8, holding back a character split across reads.
#[derive(Debug, Default)]
pub struct Utf8Decoder {
    held: Vec<u8>,
}

impl Utf8Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decodes the held bytes plus `bytes`. Invalid bytes become U+FFFD; an
    /// incomplete sequence at the end is held for the next call.
    pub fn decode(&mut self, bytes: &[u8]) -> String {
        let mut data = std::mem::take(&mut self.held);
        data.extend_from_slice(bytes);
        let mut out = String::new();
        let mut rest = data.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let (valid, after) = rest.split_at(e.valid_up_to());
                    out.push_str(&String::from_utf8_lossy(valid));
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{FFFD}');
                            rest = &after[n..];
                        }
                        None => {
                            self.held = after.to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// End of stream: a held partial character shows as U+FFFD.
    pub fn finish(self) -> String {
        String::from_utf8_lossy(&self.held).into_owned()
    }
}

/// Reads `r` until end of stream or an error on its own thread and calls
/// `push` with each non-empty decoded piece. Never touches the event loop.
pub fn spawn_reader(
    mut r: Box<dyn Read + Send>,
    push: impl Fn(&str) + Send + 'static,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut decoder = Utf8Decoder::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let text = decoder.decode(&buf[..n]);
            if !text.is_empty() {
                push(&text);
            }
        }
        let tail = decoder.finish();
        if !tail.is_empty() {
            push(&tail);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carriage_returns_overwrite_progress_lines() {
        let mut b = OutputBuffer::default();
        b.push_line("git fetch");
        b.push_str("Receiving objects:  10%\rReceiving objects:  50%");
        b.push_str("\rReceiving objects: 100%, done.\nFrom x\n");
        assert_eq!(
            b.text(),
            "git fetch\nReceiving objects: 100%, done.\nFrom x\n"
        );
    }

    #[test]
    fn carriage_return_at_end_of_a_read_overwrites() {
        let mut b = OutputBuffer::default();
        b.push_line("git fetch");
        b.push_str("Receiving objects:  10%\r");
        b.push_str("Receiving objects:  50%\r");
        b.push_str("Receiving objects: 100%, done.\n");
        assert_eq!(b.text(), "git fetch\nReceiving objects: 100%, done.\n");
    }

    #[test]
    fn crlf_split_across_reads_keeps_the_line() {
        let mut b = OutputBuffer::default();
        b.push_str("a\r");
        b.push_str("\nb");
        assert_eq!(b.text(), "a\nb");
    }

    #[test]
    fn repeated_carriage_returns_overwrite_once() {
        let mut b = OutputBuffer::default();
        b.push_str("a\r\r");
        b.push_str("b");
        assert_eq!(b.text(), "b");
    }

    #[test]
    fn push_line_starts_a_new_line_after_partial_text() {
        let mut b = OutputBuffer::default();
        b.push_str("partial");
        b.push_line("Success");
        assert_eq!(b.text(), "partial\nSuccess\n");
    }

    #[test]
    fn decoder_joins_a_split_two_byte_character() {
        let mut d = Utf8Decoder::new();
        let mut out = String::new();
        for b in "é".as_bytes() {
            out.push_str(&d.decode(&[*b]));
        }
        out.push_str(&d.finish());
        assert_eq!(out, "é");
    }

    #[test]
    fn decoder_joins_a_split_four_byte_character() {
        let mut d = Utf8Decoder::new();
        let mut out = String::new();
        for b in "a😀b".as_bytes() {
            out.push_str(&d.decode(&[*b]));
        }
        out.push_str(&d.finish());
        assert_eq!(out, "a😀b");
    }

    #[test]
    fn decoder_replaces_invalid_bytes_and_a_truncated_end() {
        let mut d = Utf8Decoder::new();
        assert_eq!(d.decode(b"a\xFFb"), "a\u{FFFD}b");
        assert_eq!(d.decode(&[0xC3]), "");
        assert_eq!(d.finish(), "\u{FFFD}");
    }

    #[test]
    fn reader_decodes_across_reads() {
        struct OneByte(std::vec::IntoIter<u8>);
        impl Read for OneByte {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.0.next() {
                    Some(b) => {
                        buf[0] = b;
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }
        }
        let got = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let sink = got.clone();
        let bytes = "é😀\u{FFFD}".as_bytes().to_vec();
        spawn_reader(Box::new(OneByte(bytes.into_iter())), move |s| {
            sink.lock().unwrap().push_str(s)
        })
        .join()
        .unwrap();
        assert_eq!(*got.lock().unwrap(), "é😀\u{FFFD}");
    }

    #[test]
    fn cap_keeps_the_start_and_marks_the_cut() {
        let mut b = OutputBuffer::new(16 * 1024);
        let line = format!("{}\n", "x".repeat(99));
        for _ in 0..(20 * 1024 / 100) {
            b.push_str(&line);
        }
        let text = b.text();
        let marker = "\n\n...\n[Output truncated at about 16 KiB]\n";
        assert!(text.ends_with(marker), "{}", &text[text.len() - 60..]);
        assert!(text.len() - marker.len() <= 16 * 1024);

        let before = b.text();
        b.push_str("more\n");
        assert_eq!(b.text(), before);

        b.push_line("Success");
        assert!(b.text().ends_with("Success\n"));

        b.clear();
        assert_eq!(b.text(), "");
        b.push_str("again\n");
        assert_eq!(b.text(), "again\n");
    }

    #[test]
    fn cap_counts_retained_text_not_written_text() {
        let mut b = OutputBuffer::new(16 * 1024);
        for i in 0..10_000 {
            b.push_str(&format!("Receiving objects: {i:5}%\r"));
        }
        b.push_str("done\n");
        assert_eq!(b.text(), "done\n");
    }

    #[test]
    fn cap_cuts_at_a_character_boundary() {
        let mut b = OutputBuffer::new(16 * 1024);
        // 3-byte characters: 16384 is not a multiple of 3.
        b.push_str(&"€".repeat(8000));
        let text = b.text();
        assert!(text.contains("[Output truncated"));
        assert!(text.starts_with('€'));
        let kept = text.split('\n').next().unwrap();
        assert!(kept.len() <= 16 * 1024);
        assert!(kept.chars().all(|c| c == '€'));
    }

    #[test]
    fn take_changed_returns_the_text_once() {
        let mut b = OutputBuffer::default();
        assert_eq!(b.take_changed(), None);
        b.push_str("a");
        assert_eq!(b.take_changed().as_deref(), Some("a"));
        assert_eq!(b.take_changed(), None);
        b.push_line("x");
        assert_eq!(b.take_changed().as_deref(), Some("a\nx\n"));
        b.clear();
        assert_eq!(b.take_changed().as_deref(), Some(""));
    }

    fn lp(label: &str, percent: Option<u32>) -> Option<LineProgress> {
        Some(LineProgress {
            label: label.to_owned(),
            percent,
        })
    }

    #[test]
    fn progress_lines_give_a_label_and_a_percentage() {
        assert_eq!(
            parse_progress("Receiving objects:  45% (450/1000), 1.20 MiB | 2.00 MiB/s"),
            lp("Receiving objects", Some(45))
        );
        assert_eq!(
            parse_progress("remote: Counting objects: 100% (5/5), done."),
            lp("remote: Counting objects", Some(100))
        );
        assert_eq!(
            parse_progress("Resolving deltas:   0% (0/3)"),
            lp("Resolving deltas", None)
        );
        assert_eq!(parse_progress("x: 250%"), lp("x", Some(100)));
        assert_eq!(parse_progress("no colon 50%"), None);
        assert_eq!(parse_progress("no percent: here"), None);
        assert_eq!(parse_progress("%: 5"), None);
        assert_eq!(parse_progress(": 5%"), None);
    }

    #[test]
    fn buffer_keeps_the_last_progress_line() {
        let mut b = OutputBuffer::default();
        b.push_line("git fetch");
        assert_eq!(b.progress(), None);
        b.take_changed();
        b.push_str("Receiving objects:  10% (1/10)\r");
        b.push_str("Receiving objects:  50% (5/10)\r");
        assert_eq!(
            b.progress(),
            Some(("Receiving objects".to_owned(), Some(50)))
        );
        assert!(b.take_changed().is_some());
        b.push_line("git fetch");
        assert_eq!(
            b.progress(),
            Some(("Receiving objects".to_owned(), Some(50)))
        );
        // A later line without a percentage keeps the earlier one.
        b.push_str("Resolving deltas:   0% (0/3)\n");
        assert_eq!(
            b.progress(),
            Some(("Resolving deltas".to_owned(), Some(50)))
        );
        b.clear();
        assert_eq!(b.progress(), None);
    }

    #[test]
    fn truncation_shows_in_the_progress_label() {
        let mut b = OutputBuffer::new(16 * 1024);
        b.push_str("Receiving objects:  10% (1/10)\n");
        b.push_str(&"x".repeat(20 * 1024));
        assert_eq!(
            b.progress(),
            Some(("[Output truncated at about 16 KiB]".to_owned(), Some(10)))
        );
    }

    #[test]
    fn output_limit_is_clamped() {
        let mut s = Settings::default();
        assert_eq!(output_limit(&s), 2 * 1024 * 1024);
        s.set("GitOutputLimitinKiB", 1u32);
        assert_eq!(output_limit(&s), 16 * 1024);
        s.set("GitOutputLimitinKiB", 999_999u32);
        assert_eq!(output_limit(&s), 100 * 1024 * 1024);
    }
}
