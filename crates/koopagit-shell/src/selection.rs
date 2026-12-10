//! `CShellExt::Initialize`: compute `ITEMIS_*` flags for a file-manager selection.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::repo::is_tree_dir;
use koopagit_core::status::WcStatus;

use crate::flags::*;
use crate::menu::Selection;

/// A repository found for one side of a query. The submodule check runs at
/// most once, whichever of the flags and the repository info asks first.
struct Found {
    repo: Repo,
    submodule: OnceCell<bool>,
}

impl Found {
    fn new(repo: Repo) -> Self {
        Found {
            repo,
            submodule: OnceCell::new(),
        }
    }

    fn is_submodule(&self) -> bool {
        *self.submodule.get_or_init(|| is_submodule_root(&self.repo))
    }
}

/// `GetAdminDirMask`: flags derived from the repository state around `path`.
fn admin_dir_mask(path: &Path, is_dir: bool, found: &Found) -> ItemFlags {
    let repo = &found.repo;
    let mut mask = INGIT | INVERSIONEDFOLDER;
    if is_dir {
        mask |= FOLDERINGIT;
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        if canonical == repo.workdir() {
            mask |= WCROOT;
            if found.is_submodule() {
                mask |= SUBMODULE;
            }
        }
    }
    let common = repo.common_dir();
    if repo.has_stash() {
        mask |= STASH;
    }
    if common.join("svn").join(".metadata").exists() {
        mask |= GITSVN;
    }
    if repo.git_dir().join("BISECT_START").exists() {
        mask |= BISECT;
    }
    if repo.git_dir().join("MERGE_HEAD").exists() {
        mask |= MERGEACTIVE;
    }
    if repo.workdir().join(".gitmodules").exists() {
        mask |= SUBMODULECONTAINER;
    }
    mask
}

/// The work tree is a submodule if the enclosing repository's `.gitmodules`
/// lists it as a `path`. The enclosing work tree is searched for, not opened.
fn is_submodule_root(repo: &Repo) -> bool {
    let Some(outer) = repo.workdir().parent().and_then(Repo::locate_work_tree) else {
        return false;
    };
    let Ok(rel) = repo.workdir().strip_prefix(&outer) else {
        return false;
    };
    let rel: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    let rel = rel.join("/");
    std::fs::read_to_string(outer.join(".gitmodules")).is_ok_and(|text| {
        text.lines().any(|l| {
            l.trim()
                .strip_prefix("path")
                .and_then(|r| r.trim_start().strip_prefix('='))
                .is_some_and(|v| v.trim() == rel)
        })
    })
}

/// Whether the folder `dir` lies in `repo`'s work tree, so a search from it
/// would find `repo`: it is under the work tree and no folder between them has
/// a `.git` entry of its own.
fn in_same_work_tree(dir: &Path, repo: &Repo) -> bool {
    let Ok(canonical) = dir.canonicalize() else {
        return false;
    };
    let Ok(rel) = canonical.strip_prefix(repo.workdir()) else {
        return false;
    };
    canonical
        .ancestors()
        .take(rel.components().count())
        .all(|d| !d.join(".git").exists())
}

fn status_flags(status: WcStatus) -> ItemFlags {
    match status {
        WcStatus::Ignored => IGNORED,
        WcStatus::Normal => NORMAL,
        WcStatus::Conflicted => CONFLICTED,
        WcStatus::Added => ADDED,
        WcStatus::Deleted => DELETED,
        _ => 0,
    }
}

fn not_versioned(status: WcStatus) -> bool {
    matches!(
        status,
        WcStatus::Unversioned | WcStatus::Ignored | WcStatus::None
    )
}

fn is_inside_git_dir(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == ".git")
}

/// `.git` exists but the repository is not usable (TortoiseGit's "Inaccessible").
/// Called only after the search for a repository from `dir` failed.
fn inaccessible(dir: &Path) -> bool {
    dir.join(".git").exists() && !Repo::is_bare_repo(dir)
}

/// What the file manager reports beside the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalyseOptions {
    /// Shift was held as the menu opened.
    pub extended: bool,
    /// The clipboard holds TortoiseGit's patch format (`TGIT_UNIFIEDDIFF`).
    pub patch_in_clipboard: bool,
    /// The clipboard holds copied files (`CF_HDROP`).
    pub paths_in_clipboard: bool,
    /// `SimpleContext`: a selected folder gets no status lookup.
    pub simple_context: bool,
}

/// Flags and paths for a selection. `items` are the selected files/folders;
/// `background` is the folder whose empty area was clicked (or the drop target).
pub fn analyse(items: &[PathBuf], background: Option<&Path>, opts: AnalyseOptions) -> Selection {
    let items: Vec<PathBuf> = items
        .iter()
        .filter(|p| !is_inside_git_dir(p))
        .cloned()
        .collect();
    let mut sel = Selection {
        items: items.clone(),
        ..Default::default()
    };
    let mut flags: ItemFlags = 0;

    if items.iter().any(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("diff") || e.eq_ignore_ascii_case("patch"))
    }) {
        flags |= PATCHFILE;
    }

    // Status is looked up for the first item only (upstream behaviour).
    let mut first_found: Option<Found> = None;
    if let Some(first) = items.first() {
        if Repo::is_bare_repo(first) {
            flags = BAREREPO | (flags & PATCHFILE);
        } else {
            let is_dir = is_tree_dir(first);
            if let Ok(repo) = Repo::discover(first) {
                let found = Found::new(repo);
                // Sets INVERSIONEDFOLDER: the parent lies in this work tree, or
                // for a work-tree root, the search runs in the submodule check.
                flags |= admin_dir_mask(first, is_dir, &found);
                // `SimpleContext`: a folder inside a work tree counts as
                // normal without asking for its status.
                let status = if is_dir && opts.simple_context {
                    Ok(WcStatus::Normal)
                } else if is_dir {
                    found.repo.folder_status(first)
                } else {
                    found.repo.path_status(first)
                }
                .unwrap_or(WcStatus::None);
                if not_versioned(status) {
                    flags &= !INGIT;
                }
                flags |= status_flags(status);
                if is_dir && !not_versioned(status) {
                    flags |= FOLDERINGIT;
                }
                fill_repo_info(&mut sel, &found);
                first_found = Some(found);
            } else if is_dir {
                // A file's search started at its parent, so its parent is in no
                // work tree either. A folder's parent may be (a broken `.git`).
                if first.parent().and_then(Repo::locate_work_tree).is_some() {
                    flags |= INVERSIONEDFOLDER;
                } else if inaccessible(first) {
                    flags |= INACCESSIBLE;
                }
            }
            if is_dir {
                flags |= FOLDER;
            }
        }
    }

    if let Some(folder) = background {
        let mut folder_flags = FOLDER;
        if Repo::is_bare_repo(folder) {
            folder_flags = BAREREPO;
        } else {
            let discovered;
            let found = match first_found
                .as_ref()
                .filter(|f| in_same_work_tree(folder, &f.repo))
            {
                Some(found) => Some(found),
                None => {
                    discovered = Repo::discover(folder).ok().map(Found::new);
                    discovered.as_ref()
                }
            };
            if let Some(found) = found {
                folder_flags |= admin_dir_mask(folder, is_tree_dir(folder), found);
                let status = found.repo.folder_status(folder).unwrap_or(WcStatus::None);
                folder_flags |= status_flags(status);
                if sel.branch.is_none() && sel.head_id.is_none() {
                    fill_repo_info(&mut sel, found);
                }
            } else if inaccessible(folder) {
                folder_flags |= INACCESSIBLE;
            }
        }
        if items.is_empty() {
            flags |= ONLYONE;
        }
        // Upstream ORs the folder's flags into the item flags, so a background
        // click inside a work tree always has INGIT set.
        flags |= folder_flags;
        sel.folder = Some(folder.to_owned());
    }

    match items.len() {
        2 => flags |= TWO,
        1 => {
            flags |= ONLYONE;
            if is_tree_dir(&items[0]) {
                sel.folder = Some(items[0].clone());
            }
        }
        _ => {}
    }
    if sel.folder.is_none() {
        sel.folder = items.first().and_then(|p| p.parent()).map(Path::to_owned);
    }
    if opts.extended {
        flags |= EXTENDED;
    }
    // `Initialize`: the patch format counts only for selected items; copied
    // files count for a background click too.
    if opts.patch_in_clipboard && !items.is_empty() {
        flags |= PATCHINCLIPBOARD;
    }
    if opts.paths_in_clipboard {
        flags |= PATHINCLIPBOARD;
    }
    sel.flags = flags;
    sel
}

fn fill_repo_info(sel: &mut Selection, found: &Found) {
    let repo = &found.repo;
    sel.branch = repo.current_branch().ok().flatten();
    sel.head_id = repo.head_id().ok().flatten();
    sel.is_submodule = found.is_submodule();
    sel.has_lfs = repo.git_dir().join("lfs").exists() || repo.common_dir().join("lfs").exists();
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::git_cli::Git;

    const EXT: AnalyseOptions = AnalyseOptions {
        extended: true,
        patch_in_clipboard: false,
        paths_in_clipboard: false,
        simple_context: false,
    };

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "i"]).unwrap();
        dir
    }

    #[test]
    fn background_of_work_tree_root() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        let sel = analyse(&[], Some(&root), AnalyseOptions::default());
        for f in [INGIT, FOLDER, FOLDERINGIT, WCROOT, ONLYONE, NORMAL] {
            assert_ne!(sel.flags & f, 0, "flag {f:#x} missing in {:#x}", sel.flags);
        }
        assert_eq!(sel.branch.as_deref(), Some("main"));
    }

    #[test]
    fn untracked_and_conflict_free_file() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("new.patch"), "").unwrap();
        let sel = analyse(&[root.join("new.patch")], None, EXT);
        assert_eq!(sel.flags & INGIT, 0);
        for f in [INVERSIONEDFOLDER, PATCHFILE, ONLYONE, EXTENDED] {
            assert_ne!(sel.flags & f, 0, "flag {f:#x} missing");
        }
        let tracked = analyse(
            &[root.join("a.txt"), root.join("new.patch")],
            None,
            AnalyseOptions::default(),
        );
        assert_ne!(tracked.flags & (INGIT | NORMAL | TWO), 0);
        assert_eq!(tracked.flags & ONLYONE, 0);
    }

    #[test]
    fn clipboard_flags() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let both = AnalyseOptions {
            patch_in_clipboard: true,
            paths_in_clipboard: true,
            ..Default::default()
        };
        let items = analyse(std::slice::from_ref(&file), None, both).flags;
        assert_eq!(
            items & (PATCHINCLIPBOARD | PATHINCLIPBOARD),
            PATCHINCLIPBOARD | PATHINCLIPBOARD
        );
        // A background click gets the copied files, not the patch.
        let background = analyse(&[], Some(dir.path()), both).flags;
        assert_eq!(
            background & (PATCHINCLIPBOARD | PATHINCLIPBOARD),
            PATHINCLIPBOARD
        );
        let none = analyse(std::slice::from_ref(&file), None, AnalyseOptions::default()).flags;
        assert_eq!(none & (PATCHINCLIPBOARD | PATHINCLIPBOARD), 0);
    }

    #[test]
    fn simple_context_skips_a_selected_folders_status() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("u")).unwrap();
        std::fs::write(root.join("u/f"), "").unwrap();
        let simple = AnalyseOptions {
            simple_context: true,
            ..Default::default()
        };
        let flags = analyse(&[root.join("u")], None, simple).flags;
        assert_eq!(
            flags & (INGIT | NORMAL | FOLDERINGIT),
            INGIT | NORMAL | FOLDERINGIT,
            "{flags:#x}"
        );
        // Without it the folder is not versioned (FOLDERINGIT comes from the
        // admin-dir mask either way).
        let flags = analyse(&[root.join("u")], None, AnalyseOptions::default()).flags;
        assert_eq!(flags & (INGIT | NORMAL), 0, "{flags:#x}");
        // A file still gets its status.
        std::fs::write(root.join("new.txt"), "").unwrap();
        let flags = analyse(&[root.join("new.txt")], None, simple).flags;
        assert_eq!(flags & (INGIT | NORMAL), 0, "{flags:#x}");
        // The setting reaches the analysis through query_menu.
        let mut settings = koopagit_core::settings::Settings::default();
        settings.set(koopagit_core::settings::keys::SIMPLE_CONTEXT, 1u32);
        let menu =
            crate::actions::query_menu(&[root.join("u")], None, Default::default(), &settings);
        let json = crate::actions::menu_json(&menu);
        assert!(!json.contains("Add to ignore list"), "{json}");
    }

    #[test]
    fn plain_folder_outside_repo() {
        let dir = tempfile::tempdir().unwrap();
        let sel = analyse(&[], Some(dir.path()), AnalyseOptions::default());
        assert_eq!(sel.flags, FOLDER | ONLYONE);
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        assert_ne!(
            analyse(&[], Some(dir.path()), AnalyseOptions::default()).flags & INACCESSIBLE,
            0
        );
    }

    #[test]
    fn folder_status_comes_from_the_index() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        let git = Git::new(&root);
        std::fs::write(root.join(".gitignore"), "ign/\n").unwrap();
        std::fs::create_dir(root.join("c")).unwrap();
        std::fs::write(root.join("c/x.txt"), "base").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "base"]).unwrap();
        git.run(["checkout", "-qb", "other"]).unwrap();
        std::fs::write(root.join("c/x.txt"), "other").unwrap();
        git.run(["commit", "-qam", "other"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(root.join("c/x.txt"), "main").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(!git.output(["merge", "other"]).unwrap().success());

        std::fs::create_dir(root.join("added")).unwrap();
        std::fs::write(root.join("added/n.txt"), "n").unwrap();
        git.run(["add", "added/n.txt"]).unwrap();
        std::fs::create_dir(root.join("u")).unwrap();
        std::fs::write(root.join("u/f"), "").unwrap();
        std::fs::create_dir(root.join("ign")).unwrap();
        std::fs::write(root.join("ign/f"), "").unwrap();

        let added = analyse(&[root.join("added")], None, AnalyseOptions::default()).flags;
        assert_ne!(added & NORMAL, 0, "{added:#x}");
        assert_eq!(added & ADDED, 0, "{added:#x}");

        let conflicted = analyse(&[root.join("c")], None, AnalyseOptions::default()).flags;
        assert_ne!(conflicted & CONFLICTED, 0, "{conflicted:#x}");
        let background = analyse(&[], Some(&root.join("c")), AnalyseOptions::default()).flags;
        assert_ne!(background & CONFLICTED, 0, "{background:#x}");
        let root_flags = analyse(&[], Some(&root), AnalyseOptions::default()).flags;
        assert_ne!(root_flags & CONFLICTED, 0, "{root_flags:#x}");

        let untracked = analyse(&[root.join("u")], None, AnalyseOptions::default()).flags;
        assert_eq!(untracked & INGIT, 0, "{untracked:#x}");
        assert_ne!(untracked & (FOLDER | INVERSIONEDFOLDER), 0);

        let ignored = analyse(&[root.join("ign")], None, AnalyseOptions::default()).flags;
        assert_ne!(ignored & IGNORED, 0, "{ignored:#x}");
        assert_eq!(ignored & INGIT, 0, "{ignored:#x}");
    }

    #[test]
    fn submodule_and_nested_background() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        let inner = tempfile::tempdir().unwrap();
        let inner_root = inner.path().canonicalize().unwrap();
        let git = Git::new(&inner_root);
        git.run(["init", "-q", "-b", "main"]).unwrap();
        git.run(["config", "user.name", "T"]).unwrap();
        git.run(["config", "user.email", "t@e"]).unwrap();
        std::fs::write(inner_root.join("i.txt"), "i").unwrap();
        git.run(["add", "."]).unwrap();
        git.run(["commit", "-qm", "i"]).unwrap();
        // The URL uses the plain temp path: on Windows `canonicalize` gives a
        // `\\?\C:\...` path, which git reads as a host name and cannot clone.
        Git::new(&root)
            .run([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                &inner.path().to_string_lossy(),
                "sub",
            ])
            .unwrap();
        let sub = root.join("sub");

        // The submodule root as the item, its superproject as the background.
        let sel = analyse(
            std::slice::from_ref(&sub),
            Some(&root),
            AnalyseOptions::default(),
        );
        assert!(sel.is_submodule);
        for f in [SUBMODULE, WCROOT, SUBMODULECONTAINER, INGIT] {
            assert_ne!(sel.flags & f, 0, "flag {f:#x} missing in {:#x}", sel.flags);
        }
        // A file in the superproject: not a submodule.
        let sel = analyse(
            &[root.join("a.txt")],
            Some(&root),
            AnalyseOptions::default(),
        );
        assert!(!sel.is_submodule);
        assert_eq!(sel.flags & SUBMODULE, 0);
        // A file inside the submodule with the submodule as background.
        let sel = analyse(&[sub.join("i.txt")], Some(&sub), AnalyseOptions::default());
        assert!(sel.is_submodule);
        assert_ne!(sel.flags & (SUBMODULE | WCROOT), 0);
    }

    #[test]
    fn an_empty_folder_is_not_versioned() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("empty")).unwrap();
        let sel = analyse(&[root.join("empty")], None, AnalyseOptions::default());
        assert_eq!(sel.flags & (INGIT | NORMAL), 0, "{:#x}", sel.flags);
        assert_ne!(sel.flags & (FOLDER | FOLDERINGIT), 0, "{:#x}", sel.flags);
        assert_eq!(sel.flags & (FOLDER | FOLDERINGIT), FOLDER | FOLDERINGIT);

        let settings = koopagit_core::settings::Settings::default();
        let menu =
            crate::actions::query_menu(&[root.join("empty")], None, Default::default(), &settings);
        let json = crate::actions::menu_json(&menu);
        assert!(json.contains("Add to ignore list"), "{json}");
        assert!(json.contains("Add..."), "{json}");
        // A folder with tracked files has no such entry.
        std::fs::create_dir(root.join("tracked")).unwrap();
        std::fs::write(root.join("tracked/f"), "f").unwrap();
        Git::new(&root).run(["add", "."]).unwrap();
        let menu = crate::actions::query_menu(
            &[root.join("tracked")],
            None,
            Default::default(),
            &settings,
        );
        assert!(!crate::actions::menu_json(&menu).contains("Add to ignore list"));
    }

    #[test]
    fn a_nonexistent_file_is_not_versioned() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        let flags = analyse(&[root.join("missing.txt")], None, AnalyseOptions::default()).flags;
        assert_eq!(flags & (INGIT | NORMAL), 0, "{flags:#x}");
        assert_ne!(flags & INVERSIONEDFOLDER, 0, "{flags:#x}");
    }

    #[test]
    fn a_failed_status_gives_no_status() {
        let dir = repo();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/f"), "f").unwrap();
        Git::new(&root).run(["add", "."]).unwrap();
        std::fs::write(root.join(".git/index"), b"these bytes are not an index").unwrap();

        let file = analyse(&[root.join("a.txt")], None, AnalyseOptions::default()).flags;
        assert_eq!(file & (INGIT | NORMAL), 0, "{file:#x}");
        let folder = analyse(&[root.join("sub")], None, AnalyseOptions::default()).flags;
        assert_eq!(folder & (INGIT | NORMAL), 0, "{folder:#x}");
        assert_ne!(folder & FOLDER, 0, "{folder:#x}");
        let background = analyse(&[], Some(&root), AnalyseOptions::default()).flags;
        assert_eq!(background & NORMAL, 0, "{background:#x}");
        // The admin mask still puts INGIT on a background click in a work tree.
        assert_ne!(background & INGIT, 0, "{background:#x}");
    }
}
