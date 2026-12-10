//! Include/exclude path lists (`OverlayIncludeList`, `OverlayExcludeList`)
//! and `NoContextPaths` matching (`ShellCache.cpp`).

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    path: String,
    recursive: bool,
    include: bool,
}

/// Overlay path filter: entries are newline-separated; a trailing `?` limits an
/// entry to that folder, otherwise it is recursive (a trailing `*` or separator
/// is ignored). The most specific entry wins; a single-folder entry beats a
/// recursive one and include beats exclude for the same path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathFilter {
    rules: Vec<Rule>,
}

fn normalize(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = p.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        p.to_lowercase()
    } else {
        p.to_owned()
    }
}

/// Expands environment variables in a list entry: `%NAME%` everywhere (as
/// `ExpandEnvironmentStrings`), and `$NAME` / `${NAME}` on Linux and macOS.
/// An unknown variable, `%%` and a lone `$` stay as written.
fn expand(entry: &str, lookup: &impl Fn(&str) -> Option<String>) -> String {
    let unix = cfg!(not(windows));
    let is_name = |n: &str| {
        n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut out = String::with_capacity(entry.len());
    let mut rest = entry;
    while let Some(i) = rest.find(['%', '$']) {
        out.push_str(&rest[..i]);
        let marker = &rest[i..];
        let (value, used) = if let Some(body) = marker.strip_prefix('%') {
            match body.find('%') {
                Some(end) if end > 0 => (lookup(&body[..end]), end + 2),
                _ => (None, 1),
            }
        } else if !unix {
            (None, 1)
        } else if let Some(body) = marker.strip_prefix("${") {
            match body.find('}') {
                Some(end) if is_name(&body[..end]) => (lookup(&body[..end]), end + 3),
                _ => (None, 1),
            }
        } else {
            let body = &marker[1..];
            let end = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(body.len());
            if is_name(&body[..end]) {
                (lookup(&body[..end]), end + 1)
            } else {
                (None, 1)
            }
        };
        match value {
            Some(v) => out.push_str(&v),
            // Unknown: keep what was written. `%%` keeps both, as the second
            // `%` is scanned again.
            None if used == 1 => out.push_str(&marker[..1]),
            None => out.push_str(&marker[..used]),
        }
        rest = &marker[used..];
    }
    out.push_str(rest);
    out
}

fn parse(list: &str, include: bool, lookup: &impl Fn(&str) -> Option<String>, out: &mut Vec<Rule>) {
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        // Expansion comes first, so `%HOME%/src?` is a single-folder entry.
        let line = expand(line, lookup);
        let line = line.as_str();
        let (body, recursive) = match line.strip_suffix('?') {
            Some(b) => (b, false),
            None => (line.trim_end_matches('*'), true),
        };
        out.push(Rule {
            path: normalize(body),
            recursive,
            include,
        });
    }
}

impl PathFilter {
    /// The filter for the `OverlayIncludeList` and `OverlayExcludeList`
    /// values, with environment variables expanded from the process environment.
    pub fn new(include: &str, exclude: &str) -> Self {
        Self::with_env(include, exclude, |name| std::env::var(name).ok())
    }

    /// [`PathFilter::new`] with the variables looked up by `lookup`.
    pub fn with_env(include: &str, exclude: &str, lookup: impl Fn(&str) -> Option<String>) -> Self {
        let mut rules = Vec::new();
        parse(include, true, &lookup, &mut rules);
        parse(exclude, false, &lookup, &mut rules);
        PathFilter { rules }
    }

    /// Whether overlays may be shown for `path` (no matching rule = allowed).
    pub fn is_allowed(&self, path: &Path) -> bool {
        let p = normalize(&path.to_string_lossy());
        self.rules
            .iter()
            .filter(|r| p == r.path || (r.recursive && p.starts_with(&format!("{}/", r.path))))
            .max_by_key(|r| (r.path.len(), !r.recursive, r.include))
            .is_none_or(|r| r.include)
    }
}

/// `NoContextPaths`: trailing `*` = prefix match, trailing separator = that
/// folder and everything below, otherwise exact; case-insensitive.
pub fn is_no_context_path(list: &str, path: &Path) -> bool {
    let p = path.to_string_lossy().replace('\\', "/").to_lowercase();
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .any(|entry| {
            let e = entry.replace('\\', "/").to_lowercase();
            if let Some(prefix) = e.strip_suffix('*') {
                p.starts_with(prefix)
            } else if let Some(dir) = e.strip_suffix('/') {
                p == dir || p.starts_with(&format!("{dir}/"))
            } else {
                p == e
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specificity_rules() {
        let f = PathFilter::new("/w/keep\n/w/only?", "/w\n/w/keep/drop*");
        assert!(!f.is_allowed(Path::new("/w/x")));
        assert!(f.is_allowed(Path::new("/w/keep/a")));
        assert!(!f.is_allowed(Path::new("/w/keep/drop/b")));
        assert!(f.is_allowed(Path::new("/w/only")));
        assert!(!f.is_allowed(Path::new("/w/only/child")));
        assert!(f.is_allowed(Path::new("/elsewhere")));
    }

    fn env(name: &str) -> Option<String> {
        (name == "W").then(|| "/w".to_owned())
    }

    #[test]
    fn lists_expand_environment_variables() {
        let f = PathFilter::with_env("%W%/keep\n%W%/only?", "%W%\n%NOPE%/x", env);
        assert!(!f.is_allowed(Path::new("/w/x")));
        assert!(f.is_allowed(Path::new("/w/keep/a")));
        assert!(f.is_allowed(Path::new("/w/only")));
        assert!(!f.is_allowed(Path::new("/w/only/child")));
        // An unknown variable stays as written.
        assert!(!f.is_allowed(Path::new("%NOPE%/x")));
        assert_eq!(expand("100%% %W", &env), "100%% %W");
        assert_eq!(expand("a$", &env), "a$");
        if cfg!(windows) {
            assert_eq!(expand("$W/${W}", &env), "$W/${W}");
        } else {
            let f = PathFilter::with_env("$W/keep\n${W}/only?", "/w", env);
            assert!(f.is_allowed(Path::new("/w/keep/a")));
            assert!(f.is_allowed(Path::new("/w/only")));
            assert!(!f.is_allowed(Path::new("/w/only/child")));
            assert_eq!(expand("$NOPE/${NOPE}/$1/${W", &env), "$NOPE/${NOPE}/$1/${W");
            assert_eq!(expand("$W_x/$W.x", &env), "$W_x//w.x");
        }
    }

    #[test]
    fn no_context_paths() {
        let list = "/tmp/x*\n/data/\n/exact";
        assert!(is_no_context_path(list, Path::new("/tmp/xyz")));
        assert!(is_no_context_path(list, Path::new("/data/a/b")));
        assert!(is_no_context_path(list, Path::new("/EXACT")));
        assert!(!is_no_context_path(list, Path::new("/exact/sub")));
    }
}
