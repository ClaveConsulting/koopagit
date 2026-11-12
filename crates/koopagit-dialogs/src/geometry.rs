//! Window geometry memory: the stored value format, on-screen checks and the
//! tracker that keeps the last normal rectangle while a window is maximized.

/// Settings prefix upstream uses for `CResizableStandAloneDialog` state.
pub const PREFIX: &str = r"TortoiseProc\ResizableState";

/// Key holding one window's geometry.
pub fn key(window: &str) -> String {
    format!("{PREFIX}\\{window}")
}

/// Key holding a divider position or flag of one window.
pub fn sub_key(window: &str, name: &str) -> String {
    format!("{PREFIX}\\{window}\\{name}")
}

/// A saved window placement. Position is physical px (absent where the
/// platform can't place windows); size is logical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub pos: Option<(i32, i32)>,
    pub size: (u32, u32),
    pub maximized: bool,
}

/// Windows smaller than this were never really sized by anyone.
const MIN_SIDE: u32 = 100;

impl Geometry {
    /// Parses `"x,y,w,h,m"` or `",,w,h,m"`.
    pub fn parse(s: &str) -> Option<Geometry> {
        let parts: Vec<&str> = s.split(',').map(str::trim).collect();
        let [x, y, w, h, m] = parts.as_slice() else {
            return None;
        };
        let pos = match (x.is_empty(), y.is_empty()) {
            (true, true) => None,
            (false, false) => Some((x.parse().ok()?, y.parse().ok()?)),
            _ => return None,
        };
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        if w < MIN_SIDE || h < MIN_SIDE {
            return None;
        }
        let maximized = match *m {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        Some(Geometry {
            pos,
            size: (w, h),
            maximized,
        })
    }

    pub fn format(&self) -> String {
        let (x, y) = match self.pos {
            Some((x, y)) => (x.to_string(), y.to_string()),
            None => (String::new(), String::new()),
        };
        format!(
            "{x},{y},{},{},{}",
            self.size.0,
            self.size.1,
            u8::from(self.maximized)
        )
    }
}

/// A monitor's area in physical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

fn overlap(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

/// True when enough of the window's title strip is on some monitor to grab it.
pub fn on_screen(pos: (i32, i32), size_px: (u32, u32), monitors: &[Rect]) -> bool {
    let (x0, y0) = (i64::from(pos.0), i64::from(pos.1));
    let (x1, y1) = (x0 + i64::from(size_px.0.min(200)), y0 + 32);
    monitors.iter().any(|m| {
        let (mx, my) = (i64::from(m.x), i64::from(m.y));
        overlap(x0, x1, mx, mx + i64::from(m.w)) >= 64
            && overlap(y0, y1, my, my + i64::from(m.h)) >= 16
    })
}

/// A smaller size when the window doesn't fit `monitor`: 90% of the monitor
/// in each axis that is too big.
pub fn fit(size_px: (u32, u32), monitor: Rect) -> Option<(u32, u32)> {
    if size_px.0 <= monitor.w && size_px.1 <= monitor.h {
        return None;
    }
    let shrink = |s: u32, m: u32| if s > m { m * 9 / 10 } else { s };
    Some((shrink(size_px.0, monitor.w), shrink(size_px.1, monitor.h)))
}

/// Follows a window while it is shown: the last normal (un-maximized)
/// rectangle and whether it is maximized now.
#[derive(Debug, Default)]
pub struct Tracker {
    normal: Option<Geometry>,
    maximized: bool,
}

impl Tracker {
    pub fn sample(&mut self, pos: Option<(i32, i32)>, size: (u32, u32), maximized: bool) {
        self.maximized = maximized;
        if !maximized {
            self.normal = Some(Geometry {
                pos,
                size,
                maximized: false,
            });
        }
    }

    pub fn result(&self) -> Option<Geometry> {
        self.normal.map(|g| Geometry {
            maximized: self.maximized,
            ..g
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_round_trip() {
        let g = Geometry {
            pos: Some((-1910, 40)),
            size: (1400, 860),
            maximized: true,
        };
        assert_eq!(g.format(), "-1910,40,1400,860,1");
        assert_eq!(Geometry::parse("-1910,40,1400,860,1"), Some(g));
        let wayland = Geometry {
            pos: None,
            size: (900, 700),
            maximized: false,
        };
        assert_eq!(wayland.format(), ",,900,700,0");
        assert_eq!(Geometry::parse(",,900,700,0"), Some(wayland));
        for bad in ["", "garbage", "1,2,3", "0,0,10,10,0", "a,b,c,d,e"] {
            assert_eq!(Geometry::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn on_screen_needs_the_title_strip_visible() {
        let mons = [Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        }];
        assert!(on_screen((100, 100), (800, 600), &mons));
        assert!(!on_screen((2500, 100), (800, 600), &mons)); // monitor unplugged
        assert!(!on_screen((100, -500), (800, 600), &mons)); // title bar above the screen
        assert!(on_screen(
            (1900, 100),
            (800, 600),
            &[
                mons[0],
                Rect {
                    x: 1920,
                    y: 0,
                    w: 1920,
                    h: 1080
                }
            ]
        ));
    }

    #[test]
    fn fit_shrinks_only_oversized_windows() {
        let m = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert_eq!(fit((1800, 900), m), None);
        assert_eq!(fit((2100, 1290), m), Some((1728, 972)));
    }

    #[test]
    fn tracker_keeps_normal_rect_while_maximized() {
        let mut t = Tracker::default();
        t.sample(Some((10, 20)), (900, 700), false);
        t.sample(Some((0, 0)), (1920, 1040), true);
        assert_eq!(
            t.result(),
            Some(Geometry {
                pos: Some((10, 20)),
                size: (900, 700),
                maximized: true
            })
        );
        t.sample(Some((30, 40)), (910, 710), false);
        assert!(!t.result().unwrap().maximized);
    }
}
