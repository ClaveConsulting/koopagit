//! Every key a Settings page saves is read somewhere in KoopaGit, or its row
//! is marked "not available" (docs/divergences.md, "Options KoopaGit does not
//! use"). A key whose reader belongs to another open item is listed in
//! [`OTHER_ITEMS`]; the test fails once it is read, so the list shrinks.

use std::path::{Path, PathBuf};

use koopagit_dialogs::settings::pages::{self, ADVANCED, Env, Store};

/// Keys read by a name built at run time: the key prefix and the file that
/// builds the name from it.
const BUILT_NAMES: &[(&str, &str)] =
    &[(r"Colors\BranchLine", "crates/koopagit-dialogs/src/log.rs")];

/// Keys that no KoopaGit source reads by name, and who uses them.
const READ_ELSEWHERE: &[(&str, &str)] = &[
    ("core.autocrlf", "git"),
    ("core.safecrlf", "git"),
    ("core.quotepath", "git"),
    (pages::PROXY_ENABLED, "Settings Apply writes http.proxy"),
    (pages::PROXY_HOST, "Settings Apply writes http.proxy"),
    (pages::PROXY_PORT, "Settings Apply writes http.proxy"),
    (pages::PROXY_USER, "Settings Apply writes http.proxy"),
    (pages::PROXY_PASSWORD, "Settings Apply writes http.proxy"),
    (pages::SSH_CLIENT, "Settings Apply writes core.sshCommand"),
];

/// Keys whose reader belongs to another open item, with the area.
const OTHER_ITEMS: &[(&str, &str)] = &[
    ("LanguageID", "LanguageID"),
    ("EnableDragContextMenu", "EnableDragContextMenu"),
    ("LogFontName", "Dialogs 1 log display options"),
    ("LogFontSize", "Dialogs 1 log display options"),
    ("LogDateFormat", "Dialogs 1 log display options"),
    ("AsteriskLogPrefix", "Dialogs 1 log display options"),
    ("UseSystemLocaleForDates", "Dialogs 1 log display options"),
    ("AbbreviateRenamings", "Dialogs 1 log display options"),
    ("SymbolizeRefNames", "Dialogs 1 log display options"),
    ("EnableLogCache", "Dialogs 1 log display options"),
    ("EnableGravatar", "Dialogs 1 log display options"),
    ("GravatarUrl", "Dialogs 1 log display options"),
    (
        "DrawTagsBranchesOnRightSide",
        "Dialogs 1 log display options",
    ),
    (
        "FullCommitMessageOnLogLine",
        "Dialogs 1 log display options",
    ),
    ("ShowBranchRevisionNumber", "Dialogs 1 log display options"),
    ("ShowDescribe", "Dialogs 1 log display options"),
    ("DescribeStrategy", "Dialogs 1 log display options"),
    ("DescribeAbbreviatedSize", "Dialogs 1 log display options"),
    ("DescribeAlwaysLong", "Dialogs 1 log display options"),
    (
        "DescribeOnlyFollowFirstParent",
        "Dialogs 1 log display options",
    ),
    ("ShowGitexeTimings", "ShowGitexeTimings"),
    ("UseMailmap", "UseMailmap"),
    (
        "tgit.logwidthmarker",
        "Dialogs 3 commit border line (not in this item's list)",
    ),
    (r"Colors\Conflict", "Colors 1 colours"),
    (r"Colors\Added", "Colors 1 colours"),
    (r"Colors\Deleted", "Colors 1 colours"),
    (r"Colors\Merged", "Colors 1 colours"),
    (r"Colors\Modified", "Colors 1 colours"),
    (r"Colors\Renamed", "Colors 1 colours"),
    (r"Colors\NoteNode", "Colors 1 colours"),
    (r"Colors\OtherRef", "Colors 1 colours"),
    (
        r"TortoiseProc\Graph\RevGraphUseLocalForCur",
        "Colors 1 revision graph option",
    ),
    ("DarkTheme", "DarkTheme"),
    (r"Colors\CurrentBranch", "Colors 2 colours"),
    (r"Colors\LocalBranch", "Colors 2 colours"),
    (r"Colors\RemoteBranch", "Colors 2 colours"),
    (r"Colors\Tag", "Colors 2 colours"),
    (r"Colors\FilterMatch", "Colors 2 colours"),
    ("DiffViewer", "unified-diff viewer settings"),
    ("BlameNewColor", "TortoiseGitBlame options"),
    ("BlameOldColor", "TortoiseGitBlame options"),
    ("BlameTabSize", "TortoiseGitBlame options"),
    (
        r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLines",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersWithinFile",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\DetectMovedOrCopiedLinesNumCharactersFromFiles",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\IgnoreWhitespace",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\OnlyFirstParent",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\ShowCompleteLog",
        "TortoiseGitBlame options",
    ),
    (
        r"TortoiseGitBlame\Workspace\FollowRenames",
        "TortoiseGitBlame options",
    ),
    ("UDiffForeCommandColor", "TortoiseGitUDiff options"),
    ("UDiffBackCommandColor", "TortoiseGitUDiff options"),
    ("UDiffForePositionColor", "TortoiseGitUDiff options"),
    ("UDiffBackPositionColor", "TortoiseGitUDiff options"),
    ("UDiffForeHeaderColor", "TortoiseGitUDiff options"),
    ("UDiffBackHeaderColor", "TortoiseGitUDiff options"),
    ("UDiffForeCommentColor", "TortoiseGitUDiff options"),
    ("UDiffBackCommentColor", "TortoiseGitUDiff options"),
    ("UDiffForeAddedColor", "TortoiseGitUDiff options"),
    ("UDiffBackAddedColor", "TortoiseGitUDiff options"),
    ("UDiffForeRemovedColor", "TortoiseGitUDiff options"),
    ("UDiffBackRemovedColor", "TortoiseGitUDiff options"),
    ("UDiffTabSize", "TortoiseGitUDiff options"),
    (
        "bugtraq.provideruuid",
        "bugtraq.provider* (Issue Tracker Integration)",
    ),
    (
        "bugtraq.provideruuid64",
        "bugtraq.provider* (Issue Tracker Integration)",
    ),
    (
        "bugtraq.providerparams",
        "bugtraq.provider* (Issue Tracker Integration)",
    ),
];

/// One key a page saves: where it shows and whether its row is unavailable.
struct Saved {
    page: &'static str,
    label: String,
    key: &'static str,
    marked: bool,
}

fn saved_keys() -> Vec<Saved> {
    let mut out: Vec<Saved> = Vec::new();
    for in_repo in [false, true] {
        for is_windows in [false, true] {
            let env = Env {
                in_repo,
                is_windows,
                ..Default::default()
            };
            for page in pages::pages(&env) {
                for opt in &page.options {
                    let key = match opt.store {
                        Store::Reg(k, _)
                        | Store::Git(k)
                        | Store::ProgMode(k)
                        | Store::ProgPath(k) => k,
                        _ => continue,
                    };
                    if out.iter().any(|s| s.key == key && s.page == page.id) {
                        continue;
                    }
                    out.push(Saved {
                        page: page.id,
                        label: opt.label.clone(),
                        key,
                        marked: opt.unavailable,
                    });
                }
            }
        }
    }
    for e in ADVANCED {
        out.push(Saved {
            page: "advanced",
            label: e.name.to_owned(),
            key: e.name,
            marked: !e.read,
        });
    }
    out
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walk(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name();
        if p.is_dir() {
            // Build output is not source.
            if name != "target" && name != "settings" && name != "tests" {
                walk(&p, exts, out);
            }
        } else if p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| exts.contains(&x))
        {
            out.push(p);
        }
    }
}

/// The workspace's source text, each file cut at its first `#[cfg(test)]`
/// module. A `#[cfg(test)]` on a single item (a constant, a function) does
/// not cut the file: real readers follow it in several files.
fn sources() -> Vec<(PathBuf, String)> {
    let root = workspace();
    let mut files = Vec::new();
    walk(&root.join("crates"), &["rs"], &mut files);
    walk(&root.join("integrations"), &["py", "swift"], &mut files);
    files
        .into_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let end = text
                .lines()
                .scan(0, |at, l| {
                    let start = *at;
                    *at += l.len() + 1;
                    Some((start, l))
                })
                .collect::<Vec<_>>()
                .windows(2)
                .find(|w| {
                    let next = w[1].1.trim_start();
                    w[0].1.trim_start().starts_with("#[cfg(test)]")
                        && (next.starts_with("mod ") || next.contains(" mod "))
                })
                .map_or(text.len(), |w| w[0].0);
            let rel = p.strip_prefix(&root).unwrap_or(&p).to_path_buf();
            Some((rel, text[..end].to_owned()))
        })
        .collect()
}

/// The ways a source file spells `s` as a string literal.
fn literals(s: &str) -> [String; 3] {
    let escaped = s.replace('\\', "\\\\");
    [
        format!("\"{escaped}\""),
        format!("r\"{s}\""),
        format!("'{escaped}'"),
    ]
}

/// The key's exact literal appears in a source file.
fn read_literally(key: &str, sources: &[(PathBuf, String)]) -> bool {
    let lits = literals(key);
    sources
        .iter()
        .any(|(_, text)| lits.iter().any(|l| text.contains(l.as_str())))
}

/// The key starts with a [`BUILT_NAMES`] prefix that its file holds.
fn read_by_built_name(key: &str, sources: &[(PathBuf, String)]) -> bool {
    BUILT_NAMES.iter().any(|(prefix, file)| {
        key.starts_with(prefix)
            && sources.iter().any(|(p, text)| {
                p == Path::new(file) && {
                    let escaped = prefix.replace('\\', "\\\\");
                    text.contains(&format!("\"{escaped}")) || text.contains(&format!("r\"{prefix}"))
                }
            })
    })
}

#[test]
fn every_saved_key_has_a_reader_or_is_marked() {
    let sources = sources();
    assert!(
        sources.len() > 50,
        "found only {} source files",
        sources.len()
    );
    let mut failures = Vec::new();
    for s in saved_keys() {
        let read = read_literally(s.key, &sources) || read_by_built_name(s.key, &sources);
        if READ_ELSEWHERE.iter().any(|(k, _)| *k == s.key) {
            continue;
        }
        let other = OTHER_ITEMS.iter().find(|(k, _)| *k == s.key);
        match (s.marked, read, other) {
            (true, _, _) => {}
            (false, true, Some((_, area))) => failures.push(format!(
                "{}: \"{}\" ({}) is read now: remove it from OTHER_ITEMS ({area})",
                s.page, s.label, s.key
            )),
            (false, true, None) | (false, false, Some(_)) => {}
            (false, false, None) => failures.push(format!(
                "{}: \"{}\" ({}) has no reader and is not marked unavailable",
                s.page, s.label, s.key
            )),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn the_tables_name_real_keys() {
    let keys: Vec<&str> = saved_keys().iter().map(|s| s.key).collect();
    for (k, _) in OTHER_ITEMS.iter().chain(READ_ELSEWHERE) {
        assert!(keys.contains(k), "{k} is not saved by any page");
    }
    let sources = sources();
    for (prefix, file) in BUILT_NAMES {
        assert!(
            keys.iter().any(|k| k.starts_with(prefix)),
            "no saved key starts with {prefix}"
        );
        assert!(
            sources.iter().any(|(p, _)| p == Path::new(file)),
            "{file} is not a source file"
        );
    }
}
