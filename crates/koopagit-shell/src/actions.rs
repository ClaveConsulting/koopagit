//! Bridging menu actions to non-Rust extensions: menu → JSON, and performing
//! an action (`koopagit-shell invoke ...`).
//!
//! Every menu item carries an `invoke` array: the extension runs
//! `koopagit-shell invoke <invoke...>` when the item is clicked, so the
//! extension never needs to understand the action itself. An item whose
//! action depends on the keys held at the click also carries `shiftInvoke`
//! and/or `ctrlInvoke`; the extension uses `ctrlInvoke` when Ctrl is held and
//! it exists, else `shiftInvoke` when Shift is held and it exists, else `invoke`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;

use crate::json::Value;
use crate::menu::{Action, ContextMenu, DIFF_LATER_KEY, Node, strip_accelerators};

/// The `invoke` arguments that perform `action`.
pub fn invoke_args(action: &Action) -> Vec<OsString> {
    match action {
        Action::Launch(inv) => std::iter::once("launch".into())
            .chain(inv.to_args())
            .collect(),
        Action::LaunchMerge(args) => std::iter::once("merge-viewer".into())
            .chain(args.iter().cloned())
            .collect(),
        Action::RememberDiffPath(p) => {
            vec!["remember-diff".into(), p.clone().into_os_string()]
        }
        Action::ForgetDiff => vec!["forget-diff".into()],
        Action::DiffRemembered(inv) => std::iter::once("diff-remembered".into())
            .chain(inv.to_args())
            .collect(),
        Action::ApplyClipboardPatch { patchpath, wc } => {
            let mut args: Vec<OsString> = vec!["apply-clipboard-patch".into()];
            if let Some(dir) = patchpath {
                let mut a = OsString::from("/patchpath:");
                a.push(dir);
                args.push(a);
            }
            if *wc {
                args.push("/wc".into());
            }
            args
        }
    }
}

fn node_json(node: &Node) -> Value {
    match node {
        Node::Separator => Value::object().with("kind", "separator"),
        Node::Item {
            label,
            help,
            action,
            shift_action,
            ctrl_action,
        } => {
            let mut v = Value::object()
                .with("kind", "item")
                .with("label", strip_accelerators(label))
                .with("help", help.as_str())
                .with("invoke", invoke_args(action));
            if let Action::Launch(inv) = action {
                v = v.with("command", inv.command.as_str());
            }
            // The extension picks one of these by the keys held at the click.
            if let Some(a) = shift_action {
                v = v.with("shiftInvoke", invoke_args(a));
            }
            if let Some(a) = ctrl_action {
                v = v.with("ctrlInvoke", invoke_args(a));
            }
            v
        }
        Node::Submenu { label, children } => Value::object()
            .with("kind", "submenu")
            .with("label", strip_accelerators(label))
            .with(
                "children",
                children.iter().map(node_json).collect::<Vec<_>>(),
            ),
    }
}

/// Renders the menu: `{"top":[...],"submenu":{"label":"KoopaGit","children":[...]}}`.
pub fn menu_json(menu: &ContextMenu) -> String {
    Value::object()
        .with("top", menu.top.iter().map(node_json).collect::<Vec<_>>())
        .with(
            "submenu",
            Value::object()
                .with("label", strip_accelerators(&menu.submenu_label))
                .with(
                    "children",
                    menu.submenu.iter().map(node_json).collect::<Vec<_>>(),
                ),
        )
        .render()
}

/// What the file manager reports when it asks for a menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MenuQuery {
    /// Shift was held as the menu opened.
    pub extended: bool,
    /// The clipboard holds TortoiseGit's patch format (`TGIT_UNIFIEDDIFF`).
    pub patch_in_clipboard: bool,
    /// The clipboard holds copied files (`CF_HDROP`).
    pub paths_in_clipboard: bool,
}

/// The full menu query an extension performs (`QueryContextMenu` early exits
/// included). Items matching `NoContextPaths` or inside `.git` are skipped, and
/// so is a matching background folder; the menu is empty when nothing remains,
/// for a background inside `.git`, and by `HideMenusForUnversionedItems`.
pub fn query_menu(
    items: &[PathBuf],
    background: Option<&Path>,
    query: MenuQuery,
    settings: &Settings,
) -> ContextMenu {
    let extended = query.extended;
    use crate::flags::*;
    use koopagit_core::settings::keys;

    let no_context = settings.string(keys::NO_CONTEXT_PATHS, "");
    let excluded = |p: &Path| crate::pathfilter::is_no_context_path(&no_context, p);
    let in_git_dir = |p: &Path| p.components().any(|c| c.as_os_str() == ".git");
    // `Initialize`: an item that is not allowed is skipped, the others keep
    // their order. A background folder that is not allowed is dropped, but one
    // inside `.git` gives no menu at all (spec-shell §1.1 exit 8).
    if background.is_some_and(in_git_dir) {
        return ContextMenu::default();
    }
    let items: Vec<PathBuf> = items
        .iter()
        .filter(|p| !excluded(p) && !in_git_dir(p))
        .cloned()
        .collect();
    let background = background.filter(|p| !excluded(p));
    if items.is_empty() && background.is_none() {
        return ContextMenu::default();
    }
    let opts = crate::selection::AnalyseOptions {
        extended,
        patch_in_clipboard: query.patch_in_clipboard,
        paths_in_clipboard: query.paths_in_clipboard,
        simple_context: settings.dword(keys::SIMPLE_CONTEXT, 0) != 0,
    };
    let mut sel = crate::selection::analyse(&items, background, opts);
    if !settings.string(DIFF_LATER_KEY, "").is_empty() {
        sel.flags |= HASDIFFLATER;
    }
    if settings.bool(keys::HIDE_MENUS_FOR_UNVERSIONED, false)
        && !extended
        && sel.flags & (INGIT | INVERSIONEDFOLDER | FOLDERINGIT | BAREREPO | INACCESSIBLE) == 0
    {
        return ContextMenu::default();
    }
    crate::menu::build(&sel, &crate::menu::MenuSettings::from_settings(settings))
}

/// Locates an executable shipped next to the helper (`koopagit-proc`,
/// `koopagit-merge`), honouring an environment override.
pub fn sibling_exe(name: &str, env_override: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(env_override) {
        return PathBuf::from(p);
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(&file)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(file))
}

/// Starts a process without waiting for it, detached from our stdio, so a
/// file-manager extension never blocks on a dialog.
fn spawn_detached(exe: &Path, args: &[OsString]) -> std::io::Result<()> {
    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut command);
    command.spawn().map(drop)
}

/// On Windows, a console program started from Explorer would open a console
/// window. `CREATE_NO_WINDOW` gives it a hidden console instead, which the
/// `git` processes it starts inherit. `DETACHED_PROCESS` is not used: Windows
/// ignores `CREATE_NO_WINDOW` when both are set, and every console program the
/// child started would then open its own window.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

/// Performs `invoke` arguments. `settings` is updated (and saved) for the
/// "Diff later" state.
pub fn invoke(args: &[OsString], settings: &mut Settings) -> Result<(), String> {
    invoke_with(
        args,
        settings,
        &sibling_exe("koopagit-proc", "KOOPAGIT_PROC"),
        &sibling_exe("koopagit-merge", "KOOPAGIT_MERGE"),
    )
}

/// [`invoke`] with explicit launcher and merge-viewer executables (in-process
/// extensions cannot use `current_exe`, which is the file manager).
pub fn invoke_with(
    args: &[OsString],
    settings: &mut Settings,
    proc_exe: &Path,
    merge_exe: &Path,
) -> Result<(), String> {
    let Some((kind, rest)) = args.split_first() else {
        return Err("invoke: missing action".to_owned());
    };
    match kind.to_str().unwrap_or_default() {
        "launch" => launch(rest, proc_exe),
        "diff-remembered" => {
            // "Diff with <stored>" consumes the remembered path.
            launch(rest, proc_exe)?;
            settings.remove(DIFF_LATER_KEY);
            settings.save().map_err(|e| e.to_string())
        }
        "merge-viewer" => spawn_detached(merge_exe, rest)
            .map_err(|e| format!("failed to start {}: {e}", merge_exe.display())),
        "remember-diff" => {
            let path = rest.first().ok_or("remember-diff: missing path")?;
            settings.set(DIFF_LATER_KEY, path.to_string_lossy());
            settings.save().map_err(|e| e.to_string())
        }
        "forget-diff" => {
            settings.remove(DIFF_LATER_KEY);
            settings.save().map_err(|e| e.to_string())
        }
        "apply-clipboard-patch" => Err(
            "apply-clipboard-patch: the patch comes from the clipboard; \
             the helper reads it from standard input"
                .to_owned(),
        ),
        _ => Err(format!(
            "invoke: unknown action '{}'",
            kind.to_string_lossy()
        )),
    }
}

/// Applies a patch taken from the clipboard (`InvokeCommand`'s ApplyPatch with
/// `ITEMIS_PATCHINCLIPBOARD`): keeps the bytes up to the first NUL, writes
/// them to a new temp file in `temp_dir`, and starts the merge viewer with
/// `/diff:<file>` followed by `args`. KoopaGitMerge deletes the file when its
/// window closes. An empty patch is an error and starts nothing.
pub fn apply_clipboard_patch(
    patch: &[u8],
    args: &[OsString],
    temp_dir: &Path,
    merge_exe: &Path,
) -> Result<(), String> {
    let end = patch.iter().position(|&b| b == 0).unwrap_or(patch.len());
    let patch = &patch[..end];
    if patch.is_empty() {
        return Err("the clipboard holds an empty patch".to_owned());
    }
    std::fs::create_dir_all(temp_dir).map_err(|e| e.to_string())?;
    let file = crate::pathfile::new_temp_path(temp_dir);
    std::fs::write(&file, patch).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut diff = OsString::from("/diff:");
    diff.push(&file);
    let args: Vec<OsString> = std::iter::once(diff).chain(args.iter().cloned()).collect();
    spawn_detached(merge_exe, &args)
        .map_err(|e| format!("failed to start {}: {e}", merge_exe.display()))
}

/// Starts the launcher with `args` (a `/command:` invocation), passing many
/// paths through a path file.
fn launch(args: &[OsString], proc_exe: &Path) -> Result<(), String> {
    let inv = Invocation::parse(args.iter().cloned()).map_err(|e| e.to_string())?;
    let inv = crate::pathfile::use_pathfile(&inv, &crate::pathfile::temp_dir())
        .map_err(|e| e.to_string())?;
    spawn_detached(proc_exe, &inv.to_args())
        .map_err(|e| format!("failed to start {}: {e}", proc_exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::*;
    use crate::menu::{MenuSettings, Selection, build};

    #[test]
    fn menu_renders_with_invoke_arrays() {
        let sel = Selection {
            flags: FOLDER | ONLYONE,
            folder: Some(PathBuf::from("/w")),
            ..Default::default()
        };
        let json = menu_json(&build(&sel, &MenuSettings::default()));
        assert!(json.starts_with(r#"{"top":[{"kind":"item","label":"Git Clone...""#));
        assert!(json.contains(r#""invoke":["launch","/command:clone","/path:/w"]"#));
        assert!(json.contains(r#""submenu":{"label":"KoopaGit","children":["#));
    }

    #[test]
    fn remember_and_forget_diff_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::load(&dir.path().join("s.ini")).unwrap();
        invoke(&["remember-diff".into(), "/a.txt".into()], &mut s).unwrap();
        assert_eq!(s.string(DIFF_LATER_KEY, ""), "/a.txt");
        let reloaded = Settings::load(&dir.path().join("s.ini")).unwrap();
        assert_eq!(reloaded.string(DIFF_LATER_KEY, ""), "/a.txt");
        invoke(&["forget-diff".into()], &mut s).unwrap();
        assert_eq!(s.string(DIFF_LATER_KEY, ""), "");
        assert!(invoke(&["bogus".into()], &mut s).is_err());
    }

    #[test]
    fn json_items_carry_shift_and_ctrl_arrays_only_when_present() {
        let sel = Selection {
            flags: INGIT | ONLYONE | HASDIFFLATER,
            items: vec![PathBuf::from("/w/a.txt")],
            folder: Some(PathBuf::from("/w")),
            ..Default::default()
        };
        let ms = MenuSettings {
            diff_later: Some(PathBuf::from("/x/b.txt")),
            ..Default::default()
        };
        let json = menu_json(&build(&sel, &ms));
        assert!(json.contains(
            r#""invoke":["launch","/command:diff","/path:/w/a.txt"],"command":"diff","shiftInvoke":["launch","/command:diff","/alternative","/path:/w/a.txt"]}"#
        ), "{json}");
        assert!(json.contains(
            r#""invoke":["diff-remembered","/command:diff","/path:/w/a.txt","/path2:/x/b.txt"],"shiftInvoke":["diff-remembered","/command:diff","/alternative","/path:/w/a.txt","/path2:/x/b.txt"],"ctrlInvoke":["forget-diff"]}"#
        ), "{json}");
        // A plain entry has neither.
        let log = json.split(r#""label":"Show log""#).nth(1).unwrap();
        let log = &log[..log.find('}').unwrap()];
        assert!(
            !log.contains("shiftInvoke") && !log.contains("ctrlInvoke"),
            "{log}"
        );
    }

    #[test]
    fn no_context_paths_skip_only_the_matching_items() {
        use koopagit_core::settings::keys;
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let mut s = Settings::default();
        s.set(keys::NO_CONTEXT_PATHS, b.to_string_lossy());
        // `b` is dropped: the menu is that of `a` alone, with ONLYONE.
        let menu = query_menu(&[a.clone(), b.clone()], None, Default::default(), &s);
        let json = menu_json(&menu);
        let remember = format!(
            r#""invoke":["remember-diff",{}]"#,
            Value::from(a.display().to_string()).render()
        );
        assert!(json.contains(&remember), "{json}");
        // Only matching items: nothing is left.
        let menu = query_menu(std::slice::from_ref(&b), None, Default::default(), &s);
        assert_eq!(menu, ContextMenu::default());
        // A matching background folder alone gives an empty menu ...
        s.set(keys::NO_CONTEXT_PATHS, format!("{}/", dir.path().display()));
        let menu = query_menu(&[], Some(dir.path()), Default::default(), &s);
        assert_eq!(menu, ContextMenu::default());
        // ... and is dropped when items remain.
        let other = tempfile::tempdir().unwrap();
        let c = other.path().join("c.txt");
        std::fs::write(&c, "c").unwrap();
        let menu = query_menu(
            std::slice::from_ref(&c),
            Some(dir.path()),
            Default::default(),
            &s,
        );
        let remember = format!(
            r#""invoke":["remember-diff",{}]"#,
            Value::from(c.display().to_string()).render()
        );
        let json = menu_json(&menu);
        assert!(json.contains(&remember), "{json}");
        // A background inside `.git` still gives an empty menu.
        let git = dir.path().join(".git");
        let menu = query_menu(
            std::slice::from_ref(&c),
            Some(&git),
            Default::default(),
            &Settings::default(),
        );
        assert_eq!(menu, ContextMenu::default());
    }

    #[test]
    fn query_menu_sets_hasdifflater_from_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let mut s = Settings::default();
        let json = menu_json(&query_menu(
            std::slice::from_ref(&file),
            None,
            Default::default(),
            &s,
        ));
        assert!(json.contains(r#""label":"Diff later""#), "{json}");
        s.set(DIFF_LATER_KEY, "/x/b.txt");
        let json = menu_json(&query_menu(
            std::slice::from_ref(&file),
            None,
            Default::default(),
            &s,
        ));
        assert!(
            json.contains(r#""label":"Diff with \"/x/b.txt\"""#),
            "{json}"
        );
    }

    /// A script that writes its NUL-separated arguments to `out` once.
    #[cfg(unix)]
    fn fake_exe(dir: &Path, out: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("fake-exe");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > '{0}.tmp' && mv '{0}.tmp' '{0}'\n",
                out.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A process another test thread forks while the script is open for
        // writing holds that handle until it execs, and running the script
        // then fails with ETXTBSY. Once one run succeeds no such handle is
        // left, so the code under test never sees the error.
        loop {
            match std::process::Command::new(&script).status() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                r => {
                    r.unwrap();
                    break;
                }
            }
        }
        let _ = std::fs::remove_file(out);
        script
    }

    /// Waits for the fake executable's output and returns its arguments.
    #[cfg(unix)]
    fn wait_for_args(out: &Path) -> Vec<u8> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !out.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the program never ran"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::read(out).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn diff_remembered_launches_and_forgets_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.out");
        let exe = fake_exe(dir.path(), &out);
        let mut s = Settings::load(&dir.path().join("s.ini")).unwrap();
        s.set(DIFF_LATER_KEY, "/x/b.txt");
        let args: Vec<OsString> = [
            "diff-remembered",
            "/command:diff",
            "/path:/a",
            "/path2:/x/b.txt",
        ]
        .map(OsString::from)
        .to_vec();
        invoke_with(&args, &mut s, &exe, &exe).unwrap();
        assert_eq!(
            wait_for_args(&out),
            b"/command:diff\0/path:/a\0/path2:/x/b.txt\0"
        );
        assert_eq!(s.string(DIFF_LATER_KEY, ""), "");
        let reloaded = Settings::load(&dir.path().join("s.ini")).unwrap();
        assert_eq!(reloaded.string(DIFF_LATER_KEY, ""), "");
    }

    #[cfg(unix)]
    #[test]
    fn launch_of_a_diff_keeps_the_stored_path() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.out");
        let exe = fake_exe(dir.path(), &out);
        let mut s = Settings::load(&dir.path().join("s.ini")).unwrap();
        s.set(DIFF_LATER_KEY, "/x/b.txt");
        let args: Vec<OsString> = ["launch", "/command:diff", "/path:/a", "/path2:/x/b.txt"]
            .map(OsString::from)
            .to_vec();
        invoke_with(&args, &mut s, &exe, &exe).unwrap();
        wait_for_args(&out);
        assert_eq!(s.string(DIFF_LATER_KEY, ""), "/x/b.txt");
    }

    #[test]
    fn clipboard_patch_invoke_arrays() {
        let wc = Action::ApplyClipboardPatch {
            patchpath: Some(PathBuf::from("/w")),
            wc: true,
        };
        assert_eq!(
            invoke_args(&wc),
            ["apply-clipboard-patch", "/patchpath:/w", "/wc"]
        );
        let bare = Action::ApplyClipboardPatch {
            patchpath: None,
            wc: false,
        };
        assert_eq!(invoke_args(&bare), ["apply-clipboard-patch"]);
        // `invoke` has no patch bytes to apply.
        let mut s = Settings::default();
        assert!(invoke(&invoke_args(&bare), &mut s).is_err());
    }

    #[test]
    fn query_menu_passes_the_clipboard_flags() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let query = MenuQuery {
            extended: true,
            patch_in_clipboard: true,
            paths_in_clipboard: false,
        };
        let menu = query_menu(
            std::slice::from_ref(&file),
            None,
            query,
            &Settings::default(),
        );
        assert!(menu_json(&menu).contains(r#""invoke":["apply-clipboard-patch"]"#));
    }

    #[cfg(unix)]
    #[test]
    fn apply_clipboard_patch_writes_the_bytes_before_the_nul() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.out");
        let exe = fake_exe(dir.path(), &out);
        let temp = dir.path().join("temp");
        let args: Vec<OsString> = vec!["/patchpath:/w".into(), "/wc".into()];
        apply_clipboard_patch(b"--- a\n+++ b\n\0junk", &args, &temp, &exe).unwrap();
        let got = wait_for_args(&out);
        let got: Vec<&[u8]> = got.split(|&b| b == 0).filter(|a| !a.is_empty()).collect();
        assert_eq!(got.len(), 3, "{got:?}");
        let file = PathBuf::from(
            String::from_utf8(got[0].to_vec())
                .unwrap()
                .strip_prefix("/diff:")
                .unwrap(),
        );
        assert_eq!(file.parent(), Some(temp.as_path()));
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("git") && name.ends_with(".tmp"), "{name}");
        assert_eq!(std::fs::read(&file).unwrap(), b"--- a\n+++ b\n");
        assert_eq!(got[1..], [b"/patchpath:/w".as_slice(), b"/wc"]);
    }

    #[test]
    fn an_empty_clipboard_patch_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join("temp");
        let missing = dir.path().join("no-such-viewer");
        assert!(apply_clipboard_patch(b"", &[], &temp, &missing).is_err());
        assert!(apply_clipboard_patch(b"\0rest", &[], &temp, &missing).is_err());
        assert!(!temp.exists() || std::fs::read_dir(&temp).unwrap().next().is_none());
    }

    /// The launcher gets the exact bytes of a non-UTF-8 path.
    #[cfg(unix)]
    #[test]
    fn launch_passes_non_utf8_paths_byte_for_byte() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.out");
        let script = fake_exe(dir.path(), &out);
        let mut path = OsString::from("/path:");
        path.push(dir.path());
        path.push(OsStr::from_bytes(b"/caf\xe9.txt"));
        let mut s = Settings::load(&dir.path().join("s.ini")).unwrap();
        let args = ["launch".into(), "/command:log".into(), path.clone()];
        invoke_with(&args, &mut s, &script, &script).unwrap();
        let got = wait_for_args(&out);
        let mut want = b"/command:log\0".to_vec();
        want.extend(path.as_bytes());
        want.push(0);
        assert_eq!(got, want);
    }
}
