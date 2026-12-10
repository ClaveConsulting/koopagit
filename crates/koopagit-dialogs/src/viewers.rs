//! Viewer windows: two-way diff and conflict editor (TortoiseGitMerge),
//! unified diff (TortoiseGitUDiff) and blame (TortoiseGitBlame).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use koopagit_core::Repo;
use koopagit_core::blame::{Blame, BlameOptions};
use koopagit_core::compare::BINARY_HEAD_BYTES;
use koopagit_core::conflict::{self, Choice, Conflict, ConflictFile, Segment};
use koopagit_core::diff::{self, DiffOptions, Whitespace};
use koopagit_core::diffload::{FileDiff, LongLines};
use koopagit_core::launcher::Invocation;
use koopagit_core::mergeview::{self, BlockOp, DiffDoc, FileCheck, Hunk, check_file};
use koopagit_core::settings::Settings;
use koopagit_core::textfile::{Line, TextFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::diffpane::{DiffPaneModel, Highlight, HighlightJob};
use crate::menus::viewers::{self as vmenu, DiffMenuInput, Pane, ViewAction};
use crate::worker::{Emit, LatestWorker};

use crate::{
    BlameRow, BlameViewer, ConflictRow, ConflictViewer, DialogResult, DiffPane, DiffViewer,
    UDiffLine, UDiffViewer, ViewerStyle, spawn_launcher,
};

/// Gives a viewer window the font in `s`: `family_key`/`size_key` (size in
/// pixels), else the defaults. The rows follow the size.
pub fn set_style_from<C>(
    c: &C,
    s: &Settings,
    family_key: &str,
    size_key: &str,
    default_family: &str,
    default_size: f32,
) where
    C: ComponentHandle,
    for<'a> ViewerStyle<'a>: slint::Global<'a, C>,
{
    let (family, size) =
        crate::diffpane::font_setting(s, family_key, size_key, default_family, default_size);
    let g = c.global::<ViewerStyle>();
    g.set_mono(family.into());
    g.set_font_size(size);
}

/// [`set_style_from`] with the user's settings.
fn set_style<C>(c: &C, family_key: &str, size_key: &str, default_family: &str, default_size: f32)
where
    C: ComponentHandle,
    for<'a> ViewerStyle<'a>: slint::Global<'a, C>,
{
    set_style_from(
        c,
        &Settings::load_default(),
        family_key,
        size_key,
        default_family,
        default_size,
    );
}

/// Reads a file for KoopaGitMerge; a missing file loads as an empty one.
fn read_file(p: &Path) -> TextFile {
    TextFile::load(&std::fs::read(p).unwrap_or_default())
}

/// Expands tabs to `tab` columns for display.
fn display(line: &str, tab: usize) -> String {
    koopagit_core::diff::display_line(line, tab)
}

/// The diff options chosen in the viewer's toolbar, with the pane's tab size
/// (`TortoiseGitMerge\TabSize`).
fn diff_options(d: &DiffViewer) -> DiffOptions {
    DiffOptions {
        tab_size: crate::diffpane::pane_tab_size(d),
        whitespace: match d.get_whitespace() {
            1 => Whitespace::IgnoreChanges,
            2 => Whitespace::IgnoreAll,
            _ => Whitespace::Compare,
        },
        ignore_case: d.get_ignore_case(),
        ignore_eol: true,
    }
}

// ---------------------------------------------------------------------------
// Save prompt on exit

/// IDS_WARNMODIFIEDLOOSECHANGES.
pub const SAVE_PROMPT: &str = "There are unsaved modifications!\nDo you want to save your changes?";

/// An answer to the exit question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveChoice {
    SaveLeft,
    SaveRight,
    SaveAll,
    /// The right (two-way) or merged (three-way) file.
    Save,
    Quit,
    Cancel,
}

/// The exit question's answers (`CMainFrame::CheckForSave`, MainFrm.cpp:2613,
/// with IDS_ASKFORSAVE_* captions): both sides of a diff modified offer each
/// side and "Save all"; otherwise one save entry. Empty when nothing changed.
pub fn save_prompt(left_modified: bool, right_modified: bool) -> Vec<(&'static str, SaveChoice)> {
    use SaveChoice as C;
    let mut out = match (left_modified, right_modified) {
        (false, false) => return Vec::new(),
        (true, true) => vec![
            ("Save Left File", C::SaveLeft),
            ("Save Right File", C::SaveRight),
            ("Save all", C::SaveAll),
        ],
        (true, false) => vec![("Save Left File", C::SaveLeft)],
        (false, true) => vec![("Save", C::Save)],
    };
    out.extend([("Quit", C::Quit), ("Cancel", C::Cancel)]);
    out
}

/// The two-way window's exit question: `save_required` (`/saverequired`,
/// with a writable right side) asks as if the right side were modified
/// (`HasUnsavedEdits`).
pub fn two_way_exit_choices(
    left_modified: bool,
    right_modified: bool,
    save_required: bool,
) -> Vec<(&'static str, SaveChoice)> {
    save_prompt(left_modified, right_modified || save_required)
}

/// The question in the conflict viewer's notice bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConflictAsk {
    None,
    /// "Mark the file as resolved?" after a save.
    Resolve,
    /// The exit question.
    Exit,
}

fn notice_buttons(choices: &[(&'static str, SaveChoice)]) -> ModelRc<SharedString> {
    let labels: Vec<SharedString> = choices.iter().map(|(l, _)| (*l).into()).collect();
    ModelRc::new(VecModel::from(labels))
}

// ---------------------------------------------------------------------------
// Two-way diff

/// The pane content for two sides' lines (as KoopaGitMerge edits them). The
/// lines become the diff's raw lines, so the diff holds no other copy.
pub fn lines_diff(left: Vec<String>, right: Vec<String>, opts: &DiffOptions) -> FileDiff {
    let (rows, dl, dr) = {
        let a: Vec<&str> = left.iter().map(String::as_str).collect();
        let b: Vec<&str> = right.iter().map(String::as_str).collect();
        let rows = diff::align(&diff::diff_lines(&a, &b, opts), &a, &b);
        let dl: Vec<String> = a.iter().map(|l| display(l, opts.tab_size)).collect();
        let dr: Vec<String> = b.iter().map(|l| display(l, opts.tab_size)).collect();
        (rows, dl, dr)
    };
    // `diff::raw_line`, in place.
    let raw = |mut v: Vec<String>| {
        for l in &mut v {
            l.retain(|c| c != '\r');
        }
        v
    };
    let raw_left = raw(left);
    let raw_right = raw(right);
    FileDiff {
        segments: diff::row_segments(&rows, &dl, &dr),
        long_lines: LongLines::build(&raw_left, &raw_right, &dl, &dr, opts.tab_size),
        tab_size: opts.tab_size,
        raw_left,
        raw_right,
        left: dl,
        right: dr,
        blocks: diff::difference_blocks(&rows),
        rows,
        placeholder: None,
    }
}

/// Whether KoopaGitMerge may write `target`: not with `/readonly` or `/blame`
/// (`read_only_switch`), and only when it is a file that is not read-only on
/// disk and does not lie inside `temp_root` (extracted revisions are deleted
/// on close).
pub fn target_writable(target: &Path, read_only_switch: bool, temp_root: &Path) -> bool {
    !read_only_switch && writable_on_disk(target) && !target.starts_with(temp_root)
}

/// `target` is a file that is not read-only on disk (upstream reads the mine
/// file's read-only attribute).
fn writable_on_disk(target: &Path) -> bool {
    std::fs::metadata(target).is_ok_and(|m| m.is_file() && !m.permissions().readonly())
}

/// Which sides of the two-way window can be edited: a side must be writable,
/// and neither file may be read-only for its encoding (a block taken from such
/// a file could carry text that is not exact).
fn editable_sides(writable: (bool, bool), left: &TextFile, right: &TextFile) -> (bool, bool) {
    let exact = left.read_only.is_none() && right.read_only.is_none();
    (writable.0 && exact, writable.1 && exact)
}

/// The status-line note for files that are read-only for their encoding;
/// empty when there are none.
fn read_only_note(left: &TextFile, right: &TextFile) -> String {
    let notes: Vec<String> = [("Left", left), ("Right", right)]
        .iter()
        .filter_map(|(side, f)| {
            f.read_only
                .map(|r| format!("{side} file is read-only: {}.", r.reason()))
        })
        .collect();
    if notes.is_empty() {
        String::new()
    } else {
        format!("{} Block commands are off.", notes.join(" "))
    }
}

/// Saves the modified sides among `save_left` / `save_right`. Every side is
/// built first; when one cannot be encoded, no file is written. The error is
/// the status-line message.
fn save_sides(
    doc: &mut DiffDoc,
    left: &Path,
    right: &Path,
    save_left: bool,
    save_right: bool,
) -> Result<(), String> {
    let mut built = Vec::new();
    let mut errors = Vec::new();
    if save_right && doc.right_modified {
        match doc.right_bytes() {
            Ok(b) => built.push((false, b)),
            Err(e) => errors.push(format!("{}: {e}", right.display())),
        }
    }
    if save_left && doc.left_modified {
        match doc.left_bytes() {
            Ok(b) => built.push((true, b)),
            Err(e) => errors.push(format!("{}: {e}", left.display())),
        }
    }
    if !errors.is_empty() {
        return Err(format!("{}. Nothing was saved.", errors.join("; ")));
    }
    for (is_left, bytes) in built {
        let path = if is_left { left } else { right };
        match std::fs::write(path, bytes) {
            Ok(()) if is_left => doc.left_modified = false,
            Ok(()) => doc.right_modified = false,
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// "The file is too big" (IDS_ERR_FILE_TOOBIG).
pub const TOO_BIG_TEXT: &str = "The file is too big";

/// What the two-way window's worker found for a load request.
#[derive(Debug)]
pub enum LoadResult {
    /// Not loaded: the text for the panes and the status line.
    Refused(String),
    /// A file is over [`LARGE_FILE_BYTES`]: ask before loading. `right` and
    /// `len` are the larger file's side and size.
    Ask { right: bool, len: u64 },
    /// The document, its diff and the diff's hunks.
    Loaded {
        doc: Box<DiffDoc>,
        diff: Box<FileDiff>,
        hunks: Vec<Hunk>,
    },
}

/// The notice-bar question before a large file is loaded (1 MB = 1,048,576
/// bytes).
pub fn large_file_question(right: bool, len: u64) -> String {
    format!(
        "The {} file is {:.1} MB. Loading it can take a long time and use a lot of memory. Load it anyway?",
        if right { "right" } else { "left" },
        len as f64 / 1_048_576.0
    )
}

/// A file's size and first 8000 bytes; a missing or unreadable file is empty.
fn file_head(p: &Path) -> (u64, Vec<u8>) {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(p) else {
        return (0, Vec::new());
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut head = Vec::new();
    if f.take(BINARY_HEAD_BYTES as u64)
        .read_to_end(&mut head)
        .is_err()
    {
        return (0, Vec::new());
    }
    (len, head)
}

/// The decoded lines of `f`, owned (for a diff on the worker).
fn owned_texts(f: &TextFile) -> Vec<String> {
    f.texts().into_iter().map(str::to_owned).collect()
}

/// Loads both files of the two-way window and diffs them (worker thread):
/// files that are too big or binary are refused, and a large one is loaded
/// only when `allow_large`.
pub fn load_two_way(
    left: &Path,
    right: &Path,
    opts: &DiffOptions,
    allow_large: bool,
) -> LoadResult {
    let (l, r) = (file_head(left), file_head(right));
    let checks = [check_file(l.0, &l.1), check_file(r.0, &r.1)];
    if checks.contains(&FileCheck::TooBig) {
        return LoadResult::Refused(TOO_BIG_TEXT.to_owned());
    }
    if let Some(i) = checks.iter().position(|c| *c == FileCheck::Binary) {
        let path = if i == 0 { left } else { right };
        return LoadResult::Refused(format!(
            "The file {} is not a valid text file!",
            path.display()
        ));
    }
    if !allow_large && checks.contains(&FileCheck::Large) {
        return LoadResult::Ask {
            right: r.0 > l.0,
            len: l.0.max(r.0),
        };
    }
    let doc = DiffDoc::new(read_file(left), read_file(right));
    let diff = lines_diff(owned_texts(&doc.left), owned_texts(&doc.right), opts);
    let hunks = mergeview::hunks_of_rows(&diff.rows);
    LoadResult::Loaded {
        doc: Box::new(doc),
        diff: Box::new(diff),
        hunks,
    }
}

/// Which diff the two-way window shows, against the document's version.
/// Every change of the document or of the diff options starts a version;
/// block commands use the shown diff's rows, so they are on only while it is
/// the current version's.
#[derive(Debug, Default)]
struct DiffState {
    version: u64,
    shown: Option<u64>,
    /// The shown diff's hunks.
    hunks: Vec<Hunk>,
}

impl DiffState {
    /// The document or the options changed; returns the new version.
    fn change(&mut self) -> u64 {
        self.version += 1;
        self.version
    }

    /// A diff for `version` arrived: `true` when it is the current version's
    /// and is to be shown. An older one is dropped.
    fn accept(&mut self, version: u64, hunks: Vec<Hunk>) -> bool {
        if version != self.version {
            return false;
        }
        self.shown = Some(version);
        self.hunks = hunks;
        true
    }

    fn blocks_on(&self) -> bool {
        self.shown == Some(self.version)
    }

    /// The shown diff's hunks; none while it is out of date.
    fn hunks(&self) -> &[Hunk] {
        if self.blocks_on() { &self.hunks } else { &[] }
    }
}

/// The question in the two-way window's notice bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MergeAsk {
    None,
    /// "Load it anyway?" before a large file.
    Large,
    /// The exit question.
    Exit,
}

/// The two-way window's worker requests.
enum TwoWayReq {
    Load {
        opts: DiffOptions,
        allow_large: bool,
    },
    /// Both sides' text at document version `version`.
    Diff {
        version: u64,
        left: Vec<String>,
        right: Vec<String>,
        opts: DiffOptions,
    },
}

enum TwoWayMsg {
    Load(LoadResult),
    Diff {
        version: u64,
        diff: Box<FileDiff>,
        hunks: Vec<Hunk>,
    },
}

/// The two-way window's document and what is known about it.
#[derive(Default)]
struct TwoWay {
    /// `None` until a load succeeds.
    doc: Option<DiffDoc>,
    state: DiffState,
    /// Which sides block commands may change.
    editable: (bool, bool),
    /// The status line's read-only note.
    note: String,
    allow_large: bool,
    /// `/saverequired` with a writable right side, until a save.
    save_required: bool,
}

/// What the two-way window shows and how it may save.
#[derive(Debug, Clone, Default)]
pub struct DiffArgs {
    pub left: PathBuf,
    pub right: PathBuf,
    pub left_title: String,
    pub right_title: String,
    /// Scrolls to this (1-based) right-hand line.
    pub line: Option<usize>,
    /// Where Save writes the right side (`/merged`); `None` is `right`.
    pub merged: Option<PathBuf>,
    /// `/readonly` or `/blame`: neither side can be edited.
    pub read_only: bool,
    /// `/saverequired`: closing asks to save even without edits.
    pub save_required: bool,
    /// Offer "Create patch file" (KoopaGitMerge only).
    pub create_patch: bool,
    /// `/basereflectedname` and `/minereflectedname`, for the patch header.
    pub reflected: Option<(String, String)>,
}

/// Shows two files side by side. The window shows at once; the files are
/// read and diffed on a worker.
pub fn run_diff(args: DiffArgs) -> DialogResult {
    let DiffArgs {
        left,
        right,
        left_title,
        right_title,
        line,
        merged,
        read_only,
        save_required,
        create_patch,
        reflected,
    } = args;
    let (left, right) = (left.as_path(), right.as_path());
    let right_target = merged.unwrap_or_else(|| right.to_owned());
    let (left_title, right_title) = (left_title.as_str(), right_title.as_str());
    let dlg = DiffViewer::new()?;
    crate::diffpane::apply_font(&dlg, &koopagit_core::settings::Settings::load_default());
    dlg.set_dialog_title(format!("{left_title} - {right_title} - KoopaGitMerge").into());
    dlg.set_left_title(left_title.into());
    dlg.set_right_title(right_title.into());
    dlg.set_status_text("Loading...".into());
    dlg.set_can_save(false);

    let tw: Rc<RefCell<TwoWay>> = Rc::default();
    let pane = DiffPaneModel::attach(&dlg);
    let menu_cache = Rc::new(crate::menus::MenuCache::default());
    let ask = Rc::new(std::cell::Cell::new(MergeAsk::None));

    // Syntax colouring runs on a worker after each diff; a newer diff makes
    // an older colouring stale, so it is dropped.
    let highlighter = {
        let pane = pane.clone();
        LatestWorker::spawn(
            || (),
            |_: &mut (), job: HighlightJob, emit| {
                if let Some(h) = job.run(|| emit.is_stale()) {
                    emit.send(h);
                }
            },
            move |h: Highlight| pane.set_highlight(h),
        )
    };
    let highlight_path = right.to_string_lossy().into_owned();
    // Shows a diff of the current document, with its status line.
    let show = {
        let weak = dlg.as_weak();
        let pane = pane.clone();
        let tw = tw.clone();
        move |fd: Box<FileDiff>| {
            let Some(d) = weak.upgrade() else { return };
            let fd = Arc::new(*fd);
            let (differences, a, b) = (fd.blocks.len(), fd.left.len(), fd.right.len());
            highlighter.submit(HighlightJob::of(&highlight_path, fd.clone()));
            pane.replace(fd);
            let mut status = if differences == 0 {
                "The files are identical".to_owned()
            } else {
                format!("{differences} difference(s)  -  Left: {a} lines  Right: {b} lines")
            };
            let note = &tw.borrow().note;
            if !note.is_empty() {
                status.push_str("  -  ");
                status.push_str(note);
            }
            d.set_status_text(status.into());
        }
    };
    let temp_root = std::env::temp_dir();
    let sides_writable = (
        target_writable(left, read_only, &temp_root),
        target_writable(&right_target, read_only, &temp_root),
    );
    let apply = {
        let weak = dlg.as_weak();
        let pane = pane.clone();
        let tw = tw.clone();
        let menu_cache = menu_cache.clone();
        let ask = ask.clone();
        move |msg: TwoWayMsg| {
            let Some(d) = weak.upgrade() else { return };
            match msg {
                TwoWayMsg::Load(result) => match result {
                    LoadResult::Refused(text) => {
                        d.global::<DiffPane>().set_placeholder(text.clone().into());
                        d.set_status_text(text.into());
                    }
                    LoadResult::Ask { right, len } => {
                        d.set_status_text(SharedString::new());
                        d.set_notice_error(false);
                        d.set_notice_text(large_file_question(right, len).into());
                        d.set_notice_buttons(ModelRc::new(VecModel::from(vec![
                            SharedString::from("Load"),
                            SharedString::from("Close"),
                        ])));
                        ask.set(MergeAsk::Large);
                    }
                    LoadResult::Loaded { doc, diff, hunks } => {
                        {
                            let mut w = tw.borrow_mut();
                            w.note = read_only_note(&doc.left, &doc.right);
                            w.editable = editable_sides(sides_writable, &doc.left, &doc.right);
                            // Only a writable right side can be required to save.
                            w.save_required = save_required && w.editable.1;
                            d.set_can_save(w.save_required);
                            w.doc = Some(*doc);
                            w.state = DiffState::default();
                            w.state.accept(0, hunks);
                        }
                        menu_cache.invalidate();
                        show(diff);
                        // Initial position: the requested line, else the
                        // first difference.
                        let fd = pane.current_diff();
                        let start = match line {
                            Some(l) => fd
                                .rows
                                .iter()
                                .position(|r| r.right == Some(l.saturating_sub(1))),
                            None => fd.blocks.first().copied(),
                        };
                        if let Some(r) = start {
                            pane.jump(r);
                            pane.set_caret_row(1, r);
                        }
                    }
                },
                TwoWayMsg::Diff {
                    version,
                    diff,
                    hunks,
                } => {
                    if !tw.borrow_mut().state.accept(version, hunks) {
                        return;
                    }
                    menu_cache.invalidate();
                    show(diff);
                }
            }
        }
    };
    let worker = {
        let (left, right) = (left.to_owned(), right.to_owned());
        Rc::new(LatestWorker::spawn(
            || (),
            move |_: &mut (), req: TwoWayReq, emit: &Emit<TwoWayMsg>| match req {
                TwoWayReq::Load { opts, allow_large } => {
                    let result = load_two_way(&left, &right, &opts, allow_large);
                    emit.send(TwoWayMsg::Load(result));
                }
                TwoWayReq::Diff {
                    version,
                    left,
                    right,
                    opts,
                } => {
                    let diff = Box::new(lines_diff(left, right, &opts));
                    let hunks = mergeview::hunks_of_rows(&diff.rows);
                    emit.send(TwoWayMsg::Diff {
                        version,
                        diff,
                        hunks,
                    });
                }
            },
            apply,
        ))
    };
    // After a change of the document or the options: a new version, and its
    // diff on the worker. Before the document is loaded, the load starts
    // again with the new options.
    let changed: Rc<dyn Fn()> = {
        let weak = dlg.as_weak();
        let tw = tw.clone();
        let menu_cache = menu_cache.clone();
        let worker = worker.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else { return };
            let opts = diff_options(&d);
            menu_cache.invalidate();
            let mut w = tw.borrow_mut();
            let allow_large = w.allow_large;
            let Some(doc) = &w.doc else {
                worker.submit(TwoWayReq::Load { opts, allow_large });
                return;
            };
            d.set_can_save(doc.left_modified || doc.right_modified || w.save_required);
            let (left, right) = (owned_texts(&doc.left), owned_texts(&doc.right));
            let version = w.state.change();
            worker.submit(TwoWayReq::Diff {
                version,
                left,
                right,
                opts,
            });
        })
    };
    worker.submit(TwoWayReq::Load {
        opts: diff_options(&dlg),
        allow_large: false,
    });
    // The pane toolbar's options and the window's own callback (Slint has
    // no callback aliases to globals) recompute alike.
    {
        let changed = changed.clone();
        dlg.on_options_changed(move || changed());
    }
    {
        let changed = changed.clone();
        dlg.global::<DiffPane>()
            .on_options_changed(move || changed());
    }
    // Block menus and editing (spec-menus.md §8.3/§8.4, two-pane). The menus
    // get list rows; the hunk is found from the diff row shown there, in the
    // shown diff's hunks. None while that diff is older than the document.
    let hunk_at_row = {
        let pane = pane.clone();
        let tw = tw.clone();
        move |row: i32| -> Option<Hunk> {
            let fd = pane.current_diff();
            let row = pane.file_row(usize::try_from(row).ok()?)?;
            mergeview::hunk_at_row(&fd.rows, &fd.blocks, tw.borrow().state.hunks(), row)
        }
    };
    {
        let hunk_at_row = hunk_at_row.clone();
        let tw = tw.clone();
        let menu_cache = menu_cache.clone();
        let model = pane.clone();
        dlg.global::<DiffPane>().on_pane_menu(move |row, side| {
            // Keyed by diff row: opening a fold moves the list rows.
            let key = usize::try_from(row)
                .ok()
                .and_then(|i| model.file_row(i))
                .map_or(-1, |k| k as i32);
            // Slint asks once per menu block: the hunk is found only when
            // the cache has no menu for this row.
            menu_cache.get(key * 2 + side, || {
                let hunk = hunk_at_row(row);
                let w = tw.borrow();
                let marked = hunk.is_some_and(|h| w.doc.as_ref().is_some_and(|d| d.is_marked(h)));
                // No block commands until the document is loaded and the
                // shown diff is current.
                let (left_writable, right_writable) = if w.doc.is_some() && w.state.blocks_on() {
                    w.editable
                } else {
                    (false, false)
                };
                vmenu::two_pane(
                    if side == 0 { Pane::Left } else { Pane::Right },
                    &DiffMenuInput {
                        in_block: hunk.is_some(),
                        left_writable,
                        right_writable,
                        marked,
                    },
                )
            })
        });
    }
    {
        let tw = tw.clone();
        let changed = changed.clone();
        let menu_cache = menu_cache.clone();
        dlg.global::<DiffPane>()
            .on_pane_menu_action(move |row, pane, id| {
                let Some(action) = <ViewAction as crate::menus::ActionId>::from_id(id) else {
                    return;
                };
                let hunk = hunk_at_row(row);
                let mut w = tw.borrow_mut();
                // Block commands use the shown diff's rows: off until it is
                // the current document's (F12 included).
                if !w.state.blocks_on() {
                    return;
                }
                let TwoWay { doc, state, .. } = &mut *w;
                let Some(doc) = doc.as_mut() else { return };
                let op = |h: Option<Hunk>, op: BlockOp, doc: &mut DiffDoc| {
                    if let Some(h) = h {
                        doc.apply(h, op);
                    }
                };
                match action {
                    ViewAction::UseLeftBlock => op(hunk, BlockOp::UseLeftBlock, doc),
                    ViewAction::UseBothLeftFirst => op(hunk, BlockOp::UseBothLeftFirst, doc),
                    ViewAction::UseBothRightFirst => op(hunk, BlockOp::UseBothRightFirst, doc),
                    ViewAction::PrependRightToLeft => op(hunk, BlockOp::PrependRightToLeft, doc),
                    ViewAction::ReplaceLeftByRight => op(hunk, BlockOp::ReplaceLeftByRight, doc),
                    ViewAction::AppendRightToLeft => op(hunk, BlockOp::AppendRightToLeft, doc),
                    ViewAction::UseLeftFile => doc.use_left_file(),
                    ViewAction::UseRightFile => doc.use_right_file(),
                    ViewAction::LeaveOnlyMarked => doc.leave_only_marked(state.hunks()),
                    // Marks change no text, and Copy changes nothing: no diff.
                    ViewAction::MarkBlock | ViewAction::UnmarkBlock => {
                        if let Some(h) = hunk {
                            doc.mark(h, action == ViewAction::MarkBlock);
                            menu_cache.invalidate();
                        }
                        return;
                    }
                    ViewAction::Copy => {
                        if let Some(h) = hunk {
                            let lines = if pane == 0 {
                                &doc.left_texts()[h.left..h.left + h.left_len]
                            } else {
                                &doc.right_texts()[h.right..h.right + h.right_len]
                            };
                            let _ = crate::clipboard::copy(&lines.join("\n"));
                        }
                        return;
                    }
                    _ => return,
                }
                drop(w);
                changed();
            });
    }
    // F12 / Alt+Right (ID_EDIT_USELEFTBLOCK): enabled only when the right view
    // is the writable target and a difference is selected.
    {
        let weak = dlg.as_weak();
        let pane = pane.clone();
        let tw = tw.clone();
        dlg.on_use_left_block(move || {
            let Some(d) = weak.upgrade() else { return };
            // `current` is a diff row; the menu action takes a list row.
            let row = usize::try_from(d.get_current())
                .ok()
                .and_then(|c| pane.view_row_of(c));
            let right_writable = tw.borrow().editable.1;
            if let (true, Some(row)) = (right_writable, row) {
                let id = crate::menus::ActionId::id(ViewAction::UseLeftBlock);
                d.global::<DiffPane>()
                    .invoke_pane_menu_action(row as i32, 1, id);
            }
        });
    }
    // Saves the modified sides among `left` / `right`; `false` if a write failed.
    let save: Rc<dyn Fn(bool, bool) -> bool> = {
        let tw = tw.clone();
        let weak = dlg.as_weak();
        let (left, right) = (left.to_owned(), right_target.clone());
        Rc::new(move |save_left, save_right| {
            let Some(d) = weak.upgrade() else {
                return false;
            };
            let mut w = tw.borrow_mut();
            let TwoWay {
                doc, save_required, ..
            } = &mut *w;
            let Some(doc) = doc.as_mut() else {
                return false;
            };
            // A required save writes the right side even without edits.
            if save_right && *save_required {
                doc.right_modified = true;
            }
            let result = save_sides(doc, &left, &right, save_left, save_right);
            if save_right && !doc.right_modified {
                *save_required = false;
            }
            d.set_can_save(doc.left_modified || doc.right_modified || *save_required);
            let ok = result.is_ok();
            d.set_status_text(result.err().unwrap_or_else(|| "Saved.".to_owned()).into());
            ok
        })
    };
    {
        let save = save.clone();
        dlg.on_save(move || {
            save(true, true);
        });
    }
    {
        let save = save.clone();
        dlg.global::<DiffPane>().on_save(move || {
            save(true, true);
        });
    }
    // "Create patch file" (`OnEditCreateunifieddifffile`): the two files on
    // disk, not unsaved edits.
    dlg.global::<DiffPane>().set_can_create_patch(create_patch);
    {
        let weak = dlg.as_weak();
        let ask = ask.clone();
        let (left, right) = (left.to_owned(), right.to_owned());
        dlg.global::<DiffPane>().on_create_patch(move || {
            let Some(d) = weak.upgrade() else { return };
            let proposal = format!(
                "{}.diff",
                right.file_name().unwrap_or_default().to_string_lossy()
            );
            let start = right.parent().filter(|p| !p.as_os_str().is_empty());
            let Some(out) = crate::pick::save_file(
                "Save as...",
                start,
                &proposal,
                crate::diffcmd::PATCH_FILTERS,
            ) else {
                return;
            };
            let names = reflected.as_ref().map(|(b, m)| (b.as_str(), m.as_str()));
            let context = crate::diffcmd::patch_context_lines();
            match crate::diffcmd::create_patch(&left, &right, &out, context, names) {
                Ok(()) => d.set_status_text(format!("Saved {}.", out.display()).into()),
                Err(e) => {
                    ask.set(MergeAsk::None);
                    d.set_notice_error(true);
                    d.set_notice_text(format!("Failed to create patch.\n{e}").into());
                    d.set_notice_buttons(ModelRc::new(VecModel::from(vec![SharedString::from(
                        "OK",
                    )])));
                }
            }
        });
    }
    // Exit (keys, Close, the window's close button): ask first when there are
    // unsaved modifications (`CMainFrame::OnClose` → `CheckForSave`).
    let prompt: Rc<RefCell<Vec<(&'static str, SaveChoice)>>> = Rc::default();
    let request_close: Rc<dyn Fn() -> bool> = {
        let tw = tw.clone();
        let weak = dlg.as_weak();
        let prompt = prompt.clone();
        let ask = ask.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else {
                return true;
            };
            let w = tw.borrow();
            let choices = w
                .doc
                .as_ref()
                .map(|doc| {
                    two_way_exit_choices(doc.left_modified, doc.right_modified, w.save_required)
                })
                .unwrap_or_default();
            drop(w);
            if choices.is_empty() {
                let _ = d.hide();
                return true;
            }
            ask.set(MergeAsk::Exit);
            d.set_notice_error(false);
            d.set_notice_text(SAVE_PROMPT.into());
            d.set_notice_buttons(notice_buttons(&choices));
            *prompt.borrow_mut() = choices;
            false
        })
    };
    {
        let request_close = request_close.clone();
        dlg.on_close_viewer(move || {
            request_close();
        });
    }
    dlg.window().on_close_requested(move || {
        if request_close() {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
    {
        let weak = dlg.as_weak();
        let tw = tw.clone();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            d.set_notice_text(SharedString::new());
            let close = match ask.replace(MergeAsk::None) {
                MergeAsk::Large if i == 0 => {
                    tw.borrow_mut().allow_large = true;
                    d.set_status_text("Loading...".into());
                    worker.submit(TwoWayReq::Load {
                        opts: diff_options(&d),
                        allow_large: true,
                    });
                    false
                }
                MergeAsk::Large => true,
                MergeAsk::Exit => match prompt.borrow().get(i as usize).map(|(_, c)| *c) {
                    Some(SaveChoice::SaveLeft) => save(true, false),
                    Some(SaveChoice::SaveRight | SaveChoice::Save) => save(false, true),
                    Some(SaveChoice::SaveAll) => save(true, true),
                    Some(SaveChoice::Quit) => true,
                    Some(SaveChoice::Cancel) | None => false,
                },
                MergeAsk::None => false,
            };
            if close {
                let _ = d.hide();
            }
        });
    }
    {
        let pane = pane.clone();
        dlg.on_next_difference(move || {
            pane.key_next_change();
        });
    }
    {
        let pane = pane.clone();
        dlg.on_previous_difference(move || {
            pane.key_previous_change();
        });
    }
    crate::window::run(&dlg, crate::window::names::MERGE_DIFF)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Conflict editor

/// Rows of the conflict view: common lines on both sides, then for each block a
/// header row and the theirs (left) / mine (right) lines padded to equal length.
pub fn conflict_rows(segments: &[Segment], choices: &[Choice]) -> Vec<ConflictRow> {
    let mut rows = Vec::new();
    let mut k = 0;
    for s in segments {
        match s {
            Segment::Common(lines) => rows.extend(lines.iter().map(|l| ConflictRow {
                ltext: display(&l.text, diff::DEFAULT_TAB_SIZE).into(),
                rtext: display(&l.text, diff::DEFAULT_TAB_SIZE).into(),
                kind: 0,
                block: -1,
                resolved: false,
                header: SharedString::new(),
            })),
            Segment::Conflict(c) => {
                rows.extend(block_rows(
                    k,
                    c,
                    choices.get(k).copied().unwrap_or_default(),
                ));
                k += 1;
            }
        }
    }
    rows
}

/// Block `k`'s rows: its header, then as many rows as its longer side.
fn block_rows(k: usize, c: &Conflict, choice: Choice) -> Vec<ConflictRow> {
    let state = match choice {
        Choice::Unresolved => "unresolved",
        Choice::Mine => "using 'mine'",
        Choice::Theirs => "using 'theirs'",
        Choice::MineThenTheirs => "using 'mine' before 'theirs'",
        Choice::TheirsThenMine => "using 'theirs' before 'mine'",
    };
    let resolved = choice != Choice::Unresolved;
    let mut rows = vec![ConflictRow {
        ltext: SharedString::new(),
        rtext: SharedString::new(),
        kind: 2,
        block: k as i32,
        resolved,
        header: format!(
            "Conflict {} ({state}) - theirs: {} / mine: {}",
            k + 1,
            c.theirs_label,
            c.ours_label
        )
        .into(),
    }];
    for i in 0..c.ours.len().max(c.theirs.len()) {
        let t = |v: &Vec<Line>| {
            v.get(i)
                .map(|l| display(&l.text, diff::DEFAULT_TAB_SIZE))
                .unwrap_or_default()
        };
        rows.push(ConflictRow {
            ltext: t(&c.theirs).into(),
            rtext: t(&c.ours).into(),
            kind: 1,
            block: k as i32,
            resolved,
            header: SharedString::new(),
        });
    }
    rows
}

/// Each block's header row in [`conflict_rows`]. The rows do not depend on
/// the choices, so this holds for the file's whole session.
pub fn conflict_header_rows(segments: &[Segment]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut row = 0;
    for s in segments {
        match s {
            Segment::Common(lines) => row += lines.len(),
            Segment::Conflict(c) => {
                out.push(row);
                row += 1 + c.ours.len().max(c.theirs.len());
            }
        }
    }
    out
}

/// Replaces only block `block`'s rows in `model`, for its choice in `choices`.
fn set_block_rows(
    model: &VecModel<ConflictRow>,
    segments: &[Segment],
    headers: &[usize],
    choices: &[Choice],
    block: usize,
) {
    use slint::Model;
    let conflict = segments
        .iter()
        .filter_map(|s| match s {
            Segment::Conflict(c) => Some(c),
            Segment::Common(_) => None,
        })
        .nth(block);
    let (Some(c), Some(&start)) = (conflict, headers.get(block)) else {
        return;
    };
    let choice = choices.get(block).copied().unwrap_or_default();
    for (i, row) in block_rows(block, c, choice).into_iter().enumerate() {
        model.set_row_data(start + i, row);
    }
}

/// Merged preview: resolved blocks rendered, unresolved ones kept with
/// markers. Marker lines use the file's usual line ending.
fn merged_preview(file: &ConflictFile, choices: &[Choice]) -> String {
    let marker = |text: String| Line {
        text,
        eol: file.usual_eol,
        ..Default::default()
    };
    let mut lines: Vec<Line> = Vec::new();
    let mut k = 0;
    for s in &file.segments {
        match s {
            Segment::Common(common) => lines.extend(common.iter().cloned()),
            Segment::Conflict(c) => {
                let choice = choices.get(k).copied().unwrap_or_default();
                match conflict::chosen(c, choice) {
                    Some(kept) => lines.extend(kept.into_iter().cloned()),
                    None => {
                        lines.push(marker(format!("<<<<<<< {}", c.ours_label)));
                        lines.extend(c.ours.iter().cloned());
                        lines.push(marker("=======".to_owned()));
                        lines.extend(c.theirs.iter().cloned());
                        lines.push(marker(format!(">>>>>>> {}", c.theirs_label)));
                    }
                }
                k += 1;
            }
        }
    }
    let refs: Vec<&Line> = lines.iter().collect();
    conflict::terminated(&refs, file.usual_eol)
        .into_iter()
        .map(|(l, eol)| format!("{}{}", l.text, eol.as_str()))
        .collect()
}

/// The conflict editor's status line; `opened_read_only` as in [`cannot_save`].
fn conflict_status(
    count: usize,
    open: usize,
    file: &ConflictFile,
    opened_read_only: bool,
) -> String {
    let mut status = if count == 0 {
        "No conflict markers found in this file.".to_owned()
    } else {
        format!("{count} conflict(s), {open} unresolved")
    };
    if let Some(note) = cannot_save(file, opened_read_only) {
        if count > 0 {
            status.push('.');
        }
        status.push(' ');
        status.push_str(&note);
    }
    status
}

/// Why the conflict editor cannot save `file`, if it cannot.
/// `opened_read_only`: `/readonly`, `/blame`, or a target that is read-only
/// on disk.
fn cannot_save(file: &ConflictFile, opened_read_only: bool) -> Option<String> {
    let reason = if opened_read_only {
        Some("it was opened read-only")
    } else {
        file.read_only.map(|r| r.reason())
    };
    reason.map(|r| format!("KoopaGitMerge cannot save this file: {r}."))
}

/// `/saverequired` after loading (`LoadViews`): dropped when the file has
/// conflicts, unless `/saverequiredonconflicts` keeps it.
pub fn save_required_after_load(save_required: bool, on_conflicts: bool, conflicts: usize) -> bool {
    save_required && (conflicts == 0 || on_conflicts)
}

/// The conflict editor's `(can_save, modified)`: `open` blocks
/// unresolved, `edits` since the last save, and a required save. A file
/// that cannot be written back never counts as modified, so closing asks
/// nothing.
pub fn conflict_flags(
    read_only: bool,
    open: usize,
    edits: bool,
    save_required: bool,
) -> (bool, bool) {
    if read_only {
        return (false, false);
    }
    let modified = edits || save_required;
    (open == 0 && modified, modified)
}

/// The exit code as the conflict editor closes (`ExitInstance`): 1 while a
/// block is unresolved, else 0.
pub fn conflict_exit_code(choices: &[Choice]) -> i32 {
    i32::from(choices.contains(&Choice::Unresolved))
}

/// What the conflict editor resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictSource {
    /// A file with conflict markers; it is also the save target.
    Markers(PathBuf),
    /// Three files (`/base /mine /theirs` without `/merged`); the save target
    /// is `mine`.
    Files {
        base: PathBuf,
        mine: PathBuf,
        theirs: PathBuf,
    },
}

impl ConflictSource {
    /// The file Save writes.
    pub fn target(&self) -> &Path {
        match self {
            ConflictSource::Markers(p) => p,
            ConflictSource::Files { mine, .. } => mine,
        }
    }
}

/// Merges three files with `git merge-file -p --diff3` (run in the mine
/// file's folder), giving the merge with diff3 conflict markers. `labels`
/// are the mine, base and theirs marker labels. Exit codes 0 to 127 are the
/// conflict count; any other is git's error.
pub fn merge_files(
    base: &Path,
    mine: &Path,
    theirs: &Path,
    labels: [&str; 3],
) -> Result<Vec<u8>, String> {
    let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_owned());
    let (base, mine, theirs) = (abs(base), abs(mine), abs(theirs));
    let dir = mine.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut args: Vec<std::ffi::OsString> =
        vec!["merge-file".into(), "-p".into(), "--diff3".into()];
    for l in labels {
        // A title shown from a path that is not UTF-8 holds U+FFFD, which
        // `Git::command` refuses; a label is only marker text.
        args.push("-L".into());
        args.push(l.replace(char::REPLACEMENT_CHARACTER, "?").into());
    }
    args.extend([
        mine.into_os_string(),
        base.into_os_string(),
        theirs.into_os_string(),
    ]);
    let out = koopagit_core::git_cli::Git::new(dir)
        .command(args)
        .map_err(|e| e.to_string())?
        .output()
        .map_err(|e| format!("git merge-file: {e}"))?;
    match out.status.code() {
        Some(0..=127) => Ok(out.stdout),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(if err.is_empty() {
                format!("git merge-file failed ({})", out.status)
            } else {
                err
            })
        }
    }
}

/// Whether the conflict editor has something to save. For a marker file
/// (`target: None`): some block has a choice. For three merged files, against
/// the bytes of the target: the result, once every block is resolved,
/// differs from them; before that, some block has a choice.
pub fn conflict_edits(file: &ConflictFile, choices: &[Choice], target: Option<&[u8]>) -> bool {
    let chosen = choices.iter().any(|c| *c != Choice::Unresolved);
    match target {
        None => chosen,
        Some(t) => match conflict::render(file, choices) {
            Some(result) => result != t,
            None => chosen,
        },
    }
}

/// Titles and options for the conflict editor.
pub struct ConflictArgs {
    pub source: ConflictSource,
    pub base_title: String,
    pub theirs_title: String,
    pub mine_title: String,
    pub merged_title: String,
    /// Files to delete when the window closes, after a success or an error.
    pub cleanup: Vec<PathBuf>,
    /// `/readonly` or `/blame`.
    pub read_only: bool,
    pub save_required: bool,
    pub save_required_on_conflicts: bool,
}

/// Three-way conflict editor on a file with conflict markers. After saving it
/// offers to mark the file resolved (`/command:resolve /noquestion /silent`).
/// The files in `args.cleanup` are deleted on every exit path, also when the
/// window cannot be created.
pub fn run_conflict(mut args: ConflictArgs) -> DialogResult<i32> {
    let cleanup = std::mem::take(&mut args.cleanup);
    let res = conflict_window(args);
    for f in &cleanup {
        let _ = std::fs::remove_file(f);
    }
    res
}

fn conflict_window(args: ConflictArgs) -> DialogResult<i32> {
    let target = args.source.target().to_owned();
    // For three files, the target's bytes as last saved: the window is
    // modified while the result differs from them.
    let (bytes, target_bytes) = match &args.source {
        ConflictSource::Markers(p) => (std::fs::read(p).unwrap_or_default(), None),
        ConflictSource::Files { base, mine, theirs } => {
            let labels = [
                args.mine_title.as_str(),
                args.base_title.as_str(),
                args.theirs_title.as_str(),
            ];
            let merged = merge_files(base, mine, theirs, labels)?;
            (merged, Some(std::fs::read(mine).unwrap_or_default()))
        }
    };
    let target_bytes = Rc::new(RefCell::new(target_bytes));
    let file = Rc::new(conflict::parse(&bytes));
    // The temp-folder rule of the two-way view is not applied: the target is
    // a working-tree file, and a repository may live in the temp folder.
    let opened_read_only = args.read_only || !writable_on_disk(&target);
    let read_only = file.read_only.is_some() || opened_read_only;
    let count = file
        .segments
        .iter()
        .filter(|s| matches!(s, Segment::Conflict(_)))
        .count();
    let save_required = Rc::new(std::cell::Cell::new(save_required_after_load(
        args.save_required,
        args.save_required_on_conflicts,
        count,
    )));
    let dlg = ConflictViewer::new()?;
    set_style(
        &dlg,
        r"TortoiseGitMerge\LogFontName",
        r"TortoiseGitMerge\LogFontSize",
        "Cascadia Code",
        13.0,
    );
    dlg.set_dialog_title(format!("{} - KoopaGitMerge", args.merged_title).into());
    dlg.set_left_title(args.theirs_title.clone().into());
    dlg.set_right_title(args.mine_title.clone().into());
    dlg.set_merged_title(args.merged_title.clone().into());
    dlg.set_read_only(read_only);
    let choices = Rc::new(RefCell::new(vec![Choice::Unresolved; count]));
    let exit_choices_of = choices.clone();
    let model = Rc::new(VecModel::from(conflict_rows(
        &file.segments,
        &choices.borrow(),
    )));
    dlg.set_rows(ModelRc::from(model.clone()));
    let headers = Rc::new(conflict_header_rows(&file.segments));

    // The merged preview and the status line, after the choices changed (the
    // caller updates the rows).
    let refresh = {
        let weak = dlg.as_weak();
        let file = file.clone();
        let choices = choices.clone();
        let save_required = save_required.clone();
        let target_bytes = target_bytes.clone();
        move || {
            let Some(d) = weak.upgrade() else { return };
            let ch = choices.borrow();
            d.set_merged_text(merged_preview(&file, &ch).into());
            let open = ch.iter().filter(|c| **c == Choice::Unresolved).count();
            d.set_status_text(conflict_status(count, open, &file, opened_read_only).into());
            let edits = conflict_edits(&file, &ch, target_bytes.borrow().as_deref());
            let (can_save, modified) = conflict_flags(read_only, open, edits, save_required.get());
            d.set_can_save(can_save);
            d.set_modified(modified);
        }
    };
    refresh();

    let header_row = {
        let headers = headers.clone();
        move |block: usize| headers.get(block).copied()
    };
    let go = {
        let weak = dlg.as_weak();
        let header_row = header_row.clone();
        move |block: usize| {
            if let Some(d) = weak.upgrade() {
                d.set_current_block(block as i32);
                if let Some(r) = header_row(block) {
                    let row_height = d.global::<ViewerStyle>().get_row_height();
                    d.set_scroll_y(-(r.saturating_sub(2) as f32) * row_height);
                }
            }
        }
    };
    {
        let weak = dlg.as_weak();
        let go = go.clone();
        dlg.on_next_conflict(move || {
            let Some(d) = weak.upgrade() else { return };
            let next = (d.get_current_block() + 1).max(0) as usize;
            if next < count {
                go(next);
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let go = go.clone();
        dlg.on_previous_conflict(move || {
            let Some(d) = weak.upgrade() else { return };
            let cur = d.get_current_block();
            if cur > 0 {
                go((cur - 1) as usize);
            }
        });
    }
    {
        let choices = choices.clone();
        let refresh = refresh.clone();
        let go = go.clone();
        let (file, model, headers) = (file.clone(), model.clone(), headers.clone());
        dlg.on_choose(move |block, which| {
            let Ok(b) = usize::try_from(block) else {
                return;
            };
            {
                let mut ch = choices.borrow_mut();
                let Some(slot) = ch.get_mut(b) else { return };
                *slot = match which {
                    1 => Choice::Mine,
                    2 => Choice::Theirs,
                    3 => Choice::MineThenTheirs,
                    4 => Choice::TheirsThenMine,
                    _ => Choice::Unresolved,
                };
            }
            set_block_rows(&model, &file.segments, &headers, &choices.borrow(), b);
            refresh();
            // Move on to the next unresolved block.
            let next = choices
                .borrow()
                .iter()
                .enumerate()
                .skip(b + 1)
                .find(|(_, c)| **c == Choice::Unresolved)
                .map(|(i, _)| i);
            if let Some(n) = next {
                go(n);
            }
        });
    }
    // Three-pane block menus (spec-menus.md §8.3-§8.5): left = theirs,
    // right = mine, bottom = merged (acts on the current block).
    let block_of = {
        let model = model.clone();
        let weak = dlg.as_weak();
        move |row: i32, pane: i32| -> Option<usize> {
            use slint::Model;
            let b = if pane == 2 {
                weak.upgrade()?.get_current_block()
            } else {
                model.row_data(usize::try_from(row).ok()?)?.block
            };
            usize::try_from(b).ok()
        }
    };
    {
        let block_of = block_of.clone();
        dlg.on_pane_menu(move |row, pane| {
            let p = match pane {
                0 => Pane::Left,
                1 => Pane::Right,
                _ => Pane::Bottom,
            };
            crate::menus::to_model(&vmenu::three_pane(p, block_of(row, pane).is_some()))
        });
    }
    {
        let weak = dlg.as_weak();
        let file = file.clone();
        let (choices, model, refresh) = (choices.clone(), model.clone(), refresh.clone());
        dlg.on_pane_menu_action(move |row, pane, id| {
            let Some(d) = weak.upgrade() else { return };
            let Some(action) = <ViewAction as crate::menus::ActionId>::from_id(id) else {
                return;
            };
            let block = block_of(row, pane);
            let choose = |which: i32| {
                if let Some(b) = block {
                    d.invoke_choose(b as i32, which);
                }
            };
            match action {
                ViewAction::UseTheirBlock => choose(2),
                ViewAction::UseMyBlock => choose(1),
                ViewAction::UseMineBeforeTheirs => choose(3),
                ViewAction::UseTheirsBeforeMine => choose(4),
                // Every block at once, then one refresh; there is no
                // unresolved block left to move to.
                ViewAction::UseTheirFile | ViewAction::UseMyFile => {
                    let which = if action == ViewAction::UseTheirFile {
                        Choice::Theirs
                    } else {
                        Choice::Mine
                    };
                    choices.borrow_mut().fill(which);
                    model.set_vec(conflict_rows(&file.segments, &choices.borrow()));
                    refresh();
                }
                ViewAction::Copy => {
                    let conflict = file
                        .segments
                        .iter()
                        .filter_map(|s| match s {
                            Segment::Conflict(c) => Some(c),
                            _ => None,
                        })
                        .nth(block.unwrap_or(usize::MAX));
                    if let Some(c) = conflict {
                        let lines = if pane == 0 { &c.theirs } else { &c.ours };
                        let text: String = lines
                            .iter()
                            .map(|l| format!("{}{}", l.text, l.eol.as_str()))
                            .collect();
                        let _ = crate::clipboard::copy(&text);
                    }
                }
                _ => {}
            }
        });
    }
    // What the notice bar asks; `closing`: Save was chosen on exit, so the
    // window closes once the resolve question is answered.
    let ask = Rc::new(std::cell::Cell::new(ConflictAsk::None));
    let closing = Rc::new(std::cell::Cell::new(false));
    {
        let weak = dlg.as_weak();
        let file = file.clone();
        let choices = choices.clone();
        let merged = target.clone();
        let ask = ask.clone();
        let closing = closing.clone();
        let save_required = save_required.clone();
        let target_bytes = target_bytes.clone();
        dlg.on_save(move || {
            let Some(d) = weak.upgrade() else { return };
            if let Some(why) = cannot_save(&file, opened_read_only) {
                closing.set(false);
                ask.set(ConflictAsk::None);
                d.set_notice_error(true);
                d.set_notice_text(why.into());
                d.set_notice_buttons(ModelRc::default());
                return;
            }
            let Some(text) = conflict::render(&file, &choices.borrow()) else {
                return;
            };
            match std::fs::write(&merged, &text) {
                Ok(()) => {
                    save_required.set(false);
                    d.set_modified(false);
                    d.set_notice_error(false);
                    let name = merged.file_name().unwrap_or_default().to_string_lossy();
                    // Three files: mine is not a conflicted file in a
                    // repository, so there is no resolve question; the window
                    // stays open as after "Not now".
                    let mut target = target_bytes.borrow_mut();
                    if let Some(t) = target.as_mut() {
                        *t = text;
                        if closing.get() {
                            let _ = d.hide();
                            return;
                        }
                        d.set_notice_text(format!("{name} saved.").into());
                        d.set_notice_buttons(ModelRc::default());
                        return;
                    }
                    d.set_notice_text(format!("{name} saved. Mark the file as resolved?").into());
                    d.set_notice_buttons(ModelRc::new(VecModel::from(vec![
                        SharedString::from("Mark as resolved"),
                        SharedString::from("Not now"),
                    ])));
                    ask.set(ConflictAsk::Resolve);
                }
                Err(e) => {
                    closing.set(false);
                    ask.set(ConflictAsk::None);
                    d.set_notice_error(true);
                    d.set_notice_text(format!("Saving failed: {e}").into());
                    d.set_notice_buttons(ModelRc::default());
                }
            }
        });
    }
    // Exit: with unsaved choices ask Save / Quit / Cancel (`CheckForSave`).
    let exit_choices = save_prompt(false, true);
    let request_close: Rc<dyn Fn() -> bool> = {
        let weak = dlg.as_weak();
        let ask = ask.clone();
        let exit_choices = exit_choices.clone();
        Rc::new(move || {
            let Some(d) = weak.upgrade() else {
                return true;
            };
            if !d.get_modified() {
                let _ = d.hide();
                return true;
            }
            ask.set(ConflictAsk::Exit);
            d.set_notice_error(false);
            d.set_notice_text(SAVE_PROMPT.into());
            d.set_notice_buttons(notice_buttons(&exit_choices));
            false
        })
    };
    {
        let weak = dlg.as_weak();
        let merged = target.clone();
        dlg.on_notice_clicked(move |i| {
            let Some(d) = weak.upgrade() else { return };
            d.set_notice_text(SharedString::new());
            match ask.replace(ConflictAsk::None) {
                ConflictAsk::Resolve if i == 0 => {
                    spawn_launcher(
                        &Invocation::new("resolve")
                            .with_paths([merged.clone()])
                            .with("closeonend", "1")
                            .with_switch("noquestion")
                            .with_switch("silent"),
                    );
                    let _ = d.hide();
                }
                ConflictAsk::Resolve => {
                    if closing.get() {
                        let _ = d.hide();
                    }
                }
                ConflictAsk::Exit => match exit_choices.get(i as usize).map(|(_, c)| *c) {
                    Some(SaveChoice::Save) if !d.get_can_save() => {
                        // IDS_ERR_MAINFRAME_FILEHASCONFLICTS, without "save anyway".
                        d.set_notice_error(true);
                        d.set_notice_buttons(ModelRc::default());
                        d.set_notice_text(
                            "There are still unresolved conflicts!\nYou should resolve those conflicts first before saving."
                                .into(),
                        );
                    }
                    Some(SaveChoice::Save) => {
                        closing.set(true);
                        d.invoke_save();
                    }
                    Some(SaveChoice::Quit) => {
                        let _ = d.hide();
                    }
                    _ => {}
                },
                ConflictAsk::None => {}
            }
        });
    }
    {
        let request_close = request_close.clone();
        dlg.on_close_viewer(move || {
            request_close();
        });
    }
    dlg.window().on_close_requested(move || {
        if request_close() {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
    if count > 0 {
        go(0);
    }
    crate::window::run(&dlg, crate::window::names::MERGE_CONFLICT)?;
    Ok(conflict_exit_code(&exit_choices_of.borrow()))
}

// ---------------------------------------------------------------------------
// Unified diff

/// Line classes of the unified-diff viewer, as the diff lexer TortoiseGitUDiff
/// uses: 0 default, 1 added, 2 removed, 3 position, 4 header, 5 command,
/// 6 comment. The first rule that matches wins.
pub fn udiff_kind(line: &str) -> i32 {
    if line.starts_with("diff ") || line.starts_with("Index: ") {
        5
    } else if line.starts_with("--- ") || line.starts_with("+++ ") || line.starts_with("====") {
        4
    } else if line == "---" || line.starts_with("@@") {
        3
    } else if line.starts_with('-') {
        2
    } else if line.starts_with('+') {
        1
    } else if line.is_empty() || line.starts_with(' ') {
        0
    } else {
        6
    }
}

/// Shows a unified diff (TortoiseGitUDiff).
pub fn run_udiff(title: &str, text: &str) -> DialogResult {
    let dlg = UDiffViewer::new()?;
    let settings = Settings::load_default();
    set_style_from(
        &dlg,
        &settings,
        "UDiffFontName",
        "UDiffFontSize",
        "Cascadia Code",
        13.0,
    );
    let tab = crate::diffpane::tab_setting(&settings, "UDiffTabSize");
    dlg.set_dialog_title(format!("{title} - KoopaGitUDiff").into());
    let lines: Vec<UDiffLine> = text
        .lines()
        .map(|l| UDiffLine {
            text: display(l, tab).into(),
            kind: udiff_kind(l),
        })
        .collect();
    let (adds, dels) = text.lines().fold((0, 0), |(a, d), l| match udiff_kind(l) {
        1 => (a + 1, d),
        2 => (a, d + 1),
        _ => (a, d),
    });
    dlg.set_status_text(
        if lines.is_empty() {
            "No differences.".to_owned()
        } else {
            format!("{adds} line(s) added, {dels} line(s) removed")
        }
        .into(),
    );
    dlg.set_lines(ModelRc::new(VecModel::from(lines)));
    {
        let weak = dlg.as_weak();
        dlg.on_close_viewer(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    crate::window::run(&dlg, crate::window::names::UDIFF)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Blame

/// The rows of a blame, tabs expanded to `tab` columns.
pub fn blame_rows(blame: &Blame, tab: usize) -> Vec<BlameRow> {
    let mut rows = Vec::with_capacity(blame.lines.len());
    let mut shade = false;
    let mut prev: Option<&str> = None;
    for l in &blame.lines {
        let first = prev != Some(l.commit.as_str());
        if first && prev.is_some() {
            shade = !shade;
        }
        prev = Some(&l.commit);
        let c = blame.commits.get(&l.commit);
        rows.push(BlameRow {
            line_no: l.final_line.to_string().into(),
            commit: l.commit.chars().take(8).collect::<String>().into(),
            author: c.map(|c| c.author.clone()).unwrap_or_default().into(),
            date: c
                .map(|c| crate::format::short_datetime(c.author_time, c.author_offset))
                .unwrap_or_default()
                .into(),
            text: display(&l.content, tab).into(),
            shade,
            first_of_group: first,
        });
    }
    rows
}

/// TortoiseGitBlame for a repository-relative path. Double-click opens the log
/// at the line's commit.
pub fn run_blame(repo: &Repo, rel: &str, rev: Option<&str>, line: Option<usize>) -> DialogResult {
    let settings = Settings::load_default();
    let blame = repo.blame(
        rel,
        &BlameOptions {
            rev: rev.map(str::to_owned),
            ..BlameOptions::from_settings(&settings)
        },
    )?;
    let tab = crate::diffpane::tab_setting(&settings, "BlameTabSize");
    let dlg = BlameViewer::new()?;
    set_style_from(
        &dlg,
        &settings,
        "BlameFontName",
        "BlameFontSize",
        "Cascadia Code",
        13.0,
    );
    let abs = repo.workdir().join(rel);
    dlg.set_dialog_title(
        format!(
            "{} - {} - KoopaGitBlame",
            abs.display(),
            rev.unwrap_or("Working Tree")
        )
        .into(),
    );
    dlg.set_rows(ModelRc::new(VecModel::from(blame_rows(&blame, tab))));
    dlg.set_status_text(format!("{} line(s)", blame.lines.len()).into());
    let blame = Rc::new(blame);
    {
        let weak = dlg.as_weak();
        let blame = blame.clone();
        dlg.on_selected(move |i| {
            let Some(d) = weak.upgrade() else { return };
            if let Some(l) = blame.lines.get(i as usize)
                && let Some(c) = blame.commits.get(&l.commit)
            {
                d.set_status_text(
                    format!(
                        "{}  {} <{}>  {}  {}",
                        &c.id[..c.id.len().min(8)],
                        c.author,
                        c.author_mail,
                        crate::format::short_datetime(c.author_time, c.author_offset),
                        c.summary
                    )
                    .into(),
                );
            }
        });
    }
    {
        let blame = blame.clone();
        let abs = abs.clone();
        dlg.on_activated(move |i| {
            if let Some(l) = blame.lines.get(i as usize) {
                if l.commit.bytes().all(|b| b == b'0') {
                    return; // "Not Committed Yet"
                }
                spawn_launcher(
                    &Invocation::new("log")
                        .with_paths([abs.clone()])
                        .with("rev", l.commit.clone()),
                );
            }
        });
    }
    // Line menu (spec-menus.md §9.1).
    let previous = {
        let blame = blame.clone();
        let workdir = repo.workdir().to_owned();
        let rel = rel.to_owned();
        move |i: i32| -> Vec<koopagit_core::blame::PreviousFile> {
            let Some(l) = usize::try_from(i).ok().and_then(|i| blame.lines.get(i)) else {
                return Vec::new();
            };
            if l.commit.bytes().all(|b| b == b'0') {
                return Vec::new();
            }
            let file = blame
                .commits
                .get(&l.commit)
                .map(|c| c.filename.clone())
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| rel.clone());
            Repo::discover(&workdir)
                .and_then(|r| r.previous_files(&l.commit, &file))
                .unwrap_or_default()
        }
    };
    {
        let previous = previous.clone();
        let cache = Rc::new(crate::menus::MenuCache::default());
        dlg.on_line_menu(move |i| {
            let previous = previous.clone();
            cache.get(i, move || vmenu::blame_line(previous(i).len()))
        });
    }
    {
        let blame = blame.clone();
        let workdir = repo.workdir().to_owned();
        let abs = abs.clone();
        dlg.on_line_menu_action(move |i, id| {
            let Some((action, parent)) = vmenu::decode_blame(id) else {
                return;
            };
            let Some(l) = usize::try_from(i).ok().and_then(|i| blame.lines.get(i)) else {
                return;
            };
            let sha = l.commit.clone();
            let commit = blame.commits.get(&sha);
            let file = commit
                .map(|c| workdir.join(&c.filename))
                .unwrap_or_else(|| abs.clone());
            let prev = previous(i);
            let target = prev.get(parent.saturating_sub(1));
            match action {
                vmenu::BlameAction::BlamePrevious => {
                    if let Some(p) = target {
                        spawn_launcher(
                            &Invocation::new("blame")
                                .with_paths([workdir.join(&p.path)])
                                .with("endrev", p.parent.clone())
                                .with("line", l.orig_line.to_string()),
                        );
                    }
                }
                vmenu::BlameAction::CompareWithPrevious => {
                    if let Some(p) = target {
                        spawn_launcher(
                            &Invocation::new("diff")
                                .with_paths([workdir.join(&p.path)])
                                .with("startrev", p.parent.clone())
                                .with("endrev", sha),
                        );
                    }
                }
                vmenu::BlameAction::ShowLog => spawn_launcher(
                    &Invocation::new("log")
                        .with_paths([file])
                        .with("rev", sha.clone())
                        .with("endrev", sha),
                ),
                vmenu::BlameAction::CopySha => {
                    let _ = crate::clipboard::copy(&sha);
                }
                vmenu::BlameAction::CopyLog => {
                    // The §2.4 "Full data" format, as the Log copies it.
                    let entry = koopagit_core::Repo::discover(&workdir)
                        .ok()
                        .and_then(|r| r.log_entries(std::slice::from_ref(&sha)).ok())
                        .and_then(|e| e.into_iter().next());
                    if let Some(e) = entry {
                        let commit = crate::logactions::full_copy_commit(&workdir, &e);
                        let text = crate::log_menu::copy_text(
                            crate::log_menu::LogAction::CopyFull,
                            &[commit],
                            false,
                        );
                        let _ = crate::clipboard::copy(&text);
                    }
                }
            }
        });
    }
    {
        let weak = dlg.as_weak();
        let blame = blame.clone();
        dlg.on_copy(move || {
            let Some(d) = weak.upgrade() else { return };
            if let Some(l) = usize::try_from(d.get_current())
                .ok()
                .and_then(|i| blame.lines.get(i))
            {
                let _ = crate::clipboard::copy(l.content.trim_end_matches(['\r', '\n']));
            }
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_close_viewer(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    if let Some(l) = line {
        let row = l.saturating_sub(1).min(blame.lines.len().saturating_sub(1));
        dlg.set_current(row as i32);
    }
    crate::window::run(&dlg, crate::window::names::BLAME)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::mergeview::LARGE_FILE_BYTES;

    #[test]
    fn lines_diff_keeps_raw_lines() {
        let owned = |v: &[&str]| v.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let d = lines_diff(
            owned(&["\tx\r", "a\rb"]),
            owned(&["\tx"]),
            &Default::default(),
        );
        assert_eq!(d.raw_left, ["\tx", "ab"]);
        assert_eq!(d.raw_right, ["\tx"]);
        assert_eq!(d.left, ["    x", "ab"]);
        let long = "y".repeat(5000);
        let d = lines_diff(owned(&["a", &long]), owned(&[&long]), &Default::default());
        assert_eq!(
            d.long_lines.left.iter().map(|l| l.line).collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(
            d.long_lines
                .right
                .iter()
                .map(|l| l.line)
                .collect::<Vec<_>>(),
            [0]
        );
    }

    #[test]
    fn load_refuses_binary_files_and_asks_for_large_ones() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("bin1"), b"a\0b").unwrap();
        std::fs::write(p("bin2"), b"\0").unwrap();
        std::fs::write(p("text"), b"a\nb\n").unwrap();
        let o = DiffOptions::default();
        let refused = |l: &str, r: &str| match load_two_way(&p(l), &p(r), &o, false) {
            LoadResult::Refused(text) => text,
            other => panic!("{other:?}"),
        };
        let not_text = |n: &str| format!("The file {} is not a valid text file!", p(n).display());
        assert_eq!(refused("bin1", "text"), not_text("bin1"));
        assert_eq!(refused("text", "bin2"), not_text("bin2"));
        // Both binary: the left side is named.
        assert_eq!(refused("bin1", "bin2"), not_text("bin1"));
        // A missing file loads as an empty one.
        match load_two_way(&p("missing"), &p("text"), &o, false) {
            LoadResult::Loaded { doc, diff, hunks } => {
                assert!(doc.left.lines.is_empty());
                assert_eq!(doc.right_texts(), ["a", "b"]);
                assert_eq!(diff.right, ["a", "b"]);
                assert_eq!(hunks.len(), 1);
            }
            other => panic!("{other:?}"),
        }
        // Over the limit: a question, unless large files are allowed.
        let line = format!("{}\n", "x".repeat(1023));
        let mut big = line.repeat((LARGE_FILE_BYTES / 1024) as usize).into_bytes();
        big.push(b'y');
        assert_eq!(big.len() as u64, LARGE_FILE_BYTES + 1);
        std::fs::write(p("big"), &big).unwrap();
        assert!(matches!(
            load_two_way(&p("text"), &p("big"), &o, false),
            LoadResult::Ask { right: true, len } if len == LARGE_FILE_BYTES + 1
        ));
        assert!(matches!(
            load_two_way(&p("big"), &p("text"), &o, false),
            LoadResult::Ask { right: false, .. }
        ));
        assert!(matches!(
            load_two_way(&p("text"), &p("big"), &o, true),
            LoadResult::Loaded { .. }
        ));
        // A binary file is refused before any question.
        assert!(matches!(
            load_two_way(&p("big"), &p("bin1"), &o, false),
            LoadResult::Refused(_)
        ));
    }

    #[test]
    fn large_file_question_names_the_side_and_size() {
        assert_eq!(
            large_file_question(true, 35_861_299),
            "The right file is 34.2 MB. Loading it can take a long time and use a lot of memory. Load it anyway?"
        );
        assert_eq!(
            large_file_question(false, LARGE_FILE_BYTES + 1),
            "The left file is 20.0 MB. Loading it can take a long time and use a lot of memory. Load it anyway?"
        );
    }

    #[test]
    fn block_commands_wait_for_the_current_diff() {
        let h = |left| Hunk {
            left,
            left_len: 1,
            right: left,
            right_len: 1,
        };
        let mut s = DiffState::default();
        assert!(!s.blocks_on(), "nothing shown yet");
        assert!(s.accept(0, vec![h(0)]));
        assert!(s.blocks_on());
        assert_eq!(s.hunks(), [h(0)]);
        // Two changes: block commands are off until the second one's diff.
        let first = s.change();
        let second = s.change();
        assert!(!s.blocks_on());
        assert!(s.hunks().is_empty(), "no hunks while the diff is old");
        assert!(!s.accept(first, vec![h(1)]), "an older diff is dropped");
        assert!(!s.blocks_on());
        assert!(s.accept(second, vec![h(2)]));
        assert!(s.blocks_on());
        assert_eq!(s.hunks(), [h(2)]);
    }

    #[test]
    fn exit_question_choices() {
        use SaveChoice as C;
        let labels =
            |l: bool, r: bool| -> Vec<&str> { save_prompt(l, r).iter().map(|(t, _)| *t).collect() };
        assert!(save_prompt(false, false).is_empty());
        assert_eq!(
            labels(true, true),
            [
                "Save Left File",
                "Save Right File",
                "Save all",
                "Quit",
                "Cancel"
            ]
        );
        assert_eq!(labels(true, false), ["Save Left File", "Quit", "Cancel"]);
        assert_eq!(labels(false, true), ["Save", "Quit", "Cancel"]);
        assert_eq!(save_prompt(false, true)[0].1, C::Save);
        assert_eq!(save_prompt(true, true)[2].1, C::SaveAll);
    }

    #[test]
    fn diff_row_texts() {
        let a = diff::split_lines("x\n\ty = 1\n");
        let b = diff::split_lines("x\nz = 1\nw\n");
        let owned = |v: Vec<&str>| v.into_iter().map(str::to_owned).collect();
        let r =
            crate::diffpane::diff_rows(&lines_diff(owned(a), owned(b), &DiffOptions::default()));
        assert_eq!(r.len(), 3);
        use crate::diffpane::side_text;
        use slint::Model;
        assert_eq!(
            (side_text(&r[1].lspans), side_text(&r[1].rspans), r[1].kind),
            ("    y = 1".to_owned(), "z = 1".to_owned(), 3)
        );
        // Changed tokens are highlighted on both sides (indent + "y" vs "z").
        let seg = |m: &slint::ModelRc<crate::Seg>| m.row_data(0).map(|s| (s.col, s.len));
        assert_eq!(
            (seg(&r[1].lsegs), seg(&r[1].rsegs)),
            (Some((0, 5)), Some((0, 1)))
        );
        // One plain span per line until syntax colouring; none for padding.
        let s = r[1].lspans.row_data(0).unwrap();
        assert_eq!((s.col, s.cls), (0, 0));
        assert_eq!(r[2].lspans.row_count(), 0);
        assert_eq!(
            (r[2].lno.as_str(), r[2].rno.as_str(), r[2].kind),
            ("", "3", 2)
        );
    }

    #[test]
    fn save_writes_both_sides_or_neither() {
        let dir = tempfile::tempdir().unwrap();
        let (l, r) = (dir.path().join("l.txt"), dir.path().join("r.txt"));
        let (left, right) = ("a\n→\nm\nL\n".as_bytes(), b"a\n\xE9\nm\nR\n");
        std::fs::write(&l, left).unwrap();
        std::fs::write(&r, right).unwrap();
        let mut doc = DiffDoc::from_bytes(left, right);
        let o = DiffOptions::default();
        doc.apply(doc.hunks(&o)[1], BlockOp::ReplaceLeftByRight);
        // "→" has no Windows-1252 form.
        doc.apply(doc.hunks(&o)[0], BlockOp::UseLeftBlock);
        assert_eq!(
            save_sides(&mut doc, &l, &r, true, true),
            Err(format!(
                "{}: line 2 cannot be written in Windows-1252. Nothing was saved.",
                r.display()
            ))
        );
        assert_eq!(std::fs::read(&l).unwrap(), left);
        assert_eq!(std::fs::read(&r).unwrap(), right);
        assert!(doc.left_modified && doc.right_modified);
        // The left side alone can be saved.
        assert_eq!(save_sides(&mut doc, &l, &r, true, false), Ok(()));
        assert_eq!(std::fs::read(&l).unwrap(), "a\n→\nm\nR\n".as_bytes());
        assert!(!doc.left_modified && doc.right_modified);
    }

    #[test]
    fn read_only_file_turns_off_editing_on_both_sides() {
        let utf16 = TextFile::load(b"\xFF\xFEa\x00\n\x00");
        let plain = TextFile::load(b"a\n");
        assert_eq!(editable_sides((true, true), &utf16, &plain), (false, false));
        assert_eq!(editable_sides((true, true), &plain, &utf16), (false, false));
        assert_eq!(editable_sides((true, true), &plain, &plain), (true, true));
        assert_eq!(editable_sides((false, true), &plain, &plain), (false, true));
        assert_eq!(
            read_only_note(&plain, &utf16),
            "Right file is read-only: it is encoded as UTF-16. Block commands are off."
        );
        assert_eq!(read_only_note(&plain, &plain), "");
    }

    #[test]
    fn conflict_rows_and_preview() {
        let f = conflict::parse(b"a\n<<<<<<< HEAD\nm1\nm2\n=======\nt\n>>>>>>> b\nz\n");
        let rows = conflict_rows(&f.segments, &[Choice::Unresolved]);
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [0, 2, 1, 1, 0]
        );
        assert_eq!((rows[3].ltext.as_str(), rows[3].rtext.as_str()), ("", "m2"));
        assert!(merged_preview(&f, &[Choice::Unresolved]).contains("<<<<<<< HEAD"));
        assert_eq!(merged_preview(&f, &[Choice::Theirs]), "a\nt\nz\n");
        assert_eq!(
            conflict_status(1, 1, &f, false),
            "1 conflict(s), 1 unresolved"
        );
        // Marker lines in the preview use the file's own line ending.
        let f = conflict::parse(b"a\r\n<<<<<<< x\r\nm\r\n=======\r\nt\r\n>>>>>>> y\r\n");
        assert_eq!(
            merged_preview(&f, &[Choice::Unresolved]),
            "a\r\n<<<<<<< x\r\nm\r\n=======\r\nt\r\n>>>>>>> y\r\n"
        );
    }

    #[test]
    fn conflict_blocks_update_in_place() {
        use slint::Model;
        let f = conflict::parse(
            b"a\n<<<<<<< HEAD\nm\n=======\nt1\nt2\nt3\n>>>>>>> b\nc\nd\n<<<<<<< HEAD\nm1\nm2\n=======\n>>>>>>> b\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> b\nz\n",
        );
        let unresolved = vec![Choice::Unresolved; 3];
        let rows = conflict_rows(&f.segments, &unresolved);
        let headers = conflict_header_rows(&f.segments);
        let kind2: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].kind == 2).collect();
        assert_eq!(headers, kind2);
        assert_eq!(headers, [1, 7, 10]);
        // Choosing the blocks one by one, each replacing only its rows, gives
        // the rows of choosing them all at once.
        let all = [Choice::Theirs, Choice::Mine, Choice::MineThenTheirs];
        let model = VecModel::from(rows);
        let mut choices = unresolved.clone();
        for (b, c) in all.iter().enumerate() {
            choices[b] = *c;
            set_block_rows(&model, &f.segments, &headers, &choices, b);
        }
        assert_eq!(
            model.iter().collect::<Vec<_>>(),
            conflict_rows(&f.segments, &all)
        );
        assert_eq!(merged_preview(&f, &choices), merged_preview(&f, &all));
        assert_eq!(
            merged_preview(&f, &all),
            "a\nt1\nt2\nt3\nc\nd\nm1\nm2\nx\ny\nz\n"
        );
    }

    #[test]
    fn target_writable_follows_the_switch_the_disk_and_the_temp_root() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let other_root = elsewhere.path();
        assert!(target_writable(&file, false, other_root), "a plain file");
        assert!(!target_writable(&file, true, other_root), "the switch");
        assert!(
            !target_writable(&file, false, dir.path()),
            "inside the temp root"
        );
        assert!(
            !target_writable(&dir.path().join("missing"), false, other_root),
            "a missing file"
        );
        assert!(!target_writable(dir.path(), false, other_root), "a folder");
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&file, perms).unwrap();
        assert!(
            !target_writable(&file, false, other_root),
            "read-only on disk"
        );
    }

    #[test]
    fn save_required_asks_without_edits_in_the_two_way_view() {
        let labels = |l: bool, r: bool, req: bool| -> Vec<&str> {
            two_way_exit_choices(l, r, req)
                .iter()
                .map(|(t, _)| *t)
                .collect()
        };
        assert!(labels(false, false, false).is_empty());
        assert_eq!(labels(false, false, true), ["Save", "Quit", "Cancel"]);
        assert_eq!(
            two_way_exit_choices(false, false, true)[0].1,
            SaveChoice::Save
        );
        assert_eq!(labels(true, false, true).len(), 5, "both sides then");
    }

    #[test]
    fn save_required_is_dropped_with_conflicts_unless_asked() {
        assert!(save_required_after_load(true, false, 0));
        assert!(!save_required_after_load(true, false, 2));
        assert!(save_required_after_load(true, true, 2));
        assert!(!save_required_after_load(false, true, 2));
    }

    #[test]
    fn conflict_editor_save_and_modified_flags() {
        // (read_only, open, edits, save_required) -> (can_save, modified)
        assert_eq!(conflict_flags(false, 2, false, false), (false, false));
        assert_eq!(conflict_flags(false, 1, true, false), (false, true));
        assert_eq!(conflict_flags(false, 0, true, false), (true, true));
        assert_eq!(conflict_flags(false, 2, false, true), (false, true));
        assert_eq!(conflict_flags(false, 0, false, true), (true, true));
        assert_eq!(conflict_flags(false, 0, false, false), (false, false));
        // Read-only: never modified, so closing asks nothing.
        assert_eq!(conflict_flags(true, 0, true, true), (false, false));
    }

    #[test]
    fn conflict_exit_code_is_one_with_an_unresolved_block() {
        assert_eq!(conflict_exit_code(&[]), 0);
        assert_eq!(conflict_exit_code(&[Choice::Mine, Choice::Theirs]), 0);
        assert_eq!(conflict_exit_code(&[Choice::Mine, Choice::Unresolved]), 1);
    }

    #[test]
    fn a_conflict_file_opened_read_only_says_so() {
        let f = conflict::parse(b"<<<<<<< x\nm\n=======\nt\n>>>>>>> y\n");
        assert_eq!(cannot_save(&f, false), None);
        assert_eq!(
            cannot_save(&f, true).as_deref(),
            Some("KoopaGitMerge cannot save this file: it was opened read-only.")
        );
        assert_eq!(
            conflict_status(1, 1, &f, true),
            "1 conflict(s), 1 unresolved. KoopaGitMerge cannot save this file: it was opened read-only."
        );
    }

    fn three_files(base: &str, mine: &str, theirs: &str) -> (tempfile::TempDir, [PathBuf; 3]) {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        let files = [p("base.txt"), p("mine.txt"), p("theirs.txt")];
        for (f, text) in files.iter().zip([base, mine, theirs]) {
            std::fs::write(f, text).unwrap();
        }
        (dir, files)
    }

    #[test]
    fn three_files_without_merged_merge_cleanly() {
        let (_dir, [base, mine, theirs]) = three_files("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n");
        let out = merge_files(&base, &mine, &theirs, ["Mine", "Base", "Theirs"]).unwrap();
        assert_eq!(out, b"A\nb\nC\n");
        let file = conflict::parse(&out);
        assert!(
            !file
                .segments
                .iter()
                .any(|s| matches!(s, Segment::Conflict(_)))
        );
        // The result differs from mine, so the window counts as modified.
        let mine_bytes = std::fs::read(&mine).unwrap();
        assert!(conflict_edits(&file, &[], Some(&mine_bytes)));
        assert!(!conflict_edits(&file, &[], Some(b"A\nb\nC\n")));
        // A marker file with no choice made has no edits.
        assert!(!conflict_edits(&file, &[], None));
        let source = ConflictSource::Files {
            base: base.clone(),
            mine: mine.clone(),
            theirs,
        };
        assert_eq!(source.target(), mine.as_path(), "the save writes into mine");
    }

    #[test]
    fn three_files_without_merged_keep_the_conflict_and_its_base() {
        let (_dir, [base, mine, theirs]) = three_files("a\nb\n", "a\nM\n", "a\nT\n");
        let out = merge_files(&base, &mine, &theirs, ["Mine", "Base", "Theirs"]).unwrap();
        let file = conflict::parse(&out);
        let blocks: Vec<&Conflict> = file
            .segments
            .iter()
            .filter_map(|s| match s {
                Segment::Conflict(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(blocks.len(), 1);
        let c = blocks[0];
        let texts = |l: &[Line]| l.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&c.ours), ["M"]);
        assert_eq!(texts(c.base.as_deref().unwrap()), ["b"]);
        assert_eq!(texts(&c.theirs), ["T"]);
        assert_eq!(
            (c.ours_label.as_str(), c.theirs_label.as_str()),
            ("Mine", "Theirs")
        );
        let mine_bytes = std::fs::read(&mine).unwrap();
        // Unresolved and untouched: nothing to save; a choice is an edit.
        assert!(!conflict_edits(
            &file,
            &[Choice::Unresolved],
            Some(&mine_bytes)
        ));
        assert!(!conflict_edits(&file, &[Choice::Mine], Some(&mine_bytes)));
        assert!(conflict_edits(&file, &[Choice::Theirs], Some(&mine_bytes)));
        // Markers: a choice is an edit, as before.
        assert!(conflict_edits(&file, &[Choice::Mine], None));
        assert_eq!(
            ConflictSource::Markers(mine.clone()).target(),
            mine.as_path()
        );
    }

    #[test]
    fn a_label_from_a_path_that_is_not_utf8_is_accepted() {
        let (_dir, [base, mine, theirs]) = three_files("a\nb\n", "a\nM\n", "a\nT\n");
        let out = merge_files(&base, &mine, &theirs, ["m\u{FFFD}", "B", "T"]).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("<<<<<<< m?\n"));
    }

    #[test]
    fn merging_a_missing_file_fails_with_gits_error() {
        let (dir, [base, mine, _]) = three_files("a\n", "a\n", "a\n");
        let err = merge_files(&base, &mine, &dir.path().join("gone"), ["M", "B", "T"]).unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn read_only_conflict_file_says_why() {
        let f = conflict::parse(
            b"a\x00\n<<<<<<< x\nm\n=======\nt\n>>>>>>> y\n<<<<<<< x\nm\n=======\nt\n>>>>>>> y\n",
        );
        assert_eq!(
            conflict_status(2, 2, &f, false),
            "2 conflict(s), 2 unresolved. KoopaGitMerge cannot save this file: it contains NUL bytes."
        );
        assert_eq!(
            cannot_save(&f, false).as_deref(),
            Some("KoopaGitMerge cannot save this file: it contains NUL bytes.")
        );
    }

    #[test]
    fn udiff_classes_and_blame_groups() {
        assert_eq!(
            [
                "diff --git a b",
                "Index: x",
                "--- a/x",
                "+++ b/x",
                "=====",
                "---",
                "@@ -1 +1 @@",
                "-y",
                "+x",
                " z",
                "",
                "index abc..def 100644",
                "new file mode 100644",
                "rename from a",
                "\\ No newline at end of file",
                "Subject: [PATCH] x",
                "commit message",
            ]
            .map(udiff_kind),
            [5, 5, 4, 4, 4, 3, 3, 2, 1, 0, 0, 6, 6, 6, 6, 6, 6]
        );
        let sha = |c: char| c.to_string().repeat(40);
        let out = format!(
            "{a} 1 1 2\nauthor A\nauthor-time 0\nsummary s\n\tl1\n{a} 2 2\n\tl2\n{b} 3 3 1\nauthor B\nauthor-time 0\nsummary t\n\tl3\n",
            a = sha('a'),
            b = sha('b')
        );
        let rows = blame_rows(&koopagit_core::blame::parse_porcelain(&out), 4);
        assert_eq!(
            rows.iter().map(|r| r.first_of_group).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert_eq!(
            rows.iter().map(|r| r.shade).collect::<Vec<_>>(),
            [false, false, true]
        );
    }
}
