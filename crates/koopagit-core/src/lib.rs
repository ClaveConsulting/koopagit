//! Git/domain core for KoopaGit.
//!
//! This crate has no GUI or OS-integration dependencies. Mutating operations
//! shell out to the `git` CLI (see [`git_cli`]) with the same arguments
//! TortoiseGit builds; read-only queries (discovery, status, log) use `gix`.

pub mod actionlog;
pub mod afterfetch;
pub mod blame;
pub mod commands;
pub mod commit;
pub mod compare;
pub mod conflict;
pub mod diff;
pub mod diffload;
pub mod error;
pub mod extras;
pub mod fileops;
pub mod git_cli;
pub mod gitconfig;
#[cfg(feature = "highlight")]
pub mod highlight;
pub mod history;
pub mod launcher;
pub mod lfs;
pub mod linecols;
pub mod listops;
pub mod log;
pub mod merge3;
pub mod mergeargs;
pub mod mergedoc;
pub mod mergeview;
pub mod misccmds;
pub mod process;
pub mod rebase;
pub mod remote;
pub mod repo;
pub mod settings;
pub mod staging;
pub mod startup;
pub mod state;
pub mod status;
pub mod subdiff;
pub mod submodule;
pub mod tempfiles;
pub mod textfile;
pub mod tools;
pub mod trace;
pub mod viewopts;
// Worker E: remaining commands.
pub mod bugtraq;
pub mod hooks;
pub mod revgraph;

pub use error::{Error, Result};
pub use repo::Repo;
