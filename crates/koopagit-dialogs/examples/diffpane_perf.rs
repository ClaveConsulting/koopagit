//! Scrolling performance of the diff pane: a `DiffViewer` on a generated
//! 5,000-line Rust file with about ten spans per line, paging down on a
//! timer (like holding PageDown) for five seconds, then quitting.
//!
//! `SLINT_DEBUG_PERFORMANCE=refresh_full_speed,console cargo run --release \
//!  -p koopagit-dialogs --example diffpane_perf`

use std::time::{Duration, Instant};

use koopagit_core::settings::Settings;
use koopagit_dialogs::{DiffPane, DiffRow, DiffViewer, TextSpan};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

const LINES: usize = 5_000;

fn line(i: usize) -> String {
    format!("    let value_{i} = compute(alpha, beta, {i}).unwrap_or(0); // note {i}")
}

/// Splits a line at token boundaries: about ten spans with rotating classes.
fn spans(text: &str) -> ModelRc<TextSpan> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<char> = text.chars().collect();
    for i in 1..=chars.len() {
        let boundary =
            i == chars.len() || chars[i] == ' ' && chars[i - 1] != ' ' || "(,.;".contains(chars[i]);
        if boundary {
            let piece: String = chars[start..i].iter().collect();
            out.push(TextSpan {
                text: piece.as_str().into(),
                col: start as i32,
                cls: (out.len() % 6) as i32,
            });
            start = i;
        }
    }
    ModelRc::new(VecModel::from(out))
}

fn main() -> Result<(), slint::PlatformError> {
    let dlg = DiffViewer::new()?;
    // The real look: the pane font of default settings (bundled Cascadia Code).
    koopagit_dialogs::diffpane::apply_font(&dlg, &Settings::default());
    let rows: Vec<DiffRow> = (0..LINES)
        .map(|i| {
            let kind = match i % 40 {
                10 => 1,
                11 => 2,
                12..=14 => 3,
                _ => 0,
            };
            let text = line(i);
            DiffRow {
                lno: (i + 1).to_string().into(),
                rno: (i + 1).to_string().into(),
                kind,
                lspans: if kind == 2 {
                    ModelRc::default()
                } else {
                    spans(&text)
                },
                rspans: if kind == 1 {
                    ModelRc::default()
                } else {
                    spans(&text)
                },
                ..Default::default()
            }
        })
        .collect();
    let spans_total: usize = rows.len() * line(0).split(' ').count();
    eprintln!("{LINES} rows, ~{spans_total} spans");
    dlg.global::<DiffPane>()
        .set_rows(ModelRc::new(VecModel::from(rows)));

    let start = Instant::now();
    let pages = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let timer = Timer::default();
    {
        let weak = dlg.as_weak();
        let pages = pages.clone();
        // Keyboard auto-repeat rate: ~30 PageDowns a second.
        timer.start(TimerMode::Repeated, Duration::from_millis(33), move || {
            let Some(d) = weak.upgrade() else { return };
            let g = d.global::<DiffPane>();
            g.set_scroll_y(g.get_scroll_y() - 600.0);
            pages.set(pages.get() + 1);
            if start.elapsed() > Duration::from_secs(5) {
                eprintln!("{} pages in {:?}", pages.get(), start.elapsed());
                let _ = slint::quit_event_loop();
            }
        });
    }
    dlg.run()
}
