//! Windows Explorer shell extension: TortoiseGit's context menu
//! (`IShellExtInit` + `IContextMenu`) and status overlays
//! (`IShellIconOverlayIdentifier`, one COM class per overlay slot).
//!
//! Thin by design: menus and statuses come from `koopagit-shell`'s logic, and
//! every action starts `koopagit-proc.exe` (next to this DLL) as a separate
//! process, so a crash or hang never takes Explorer down.
//!
//! On non-Windows targets this crate is empty.
//!
//! Status: type-checked for `x86_64-pc-windows-msvc`; not yet loaded into a
//! real Explorer (see README.md).
#![cfg(windows)]

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU16, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use koopagit_core::settings::Settings;
use koopagit_shell::actions;
use koopagit_shell::expiring::Expiring;
use koopagit_shell::menu::{Action, ContextMenu, Node, SUBMENU_LABEL};
use koopagit_shell::overlay::{Overlay, OverlaySet, OverlaySettings, overlay_for_path};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER,
    E_UNEXPECTED, HINSTANCE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IClassFactory, IClassFactory_Impl, IDataObject, TYMED_HGLOBAL,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_DEFAULTONLY, CMF_EXTENDEDVERBS, CMINVOKECOMMANDINFO, DragQueryFileW, HDROP, IContextMenu,
    IContextMenu_Impl, ISIOI_ICONFILE, ISIOI_ICONINDEX, IShellExtInit, IShellExtInit_Impl,
    IShellIconOverlayIdentifier, IShellIconOverlayIdentifier_Impl, SHGetPathFromIDListW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, HMENU, InsertMenuW, MF_BYPOSITION, MF_POPUP, MF_SEPARATOR,
    MF_STRING,
};
use windows::core::{
    BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PSTR, PWSTR, Ref, implement,
};

/// CLSID of the context-menu handler (`{5e1a8f00-...}` block is KoopaGit's own).
pub const CLSID_CONTEXT_MENU: GUID = GUID::from_u128(0x5e1a8f00_6b4c_4d1f_9a2e_7c0d3b1e4a00);

/// CLSIDs of the overlay handlers, in [`Overlay::ALL`] order.
pub const CLSID_OVERLAYS: [GUID; 9] = [
    GUID::from_u128(0x5e1a8f01_6b4c_4d1f_9a2e_7c0d3b1e4a01),
    GUID::from_u128(0x5e1a8f02_6b4c_4d1f_9a2e_7c0d3b1e4a02),
    GUID::from_u128(0x5e1a8f03_6b4c_4d1f_9a2e_7c0d3b1e4a03),
    GUID::from_u128(0x5e1a8f04_6b4c_4d1f_9a2e_7c0d3b1e4a04),
    GUID::from_u128(0x5e1a8f05_6b4c_4d1f_9a2e_7c0d3b1e4a05),
    GUID::from_u128(0x5e1a8f06_6b4c_4d1f_9a2e_7c0d3b1e4a06),
    GUID::from_u128(0x5e1a8f07_6b4c_4d1f_9a2e_7c0d3b1e4a07),
    GUID::from_u128(0x5e1a8f08_6b4c_4d1f_9a2e_7c0d3b1e4a08),
    GUID::from_u128(0x5e1a8f09_6b4c_4d1f_9a2e_7c0d3b1e4a09),
];

static DLL_INSTANCE: AtomicIsize = AtomicIsize::new(0);

/// The directory containing this DLL (where `koopagit-proc.exe` and the icons live).
fn module_dir() -> PathBuf {
    let mut buf = [0u16; 1024];
    let module = HINSTANCE(DLL_INSTANCE.load(Ordering::Relaxed) as *mut c_void);
    let len = unsafe { GetModuleFileNameW(Some(module.into()), &mut buf) } as usize;
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
    path.parent().map(Path::to_owned).unwrap_or_default()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---- panic guard -------------------------------------------------------------

/// Runs the body of a COM method. A panic must never unwind out of an
/// `extern "system"` function, which would abort Explorer, so it becomes
/// `E_UNEXPECTED`.
fn guard<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

/// [`guard`] for functions that return a bare `HRESULT`.
fn guard_hresult(f: impl FnOnce() -> HRESULT) -> HRESULT {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(E_UNEXPECTED)
}

/// Locks a mutex, recovering one poisoned by an earlier panic, so one caught
/// panic does not cause a second one inside Explorer.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- overlays ---------------------------------------------------------------

/// How long the overlay of the last queried path is kept. Upstream's
/// `g_filepath`/`g_filestatus` never expire; they rely on TGitCache.
const STATUS_TTL: Duration = Duration::from_secs(1);
/// How long the overlay settings are kept (upstream's `REGISTRYTIMEOUT`).
const SETTINGS_TTL: Duration = Duration::from_secs(2);

/// One-entry cache shared by all overlay handlers: Explorer asks every handler
/// about the same path in turn (`g_filepath`/`g_filestatus` upstream).
static LAST_STATUS: Mutex<Expiring<PathBuf, Option<Overlay>>> =
    Mutex::new(Expiring::new(STATUS_TTL));
static OVERLAY_SETTINGS: Mutex<Expiring<(), OverlaySettings>> =
    Mutex::new(Expiring::new(SETTINGS_TTL));

/// The overlay settings, read from disk at most once per [`SETTINGS_TTL`].
/// No lock is held while the file is read.
fn overlay_settings() -> OverlaySettings {
    // The lookup's time is the one stored, so the settings are never more
    // than SETTINGS_TTL older than the read that missed.
    let now = Instant::now();
    let hit = lock(&OVERLAY_SETTINGS).get(&(), now).cloned();
    if let Some(settings) = hit {
        return settings;
    }
    let settings = OverlaySettings::from_settings(&Settings::load_default());
    lock(&OVERLAY_SETTINGS).put((), settings.clone(), now);
    settings
}

/// The overlay slots whose handler Explorer loaded (bit i = `Overlay::ALL[i]`).
/// Explorer calls `GetOverlayInfo` only on the handlers it loaded (at most 15
/// in all), so each handler sets its bit there.
static LOADED: AtomicU16 = AtomicU16::new(0);

/// The overlay for `path`. No lock is held while the status is computed, so
/// two threads that miss at the same time each compute it once.
fn cached_overlay(path: PathBuf) -> Option<Overlay> {
    let hit = lock(&LAST_STATUS).get(&path, Instant::now()).copied();
    if let Some(overlay) = hit {
        return overlay;
    }
    let mut settings = overlay_settings();
    settings.loaded = OverlaySet::from_bits(LOADED.load(Ordering::Relaxed));
    let overlay = overlay_for_path(&path, &settings);
    lock(&LAST_STATUS).put(path, overlay, Instant::now());
    overlay
}

#[implement(IShellIconOverlayIdentifier)]
struct OverlayHandler {
    overlay: Overlay,
}

impl IShellIconOverlayIdentifier_Impl for OverlayHandler_Impl {
    fn IsMemberOf(&self, pwszpath: &PCWSTR, _dwattrib: u32) -> windows::core::Result<()> {
        guard(|| {
            let path = PathBuf::from(unsafe { pwszpath.to_string() }.map_err(|_| E_INVALIDARG)?);
            if cached_overlay(path) == Some(self.overlay) {
                Ok(())
            } else {
                Err(S_FALSE.into())
            }
        })
    }

    fn GetOverlayInfo(
        &self,
        pwsziconfile: PWSTR,
        cchmax: i32,
        pindex: *mut i32,
        pdwflags: *mut u32,
    ) -> windows::core::Result<()> {
        guard(|| {
            if pwsziconfile.is_null() || pindex.is_null() || pdwflags.is_null() {
                return Err(E_POINTER.into());
            }
            let icon = module_dir()
                .join("icons")
                .join(format!("{}Icon.ico", self.overlay.icon_name()));
            let w = wide(&icon.to_string_lossy());
            if w.len() > cchmax as usize {
                return Err(E_FAIL.into());
            }
            unsafe {
                std::ptr::copy_nonoverlapping(w.as_ptr(), pwsziconfile.0, w.len());
                *pindex = 0;
                *pdwflags = ISIOI_ICONFILE | ISIOI_ICONINDEX;
            }
            LOADED.fetch_or(OverlaySet::bit(self.overlay), Ordering::Relaxed);
            Ok(())
        })
    }

    /// Upstream priorities: Conflict 0 ... Normal 6; Ignored/Unversioned 100.
    fn GetPriority(&self) -> windows::core::Result<i32> {
        guard(|| {
            Ok(match self.overlay {
                Overlay::Conflict => 0,
                Overlay::Modified => 1,
                Overlay::Deleted => 2,
                Overlay::ReadOnly => 3,
                Overlay::Locked => 4,
                Overlay::Added => 5,
                Overlay::Normal => 6,
                Overlay::Ignored | Overlay::Unversioned => 100,
            })
        })
    }
}

// ---- context menu -----------------------------------------------------------

#[derive(Default)]
struct MenuState {
    items: Vec<PathBuf>,
    background: Option<PathBuf>,
    /// Action per command offset (`idCmdFirst + index`).
    actions: Vec<Action>,
}

#[implement(IShellExtInit, IContextMenu)]
#[derive(Default)]
struct ContextMenuHandler {
    state: Mutex<MenuState>,
}

impl ContextMenuHandler_Impl {
    /// Locks the menu state. A lock poisoned by an earlier panic is recovered,
    /// so one panic does not cause a second one inside Explorer.
    fn state(&self) -> MutexGuard<'_, MenuState> {
        lock(&self.state)
    }
}

impl IShellExtInit_Impl for ContextMenuHandler_Impl {
    fn Initialize(
        &self,
        pidlfolder: *const ITEMIDLIST,
        pdtobj: Ref<IDataObject>,
        _hkeyprogid: HKEY,
    ) -> windows::core::Result<()> {
        guard(|| {
            let mut state = self.state();
            *state = MenuState::default();
            if !pidlfolder.is_null() {
                let mut buf = [0u16; 260];
                if unsafe { SHGetPathFromIDListW(pidlfolder, &mut buf) }.as_bool() {
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    state.background = Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                }
            }
            if let Some(data) = pdtobj.as_ref() {
                let format = FORMATETC {
                    cfFormat: CF_HDROP.0,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                };
                let mut medium = unsafe { data.GetData(&format)? };
                let hdrop = HDROP(unsafe { medium.u.hGlobal.0 });
                let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
                for i in 0..count {
                    let len = unsafe { DragQueryFileW(hdrop, i, None) } as usize;
                    let mut buf = vec![0u16; len + 1];
                    unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
                    state
                        .items
                        .push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                }
                unsafe { ReleaseStgMedium(&mut medium) };
            }
            Ok(())
        })
    }
}

/// Inserts `nodes` into `menu` at `pos`, recording actions; returns the next position.
///
/// `pos` advances only when `InsertMenuW` succeeds. A failed item gives its
/// action back, so command ids stay contiguous and the count returned by
/// `QueryContextMenu` matches the items that exist. A failed popup is
/// destroyed, with its children's actions.
fn insert_nodes(
    menu: HMENU,
    mut pos: u32,
    nodes: &[Node],
    first_id: u32,
    last_id: u32,
    actions: &mut Vec<Action>,
) -> u32 {
    for node in nodes {
        match node {
            Node::Separator => {
                let inserted = unsafe {
                    InsertMenuW(menu, pos, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null())
                };
                if inserted.is_err() {
                    continue;
                }
            }
            Node::Item { label, action, .. } => {
                let id = first_id + actions.len() as u32;
                if id > last_id {
                    break;
                }
                actions.push(action.clone());
                let w = wide(label);
                let inserted = unsafe {
                    InsertMenuW(
                        menu,
                        pos,
                        MF_BYPOSITION | MF_STRING,
                        id as usize,
                        PCWSTR(w.as_ptr()),
                    )
                };
                if inserted.is_err() {
                    actions.pop();
                    continue;
                }
            }
            Node::Submenu { label, children } => {
                let Ok(popup) = (unsafe { CreatePopupMenu() }) else {
                    continue;
                };
                let kept = actions.len();
                insert_nodes(popup, 0, children, first_id, last_id, actions);
                let w = wide(label);
                let inserted = unsafe {
                    InsertMenuW(
                        menu,
                        pos,
                        MF_BYPOSITION | MF_POPUP | MF_STRING,
                        popup.0 as usize,
                        PCWSTR(w.as_ptr()),
                    )
                };
                if inserted.is_err() {
                    // Destroys the popup's own items too.
                    let _ = unsafe { DestroyMenu(popup) };
                    actions.truncate(kept);
                    continue;
                }
            }
        }
        pos += 1;
    }
    pos
}

impl IContextMenu_Impl for ContextMenuHandler_Impl {
    fn QueryContextMenu(
        &self,
        hmenu: HMENU,
        indexmenu: u32,
        idcmdfirst: u32,
        idcmdlast: u32,
        uflags: u32,
    ) -> HRESULT {
        guard_hresult(|| {
            if uflags & CMF_DEFAULTONLY != 0 {
                return S_OK;
            }
            let settings = Settings::load_default();
            let (items, background) = {
                let s = self.state();
                (s.items.clone(), s.background.clone())
            };
            let extended = uflags & CMF_EXTENDEDVERBS != 0;
            let menu: ContextMenu =
                actions::query_menu(&items, background.as_deref(), extended, &settings);
            if menu.top.is_empty() && menu.submenu.is_empty() {
                return S_OK;
            }
            let mut acts = Vec::new();
            let mut nodes = vec![Node::Separator];
            nodes.extend(menu.top.iter().cloned());
            if !menu.submenu.is_empty() {
                nodes.push(Node::Submenu {
                    label: SUBMENU_LABEL.to_owned(),
                    children: menu.submenu.clone(),
                });
            }
            nodes.push(Node::Separator);
            insert_nodes(hmenu, indexmenu, &nodes, idcmdfirst, idcmdlast, &mut acts);
            let count = acts.len() as u32;
            self.state().actions = acts;
            // MAKE_HRESULT(SEVERITY_SUCCESS, FACILITY_NULL, count)
            HRESULT(count as i32)
        })
    }

    fn InvokeCommand(&self, pici: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        guard(|| {
            let info = unsafe { pici.as_ref() }.ok_or(E_POINTER)?;
            let verb = info.lpVerb.0 as usize;
            if verb >> 16 != 0 {
                // String verbs are not supported.
                return Err(E_INVALIDARG.into());
            }
            let action = self
                .state()
                .actions
                .get(verb)
                .cloned()
                .ok_or(E_INVALIDARG)?;
            let dir = module_dir();
            let mut settings = Settings::load_default();
            actions::invoke_with(
                &actions::invoke_args(&action),
                &mut settings,
                &dir.join("koopagit-proc.exe"),
                &dir.join("koopagit-merge.exe"),
            )
            .map_err(|_| E_FAIL.into())
        })
    }

    fn GetCommandString(
        &self,
        _idcmd: usize,
        _utype: u32,
        _preserved: *const u32,
        _pszname: PSTR,
        _cchmax: u32,
    ) -> windows::core::Result<()> {
        // Help strings are optional; Explorer copes with E_NOTIMPL-like failures.
        guard(|| Err(E_INVALIDARG.into()))
    }
}

// ---- class factory and DLL exports ------------------------------------------

#[derive(Clone, Copy)]
enum Kind {
    ContextMenu,
    Overlay(Overlay),
}

#[implement(IClassFactory)]
struct Factory {
    kind: Kind,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        guard(|| {
            if punkouter.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            if riid.is_null() || ppvobject.is_null() {
                return Err(E_POINTER.into());
            }
            let unknown: IUnknown = match self.kind {
                Kind::ContextMenu => ContextMenuHandler::default().into(),
                Kind::Overlay(overlay) => OverlayHandler { overlay }.into(),
            };
            unsafe { unknown.query(riid, ppvobject).ok() }
        })
    }

    fn LockServer(&self, _flock: BOOL) -> windows::core::Result<()> {
        guard(|| Ok(()))
    }
}

/// # Safety
/// Called by COM with valid out-pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    guard_hresult(|| {
        if rclsid.is_null() || ppv.is_null() {
            return E_POINTER;
        }
        let clsid = unsafe { *rclsid };
        let kind = if clsid == CLSID_CONTEXT_MENU {
            Kind::ContextMenu
        } else if let Some(i) = CLSID_OVERLAYS.iter().position(|c| *c == clsid) {
            Kind::Overlay(Overlay::ALL[i])
        } else {
            return CLASS_E_CLASSNOTAVAILABLE;
        };
        let factory: IClassFactory = Factory { kind }.into();
        unsafe { factory.query(riid, ppv) }
    })
}

/// Explorer may unload us when nothing is in use; staying loaded is simpler and safe.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    guard_hresult(|| S_FALSE)
}

/// # Safety
/// Called by the loader.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(instance: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    // A panic fails the load cleanly instead of unwinding into the loader.
    catch_unwind(AssertUnwindSafe(|| {
        if reason == DLL_PROCESS_ATTACH {
            DLL_INSTANCE.store(instance.0 as isize, Ordering::Relaxed);
        }
        BOOL(1)
    }))
    .unwrap_or(BOOL(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;

    fn item(label: &str) -> Node {
        Node::Item {
            label: label.to_owned(),
            help: String::new(),
            action: Action::LaunchMerge(Vec::new()),
        }
    }

    fn sample_nodes() -> Vec<Node> {
        vec![
            Node::Separator,
            item("One"),
            item("Two"),
            Node::Submenu {
                label: "Sub".to_owned(),
                children: vec![item("Three"), item("Four")],
            },
        ]
    }

    #[test]
    fn guard_passes_results_through() {
        assert_eq!(guard(|| Ok(7)).unwrap(), 7);
        let err = guard::<()>(|| Err(E_FAIL.into())).unwrap_err();
        assert_eq!(err.code(), E_FAIL);
    }

    #[test]
    fn guard_turns_a_panic_into_e_unexpected() {
        let err = guard::<()>(|| panic!("boom")).unwrap_err();
        assert_eq!(err.code(), E_UNEXPECTED);
    }

    #[test]
    fn guard_hresult_passes_through_and_catches() {
        assert_eq!(guard_hresult(|| S_FALSE), S_FALSE);
        assert_eq!(guard_hresult(|| panic!("boom")), E_UNEXPECTED);
    }

    #[test]
    fn insert_nodes_fills_a_menu() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        let mut actions = Vec::new();
        let next = insert_nodes(menu, 3, &sample_nodes(), 100, 200, &mut actions);
        assert_eq!(next, 3 + 4);
        assert_eq!(actions.len(), 4);
        assert_eq!(unsafe { GetMenuItemCount(Some(menu)) }, 4);
        let _ = unsafe { DestroyMenu(menu) };
    }

    #[test]
    fn insert_nodes_rolls_back_when_the_menu_is_invalid() {
        let nodes = vec![
            item("One"),
            Node::Submenu {
                label: "Sub".to_owned(),
                children: vec![item("Two"), item("Three")],
            },
        ];
        let mut actions = Vec::new();
        let next = insert_nodes(HMENU::default(), 5, &nodes, 100, 200, &mut actions);
        assert_eq!(next, 5);
        assert!(actions.is_empty());
    }
}
