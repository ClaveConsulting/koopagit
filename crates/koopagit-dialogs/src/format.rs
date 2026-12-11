//! Formatting helpers shared by dialogs.

use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, FixedOffset, Locale, Offset, TimeZone};
use koopagit_core::settings::Settings;

/// `COLORREF` (`0x00BBGGRR`), as the settings store colours, to RGB.
pub fn colorref_rgb(c: u32) -> [u8; 3] {
    [c as u8, (c >> 8) as u8, (c >> 16) as u8]
}

/// Current local wall-clock time as `HH:MM:SS` (UTC; no time-zone database).
pub fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let s = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Formats a commit time like TortoiseGit's short date/time format
/// (`LogDateFormat`, default on): `YYYY-MM-DD HH:MM`, in the commit's own offset.
pub fn short_datetime(time: i64, offset: i32) -> String {
    let local = time + i64::from(offset);
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60
    )
}

/// `YYYY-MM-DDTHH:MM:SS` in the given offset (the author-date picker format).
pub fn iso_datetime(time: i64, offset: i32) -> String {
    let local = time + i64::from(offset);
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let secs = local.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

/// Seconds since the epoch.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Relative time ("Relative Times in log" setting), e.g. `3 days ago`.
pub fn relative_time(time: i64, now: i64) -> String {
    let d = (now - time).max(0);
    let (n, unit) = match d {
        0..60 => (d, "second"),
        60..3_600 => (d / 60, "minute"),
        3_600..86_400 => (d / 3_600, "hour"),
        86_400..604_800 => (d / 86_400, "day"),
        604_800..2_629_800 => (d / 604_800, "week"),
        2_629_800..31_557_600 => (d / 2_629_800, "month"),
        _ => (d / 31_557_600, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// How the Log shows a date (`LoglistUtils.cpp` `FormatDateAndTime`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateFormat {
    /// `LogDateFormat`: the short date (default) or the long date.
    pub short: bool,
    /// `UseSystemLocaleForDates`: the locale's formats (default) or ISO.
    pub system_locale: bool,
    /// `RelativeTimes`.
    pub relative: bool,
    /// The locale's name, e.g. `nb_NO`; `en_US` when unknown.
    pub locale: String,
}

impl Default for DateFormat {
    fn default() -> DateFormat {
        DateFormat {
            short: true,
            system_locale: true,
            relative: false,
            locale: "en_US".to_owned(),
        }
    }
}

impl DateFormat {
    pub fn from_settings(s: &Settings) -> DateFormat {
        DateFormat {
            short: s.bool("LogDateFormat", true),
            system_locale: s.bool("UseSystemLocaleForDates", true),
            relative: s.bool("RelativeTimes", false),
            locale: system_locale_name(),
        }
    }

    /// `time` in the machine's time zone (`offset` is the zone's offset at
    /// `time`, so tests are independent of the machine).
    pub fn format(&self, time: i64, offset: i32, now: i64) -> String {
        if self.relative {
            return relative_words(now - time);
        }
        let zone = FixedOffset::east_opt(offset).unwrap_or(FixedOffset::east_opt(0).unwrap());
        let Some(t) = DateTime::from_timestamp(time, 0).map(|t| t.with_timezone(&zone)) else {
            return String::new();
        };
        if !self.system_locale {
            return t.format("%Y-%m-%d %H:%M:%S").to_string();
        }
        let locale = locale_of(&self.locale);
        let pattern = if self.short {
            "%x %X"
        } else {
            "%A, %-d %B %Y %X"
        };
        t.format_localized(pattern, locale).to_string()
    }

    /// `time` in the machine's time zone, now.
    pub fn format_local(&self, time: i64) -> String {
        self.format(time, local_offset(time), now())
    }
}

/// The chrono locale of `name`; `en_US` when it has none.
fn locale_of(name: &str) -> Locale {
    Locale::try_from(name).unwrap_or(Locale::en_US)
}

/// The system locale's name in chrono's form (`nb-NO` becomes `nb_NO`);
/// `en_US` when unknown.
fn system_locale_name() -> String {
    sys_locale::get_locale()
        .map(|l| locale_name(&l))
        .unwrap_or_else(|| "en_US".to_owned())
}

/// `tag` (`nb-NO`, `de_DE.UTF-8`) as a locale chrono knows, or `en_US`.
fn locale_name(tag: &str) -> String {
    let name = tag.split(['.', '@']).next().unwrap_or("").replace('-', "_");
    if Locale::try_from(name.as_str()).is_ok() {
        name
    } else {
        "en_US".to_owned()
    }
}

/// Upstream's relative words for `secs` seconds ago.
fn relative_words(secs: i64) -> String {
    let secs = secs.max(0);
    let (minutes, hours, days) = (secs / 60, secs / 3_600, secs / 86_400);
    if days >= 3 * 365 {
        format!("{} Years ago", days / 365)
    } else if days >= 60 {
        format!("{} Months ago", days / 30)
    } else if days >= 14 {
        format!("{} Weeks ago", days / 7)
    } else if days >= 2 {
        format!("{days} Days ago")
    } else if hours >= 2 {
        format!("{hours} Hours ago")
    } else if minutes >= 2 {
        format!("{minutes} minutes ago")
    } else if secs == 1 {
        "1 Second ago".to_owned()
    } else {
        format!("{secs} Seconds ago")
    }
}

/// The machine's UTC offset at `time`, in seconds.
pub fn local_offset(time: i64) -> i32 {
    chrono::Local
        .timestamp_opt(time, 0)
        .single()
        .map(|t| t.offset().fix().local_minus_utc())
        .unwrap_or(0)
}

// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(short_datetime(0, 0), "1970-01-01 00:00");
        assert_eq!(short_datetime(1_700_000_000, 3600), "2023-11-14 23:13");
        assert_eq!(relative_time(0, 90), "1 minute ago");
        assert_eq!(iso_datetime(1_700_000_000, 0), "2023-11-14T22:13:20");
        assert_eq!(relative_time(0, 3 * 86_400), "3 days ago");
    }

    fn fmt(short: bool, system_locale: bool, locale: &str) -> DateFormat {
        DateFormat {
            short,
            system_locale,
            relative: false,
            locale: locale.to_owned(),
        }
    }

    const T: i64 = 1_700_000_000; // 2023-11-14 22:13:20 UTC, a Tuesday

    #[test]
    fn iso_when_the_locale_is_off() {
        for short in [true, false] {
            assert_eq!(
                fmt(short, false, "de_DE").format(T, 0, T),
                "2023-11-14 22:13:20"
            );
        }
    }

    #[test]
    fn a_fixed_offset_moves_the_time() {
        assert_eq!(
            fmt(true, false, "en_US").format(T, 3600, T),
            "2023-11-14 23:13:20"
        );
        assert_eq!(
            fmt(true, false, "en_US").format(T, -23 * 3600, T),
            "2023-11-13 23:13:20"
        );
    }

    #[test]
    fn locale_short_and_long() {
        assert_eq!(
            fmt(true, true, "en_US").format(T, 0, T),
            "11/14/2023 10:13:20 PM"
        );
        assert_eq!(
            fmt(false, true, "en_US").format(T, 0, T),
            "Tuesday, 14 November 2023 10:13:20 PM"
        );
        assert_eq!(
            fmt(true, true, "de_DE").format(T, 0, T),
            "14.11.2023 22:13:20"
        );
        assert_eq!(
            fmt(false, true, "de_DE").format(T, 0, T),
            "Dienstag, 14 November 2023 22:13:20"
        );
        // An unknown locale falls back to en_US.
        assert_eq!(
            fmt(true, true, "xx_YY").format(T, 0, T),
            "11/14/2023 10:13:20 PM"
        );
    }

    #[test]
    fn locale_names() {
        assert_eq!(locale_name("nb-NO"), "nb_NO");
        assert_eq!(locale_name("de_DE.UTF-8"), "de_DE");
        assert_eq!(locale_name("C"), "en_US");
        assert_eq!(locale_name(""), "en_US");
    }

    #[test]
    fn relative_thresholds() {
        let f = DateFormat {
            relative: true,
            ..DateFormat::default()
        };
        let day = 86_400;
        let ago = |secs: i64| f.format(T - secs, 0, T);
        assert_eq!(ago(3 * 365 * day), "3 Years ago");
        assert_eq!(ago(3 * 365 * day - 1), "36 Months ago");
        assert_eq!(ago(60 * day), "2 Months ago");
        assert_eq!(ago(60 * day - 1), "8 Weeks ago");
        assert_eq!(ago(14 * day), "2 Weeks ago");
        assert_eq!(ago(14 * day - 1), "13 Days ago");
        assert_eq!(ago(2 * day), "2 Days ago");
        assert_eq!(ago(2 * day - 1), "47 Hours ago");
        assert_eq!(ago(2 * 3600), "2 Hours ago");
        assert_eq!(ago(2 * 3600 - 1), "119 minutes ago");
        assert_eq!(ago(120), "2 minutes ago");
        assert_eq!(ago(119), "119 Seconds ago");
        assert_eq!(ago(1), "1 Second ago");
        assert_eq!(ago(0), "0 Seconds ago");
        assert_eq!(ago(-5), "0 Seconds ago");
    }
}
