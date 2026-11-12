//! Syntax colouring of display lines (syntect + two-face). Spans are in char
//! columns of the display line, never byte offsets.

use std::sync::OnceLock;

use syntect::easy::ScopeRangeIterator;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenClass {
    Plain = 0,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Variable,
    Constant,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Heading,
}

/// A coloured run: `len` chars from char column `col` of the display line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub col: usize,
    pub len: usize,
    pub class: TokenClass,
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

fn find_syntax<'a>(set: &'a SyntaxSet, path: &str, first: &str) -> Option<&'a SyntaxReference> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let by_ext = |e: &str| set.find_syntax_by_extension(e);
    let found =
        by_ext(name)
            .or_else(|| by_ext(ext))
            .or_else(|| match ext.to_ascii_lowercase().as_str() {
                "jsx" | "mjs" | "cjs" => by_ext("js"),
                "ts" | "mts" | "cts" => by_ext("ts").or_else(|| by_ext("js")),
                "tsx" => by_ext("tsx")
                    .or_else(|| by_ext("ts"))
                    .or_else(|| by_ext("js")),
                "yml" => by_ext("yaml"),
                _ => None,
            });
    found.or_else(|| set.find_syntax_by_first_line(first))
}

fn starts(stack: &[Scope], prefix: &str) -> bool {
    stack.iter().any(|s| s.build_string().starts_with(prefix))
}

fn classify(stack: &[Scope]) -> TokenClass {
    use TokenClass::*;
    if starts(stack, "comment") {
        return Comment;
    }
    if starts(stack, "string") {
        return String;
    }
    let Some(inner) = stack.last().map(|s| s.build_string()) else {
        return Plain;
    };
    let is = |p: &str| inner.starts_with(p);
    if is("constant.numeric") {
        Number
    } else if is("constant.language") || is("constant.character") {
        Constant
    } else if is("keyword.operator") {
        Operator
    } else if is("keyword") || is("storage.type") || is("storage.modifier") {
        Keyword
    } else if is("entity.name.type") || is("support.type") || is("entity.name.class") {
        Type
    } else if is("entity.name.function") || is("support.function") {
        Function
    } else if is("variable") {
        Variable
    } else if is("punctuation") {
        Punctuation
    } else if is("entity.name.tag") {
        Tag
    } else if is("entity.other.attribute-name") {
        Attribute
    } else if is("markup.heading") {
        Heading
    } else {
        Plain
    }
}

/// Longer lines (minified bundles) stay plain: parsing them is slow and
/// cannot be cancelled in the middle.
pub const MAX_LINE_CHARS: usize = 4096;

/// Cancellation is polled after this many bytes of text.
const POLL_BYTES: usize = 64 * 1024;

/// Highlights every display line of a file; `None` for an unknown file type.
pub fn highlight(path: &str, lines: &[String]) -> Option<Vec<Vec<Span>>> {
    highlight_until(path, lines, || false)
}

/// Like [`highlight`], but gives up (returning `None`) as soon as `cancelled`
/// says so; it is polled about every 64 KB of text, so a worker can drop a
/// superseded file instead of finishing it. Lines over [`MAX_LINE_CHARS`] are
/// not parsed (one Plain span each; the parse state is not advanced by them,
/// so a multi-line construct spanning such a line may drift).
pub fn highlight_until(
    path: &str,
    lines: &[String],
    cancelled: impl Fn() -> bool,
) -> Option<Vec<Vec<Span>>> {
    let set = syntaxes();
    let syntax = find_syntax(set, path, lines.first().map_or("", |l| l.as_str()))?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Vec::with_capacity(lines.len());
    let mut since_poll = 0usize;
    for line in lines {
        if since_poll == 0 && cancelled() {
            return None;
        }
        since_poll += line.len() + 1;
        if since_poll >= POLL_BYTES {
            since_poll = 0;
        }
        let line_chars = line.chars().count();
        if line_chars > MAX_LINE_CHARS {
            out.push(vec![Span {
                col: 0,
                len: line_chars,
                class: TokenClass::Plain,
            }]);
            continue;
        }
        let mut text = String::with_capacity(line.len() + 1);
        text.push_str(line);
        text.push('\n');
        let mut spans: Vec<Span> = Vec::new();
        if let Ok(ops) = state.parse_line(&text, set) {
            // Byte offset -> char column, advancing monotonically.
            let (mut byte, mut col) = (0usize, 0usize);
            let mut chars = text.char_indices().peekable();
            let mut to_col = |target: usize| {
                while byte < target {
                    match chars.next() {
                        Some((_, c)) => {
                            byte += c.len_utf8();
                            col += 1;
                        }
                        None => break,
                    }
                }
                col
            };
            for (range, op) in ScopeRangeIterator::new(&ops, &text) {
                let _ = stack.apply(op);
                if range.is_empty() {
                    continue;
                }
                let start = to_col(range.start);
                let end = to_col(range.end).min(line_chars);
                if end <= start {
                    continue;
                }
                let class = classify(stack.as_slice());
                match spans.last_mut() {
                    Some(l) if l.class == class && l.col + l.len == start => l.len += end - start,
                    _ => spans.push(Span {
                        col: start,
                        len: end - start,
                        class,
                    }),
                }
            }
        }
        out.push(spans);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_keywords_strings_and_comments() {
        let lines = vec!["if x { return \"hi\"; } // c".to_string()];
        let spans = &highlight("src/main.rs", &lines).unwrap()[0];
        let class_at = |col| {
            spans
                .iter()
                .find(|s| s.col <= col && col < s.col + s.len)
                .map(|s| s.class)
        };
        assert_eq!(class_at(0), Some(TokenClass::Keyword));
        assert_eq!(class_at(14), Some(TokenClass::String));
        assert_eq!(class_at(15), Some(TokenClass::String));
        assert_eq!(class_at(25), Some(TokenClass::Comment));
    }

    #[test]
    fn every_required_language_is_known() {
        for p in [
            "a.cs", "a.js", "a.jsx", "a.ts", "a.tsx", "a.json", "a.rs", "a.md",
        ] {
            assert!(highlight(p, &["x".into()]).is_some(), "{p}");
        }
        assert!(highlight("a.unknownext", &["x".into()]).is_none());
    }

    #[test]
    fn spans_are_char_columns_with_multibyte_text() {
        let spans = &highlight("a.rs", &["let æøå = \"x\";".into()]).unwrap()[0];
        assert!(
            spans
                .iter()
                .any(|s| s.class == TokenClass::String && s.col == 10 && s.len == 3)
        );
    }

    #[test]
    fn long_lines_stay_plain_and_neighbours_highlight() {
        let long = format!("let s = \"{}\";", "x".repeat(5000));
        let lines = vec!["let a = 1;".to_string(), long.clone(), "let b = 2;".into()];
        let out = highlight("a.rs", &lines).unwrap();
        assert_eq!(
            out[1],
            [Span {
                col: 0,
                len: long.chars().count(),
                class: TokenClass::Plain
            }]
        );
        for i in [0, 2] {
            assert!(out[i].iter().any(|s| s.class == TokenClass::Keyword), "{i}");
        }
    }

    #[test]
    fn first_line_picks_the_syntax_when_the_extension_is_unknown() {
        let sh = highlight(
            "foo.unknownext",
            &["#!/bin/bash".into(), "echo \"x\"".into()],
        );
        assert!(sh.is_some());
        assert!(highlight("a.unknownext", &["x".into()]).is_none());
    }
}
