//! Setup every KoopaGit window gets before it runs: the theme chosen under
//! Settings > General > Theme, F1 and the Help button, the
//! `KOOPAGIT_SNAPSHOT` debug hook and, for
//! the resizable windows, size/position memory (`run`/`show`).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use koopagit_core::settings::Settings;
use slint::ComponentHandle;

use crate::geometry::{self, Geometry, Rect, Tracker};

use crate::{HelpBridge, Theme};

/// Settings key of the Theme combo (a KoopaGit addition, docs/divergences.md).
pub const THEME_KEY: &str = "KoopaGitTheme";

/// The theme of this process: the style new windows get, and the last style
/// that was not Dark, which Ctrl+Alt+D returns to.
struct ThemeState {
    style: i32,
    last_non_dark: i32,
}

fn theme_state() -> &'static Mutex<ThemeState> {
    static STATE: OnceLock<Mutex<ThemeState>> = OnceLock::new();
    STATE.get_or_init(|| {
        // Debug aid alongside KOOPAGIT_SNAPSHOT: render a theme without changing settings.
        let style = if let Some(v) = std::env::var_os("KOOPAGIT_THEME") {
            parse_theme(&v.to_string_lossy())
        } else {
            let settings = koopagit_core::settings::Settings::load_default();
            settings.dword(THEME_KEY, 0).min(2) as i32
        };
        Mutex::new(ThemeState {
            style,
            last_non_dark: if style == 2 { 1 } else { style },
        })
    })
}

/// 0 Classic, 1 Light, 2 Dark.
pub fn theme_style() -> i32 {
    theme_state().lock().map_or(0, |s| s.style)
}

/// Ctrl+Alt+D (`CTheme::SetDarkTheme(!IsDarkTheme())`) on KoopaGit's three
/// styles: from Dark back to the last style that was not Dark, else to Dark.
pub fn toggled_style(current: i32, last_non_dark: i32) -> i32 {
    if current == 2 { last_non_dark } else { 2 }
}

/// Switches the process to the other style and returns it.
fn toggle_theme_style() -> i32 {
    let mut state = theme_state().lock().unwrap_or_else(|e| e.into_inner());
    let next = toggled_style(state.style, state.last_non_dark);
    if state.style != 2 {
        state.last_non_dark = state.style;
    }
    state.style = next;
    next
}

fn parse_theme(v: &str) -> i32 {
    match v.to_ascii_lowercase().as_str() {
        "1" | "light" => 1,
        "2" | "dark" => 2,
        _ => 0,
    }
}

/// Applies the theme to `component` and installs [`install_help`]; call
/// before showing it.
pub fn apply_theme<C>(component: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    let style = theme_style();
    if style != 0 {
        component.global::<Theme>().set_style(style);
    }
    // Ctrl+Alt+D in a dialog: this window changes now, windows opened later
    // use the new style, and the setting is saved.
    let weak = component.as_weak();
    component.global::<Theme>().on_toggle_dark(move || {
        let next = toggle_theme_style();
        if let Some(c) = weak.upgrade() {
            c.global::<Theme>().set_style(next);
        }
        // KOOPAGIT_THEME is a debug aid and must not change the settings.
        if std::env::var_os("KOOPAGIT_THEME").is_none() {
            let mut settings = Settings::load_default();
            settings.set(THEME_KEY, next);
            let _ = settings.save_where(|k| k == THEME_KEY);
        }
    });
    install_help(component);
}

/// Makes F1 and the Help button of `component` open the manual page of the
/// topic the dialog sends (`crate::help::open`).
pub fn install_help<C>(component: &C)
where
    C: ComponentHandle,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    component
        .global::<HelpBridge>()
        .on_open(|topic| crate::help::open(&topic));
}

/// Theme plus the snapshot hook: the common setup before `run()`/`show()`.
pub fn prepare<C>(component: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    apply_theme(component);
    crate::snapshot::arm(component);
}

/// Names windows are remembered under (`TortoiseProc\ResizableState\<name>`);
/// upstream's `EnableSaveRestore` names where TortoiseGit has the dialog.
pub mod names {
    pub const LOG: &str = "LogDlg";
    pub const FILE_DIFF: &str = "FileDiffDlg";
    pub const COMMIT: &str = "CommitDlg";
    pub const SETTINGS: &str = "SettingsDlg";
    pub const REPO_BROWSER: &str = "Reposbrowser";
    pub const SYNC: &str = "SyncDlg";
    pub const REBASE: &str = "RebaseDlg";
    pub const BROWSE_REFS: &str = "BrowseRefs";
    pub const REFLOG: &str = "RefLogDlg";
    pub const REV_GRAPH: &str = "RevisionGraphDlg";
    pub const WORKING_TREE: &str = "WorkingTreeDlg";
    pub const LFS_LOCKS: &str = "LFSLocksDlg";
    pub const PROGRESS: &str = "GITProgressDlg";
    pub const LIST_PROGRESS: &str = "GitProgressListDlg";
    pub const MERGE_DIFF: &str = "KoopaGitMergeDiff";
    pub const MERGE_CONFLICT: &str = "KoopaGitMergeConflict";
    pub const UDIFF: &str = "KoopaGitUDiff";
    pub const BLAME: &str = "KoopaGitBlame";
    pub const SUBMODULE_UPDATE: &str = "SubmoduleUpdateDlg";
}

/// A value remembered with a window besides its geometry (a divider
/// position, a pane's visibility), stored under `<window>\<key>`.
pub struct Extra {
    key: &'static str,
    get: Box<dyn Fn() -> String>,
    set: Box<dyn Fn(&str)>,
}

impl Extra {
    /// A length in logical px; restored only when it parses as a positive number.
    pub fn length(
        key: &'static str,
        get: impl Fn() -> f32 + 'static,
        set: impl Fn(f32) + 'static,
    ) -> Extra {
        Extra {
            key,
            get: Box::new(move || format!("{}", get().round())),
            set: Box::new(move |v| {
                if let Ok(v) = v.trim().parse::<f32>()
                    && v.is_finite()
                    && v > 0.0
                {
                    set(v);
                }
            }),
        }
    }

    /// A flag stored as `0`/`1`.
    pub fn flag(
        key: &'static str,
        get: impl Fn() -> bool + 'static,
        set: impl Fn(bool) + 'static,
    ) -> Extra {
        Extra {
            key,
            get: Box::new(move || u8::from(get()).to_string()),
            set: Box::new(move |v| match v.trim() {
                "0" => set(false),
                "1" => set(true),
                _ => {}
            }),
        }
    }
}

/// The geometry to restore from a stored value, if it is usable.
pub fn restore_plan(stored: Option<&str>) -> Option<Geometry> {
    stored.and_then(Geometry::parse)
}

/// Shows `c` modally like `c.run()`, restoring and then saving its geometry.
pub fn run<C>(c: &C, name: &'static str) -> Result<(), slint::PlatformError>
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    run_with(c, name, Vec::new())
}

/// [`run`] plus extra remembered values.
pub fn run_with<C>(
    c: &C,
    name: &'static str,
    extras: Vec<Extra>,
) -> Result<(), slint::PlatformError>
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    arm(c, name, extras);
    let r = c.run();
    // Every window is hidden once the event loop has ended, including
    // non-modal ones whose hidden tick never came.
    flush_all();
    r
}

/// Shows `c` without blocking (for `show()` + `keep_alive` windows); its
/// geometry is saved once it is hidden.
pub fn show<C>(c: &C, name: &'static str) -> Result<(), slint::PlatformError>
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    show_with(c, name, Vec::new())
}

/// [`show`] plus extra remembered values.
pub fn show_with<C>(
    c: &C,
    name: &'static str,
    extras: Vec<Extra>,
) -> Result<(), slint::PlatformError>
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    arm(c, name, extras);
    c.show()
}

/// Saves the geometry of a window shown through [`run`]/[`show`] now,
/// unless it was saved already.
pub fn save_now<C: ComponentHandle>(c: &C) {
    let id = window_id(c.window());
    let mem = MEMORY.with(|m| m.borrow().iter().find(|e| e.id == id).cloned());
    if let Some(mem) = mem {
        mem.save();
    }
}

thread_local! {
    static MEMORY: RefCell<Vec<Rc<Memory>>> = const { RefCell::new(Vec::new()) };
}

fn window_id(w: &slint::Window) -> usize {
    w as *const slint::Window as usize
}

/// What a window's state reads from the live window.
struct Sample {
    pos: (i32, i32),
    size: (u32, u32),
    maximized: bool,
    visible: bool,
}

struct Memory {
    id: usize,
    name: &'static str,
    extras: Vec<Extra>,
    tracker: RefCell<Tracker>,
    position_supported: Cell<bool>,
    guarded: Cell<bool>,
    saved: Cell<bool>,
    read: Box<dyn Fn() -> Option<Sample>>,
    timer: slint::Timer,
}

impl Memory {
    fn sample(&self) -> Option<Sample> {
        let s = (self.read)()?;
        if s.visible {
            let pos = self.position_supported.get().then_some(s.pos);
            self.tracker.borrow_mut().sample(pos, s.size, s.maximized);
        }
        Some(s)
    }

    fn save(&self) {
        if self.saved.replace(true) {
            return;
        }
        self.timer.stop();
        // A hidden window keeps its size and position but not its maximized
        // state, so the last sample taken while shown wins for that.
        let maximized = self.tracker.borrow().result().is_some_and(|g| g.maximized);
        if !maximized && let Some(s) = (self.read)() {
            let pos = self.position_supported.get().then_some(s.pos);
            self.tracker.borrow_mut().sample(pos, s.size, false);
        }
        let mut settings = Settings::load_default();
        if let Some(g) = self.tracker.borrow().result() {
            settings.set(&geometry::key(self.name), g.format());
        }
        for e in &self.extras {
            settings.set(&geometry::sub_key(self.name, e.key), (e.get)());
        }
        if let Err(e) = settings.save() {
            eprintln!("koopagit: could not save the window size: {e}");
        }
        let id = self.id;
        MEMORY.with(|m| m.borrow_mut().retain(|e| e.id != id || !e.saved.get()));
    }
}

fn flush_all() {
    let pending: Vec<Rc<Memory>> = MEMORY.with(|m| m.borrow().clone());
    for mem in pending {
        mem.save();
    }
}

/// Theme, snapshot hook, restore, and the sampling timer.
fn arm<C>(c: &C, name: &'static str, extras: Vec<Extra>)
where
    C: ComponentHandle + 'static,
    for<'a> Theme<'a>: slint::Global<'a, C>,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    prepare(c);
    let settings = Settings::load_default();
    let window = c.window();
    let mut tracker = Tracker::default();
    if let Some(g) = restore_plan(settings.get(&geometry::key(name))) {
        window.set_size(slint::LogicalSize::new(g.size.0 as f32, g.size.1 as f32));
        if let Some((x, y)) = g.pos {
            window.set_position(slint::PhysicalPosition::new(x, y));
        }
        if g.maximized {
            window.set_maximized(true);
        }
        tracker.sample(g.pos, g.size, false);
        tracker.sample(None, g.size, g.maximized);
    }
    for e in &extras {
        if let Some(v) = settings.get(&geometry::sub_key(name, e.key)) {
            (e.set)(v);
        }
    }
    let weak = c.as_weak();
    let read = Box::new(move || {
        let c = weak.upgrade()?;
        let w = c.window();
        let size = w.size().to_logical(w.scale_factor());
        let pos = w.position();
        Some(Sample {
            pos: (pos.x, pos.y),
            size: (size.width.round() as u32, size.height.round() as u32),
            maximized: w.is_maximized(),
            visible: w.is_visible(),
        })
    });
    let id = window_id(window);
    // A released window's address can be reused by this one before the old entry's timer has
    // saved it (a hidden window kept by `keep_alive` is freed some time after it hides), so
    // save the old entry first when its window is gone.
    let stale: Vec<Rc<Memory>> = MEMORY.with(|m| {
        let mut m = m.borrow_mut();
        let (stale, keep) = m.drain(..).partition(|e| e.id == id);
        *m = keep;
        stale
    });
    for old in stale {
        if (old.read)().is_none() {
            old.save();
        }
    }
    let mem = Rc::new(Memory {
        id,
        name,
        extras,
        tracker: RefCell::new(tracker),
        position_supported: Cell::new(true),
        guarded: Cell::new(false),
        saved: Cell::new(false),
        read,
        timer: slint::Timer::default(),
    });
    MEMORY.with(|m| m.borrow_mut().push(mem.clone()));

    let weak_mem = Rc::downgrade(&mem);
    let weak_c = c.as_weak();
    slint::Timer::single_shot(Duration::ZERO, {
        let weak_mem = weak_mem.clone();
        let weak_c = weak_c.clone();
        move || guard(&weak_mem, &weak_c)
    });
    mem.timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(500),
        move || {
            guard(&weak_mem, &weak_c);
            let Some(mem) = weak_mem.upgrade() else {
                return;
            };
            match mem.sample() {
                Some(s) if s.visible => {}
                _ => mem.save(),
            }
        },
    );
}

/// Once the native window exists: keeps it on a monitor and no bigger than
/// one, and learns whether the platform lets windows be placed (it doesn't
/// on native Wayland).
fn guard<C: ComponentHandle>(mem: &Weak<Memory>, c: &slint::Weak<C>) {
    use slint::winit_030::WinitWindowAccessor;
    let (Some(mem), Some(c)) = (mem.upgrade(), c.upgrade()) else {
        return;
    };
    if mem.guarded.get() {
        return;
    }
    let window = c.window();
    let Some(info) = window.with_winit_window(|w| {
        let monitors: Vec<Rect> = w
            .available_monitors()
            .map(|m| {
                let (p, s) = (m.position(), m.size());
                Rect {
                    x: p.x,
                    y: p.y,
                    w: s.width,
                    h: s.height,
                }
            })
            .collect();
        let primary = w.primary_monitor().map(|m| {
            let (p, s) = (m.position(), m.size());
            Rect {
                x: p.x,
                y: p.y,
                w: s.width,
                h: s.height,
            }
        });
        let pos = w.outer_position().ok().map(|p| (p.x, p.y));
        let size = w.outer_size();
        (monitors, primary, pos, (size.width, size.height))
    }) else {
        // No winit window (yet, or the testing backend): try again on the
        // next tick; positions are assumed to work meanwhile.
        return;
    };
    mem.guarded.set(true);
    let (monitors, primary, pos, size_px) = info;
    mem.position_supported.set(pos.is_some());
    let Some(home) = primary.or_else(|| monitors.first().copied()) else {
        return;
    };
    let mut size_px = size_px;
    let current = pos.and_then(|p| {
        let (cx, cy) = (p.0 + size_px.0 as i32 / 2, p.1 + size_px.1 as i32 / 2);
        monitors
            .iter()
            .find(|m| cx >= m.x && cx < m.x + m.w as i32 && cy >= m.y && cy < m.y + m.h as i32)
            .copied()
    });
    let target = current.unwrap_or(home);
    if !window.is_maximized()
        && let Some((w, h)) = geometry::fit(size_px, target)
    {
        window.set_size(slint::PhysicalSize::new(w, h));
        size_px = (w, h);
    }
    if let Some(p) = pos
        && !geometry::on_screen(p, size_px, &monitors)
    {
        let x = home.x + (home.w.saturating_sub(size_px.0) / 2) as i32;
        let y = home.y + (home.h.saturating_sub(size_px.1) / 2) as i32;
        window.set_position(slint::PhysicalPosition::new(x, y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_alt_d_goes_to_dark_and_back_to_the_last_non_dark_style() {
        // Classic user: Classic, Dark, Classic.
        assert_eq!(toggled_style(0, 0), 2);
        assert_eq!(toggled_style(2, 0), 0);
        // Light user.
        assert_eq!(toggled_style(1, 1), 2);
        assert_eq!(toggled_style(2, 1), 1);
    }

    #[test]
    fn theme_names_and_numbers() {
        assert_eq!(parse_theme("dark"), 2);
        assert_eq!(parse_theme("Light"), 1);
        assert_eq!(parse_theme("2"), 2);
        assert_eq!(parse_theme("classic"), 0);
        assert_eq!(parse_theme("bogus"), 0);
    }
}
