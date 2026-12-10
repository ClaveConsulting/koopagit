//! Native file and folder pickers (`rfd`), for "Save revision to...",
//! "Export selection to...", Clone/Export "Browse..." buttons, and the
//! Log / Browse References picker processes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use koopagit_core::launcher::Invocation;

/// Asks for a folder. `start` is the initially shown directory.
pub fn folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(title);
    if let Some(s) = start {
        d = d.set_directory(s);
    }
    d.pick_folder()
}

/// Asks for a file to open; `filters` are `(name, extensions)` pairs.
pub fn open_file(
    title: &str,
    start: Option<&Path>,
    filters: &[(&str, &[&str])],
) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(title);
    if let Some(s) = start {
        d = d.set_directory(s);
    }
    for (name, exts) in filters {
        d = d.add_filter(*name, exts);
    }
    d.pick_file()
}

/// Asks for several files to open.
pub fn open_files(title: &str, start: Option<&Path>, filters: &[(&str, &[&str])]) -> Vec<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(title);
    if let Some(s) = start {
        d = d.set_directory(s);
    }
    for (name, exts) in filters {
        d = d.add_filter(*name, exts);
    }
    d.pick_files().unwrap_or_default()
}

/// Asks where to save a file, proposing `file_name` in `start`; `filters`
/// are `(name, extensions)` pairs, none for any file.
pub fn save_file(
    title: &str,
    start: Option<&Path>,
    file_name: &str,
    filters: &[(&str, &[&str])],
) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(file_name);
    if let Some(s) = start {
        d = d.set_directory(s);
    }
    for (name, exts) in filters {
        d = d.add_filter(*name, exts);
    }
    d.save_file()
}

/// Runs a picker dialog (`inv` plus `/outfile:<tmp>`, e.g. the Log or Browse
/// References) as its own process without blocking the caller's dialog —
/// upstream opens them modally in-process. When the user picks something,
/// `done` gets the first line written to the file, on the UI thread.
pub fn launcher_picker(inv: Invocation, done: impl FnOnce(String) + Send + 'static) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let out = std::env::temp_dir().join(format!(
        "koopagit-pick-{}-{}-{}.txt",
        std::process::id(),
        crate::format::now(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let inv = inv.with("outfile", out.as_os_str());
    let exe = std::env::current_exe().unwrap_or_else(|_| "koopagit-proc".into());
    std::thread::spawn(move || {
        let status = std::process::Command::new(exe).args(inv.to_args()).status();
        let picked = std::fs::read_to_string(&out).unwrap_or_default();
        let _ = std::fs::remove_file(&out);
        let line = picked.lines().next().unwrap_or_default().trim().to_owned();
        if status.is_ok() && !line.is_empty() {
            let _ = slint::invoke_from_event_loop(move || done(line));
        }
    });
}

/// What `CBrowseRefsDlg::PickRefForCombo` puts into a combo: a local branch
/// by its short name, any other ref with `refs/` removed (`StripRefName`).
/// A SHA-1 from the Log or RefLog stays as it is.
pub fn combo_text(full: &str) -> String {
    crate::menus::refbrowse::strip_ref_name(full).to_owned()
}

/// `refs/remotes/<remote>/<branch>` split at the first `/` after
/// `refs/remotes/`. Anything else returns `None`.
pub fn split_remote_ref(full: &str) -> Option<(String, String)> {
    let (remote, branch) = full.strip_prefix("refs/remotes/")?.split_once('/')?;
    if remote.is_empty() || branch.is_empty() {
        return None;
    }
    Some((remote.to_owned(), branch.to_owned()))
}

/// The index of `text` in `items`, after appending it when it is missing.
pub fn select_or_add(items: &mut Vec<String>, text: &str) -> usize {
    match items.iter().position(|i| i == text) {
        Some(i) => i,
        None => {
            items.push(text.to_owned());
            items.len() - 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_text_strips_refs() {
        assert_eq!(combo_text("refs/heads/a/b"), "a/b");
        assert_eq!(combo_text("refs/remotes/o/m"), "remotes/o/m");
        assert_eq!(combo_text("refs/tags/v1"), "tags/v1");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(combo_text(sha), sha);
    }

    #[test]
    fn split_remote_ref_splits_at_the_first_slash() {
        assert_eq!(
            split_remote_ref("refs/remotes/origin/feature/x"),
            Some(("origin".into(), "feature/x".into()))
        );
        assert_eq!(split_remote_ref("refs/heads/x"), None);
        assert_eq!(split_remote_ref("refs/remotes/origin"), None);
        assert_eq!(split_remote_ref("refs/remotes/origin/"), None);
    }

    #[test]
    fn select_or_add_appends_a_missing_entry() {
        let mut items = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(select_or_add(&mut items, "b"), 1);
        assert_eq!(items, ["a", "b"]);
        assert_eq!(select_or_add(&mut items, "c"), 2);
        assert_eq!(items, ["a", "b", "c"]);
    }
}
