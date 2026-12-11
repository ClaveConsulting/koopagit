//! Rust side of the shared patch pane (`PatchPane` global in patchpane.slint):
//! the patch loaded off the UI thread with a size cap, its coloured lines,
//! the find bar's search and, in the Commit dialog's staging modes, the
//! parsed patch and the selected lines. Changed Files and the Commit dialog
//! use it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use koopagit_core::git_cli::Git;
use koopagit_core::listops;
use koopagit_core::settings::Settings;
use koopagit_core::staging::Patch;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::worker::{Emit, LatestWorker};
use crate::{PatchPane, UDiffLine};

/// The most patch text the pane shows.
pub const PATCH_CAP: usize = 256 * 1024;

/// The last line of a patch cut at [`PATCH_CAP`].
pub const PATCH_CUT_NOTE: &str = "[The patch is longer than 256 KiB and was cut here. Open the files in KoopaGitMerge to see all changes.]";

/// How long the pane waits after a selection change (`FILEDIFF_TIMER`).
pub const PATCH_DELAY: Duration = Duration::from_millis(100);

/// The last line of a patch cut at [`PATCH_CAP`] in a staging mode.
pub const STAGING_CUT_NOTE: &str = "[The patch is longer than 256 KiB and was cut here. Use the check box to stage or unstage the whole file.]";

/// One request of the patch pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatchReq {
    /// The `git` command line without its paths and without `--`.
    pub args: Vec<String>,
    /// The paths the patch covers; empty for no path limit.
    pub paths: Vec<String>,
    /// The note added when the patch is cut at the cap.
    pub cut_note: &'static str,
    /// The staging commands may run on this patch (the Commit dialog's
    /// staging modes, for a row they apply to).
    pub stageable: bool,
}

/// The patch of `req` as git wrote it, at most `cap` bytes, and whether it
/// is complete. A cut patch ends with `req.cut_note`; a failed one is git's
/// error. A long path list runs as one `git` per chunk of `budget`
/// characters of paths, until the cap.
pub fn patch_bytes(
    git: &Git,
    req: &PatchReq,
    cap: usize,
    budget: usize,
    stop: impl Fn() -> bool,
) -> (Vec<u8>, bool) {
    let chunks = if req.paths.is_empty() {
        vec![&req.paths[..]]
    } else {
        listops::path_chunks(&req.paths, budget)
    };
    let mut bytes = Vec::new();
    for chunk in chunks {
        let room = cap.saturating_sub(bytes.len());
        if room == 0 {
            bytes.extend_from_slice(req.cut_note.as_bytes());
            return (bytes, false);
        }
        let mut args = req.args.clone();
        args.push("--".to_owned());
        args.extend(chunk.iter().cloned());
        match git.run_capped(&args, room, &stop) {
            Ok(c) => {
                bytes.extend_from_slice(&c.bytes);
                if c.cut {
                    bytes.extend_from_slice(req.cut_note.as_bytes());
                    return (bytes, false);
                }
            }
            Err(e) => return (e.to_string().into_bytes(), false),
        }
    }
    (bytes, true)
}

/// The next match after `from` (forward) or the previous one before it
/// (backward), as (line, character column, length in characters) on the
/// lines' display text. Forward, a match may start at `from` itself; backward
/// it starts before it. `None` for `from` searches from the top (forward) or
/// from the end (backward). A plain substring search that never wraps around
/// and never spans two lines. Without `match_case` each character is compared
/// in its lowercase form, which keeps columns one to one.
pub fn find_match(
    lines: &[String],
    needle: &str,
    match_case: bool,
    from: Option<(usize, usize)>,
    forward: bool,
) -> Option<(usize, usize, usize)> {
    if needle.is_empty() || lines.is_empty() {
        return None;
    }
    let fold = |s: &str| -> Vec<char> {
        s.chars()
            .map(|c| {
                if match_case {
                    c
                } else {
                    c.to_lowercase().next().unwrap_or(c)
                }
            })
            .collect()
    };
    let needle = fold(needle);
    let len = needle.len();
    let starts = |line: &str| -> Vec<usize> {
        let hay = fold(line);
        if hay.len() < len {
            return Vec::new();
        }
        (0..=hay.len() - len)
            .filter(|&i| hay[i..i + len] == needle[..])
            .collect()
    };
    if forward {
        let (line0, col0) = from.unwrap_or((0, 0));
        for (l, text) in lines.iter().enumerate().skip(line0) {
            if let Some(c) = starts(text).into_iter().find(|&c| l > line0 || c >= col0) {
                return Some((l, c, len));
            }
        }
    } else {
        let (line0, col0) = from.unwrap_or((lines.len() - 1, usize::MAX));
        for l in (0..=line0.min(lines.len() - 1)).rev() {
            if let Some(c) = starts(&lines[l])
                .into_iter()
                .rev()
                .find(|&c| l < line0 || c < col0)
            {
                return Some((l, c, len));
            }
        }
    }
    None
}

/// The pane's lines and its current match.
struct Shared<C: slint::StrongHandle> {
    weak: slint::Weak<C>,
    lines: Rc<VecModel<UDiffLine>>,
    /// The lines' display text, for the search.
    texts: RefCell<Vec<String>>,
    /// The current match: line, column, length.
    current: Cell<Option<(usize, usize, usize)>>,
    /// The patch shown, parsed from its bytes; `None` when the pane is empty.
    patch: RefCell<Option<Rc<Patch>>>,
    /// The paths of the patch shown.
    paths: RefCell<Vec<String>>,
    /// The patch shown arrived whole: not cut and not a git error.
    complete: Cell<bool>,
    /// The staging commands may run on the patch shown.
    stageable: Cell<bool>,
    /// A new patch has been asked for and has not arrived.
    pending: Cell<bool>,
    /// A staging command runs.
    busy: Cell<bool>,
    /// The scroll position the next patch keeps, kept within its length.
    keep_scroll: Cell<Option<f32>>,
}

impl<C> Shared<C>
where
    C: ComponentHandle + 'static,
    for<'a> PatchPane<'a>: slint::Global<'a, C>,
{
    fn clear_match(&self, g: &PatchPane<'_>) {
        self.current.set(None);
        g.set_match_line(-1);
        g.set_not_found(false);
    }

    /// Shows `bytes`: one coloured line per line, no match, no selection,
    /// the top in view (or the kept scroll position).
    fn show(&self, bytes: &[u8], complete: bool, stageable: bool, paths: Vec<String>) {
        let Some(c) = self.weak.upgrade() else { return };
        let patch = Patch::parse(bytes);
        let shown: Vec<String> = patch
            .lines
            .iter()
            .map(|l| {
                koopagit_core::diff::display_line(&l.text, koopagit_core::diff::DEFAULT_TAB_SIZE)
            })
            .collect();
        self.lines.set_vec(
            patch
                .lines
                .iter()
                .zip(&shown)
                .map(|(l, s)| UDiffLine {
                    text: s.as_str().into(),
                    kind: crate::viewers::udiff_kind(&l.text),
                })
                .collect::<Vec<_>>(),
        );
        let count = patch.lines.len();
        *self.texts.borrow_mut() = shown;
        *self.patch.borrow_mut() = (!bytes.is_empty()).then(|| Rc::new(patch));
        *self.paths.borrow_mut() = paths;
        self.complete.set(complete);
        self.stageable.set(stageable);
        self.pending.set(false);
        let g = c.global::<PatchPane>();
        self.clear_match(&g);
        g.set_sel_anchor(-1);
        g.set_sel_end(-1);
        let y = match self.keep_scroll.take() {
            Some(y) => {
                let end = count as f32 * g.get_row_height() - g.get_visible_height();
                y.max(-end.max(0.0)).min(0.0)
            }
            None => 0.0,
        };
        g.set_scroll_y(y);
        self.update_enabled();
    }

    /// Sets `staging-enabled`: the commands may run on the patch shown.
    fn update_enabled(&self) {
        let Some(c) = self.weak.upgrade() else { return };
        let on = self.stageable.get()
            && self.complete.get()
            && !self.pending.get()
            && !self.busy.get()
            && self.patch.borrow().is_some();
        c.global::<PatchPane>().set_staging_enabled(on);
    }

    /// Searches from `from` and shows the match.
    fn search(&self, forward: bool, from: Option<(usize, usize)>) {
        let Some(c) = self.weak.upgrade() else { return };
        let g = c.global::<PatchPane>();
        let needle = g.get_find_text();
        if needle.is_empty() {
            self.clear_match(&g);
            return;
        }
        let found = find_match(
            &self.texts.borrow(),
            &needle,
            g.get_match_case(),
            from,
            forward,
        );
        let Some((line, col, len)) = found else {
            g.set_not_found(true);
            return;
        };
        self.current.set(Some((line, col, len)));
        g.set_not_found(false);
        g.set_match_line(line as i32);
        g.set_match_col(col as i32);
        g.set_match_len(len as i32);
        // Scroll only when the line is out of view.
        let (row, visible) = (g.get_row_height(), g.get_visible_height());
        let (top, y) = (line as f32 * row, g.get_scroll_y());
        if top < -y {
            g.set_scroll_y(-top);
        } else if top + row > -y + visible {
            g.set_scroll_y(-(top + row - visible));
        }
    }

    fn start(&self) -> Option<(usize, usize)> {
        self.current.get().map(|(l, c, _)| (l, c))
    }
}

/// Drives one window's `PatchPane`: requests, the worker and the find bar.
pub struct PatchPaneCtl<C: slint::StrongHandle> {
    shared: Rc<Shared<C>>,
    worker: Rc<LatestWorker<PatchReq>>,
    timer: slint::Timer,
}

impl<C> PatchPaneCtl<C>
where
    C: ComponentHandle + 'static,
    for<'a> PatchPane<'a>: slint::Global<'a, C>,
{
    /// Sets the font from `settings` and wires the global's callbacks.
    /// `git` runs the requests; `on_close` is the dialog's "hide the pane"
    /// handler, called by Esc with the find bar hidden.
    pub fn new(c: &C, settings: &Settings, git: Git, on_close: impl Fn() + 'static) -> Self {
        let (family, size) = crate::diffpane::font_setting(
            settings,
            "UDiffFontName",
            "UDiffFontSize",
            "Cascadia Code",
            13.0,
        );
        let g = c.global::<PatchPane>();
        g.set_font_family(family.into());
        g.set_font_size(size);
        let lines = Rc::new(VecModel::<UDiffLine>::default());
        g.set_lines(ModelRc::from(lines.clone()));
        let shared = Rc::new(Shared {
            weak: c.as_weak(),
            lines,
            texts: RefCell::new(Vec::new()),
            current: Cell::new(None),
            patch: RefCell::new(None),
            paths: RefCell::new(Vec::new()),
            complete: Cell::new(false),
            stageable: Cell::new(false),
            pending: Cell::new(false),
            busy: Cell::new(false),
            keep_scroll: Cell::new(None),
        });
        {
            let shared = shared.clone();
            g.on_find_edited(move || shared.search(true, shared.start()));
        }
        {
            let shared = shared.clone();
            g.on_find(move |forward| {
                let from = if forward {
                    shared.start().map(|(l, c)| (l, c + 1))
                } else {
                    shared.start()
                };
                shared.search(forward, from);
            });
        }
        g.on_close(on_close);
        let worker = {
            let apply = shared.clone();
            Rc::new(LatestWorker::spawn(
                move || git,
                |git: &mut Git, req: PatchReq, emit: &Emit<(PatchReq, Vec<u8>, bool)>| {
                    let (bytes, complete) =
                        patch_bytes(git, &req, PATCH_CAP, listops::PATH_BUDGET, || {
                            emit.is_stale()
                        });
                    emit.send((req, bytes, complete));
                },
                move |(req, bytes, complete): (PatchReq, Vec<u8>, bool)| {
                    apply.show(&bytes, complete, req.stageable, req.paths)
                },
            ))
        };
        PatchPaneCtl {
            shared,
            worker,
            timer: slint::Timer::default(),
        }
    }

    /// Asks for a new patch 100 ms after the last call. `make` runs then:
    /// `None` empties the pane, `Some` loads that request.
    pub fn request(&self, make: impl Fn() -> Option<PatchReq> + 'static) {
        self.request_with(make, false);
    }

    /// Like [`PatchPaneCtl::request`], and the new patch keeps the scroll
    /// position the pane has when the request starts, within its length.
    pub fn request_keeping_scroll(&self, make: impl Fn() -> Option<PatchReq> + 'static) {
        self.request_with(make, true);
    }

    fn request_with(&self, make: impl Fn() -> Option<PatchReq> + 'static, keep: bool) {
        let worker = self.worker.clone();
        let shared = self.shared.clone();
        shared.pending.set(true);
        shared.update_enabled();
        self.timer.start(
            slint::TimerMode::SingleShot,
            PATCH_DELAY,
            move || match make() {
                Some(req) => {
                    let y = shared
                        .weak
                        .upgrade()
                        .map(|c| c.global::<PatchPane>().get_scroll_y());
                    shared.keep_scroll.set(if keep { y } else { None });
                    worker.submit(req);
                }
                None => {
                    worker.cancel();
                    shared.show(b"", false, false, Vec::new());
                }
            },
        );
    }

    /// Cancels the running request and empties the pane.
    pub fn clear(&self) {
        self.timer.stop();
        self.worker.cancel();
        self.shared.show(b"", false, false, Vec::new());
    }

    /// Sets the staging mode (0 off, 1 stage, 2 unstage) and clears the
    /// selection.
    pub fn set_staging(&self, mode: i32) {
        let Some(c) = self.shared.weak.upgrade() else {
            return;
        };
        let g = c.global::<PatchPane>();
        g.set_staging(mode);
        g.set_sel_anchor(-1);
        g.set_sel_end(-1);
    }

    /// A staging command runs (`true`) or has ended: the commands wait.
    pub fn set_busy(&self, busy: bool) {
        self.shared.busy.set(busy);
        self.shared.update_enabled();
    }

    /// The staging commands: `handler(true)` for the selected hunks,
    /// `handler(false)` for the selected lines.
    pub fn on_stage(&self, handler: impl Fn(bool) + 'static) {
        if let Some(c) = self.shared.weak.upgrade() {
            c.global::<PatchPane>().on_stage(handler);
        }
    }

    /// The patch shown and the selection as `first <= last` line indexes;
    /// `None` when the patch is cut, failed or pending, or nothing is
    /// selected.
    pub fn patch_for_staging(&self) -> Option<(Rc<Patch>, usize, usize)> {
        let s = &self.shared;
        if !s.complete.get() || s.pending.get() {
            return None;
        }
        let patch = s.patch.borrow().clone()?;
        let c = s.weak.upgrade()?;
        let g = c.global::<PatchPane>();
        let anchor = usize::try_from(g.get_sel_anchor()).ok()?;
        let end = usize::try_from(g.get_sel_end()).ok()?;
        let (first, last) = (anchor.min(end), anchor.max(end));
        (last < patch.lines.len()).then_some((patch, first, last))
    }

    /// The paths of the patch shown.
    pub fn shown_paths(&self) -> Vec<String> {
        self.shared.paths.borrow().clone()
    }

    /// Shows `text` at once as a complete patch the staging commands may
    /// run on, for tests.
    #[doc(hidden)]
    pub fn show_text(&self, text: &str) {
        self.shared.show(text.as_bytes(), true, true, Vec::new());
    }

    /// The number of lines shown, for tests.
    #[doc(hidden)]
    pub fn line_count(&self) -> usize {
        self.shared.lines.row_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn find_forward_and_backward_without_wrapping() {
        let l = lines(&["alpha", "beta", "alpha beta", "gamma"]);
        assert_eq!(find_match(&l, "beta", true, None, true), Some((1, 0, 4)));
        assert_eq!(
            find_match(&l, "beta", true, Some((1, 1)), true),
            Some((2, 6, 4))
        );
        // No wrap at the end.
        assert_eq!(find_match(&l, "beta", true, Some((2, 7)), true), None);
        assert_eq!(find_match(&l, "alpha", true, None, false), Some((2, 0, 5)));
        assert_eq!(
            find_match(&l, "alpha", true, Some((2, 0)), false),
            Some((0, 0, 5))
        );
        // No wrap at the start.
        assert_eq!(find_match(&l, "alpha", true, Some((0, 0)), false), None);
        // A match at `from` counts forward, not backward.
        assert_eq!(
            find_match(&l, "alpha", true, Some((0, 0)), true),
            Some((0, 0, 5))
        );
    }

    #[test]
    fn find_case_empty_and_twice_on_a_line() {
        let l = lines(&["Foo foo", "none"]);
        assert_eq!(find_match(&l, "foo", true, None, true), Some((0, 4, 3)));
        assert_eq!(find_match(&l, "foo", false, None, true), Some((0, 0, 3)));
        assert_eq!(
            find_match(&l, "foo", false, Some((0, 1)), true),
            Some((0, 4, 3))
        );
        assert_eq!(
            find_match(&l, "foo", false, Some((0, 4)), false),
            Some((0, 0, 3))
        );
        assert_eq!(find_match(&l, "", false, None, true), None);
        assert_eq!(find_match(&l, "zzz", false, None, true), None);
        assert_eq!(find_match(&[], "a", false, None, false), None);
        // A match never spans two lines.
        assert_eq!(find_match(&l, "foonone", false, None, true), None);
    }

    #[test]
    fn find_columns_count_characters() {
        let l = lines(&["äö€ x", "ÄÖ x"]);
        assert_eq!(find_match(&l, "x", true, None, true), Some((0, 4, 1)));
        assert_eq!(
            find_match(&l, "ö", false, Some((1, 0)), true),
            Some((1, 1, 1))
        );
        assert_eq!(find_match(&l, "Ö", false, None, true), Some((0, 1, 1)));
        assert_eq!(find_match(&l, "Ö", true, None, true), Some((1, 1, 1)));
    }

    #[test]
    fn patch_bytes_in_chunks_stay_within_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.run(["init", "-q", "-b", "main"]).unwrap();
        for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
            git.run(["config", k, v]).unwrap();
        }
        let names = ["a.txt", "b.txt", "c.txt"];
        for n in names {
            std::fs::write(dir.path().join(n), "x\n").unwrap();
        }
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-qm", "one"]).unwrap();
        // Latin-1 text: each byte decodes to a 3-byte replacement character.
        for n in names {
            std::fs::write(dir.path().join(n), vec![0xE9u8; 400]).unwrap();
        }
        let req = |paths: &[&str]| PatchReq {
            args: ["diff", "--no-color", "-M", "HEAD"]
                .map(String::from)
                .to_vec(),
            paths: paths.iter().map(|p| p.to_string()).collect(),
            cut_note: PATCH_CUT_NOTE,
            stageable: false,
        };
        // One path per chunk; the second chunk is cut at the cap. The bytes
        // are git's, not a decoded form.
        let (bytes, complete) = patch_bytes(&git, &req(&names), 1000, 1, || false);
        let text = String::from_utf8_lossy(&bytes);
        assert!(!complete);
        assert!(text.contains("+++ b/a.txt"), "{text}");
        assert!(bytes.windows(400).any(|w| w == [0xE9u8; 400]));
        assert!(bytes.len() <= 1000 + PATCH_CUT_NOTE.len());
        assert!(text.ends_with(PATCH_CUT_NOTE), "{text}");
        assert!(!text.contains("c.txt"), "{text}");
        // Under the cap, every chunk's patch is joined.
        let (bytes, complete) = patch_bytes(&git, &req(&names), 1 << 20, 1, || false);
        let text = String::from_utf8_lossy(&bytes);
        assert!(complete);
        for n in names {
            assert!(text.contains(&format!("+++ b/{n}")), "{text}");
        }
        assert!(!text.contains(PATCH_CUT_NOTE));
        // No paths: one run of `args --`.
        let (bytes, _) = patch_bytes(&git, &req(&[]), 1 << 20, 1, || false);
        assert!(String::from_utf8_lossy(&bytes).contains("+++ b/c.txt"));
        // A git error is shown and is not complete.
        let bad = PatchReq {
            args: vec!["diff".into(), "no-such-rev".into()],
            ..req(&[])
        };
        let (bytes, complete) = patch_bytes(&git, &bad, 1 << 20, 1, || false);
        assert!(!complete);
        assert!(!bytes.is_empty());
    }
}
