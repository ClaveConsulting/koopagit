//! `koopagit-askpass <prompt>` — SshAskPass-compatible helper. Git and ssh run
//! it through `GIT_ASKPASS` / `SSH_ASKPASS` with the prompt as its argument; it
//! writes the answer to stdout. Set `KOOPAGIT_SNAPSHOT=<png>` to render once.

use std::process::ExitCode;

fn main() -> ExitCode {
    koopagit_dialogs::platform::init();
    // A key path in the prompt need not be UTF-8: show it lossily rather than panic.
    let prompt = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    ExitCode::from(koopagit_dialogs::askpass::run(&prompt))
}
