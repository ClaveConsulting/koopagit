use std::path::PathBuf;

/// Errors produced by the core library.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("'{0}' is not inside a git working tree")]
    NotAWorkingTree(PathBuf),
    #[error("failed to run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("git {args} failed (exit code {code:?}):\n{stderr}")]
    GitFailed {
        args: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("gix: {0}")]
    Gix(String),
    #[error("invalid command line: {0}")]
    InvalidCommandLine(String),
    /// `git show` could not write a revision of a file (RC:4062), with git's message.
    #[error("Failed to checkout file \"{path}\" of revision {rev} to \"{}\".\n{stderr}", dest.display())]
    Extract {
        path: String,
        rev: String,
        dest: PathBuf,
        stderr: String,
    },
    #[error(
        "KoopaGit cannot pass '{arg}' to git, because the file name is not valid UTF-8 (shown here with \u{FFFD}). Use git on the command line for this file."
    )]
    UnrepresentablePath { arg: String },
    #[error(
        "KoopaGit cannot work with '{}', because the file name is not valid UTF-8. Use git on the command line for this file.",
        .0.display()
    )]
    NonUtf8Path(PathBuf),
    #[error("'{}' is not inside the working tree '{}'.", .0.display(), .1.display())]
    PathOutsideWorkTree(PathBuf, PathBuf),
    /// The caller's cancel check turned true (a superseded load).
    #[error("cancelled")]
    Cancelled,
    #[error("the settings file {0} is locked by another KoopaGit process")]
    SettingsLocked(PathBuf),
}

impl Error {
    pub(crate) fn gix(e: impl std::fmt::Display) -> Self {
        Error::Gix(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
