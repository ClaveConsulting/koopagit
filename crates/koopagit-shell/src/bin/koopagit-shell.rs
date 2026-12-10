//! `koopagit-shell`: the helper non-Rust file-manager extensions call.
//!
//! ```text
//! koopagit-shell menu [--extended] [--background <dir>] [-- <paths...>]
//! koopagit-shell menu [--extended] [--background <dir>] --stdin
//! koopagit-shell status <paths...>
//! koopagit-shell status --stdin
//! koopagit-shell invoke <action> [args...]
//! koopagit-shell invoke apply-clipboard-patch [args...]   (patch on stdin)
//! koopagit-shell --help
//! ```
//!
//! `menu` prints the context menu as JSON, `status` prints one
//! `<overlay-id>\t<path>\0` record per path in input order (`none` when no
//! overlay applies; the path's raw bytes, then one NUL byte and no newline),
//! and `invoke` performs the `invoke` array of a menu item.
//!
//! With --stdin, `status` and `menu` read their paths from standard input,
//! separated by NUL when the input contains one, else by newlines. Without it,
//! neither reads standard input.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use koopagit_core::settings::Settings;
use koopagit_shell::actions;
use koopagit_shell::overlay::{OverlaySettings, overlays_for_paths};

const USAGE: &str = "usage:
  koopagit-shell menu [--extended] [--background <dir>] [-- <paths...>]
  koopagit-shell menu [--extended] [--background <dir>] --stdin
  koopagit-shell status <paths...>    (prints <id>\t<path>\0 records)
  koopagit-shell status --stdin
  koopagit-shell invoke <launch|diff-remembered|merge-viewer|remember-diff|forget-diff> [args...]
  koopagit-shell invoke apply-clipboard-patch [/patchpath:<dir>] [/wc]   (reads the patch from standard input)
  koopagit-shell --help

With --stdin, `status` and `menu` read their paths from standard input, separated by NUL when the input contains one, else by newlines.";

/// Splits a `--stdin` path list: by NUL when the input holds one, else
/// by newlines (dropping a `\r` before each). Empty entries are skipped.
fn split_path_list(input: &[u8]) -> Vec<OsString> {
    let entries: Vec<&[u8]> = if input.contains(&0) {
        input.split(|&b| b == 0).collect()
    } else {
        input
            .split(|&b| b == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .collect()
    };
    entries
        .into_iter()
        .filter(|e| !e.is_empty())
        .map(path_from_bytes)
        .collect()
}

/// Reads a `--stdin` path list, printing the error and returning `None` when
/// standard input cannot be read.
fn read_stdin_paths() -> Option<Vec<OsString>> {
    let mut input = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut input) {
        eprintln!("koopagit-shell: cannot read standard input: {e}");
        return None;
    }
    Some(split_path_list(&input))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    if matches!(cmd.to_str(), Some("--help" | "-h" | "help")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let mut settings = Settings::load_default();
    match cmd.to_str().unwrap_or_default() {
        "menu" => {
            let mut extended = false;
            let mut background = None;
            let mut from_stdin = false;
            let mut paths = Vec::new();
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.to_str() {
                    Some("--extended") => extended = true,
                    Some("--background") => background = it.next().map(PathBuf::from),
                    Some("--stdin") => from_stdin = true,
                    Some("--") => paths.extend(it.by_ref().map(PathBuf::from)),
                    _ => paths.push(PathBuf::from(a)),
                }
            }
            if from_stdin {
                // Path arguments are ignored with --stdin, as `status --stdin` does.
                let Some(names) = read_stdin_paths() else {
                    return ExitCode::FAILURE;
                };
                paths = names.into_iter().map(PathBuf::from).collect();
            }
            let query = actions::MenuQuery {
                extended,
                ..Default::default()
            };
            let menu = actions::query_menu(&paths, background.as_deref(), query, &settings);
            println!("{}", actions::menu_json(&menu));
            ExitCode::SUCCESS
        }
        "status" => {
            let names: Vec<OsString> = if rest.first().is_some_and(|a| a == "--stdin") {
                let Some(names) = read_stdin_paths() else {
                    return ExitCode::FAILURE;
                };
                names
            } else {
                rest.to_vec()
            };
            let paths: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
            let overlays = overlays_for_paths(&paths, &OverlaySettings::from_settings(&settings));
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            for (name, overlay) in names.iter().zip(overlays) {
                let id = overlay.map_or("none", |o| o.id());
                let record = [id.as_bytes(), b"\t", &path_bytes(name), b"\0"].concat();
                if out.write_all(&record).is_err() {
                    return ExitCode::FAILURE;
                }
            }
            match out.flush() {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        "invoke" if rest.first().is_some_and(|a| a == "apply-clipboard-patch") => {
            let mut patch = Vec::new();
            if let Err(e) = std::io::stdin().read_to_end(&mut patch) {
                eprintln!("koopagit-shell: cannot read standard input: {e}");
                return ExitCode::FAILURE;
            }
            let applied = actions::apply_clipboard_patch(
                &patch,
                &rest[1..],
                &koopagit_shell::pathfile::temp_dir(),
                &actions::sibling_exe("koopagit-merge", "KOOPAGIT_MERGE"),
            );
            match applied {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("koopagit-shell: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "invoke" => match actions::invoke(rest, &mut settings) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("koopagit-shell: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// A path's bytes for the `status` records: raw on Unix, UTF-8 elsewhere.
#[cfg(unix)]
fn path_bytes(p: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    p.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_bytes(p: &std::ffi::OsStr) -> Vec<u8> {
    p.to_string_lossy().into_owned().into_bytes()
}

/// A path read from standard input: raw bytes on Unix, lossy UTF-8 elsewhere.
#[cfg(unix)]
fn path_from_bytes(b: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(b).to_owned()
}

#[cfg(not(unix))]
fn path_from_bytes(b: &[u8]) -> OsString {
    String::from_utf8_lossy(b).into_owned().into()
}
