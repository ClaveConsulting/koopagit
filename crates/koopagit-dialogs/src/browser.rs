//! Opens an address in the default browser.

use crate::msgbox;

/// The command that hands `url` to the default browser.
pub fn browser_command(url: &str) -> std::process::Command {
    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = std::process::Command::new("open");
        cmd.arg(url);
    } else if cfg!(windows) {
        // `explorer` drops a `#` anchor and `cmd /C start` parses the URL as a
        // shell line; this is how `ShellExecute` hands a URL to the browser.
        cmd = std::process::Command::new("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(url);
    } else {
        cmd = std::process::Command::new("xdg-open");
        cmd.arg(url);
    }
    cmd
}

/// Opens `url` in the default browser. When no browser can be started, shows
/// the address instead.
pub fn open_url(url: &str) {
    if koopagit_core::process::spawn_detached(&mut browser_command(url)).is_err() {
        msgbox::info("KoopaGit", url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_command_is_the_platforms_opener() {
        let cmd = browser_command("https://example.org/#a");
        let program = cmd.get_program().to_string_lossy().into_owned();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if cfg!(windows) {
            assert_eq!(program, "rundll32");
            assert_eq!(
                args,
                ["url.dll,FileProtocolHandler", "https://example.org/#a"]
            );
        } else if cfg!(target_os = "macos") {
            assert_eq!(program, "open");
            assert_eq!(args, ["https://example.org/#a"]);
        } else {
            assert_eq!(program, "xdg-open");
            assert_eq!(args, ["https://example.org/#a"]);
        }
    }
}
