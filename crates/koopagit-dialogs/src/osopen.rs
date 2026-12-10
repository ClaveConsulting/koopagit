//! Handing paths to the desktop: `ShellOpen` and `ExploreTo`.

use std::path::Path;
use std::process::Command;

/// Opens `path` with its default application (`CAppUtils::ShellOpen`).
pub fn open(path: &Path) -> std::io::Result<()> {
    let mut c = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    koopagit_core::process::spawn_detached(c.arg(path))
}

/// Shows `path` in the file manager (`CAppUtils::ExploreTo`): a folder is
/// opened, a file is revealed in its folder where the platform supports it.
pub fn explore_to(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        return open(path);
    }
    if cfg!(target_os = "macos") {
        koopagit_core::process::spawn_detached(Command::new("open").arg("-R").arg(path))
    } else if cfg!(windows) {
        koopagit_core::process::spawn_detached(
            Command::new("explorer").arg(format!("/select,{}", path.display())),
        )
    } else {
        open(path.parent().unwrap_or(path))
    }
}

/// "Open with...": the Windows "Open with" dialog; elsewhere an application picker.
pub fn open_with(p: &Path) {
    if cfg!(windows) {
        let _ = koopagit_core::process::spawn_detached(
            std::process::Command::new("rundll32")
                .arg("shell32.dll,OpenAs_RunDLL")
                .arg(p),
        );
        return;
    }
    let apps = if cfg!(target_os = "macos") {
        Some(std::path::PathBuf::from("/Applications"))
    } else {
        Some(std::path::PathBuf::from("/usr/bin"))
    };
    let Some(app) = crate::pick::open_file("Open with", apps.as_deref(), &[]) else {
        return;
    };
    let r = if cfg!(target_os = "macos") {
        koopagit_core::process::spawn_detached(
            std::process::Command::new("open")
                .arg("-a")
                .arg(&app)
                .arg(p),
        )
    } else {
        koopagit_core::process::spawn_detached(std::process::Command::new(&app).arg(p))
    };
    if let Err(e) = r {
        eprintln!("koopagit: open with {}: {e}", app.display());
    }
}
