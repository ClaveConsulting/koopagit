//! The COM classes and DLL exports (Windows only).

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU16, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::registry::{self, Key, Removal, Root, Scope};
use crate::text::{copy_utf8, copy_utf16};
use koopagit_core::Repo;
use koopagit_core::settings::Settings;
use koopagit_shell::actions;
use koopagit_shell::actions::MenuQuery;
use koopagit_shell::expiring::Expiring;
use koopagit_shell::menu::{Action, ContextMenu, Keys, Node, strip_accelerators};
use koopagit_shell::overlay::{Overlay, OverlaySet, OverlaySettings, overlay_for_path};
use koopagit_shell::pathfile;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER,
    E_UNEXPECTED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, HINSTANCE, S_FALSE, S_OK,
    WAIT_OBJECT_0, WIN32_ERROR,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, DVASPECT_CONTENT, FORMATETC,
    IClassFactory, IClassFactory_Impl, IDataObject, IPersistFile, STGM_READ, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegSetValueExW,
};
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_DEFAULTONLY, CMF_EXTENDEDVERBS, CMF_VERBSONLY, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
    DragQueryFileW, GCS_HELPTEXTA, GCS_HELPTEXTW, GCS_VERBA, GCS_VERBW, HDROP, IContextMenu,
    IContextMenu_Impl, ISIOI_ICONFILE, ISIOI_ICONINDEX, IShellExtInit, IShellExtInit_Impl,
    IShellIconOverlayIdentifier, IShellIconOverlayIdentifier_Impl, IShellLinkW, SHCNE_ASSOCCHANGED,
    SHCNF_IDLIST, SHChangeNotify, SHGetNameFromIDList, SIGDN_FILESYSPATH, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, InsertMenuItemW,
    MENU_ITEM_MASK, MENUITEMINFOW, MFT_SEPARATOR, MIIM_DATA, MIIM_FTYPE, MIIM_ID, MIIM_STRING,
    MIIM_SUBMENU,
};
use windows::core::{
    BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PSTR, PWSTR, Ref, implement, w,
};

/// CLSID of the context-menu handler.
const CLSID_CONTEXT_MENU: GUID = GUID::from_u128(registry::CONTEXT_MENU_CLSID);

/// CLSIDs of the overlay handlers, in [`Overlay::ALL`] order.
const CLSID_OVERLAYS: [GUID; 9] = {
    let mut guids = [GUID::zeroed(); 9];
    let mut i = 0;
    while i < guids.len() {
        guids[i] = GUID::from_u128(registry::OVERLAY_CLSIDS[i]);
        i += 1;
    }
    guids
};

static DLL_INSTANCE: AtomicIsize = AtomicIsize::new(0);

/// The full path of this DLL. The buffer doubles until the path fits.
fn module_path() -> Option<OsString> {
    let module = HINSTANCE(DLL_INSTANCE.load(Ordering::Relaxed) as *mut c_void);
    let mut buf = vec![0u16; 260];
    loop {
        let len = unsafe { GetModuleFileNameW(Some(module.into()), &mut buf) } as usize;
        if len == 0 {
            return None;
        }
        if len < buf.len() {
            return Some(OsString::from_wide(&buf[..len]));
        }
        if buf.len() >= 1 << 16 {
            return None;
        }
        buf.resize(buf.len() * 2, 0);
    }
}

/// The directory containing this DLL (where `koopagit-proc.exe` and the icons live).
fn module_dir() -> PathBuf {
    let path = PathBuf::from(module_path().unwrap_or_default());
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

/// The auto-reset event `koopagit-proc` sets when a command changed a working
/// tree (upstream's `TortoiseGitCacheInvalidationEvent`), opened once and kept for
/// the life of the DLL. Stored as an integer because a `HANDLE` is not `Sync`;
/// 0 means it could not be opened, and the cache then only expires.
static INVALIDATION_EVENT: OnceLock<usize> = OnceLock::new();

/// Whether the launcher set the invalidation event since the last check. The
/// event is auto-reset, so this check consumes it, as upstream's does.
fn cache_invalidated() -> bool {
    let event = *INVALIDATION_EVENT.get_or_init(|| {
        // SAFETY: a valid, NUL-terminated name; the handle is never closed.
        unsafe { CreateEventW(None, false, false, w!("KoopaGitCacheInvalidationEvent")) }
            .map_or(0, |h| h.0 as usize)
    });
    // SAFETY: `event` is the handle opened above, still open.
    event != 0 && unsafe { WaitForSingleObject(HANDLE(event as *mut c_void), 0) } == WAIT_OBJECT_0
}

/// The overlay for `path`. No lock is held while the status is computed, so
/// two threads that miss at the same time each compute it once.
fn cached_overlay(path: PathBuf) -> Option<Overlay> {
    if cache_invalidated() {
        lock(&LAST_STATUS).clear();
    }
    let hit = lock(&LAST_STATUS).get(&path, Instant::now()).copied();
    if let Some(overlay) = hit {
        return overlay;
    }
    let mut settings = overlay_settings();
    // "Disable status cache for elevated processes": an elevated Explorer
    // (or file dialog) shows no overlays.
    if settings.only_non_elevated && process_is_elevated() {
        return None;
    }
    settings.loaded = OverlaySet::from_bits(LOADED.load(Ordering::Relaxed));
    let overlay = overlay_for_path(&path, &settings);
    lock(&LAST_STATUS).put(path, overlay, Instant::now());
    overlay
}

/// Whether the process that loaded the extension runs elevated
/// (`TokenElevation`), read once per process.
fn process_is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| {
        let mut token = HANDLE::default();
        // SAFETY: the pseudo handle of this process; `token` is closed below.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        // SAFETY: the buffer is a TOKEN_ELEVATION of the size passed.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                Some(std::ptr::from_mut(&mut elevation).cast::<c_void>()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        }
        .is_ok();
        // SAFETY: `token` was opened above and is not used after this.
        let _ = unsafe { CloseHandle(token) };
        ok && elevation.TokenIsElevated != 0
    })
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

/// `CMIC_MASK_UNICODE`: `CMINVOKECOMMANDINFOEX.lpVerbW` is valid.
const CMIC_MASK_UNICODE: u32 = 0x4000;
/// Upstream's help text for an entry that has none (`IDS_MENUDESCDEFAULT`).
const DEFAULT_HELP: &str = "no description for this command is available";
/// Buffer for a shortcut's target (the longest extended-length path).
const MAX_TARGET: usize = 32_768;

/// Its address marks every item this extension inserts (`dwItemData`), so the
/// menu is never added twice when a folder matches both `Directory` and
/// `Folder` (spec-shell §1.1 exit 11).
static MENU_MARKER: u8 = 0;

fn marker() -> usize {
    &MENU_MARKER as *const u8 as usize
}

/// One command of the inserted menu, at offset `idCmdFirst + index`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuEntry {
    /// The clicked item, with its Shift and Ctrl actions ([`Node::action_for`]).
    item: Node,
    /// The label without accelerators (`GCS_VERB*`, string `InvokeCommand`).
    verb: String,
    /// The status-bar text (`GCS_HELPTEXT*`).
    help: String,
}

#[derive(Default)]
struct MenuState {
    items: Vec<PathBuf>,
    background: Option<PathBuf>,
    entries: Vec<MenuEntry>,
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

/// The file-system path of a folder's ID list, without a length limit.
/// `None` for a library or another folder that is not on the file system.
fn folder_path(pidl: *const ITEMIDLIST) -> Option<PathBuf> {
    let name = unsafe { SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH) }.ok()?;
    let path = PathBuf::from(OsString::from_wide(unsafe { name.as_wide() }));
    unsafe { CoTaskMemFree(Some(name.0 as *const c_void)) };
    Some(path)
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
                state.background = folder_path(pidlfolder);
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

/// A `MENUITEMINFOW` that marks the item with [`marker`].
fn marked_item(mask: MENU_ITEM_MASK) -> MENUITEMINFOW {
    MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: mask | MIIM_DATA,
        dwItemData: marker(),
        ..Default::default()
    }
}

/// Whether `menu` already holds an item this extension inserted.
fn menu_has_marker(menu: HMENU) -> bool {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    (0..count.max(0) as u32).any(|i| {
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_DATA,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, i, true, &mut info) }.is_ok() && info.dwItemData == marker()
    })
}

/// Inserts `nodes` into `menu` at `pos`, recording entries; returns the next position.
///
/// Every inserted separator, item and popup carries [`marker`]. `pos`
/// advances only when an insert succeeds. A failed item gives its entry back,
/// so command ids stay contiguous and the count returned by
/// `QueryContextMenu` matches the items that exist. A failed popup is
/// destroyed, with its children's entries.
fn insert_nodes(
    menu: HMENU,
    mut pos: u32,
    nodes: &[Node],
    first_id: u32,
    last_id: u32,
    entries: &mut Vec<MenuEntry>,
) -> u32 {
    for node in nodes {
        match node {
            Node::Separator => {
                let info = MENUITEMINFOW {
                    fType: MFT_SEPARATOR,
                    ..marked_item(MIIM_FTYPE)
                };
                if unsafe { InsertMenuItemW(menu, pos, true, &info) }.is_err() {
                    continue;
                }
            }
            Node::Item { label, help, .. } => {
                let id = first_id + entries.len() as u32;
                if id > last_id {
                    break;
                }
                entries.push(MenuEntry {
                    item: node.clone(),
                    verb: strip_accelerators(label),
                    help: if help.is_empty() {
                        DEFAULT_HELP.to_owned()
                    } else {
                        help.clone()
                    },
                });
                let mut w = wide(label);
                let info = MENUITEMINFOW {
                    wID: id,
                    dwTypeData: PWSTR(w.as_mut_ptr()),
                    ..marked_item(MIIM_ID | MIIM_STRING)
                };
                if unsafe { InsertMenuItemW(menu, pos, true, &info) }.is_err() {
                    entries.pop();
                    continue;
                }
            }
            Node::Submenu { label, children } => {
                let Ok(popup) = (unsafe { CreatePopupMenu() }) else {
                    continue;
                };
                let kept = entries.len();
                insert_nodes(popup, 0, children, first_id, last_id, entries);
                let mut w = wide(label);
                let info = MENUITEMINFOW {
                    hSubMenu: popup,
                    dwTypeData: PWSTR(w.as_mut_ptr()),
                    ..marked_item(MIIM_SUBMENU | MIIM_STRING)
                };
                if unsafe { InsertMenuItemW(menu, pos, true, &info) }.is_err() {
                    // Destroys the popup's own items too.
                    let _ = unsafe { DestroyMenu(popup) };
                    entries.truncate(kept);
                    continue;
                }
            }
        }
        pos += 1;
    }
    pos
}

/// The target of a shortcut (`.lnk`, any case); any other path is its own
/// target. `None` when the shortcut cannot be read or has no path.
fn shortcut_target(path: &Path) -> Option<PathBuf> {
    let is_lnk = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    if !is_lnk {
        return Some(path.to_owned());
    }
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = link.cast().ok()?;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe { file.Load(PCWSTR(name.as_ptr()), STGM_READ) }.ok()?;
    let mut buf = vec![0u16; MAX_TARGET];
    unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0) }.ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (len > 0).then(|| PathBuf::from(OsString::from_wide(&buf[..len])))
}

/// The registered id of TortoiseGit's patch clipboard format.
fn patch_format() -> u32 {
    let name = wide("TGIT_UNIFIEDDIFF");
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) }
}

/// Whether the clipboard holds `format` (0, an unregistered format, never).
fn clipboard_has(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

/// The bytes of the `TGIT_UNIFIEDDIFF` clipboard data, or `None` when the
/// clipboard cannot be opened or holds no such data.
fn clipboard_patch() -> Option<Vec<u8>> {
    let format = patch_format();
    if format == 0 {
        return None;
    }
    unsafe { OpenClipboard(None) }.ok()?;
    let bytes = (|| {
        let handle = unsafe { GetClipboardData(format) }.ok()?;
        let global = HGLOBAL(handle.0);
        let ptr = unsafe { GlobalLock(global) };
        if ptr.is_null() {
            return None;
        }
        let size = unsafe { GlobalSize(global) };
        let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) }.to_vec();
        let _ = unsafe { GlobalUnlock(global) };
        Some(bytes)
    })();
    let _ = unsafe { CloseClipboard() };
    bytes
}

/// Whether `key` is held down now.
fn key_down(key: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(key.0)) } as u16) & 0x8000 != 0
}

/// The verb `InvokeCommand` was called with, or `None` for a command offset.
///
/// # Safety
/// `info` points to a `CMINVOKECOMMANDINFO` of at least `info.cbSize` bytes.
unsafe fn string_verb(info: &CMINVOKECOMMANDINFO) -> Option<String> {
    let ex_size = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
    if info.cbSize >= ex_size && info.fMask & CMIC_MASK_UNICODE != 0 {
        let ex = unsafe { &*(info as *const CMINVOKECOMMANDINFO).cast::<CMINVOKECOMMANDINFOEX>() };
        if (ex.lpVerbW.0 as usize) >> 16 != 0 {
            return Some(String::from_utf16_lossy(unsafe { ex.lpVerbW.as_wide() }));
        }
    }
    if (info.lpVerb.0 as usize) >> 16 != 0 {
        return Some(String::from_utf8_lossy(unsafe { info.lpVerb.as_bytes() }).into_owned());
    }
    None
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
            // Spec-shell §1.1 exit 11: another of our classes already added it.
            if menu_has_marker(hmenu) {
                return S_OK;
            }
            let (items, background) = {
                let s = self.state();
                (s.items.clone(), s.background.clone())
            };
            // Spec-shell §1.1 exit 10: a shortcut's menu (Start menu, desktop)
            // shows entries only when its target is in a working tree.
            if uflags & CMF_VERBSONLY != 0 && items.len() == 1 {
                match shortcut_target(&items[0]) {
                    Some(target) if Repo::is_in_working_tree(&target) => {}
                    _ => return S_OK,
                }
            }
            let settings = Settings::load_default();
            let query = MenuQuery {
                extended: uflags & CMF_EXTENDEDVERBS != 0,
                patch_in_clipboard: clipboard_has(patch_format()),
                paths_in_clipboard: clipboard_has(u32::from(CF_HDROP.0)),
            };
            let menu: ContextMenu =
                actions::query_menu(&items, background.as_deref(), query, &settings);
            if menu.top.is_empty() && menu.submenu.is_empty() {
                return S_OK;
            }
            let mut entries = Vec::new();
            let mut nodes = vec![Node::Separator];
            nodes.extend(menu.top.iter().cloned());
            if !menu.submenu.is_empty() {
                nodes.push(Node::Submenu {
                    label: menu.submenu_label.clone(),
                    children: menu.submenu.clone(),
                });
            }
            nodes.push(Node::Separator);
            insert_nodes(
                hmenu,
                indexmenu,
                &nodes,
                idcmdfirst,
                idcmdlast,
                &mut entries,
            );
            let count = entries.len() as u32;
            self.state().entries = entries;
            // MAKE_HRESULT(SEVERITY_SUCCESS, FACILITY_NULL, count)
            HRESULT(count as i32)
        })
    }

    fn InvokeCommand(&self, pici: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        guard(|| {
            let info = unsafe { pici.as_ref() }.ok_or(E_POINTER)?;
            let action = {
                let state = self.state();
                let entry = match unsafe { string_verb(info) } {
                    Some(verb) => state.entries.iter().find(|e| e.verb == verb),
                    None => state.entries.get(info.lpVerb.0 as usize),
                };
                // Upstream reads the keys at the click (`GetAsyncKeyState`).
                let keys = Keys {
                    shift: key_down(VK_SHIFT),
                    ctrl: key_down(VK_CONTROL),
                };
                let entry = entry.ok_or(E_INVALIDARG)?;
                entry.item.action_for(keys).ok_or(E_INVALIDARG)?.clone()
            };
            let dir = module_dir();
            if let Action::ApplyClipboardPatch { .. } = action {
                let patch = clipboard_patch().ok_or(E_FAIL)?;
                let args = actions::invoke_args(&action);
                return actions::apply_clipboard_patch(
                    &patch,
                    &args[1..],
                    &pathfile::temp_dir(),
                    &dir.join("koopagit-merge.exe"),
                )
                .map_err(|_| E_FAIL.into());
            }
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
        idcmd: usize,
        utype: u32,
        _preserved: *const u32,
        pszname: PSTR,
        cchmax: u32,
    ) -> windows::core::Result<()> {
        guard(|| {
            if pszname.is_null() || cchmax == 0 {
                return Err(E_INVALIDARG.into());
            }
            let state = self.state();
            let entry = state.entries.get(idcmd).ok_or(E_INVALIDARG)?;
            let len = cchmax as usize;
            let copied = match utype {
                GCS_HELPTEXTW | GCS_VERBW => {
                    let text = if utype == GCS_HELPTEXTW {
                        &entry.help
                    } else {
                        &entry.verb
                    };
                    // The caller's buffer holds `cchmax` UTF-16 units.
                    let buf =
                        unsafe { std::slice::from_raw_parts_mut(pszname.0.cast::<u16>(), len) };
                    copy_utf16(text, buf)
                }
                GCS_HELPTEXTA | GCS_VERBA => {
                    let text = if utype == GCS_HELPTEXTA {
                        &entry.help
                    } else {
                        &entry.verb
                    };
                    let buf = unsafe { std::slice::from_raw_parts_mut(pszname.0, len) };
                    copy_utf8(text, buf)
                }
                _ => false,
            };
            if copied {
                Ok(())
            } else {
                Err(E_INVALIDARG.into())
            }
        })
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

// ---- self-registration ------------------------------------------------------

fn hkey(root: Root) -> HKEY {
    match root {
        Root::LocalMachine => HKEY_LOCAL_MACHINE,
        Root::CurrentUser => HKEY_CURRENT_USER,
    }
}

/// Creates `key` and writes its values as `REG_SZ`.
fn write_key(key: &Key) -> Result<(), WIN32_ERROR> {
    let path = wide(&key.path);
    let mut handle = HKEY::default();
    let err = unsafe {
        RegCreateKeyExW(
            hkey(key.root),
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut handle,
            None,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(err);
    }
    let mut result = Ok(());
    for (name, data) in &key.values {
        let name = wide(name);
        let data = wide(data);
        let bytes: Vec<u8> = data.iter().flat_map(|u| u.to_le_bytes()).collect();
        let err =
            unsafe { RegSetValueExW(handle, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&bytes)) };
        if err != ERROR_SUCCESS {
            result = Err(err);
            break;
        }
    }
    let _ = unsafe { RegCloseKey(handle) };
    result
}

/// Removes everything `unregister_keys(scope)` names. A key or value that
/// does not exist counts as removed. Returns the first other error, after
/// every removal was tried.
fn remove_keys(scope: Scope) -> Result<(), WIN32_ERROR> {
    let mut first = Ok(());
    for removal in registry::unregister_keys(scope) {
        let err = match &removal {
            Removal::Tree { root, path } => {
                let path = wide(path);
                unsafe { RegDeleteTreeW(hkey(*root), PCWSTR(path.as_ptr())) }
            }
            Removal::Value { root, path, name } => {
                let path = wide(path);
                let name = wide(name);
                unsafe {
                    RegDeleteKeyValueW(hkey(*root), PCWSTR(path.as_ptr()), PCWSTR(name.as_ptr()))
                }
            }
        };
        if err != ERROR_SUCCESS && err != ERROR_FILE_NOT_FOUND && first.is_ok() {
            first = Err(err);
        }
    }
    first
}

/// Writes every key for `scope`, with this DLL as the server. On the first
/// failure the keys written so far are removed again.
fn register(scope: Scope) -> HRESULT {
    let Some(dll) = module_path().and_then(|p| p.into_string().ok()) else {
        return E_FAIL;
    };
    for key in registry::register_keys(scope, &dll) {
        if let Err(err) = write_key(&key) {
            let _ = remove_keys(scope);
            return err.to_hresult();
        }
    }
    notify_association_change();
    S_OK
}

fn unregister(scope: Scope) -> HRESULT {
    match remove_keys(scope) {
        Ok(()) => {
            notify_association_change();
            S_OK
        }
        Err(err) => err.to_hresult(),
    }
}

/// Tells Explorer that the shell extensions changed.
fn notify_association_change() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// `regsvr32 koopagit_explorer.dll`: registers for every user (HKLM, admin).
#[unsafe(no_mangle)]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    guard_hresult(|| register(Scope::Machine))
}

/// `regsvr32 /u koopagit_explorer.dll`: removes the every-user registration.
#[unsafe(no_mangle)]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    guard_hresult(|| unregister(Scope::Machine))
}

/// `regsvr32 /n /i:user koopagit_explorer.dll` registers for the current user
/// only (HKCU, no admin); `/u /n /i:user` removes it. An empty command line
/// or `machine` works on every user's registration.
///
/// # Safety
/// `cmdline` is null or a NUL-terminated UTF-16 string.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllInstall(install: BOOL, cmdline: PCWSTR) -> HRESULT {
    guard_hresult(|| {
        let cmdline =
            (!cmdline.is_null()).then(|| String::from_utf16_lossy(unsafe { cmdline.as_wide() }));
        let Some(scope) = registry::install_scope(cmdline.as_deref().map(str::trim)) else {
            return E_INVALIDARG;
        };
        if install.as_bool() {
            register(scope)
        } else {
            unregister(scope)
        }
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
    use koopagit_shell::menu::SUBMENU_LABEL;

    fn item(label: &str) -> Node {
        Node::item(label, "", Action::LaunchMerge(Vec::new()))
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
        let mut entries = Vec::new();
        let next = insert_nodes(menu, 3, &sample_nodes(), 100, 200, &mut entries);
        assert_eq!(next, 3 + 4);
        assert_eq!(entries.len(), 4);
        assert_eq!(unsafe { GetMenuItemCount(Some(menu)) }, 4);
        let _ = unsafe { DestroyMenu(menu) };
    }

    #[test]
    fn insert_nodes_records_verbs_and_help() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        let nodes = vec![
            Node::item(
                "Git &Commit -> \"main\"...",
                "Commit your changes",
                Action::LaunchMerge(Vec::new()),
            ),
            Node::Submenu {
                label: SUBMENU_LABEL.to_owned(),
                children: vec![item("Show &log")],
            },
        ];
        let mut entries = Vec::new();
        insert_nodes(menu, 0, &nodes, 100, 200, &mut entries);
        let verbs: Vec<&str> = entries.iter().map(|e| e.verb.as_str()).collect();
        assert_eq!(verbs, ["Git Commit -> \"main\"...", "Show log"]);
        assert_eq!(entries[0].help, "Commit your changes");
        assert_eq!(entries[1].help, DEFAULT_HELP);
        let _ = unsafe { DestroyMenu(menu) };
    }

    #[test]
    fn inserted_items_carry_the_marker() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        assert!(!menu_has_marker(menu));
        let mut entries = Vec::new();
        insert_nodes(menu, 0, &sample_nodes(), 100, 200, &mut entries);
        assert!(menu_has_marker(menu));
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
        let mut entries = Vec::new();
        let next = insert_nodes(HMENU::default(), 5, &nodes, 100, 200, &mut entries);
        assert_eq!(next, 5);
        assert!(entries.is_empty());
    }
}
