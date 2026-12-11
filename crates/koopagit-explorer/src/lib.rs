//! Windows Explorer shell extension: a context menu modelled on TortoiseGit's
//! (`IShellExtInit` + `IContextMenu`) and status overlays
//! (`IShellIconOverlayIdentifier`, one COM class per overlay slot).
//!
//! Thin by design: menus and statuses come from `koopagit-shell`'s logic, and
//! every action starts `koopagit-proc.exe` (next to this DLL) as a separate
//! process, so a crash or hang never takes Explorer down.
//!
//! [`registry`] (the CLSIDs and every registry key) builds on every platform,
//! so its tests run everywhere. On other platforms the DLL exports nothing.
//!
//! Status: type-checked for `x86_64-pc-windows-msvc`; not yet loaded into a
//! real Explorer (see README.md).

pub mod registry;
pub mod text;

#[cfg(windows)]
mod com;
