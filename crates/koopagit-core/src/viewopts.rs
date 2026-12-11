//! The view options KoopaGitMerge and KoopaGitUDiff remember, under
//! TortoiseGitMerge's and TortoiseGitUDiff's keys and defaults.

use crate::diff::Whitespace;
use crate::settings::Settings;

/// 0 compare, 1 ignore all, 2 ignore changes.
pub const IGNORE_WS: &str = r"TortoiseGitMerge\IgnoreWS";
pub const CASE_INSENSITIVE: &str = r"TortoiseGitMerge\CaseInsensitive";
pub const IGNORE_EOL: &str = r"TortoiseGitMerge\IgnoreEOL";
pub const VIEW_WHITESPACES: &str = r"TortoiseGitMerge\ViewWhitespaces";
/// "Inline diff".
pub const DISPLAY_BIN_DIFF: &str = r"TortoiseGitMerge\DisplayBinDiff";
pub const WRAP_LINES: &str = r"TortoiseGitMerge\WrapLines";
/// Upstream's `TortoiseGit\UDiffLineWrap`.
pub const UDIFF_LINE_WRAP: &str = "UDiffLineWrap";

/// KoopaGitMerge's remembered options. "Inline diff word-wise" is not one:
/// it starts on in every window, as upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeViewOptions {
    pub whitespace: Whitespace,
    pub ignore_case: bool,
    pub ignore_eol: bool,
    pub show_whitespace: bool,
    pub inline_diff: bool,
    pub wrap: bool,
}

impl Default for MergeViewOptions {
    /// Upstream's defaults.
    fn default() -> Self {
        MergeViewOptions {
            whitespace: Whitespace::Compare,
            ignore_case: false,
            ignore_eol: true,
            show_whitespace: true,
            inline_diff: true,
            wrap: false,
        }
    }
}

/// `IgnoreWS`'s number for `w`.
pub fn whitespace_value(w: Whitespace) -> u32 {
    match w {
        Whitespace::Compare => 0,
        Whitespace::IgnoreAll => 1,
        Whitespace::IgnoreChanges => 2,
    }
}

/// The `Whitespace` of `IgnoreWS`'s number; anything unknown compares.
pub fn whitespace_of(v: u32) -> Whitespace {
    match v {
        1 => Whitespace::IgnoreAll,
        2 => Whitespace::IgnoreChanges,
        _ => Whitespace::Compare,
    }
}

impl MergeViewOptions {
    /// Reads each key; a missing value, or one that is not a number, gives
    /// upstream's default. A boolean key is on when its number is not 0.
    pub fn load(s: &Settings) -> Self {
        let d = MergeViewOptions::default();
        MergeViewOptions {
            whitespace: whitespace_of(s.dword(IGNORE_WS, whitespace_value(d.whitespace))),
            ignore_case: s.bool(CASE_INSENSITIVE, d.ignore_case),
            ignore_eol: s.bool(IGNORE_EOL, d.ignore_eol),
            show_whitespace: s.bool(VIEW_WHITESPACES, d.show_whitespace),
            inline_diff: s.bool(DISPLAY_BIN_DIFF, d.inline_diff),
            wrap: s.bool(WRAP_LINES, d.wrap),
        }
    }

    /// Writes all six keys with upstream's values (into `s` only; the window
    /// saves the key that changed with `Settings::save_where`).
    pub fn store(&self, s: &mut Settings) {
        s.set(IGNORE_WS, whitespace_value(self.whitespace));
        s.set_bool(CASE_INSENSITIVE, self.ignore_case);
        s.set_bool(IGNORE_EOL, self.ignore_eol);
        s.set_bool(VIEW_WHITESPACES, self.show_whitespace);
        s.set_bool(DISPLAY_BIN_DIFF, self.inline_diff);
        s.set_bool(WRAP_LINES, self.wrap);
    }
}

/// KoopaGitUDiff's "Wrap long lines" (default off).
pub fn udiff_wrap(s: &Settings) -> bool {
    s.bool(UDIFF_LINE_WRAP, false)
}

pub fn set_udiff_wrap(s: &mut Settings, on: bool) {
    s.set_bool(UDIFF_LINE_WRAP, on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_settings_give_upstreams_defaults() {
        let o = MergeViewOptions::load(&Settings::default());
        assert_eq!(o, MergeViewOptions::default());
        assert_eq!(
            (o.whitespace, o.ignore_case, o.ignore_eol),
            (Whitespace::Compare, false, true)
        );
        assert_eq!(
            (o.show_whitespace, o.inline_diff, o.wrap),
            (true, true, false)
        );
        assert!(!udiff_wrap(&Settings::default()));
    }

    #[test]
    fn each_key_is_read() {
        let mut s = Settings::default();
        s.set(IGNORE_WS, "2");
        s.set(CASE_INSENSITIVE, "1");
        s.set(IGNORE_EOL, "0");
        s.set(VIEW_WHITESPACES, "0");
        s.set(DISPLAY_BIN_DIFF, "0");
        s.set(WRAP_LINES, "5");
        s.set(UDIFF_LINE_WRAP, "1");
        assert_eq!(
            MergeViewOptions::load(&s),
            MergeViewOptions {
                whitespace: Whitespace::IgnoreChanges,
                ignore_case: true,
                ignore_eol: false,
                show_whitespace: false,
                inline_diff: false,
                wrap: true,
            }
        );
        assert!(udiff_wrap(&s));
    }

    #[test]
    fn ignore_ws_maps_both_ways() {
        for (v, w) in [
            (0, Whitespace::Compare),
            (1, Whitespace::IgnoreAll),
            (2, Whitespace::IgnoreChanges),
        ] {
            assert_eq!(whitespace_of(v), w);
            assert_eq!(whitespace_value(w), v);
        }
        assert_eq!(whitespace_of(3), Whitespace::Compare);
        let mut s = Settings::default();
        s.set(IGNORE_WS, "7");
        assert_eq!(MergeViewOptions::load(&s).whitespace, Whitespace::Compare);
    }

    #[test]
    fn a_value_that_is_not_a_number_gives_the_default() {
        let mut s = Settings::default();
        for key in [
            IGNORE_WS,
            CASE_INSENSITIVE,
            IGNORE_EOL,
            VIEW_WHITESPACES,
            DISPLAY_BIN_DIFF,
            WRAP_LINES,
            UDIFF_LINE_WRAP,
        ] {
            s.set(key, "yes");
        }
        assert_eq!(MergeViewOptions::load(&s), MergeViewOptions::default());
        assert!(!udiff_wrap(&s));
    }

    #[test]
    fn store_then_load_gives_the_same_options() {
        let o = MergeViewOptions {
            whitespace: Whitespace::IgnoreAll,
            ignore_case: true,
            ignore_eol: false,
            show_whitespace: false,
            inline_diff: true,
            wrap: true,
        };
        let mut s = Settings::default();
        o.store(&mut s);
        assert_eq!(s.get(IGNORE_WS), Some("1"));
        assert_eq!(s.get(IGNORE_EOL), Some("0"));
        assert_eq!(MergeViewOptions::load(&s), o);
        set_udiff_wrap(&mut s, true);
        assert_eq!(s.get(UDIFF_LINE_WRAP), Some("1"));
        set_udiff_wrap(&mut s, false);
        assert!(!udiff_wrap(&s));
    }
}
