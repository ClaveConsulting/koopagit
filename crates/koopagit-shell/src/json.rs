//! A tiny JSON writer for the helper binary's output (no serde dependency).

use std::ffi::{OsStr, OsString};

/// Escapes `s` as a JSON string literal, including the quotes.
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    escape_into(&mut out, s);
    out.push('"');
    out
}

/// Escapes a file name or argument as a JSON string literal. Each byte that is
/// not valid UTF-8 becomes `\udcXX` (PEP 383 "surrogateescape"), which Python's
/// `json` and `subprocess` turn back into the same byte.
pub fn os_string(s: &OsStr) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        for chunk in s.as_bytes().utf8_chunks() {
            escape_into(&mut out, chunk.valid());
            for b in chunk.invalid() {
                out.push_str(&format!("\\udc{b:02x}"));
            }
        }
    }
    #[cfg(not(unix))]
    escape_into(&mut out, &s.to_string_lossy());
    out.push('"');
    out
}

fn escape_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

/// A JSON value under construction.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Str(String),
    /// A file name or argument, written with [`os_string`].
    OsStr(OsString),
    Array(Vec<Value>),
    /// Keys keep insertion order.
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn object() -> Self {
        Value::Object(Vec::new())
    }

    /// Builder: adds `key: value` to an object (no-op for other variants).
    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        if let Value::Object(fields) = &mut self {
            fields.push((key.to_owned(), value.into()));
        }
        self
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Str(s) => out.push_str(&string(s)),
            Value::OsStr(s) => out.push_str(&os_string(s)),
            Value::Array(items) => {
                out.push('[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Value::Object(fields) => {
                out.push('{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&string(k));
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Self {
        Value::Array(v)
    }
}

impl From<Vec<String>> for Value {
    fn from(v: Vec<String>) -> Self {
        Value::Array(v.into_iter().map(Value::Str).collect())
    }
}

impl From<Vec<OsString>> for Value {
    fn from(v: Vec<OsString>) -> Self {
        Value::Array(v.into_iter().map(Value::OsStr).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_nests() {
        assert_eq!(string("a\"b\\c\n\u{1}é"), "\"a\\\"b\\\\c\\n\\u0001é\"");
        let v = Value::object()
            .with("label", "Diff with \"x\"")
            .with("top", true)
            .with("argv", vec!["/command:log".to_owned()])
            .with("none", Value::Null);
        assert_eq!(
            v.render(),
            r#"{"label":"Diff with \"x\"","top":true,"argv":["/command:log"],"none":null}"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_bytes_become_surrogate_escapes() {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(
            os_string(OsStr::from_bytes(b"caf\xe9.txt")),
            r#""caf\udce9.txt""#
        );
        assert_eq!(os_string(OsStr::new("a\"é\n")), string("a\"é\n"));
    }
}
