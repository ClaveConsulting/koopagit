//! `koopagit-merge` — TortoiseGitMerge-compatible viewer. It reads
//! TortoiseGitMerge's command line (`docs/spec/spec-merge.md`): `/base:<f>
//! /mine:<f>` (diff), `+ /theirs:<f> [/merged:<f>]` (conflicts), `/diff:<patch>`
//! (unified diff), `/?`. Set `KOOPAGIT_SNAPSHOT=<png>` to render once.

use std::ffi::OsString;
use std::process::ExitCode;

use koopagit_core::mergeargs;
use koopagit_dialogs::{diffcmd, msgbox};

fn main() -> ExitCode {
    koopagit_dialogs::platform::init();
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let args = match mergeargs::parse(&raw, |p| p.exists()) {
        Ok(a) => a,
        Err(e) => {
            msgbox::error("KoopaGitMerge", &e.to_string());
            return ExitCode::FAILURE;
        }
    };
    match diffcmd::merge_app(&args) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(e) => {
            msgbox::error("KoopaGitMerge", &e.to_string());
            ExitCode::FAILURE
        }
    }
}
