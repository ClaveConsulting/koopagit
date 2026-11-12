//! `KOOPAGIT_TRACE=1` stage timings printed to stderr.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// True when `KOOPAGIT_TRACE` is `1` or `true` (read once).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("KOOPAGIT_TRACE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// Timings for one operation; each stage prints its delta and total.
#[derive(Clone)]
pub struct Trace {
    label: Arc<str>,
    pub(crate) started: Instant,
    last: Arc<Mutex<Instant>>,
}

impl std::fmt::Debug for Trace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trace").field("label", &self.label).finish()
    }
}

impl Trace {
    pub fn start(label: impl Into<String>) -> Trace {
        let now = Instant::now();
        Trace {
            label: label.into().into(),
            started: now,
            last: Arc::new(Mutex::new(now)),
        }
    }

    /// Prints the stage line to stderr when tracing is enabled.
    pub fn stage(&self, name: &str) {
        if enabled() {
            eprintln!("{}", self.line_at(name, Instant::now()));
        }
    }

    /// The line for stage `name` reached at `now`; advances the delta base.
    pub fn line_at(&self, name: &str, now: Instant) -> String {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let delta = now.saturating_duration_since(*last);
        *last = now;
        let total = now.saturating_duration_since(self.started);
        format!(
            "koopagit-trace: {}: {name} +{:.1}ms ({:.1}ms)",
            self.label,
            delta.as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn stage_lines_show_delta_and_total() {
        let t = Trace::start("log select");
        let t0 = t.started;
        let a = t.line_at("files resolved", t0 + Duration::from_millis(12));
        assert_eq!(
            a,
            "koopagit-trace: log select: files resolved +12.0ms (12.0ms)"
        );
        let b = t.line_at("diff computed", t0 + Duration::from_millis(30));
        assert_eq!(
            b,
            "koopagit-trace: log select: diff computed +18.0ms (30.0ms)"
        );
    }
}
