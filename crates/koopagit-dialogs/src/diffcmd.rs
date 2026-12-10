//! `/command:diff`, `prevdiff`, `showcompare`, `conflicteditor`, `blame`
//! (`DiffCommand`, `PrevDiffCommand`, `ShowCompareCommand`,
//! `CAppUtils::ConflictEdit`, `BlameCommand`) and the `koopagit-merge`
//! (TortoiseGitMerge) entry point.

use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::launcher::Invocation;
use koopagit_core::mergeargs::{MergeArgs, MergeMode};
use koopagit_core::settings::Settings;
use koopagit_core::subdiff;
use koopagit_core::tools::{self, Tool};

use crate::viewers::{self, ConflictArgs, ConflictSource, DiffArgs};
use crate::{Context, DialogResult, msgbox, spawn_launcher};

/// Path of a sibling executable (`koopagit-merge`) next to the running one.
pub fn sibling_exe(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(&file)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(file))
}

fn spawn(args: &[String]) {
    let Some((exe, rest)) = args.split_first() else {
        return;
    };
    if let Err(e) =
        koopagit_core::process::spawn_detached(std::process::Command::new(exe).args(rest))
    {
        msgbox::error(
            "KoopaGit",
            &format!("Could not start the diff/merge program:\n{exe}\n\n{e}"),
        );
    }
}

/// `StartExtDiff`: the configured external tool, or the built-in viewer.
pub fn start_diff(
    settings: &Settings,
    base: &Path,
    mine: &Path,
    base_name: &str,
    mine_name: &str,
    alternative: bool,
    line: Option<i64>,
) {
    match tools::pick_diff_tool(settings, base, mine, alternative) {
        Tool::Internal => {
            let mut args = vec![
                sibling_exe("koopagit-merge").to_string_lossy().into_owned(),
                format!("/base:{}", base.display()),
                format!("/mine:{}", mine.display()),
                format!("/basename:{base_name}"),
                format!("/minename:{mine_name}"),
            ];
            if let Some(l) = line {
                args.push(format!("/line:{l}"));
            }
            spawn(&args);
        }
        Tool::External(cmd) => {
            let (b, m) = (base.to_string_lossy(), mine.to_string_lossy());
            spawn(&tools::expand_command(
                &cmd,
                &[
                    ("base", &b),
                    ("mine", &m),
                    ("bname", base_name),
                    ("yname", mine_name),
                    ("bpath", &b),
                    ("ypath", &m),
                ],
                &["base", "mine"],
            ));
        }
    }
}

/// The four files of a merge view.
pub struct MergeFiles<'a> {
    pub base: &'a Path,
    pub theirs: &'a Path,
    pub mine: &'a Path,
    pub merged: &'a Path,
}

/// The pane names of a merge view.
pub struct MergeNames<'a> {
    pub base: &'a str,
    pub theirs: &'a str,
    pub mine: &'a str,
    pub merged: &'a str,
}

/// `StartExtMerge`: the configured merge tool, or KoopaGitMerge with
/// `/base /theirs /mine /merged`, the names and the given `switches`
/// (e.g. `saverequired`). `wtroot` fills an external tool's `%wtroot`.
pub fn start_merge(
    settings: &Settings,
    files: MergeFiles<'_>,
    names: MergeNames<'_>,
    alternative: bool,
    switches: &[&str],
    wtroot: &Path,
) {
    let (args, _) = merge_command(settings, files, names, alternative, switches, wtroot);
    spawn(&args);
}

/// The command line [`start_merge`] runs, and whether it is an external tool
/// (true) rather than KoopaGitMerge.
fn merge_command(
    settings: &Settings,
    files: MergeFiles<'_>,
    names: MergeNames<'_>,
    alternative: bool,
    switches: &[&str],
    wtroot: &Path,
) -> (Vec<String>, bool) {
    match tools::pick_merge_tool(settings, files.merged, alternative) {
        Tool::Internal => {
            let mut args = vec![
                sibling_exe("koopagit-merge").to_string_lossy().into_owned(),
                format!("/base:{}", files.base.display()),
                format!("/theirs:{}", files.theirs.display()),
                format!("/mine:{}", files.mine.display()),
                format!("/merged:{}", files.merged.display()),
                format!("/basename:{}", names.base),
                format!("/theirsname:{}", names.theirs),
                format!("/minename:{}", names.mine),
                format!("/mergedname:{}", names.merged),
            ];
            args.extend(switches.iter().map(|s| format!("/{s}")));
            (args, false)
        }
        Tool::External(cmd) => {
            let s = |p: &Path| p.to_string_lossy().into_owned();
            let args = tools::expand_command(
                &cmd,
                &[
                    ("base", &s(files.base)),
                    ("theirs", &s(files.theirs)),
                    ("mine", &s(files.mine)),
                    ("merged", &s(files.merged)),
                    ("bname", names.base),
                    ("tname", names.theirs),
                    ("yname", names.mine),
                    ("mname", names.merged),
                    ("wtroot", &s(wtroot)),
                ],
                &["base", "theirs", "mine", "merged"],
            );
            (args, true)
        }
    }
}

/// Writes `text` to a temp `<stem>.<nnn>.diff` file and opens it in the
/// unified-diff viewer, in its own process: the external `DiffViewer` with
/// `title` (or `stem`) for `%title`, or `koopagit-merge /diff:<file>
/// [/title:<title>]`. A viewer that cannot start shows in a message box.
pub(crate) fn show_patch(stem: &str, text: &str, title: Option<&str>) {
    use std::io::Write;
    let Ok((file, mut f)) = koopagit_core::tempfiles::new_file(stem, ".diff") else {
        return;
    };
    if f.write_all(text.as_bytes()).is_err() {
        return;
    }
    drop(f);
    let settings = Settings::load_default();
    let mut args = unified_file_args(&settings, &file, title.unwrap_or(stem), false);
    if let (Some(t), Tool::Internal) = (title, tools::pick_udiff_viewer(&settings, false)) {
        args.push(format!("/title:{t}"));
    }
    if let Err(text) = spawn_unified(&args) {
        msgbox::ask_async("KoopaGit", &text, &["OK"], |_| {});
    }
}

/// The command line that shows the patch file `patch` in the unified-diff
/// viewer (`StartUnifiedDiffViewer`): the external `DiffViewer` with `%1` and
/// `%title`, or KoopaGitUDiff (`koopagit-merge /diff:<patch>`).
pub(crate) fn unified_file_args(
    settings: &Settings,
    patch: &Path,
    title: &str,
    alternative: bool,
) -> Vec<String> {
    match tools::pick_udiff_viewer(settings, alternative) {
        Tool::External(cmd) => tools::expand_udiff_command(&cmd, &patch.to_string_lossy(), title),
        Tool::Internal => vec![
            sibling_exe("koopagit-merge").to_string_lossy().into_owned(),
            format!("/diff:{}", patch.to_string_lossy()),
        ],
    }
}

/// Starts the unified-diff viewer on a patch file, without waiting for it.
/// `Err` holds the "Could not start diff viewer!" text for the caller to show.
pub fn start_unified_file(
    settings: &Settings,
    patch: &Path,
    title: &str,
    alternative: bool,
) -> Result<(), String> {
    spawn_unified(&unified_file_args(settings, patch, title, alternative))
}

/// Starts a unified-diff viewer command line without waiting for it. `Err`
/// holds the "Could not start diff viewer!" text.
fn spawn_unified(args: &[String]) -> Result<(), String> {
    let Some((exe, rest)) = args.split_first() else {
        return Ok(());
    };
    koopagit_core::process::spawn_detached(std::process::Command::new(exe).args(rest))
        .map_err(|e| format!("Could not start diff viewer!\n\n{exe}\n\n{e}"))
}

/// [`start_unified_file`] from a dialog: a failure shows in a message box
/// that does not block the dialog's event loop.
pub(crate) fn start_unified_file_async(settings: &Settings, patch: &Path, title: &str) {
    if let Err(text) = start_unified_file(settings, patch, title, false) {
        msgbox::ask_async("KoopaGit", &text, &["OK"], |_| {});
    }
}

/// Shows diff text made in this process: in the external `DiffViewer`
/// through a temp file `<name>.<nnn>.diff`, or in KoopaGitUDiff in-process.
pub(crate) fn show_unified_text(
    settings: &Settings,
    name: &str,
    title: &str,
    text: &str,
    alternative: bool,
) -> DialogResult {
    if tools::pick_udiff_viewer(settings, alternative) == Tool::Internal {
        return viewers::run_udiff(title, text);
    }
    let (patch, mut file) = koopagit_core::tempfiles::new_file(name, ".diff")?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    drop(file);
    if let Err(e) = start_unified_file(settings, &patch, title, alternative) {
        msgbox::error("KoopaGit", &e);
    }
    Ok(())
}

/// The temp-file name of a diff of `rel`: its file name, or `diff` for a
/// whole revision.
fn udiff_name(rel: &str) -> &str {
    Path::new(rel)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("diff")
}

/// `<path>: <shorthash>` title of a revision.
pub(crate) fn rev_title(repo: &Repo, rel: &str, rev: &str) -> String {
    format!(
        "{rel}: {}",
        repo.short_id(rev).unwrap_or_else(|_| rev.to_owned())
    )
}

pub(crate) fn wt_title(rel: &str) -> String {
    format!("{rel}: Working Tree")
}

/// The `git diff` arguments for the unified viewer.
pub(crate) fn unified_diff_args(revs: &[&str], rel: Option<&str>, no_prefix: bool) -> Vec<String> {
    let mut args = vec!["diff".to_owned(), "--no-color".to_owned()];
    if no_prefix {
        args.push("--no-prefix".to_owned());
    }
    args.extend(revs.iter().map(|r| (*r).to_owned()));
    args.push("--".to_owned());
    if let Some(r) = rel.filter(|r| !r.is_empty()) {
        args.push(r.to_owned());
    }
    args
}

/// `git diff` text for the unified viewer.
pub(crate) fn unified_text(
    repo: &Repo,
    revs: &[&str],
    rel: Option<&str>,
    no_prefix: bool,
) -> DialogResult<String> {
    Ok(repo.git().run(unified_diff_args(revs, rel, no_prefix))?)
}

/// `IDS_PROC_DIFFERROR_FILENOTINWORKINGTREE` when the working tree side
/// `path` does not exist; `None` when it does.
pub(crate) fn missing_wt_question(path: &Path) -> Option<String> {
    (!path.exists()).then(|| {
        format!(
            "The file \"{}\" does not exist in your working tree.\nDo you want to select another file to diff?",
            path.display()
        )
    })
}

/// The working tree side of a diff and its title: `path` when it exists,
/// else the file the person picks after TortoiseGit's question (its full
/// path is the title). `None` ends the command.
fn wt_side(path: &Path, rel: &str) -> Option<(PathBuf, String)> {
    let Some(question) = missing_wt_question(path) else {
        return Some((path.to_owned(), wt_title(rel)));
    };
    if msgbox::ask("KoopaGit", &question, &["Yes", "No"]) != Some(0) {
        return None;
    }
    let chosen = crate::pick::open_file("Select file", path.parent(), &[])?;
    let title = chosen.display().to_string();
    Some((chosen, title))
}

pub(crate) fn is_zero_rev(r: &str) -> bool {
    !r.is_empty() && r.bytes().all(|b| b == b'0')
}

/// Where `/command:diff` without `/path2` sends its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRoute {
    /// A folder: Check for modifications (spec-dialogs §2.3).
    RepoStatus,
    /// The Submodule Diff window.
    Submodule,
    /// A file diff.
    File,
}

/// `DiffCommand`: a folder opens Check for modifications unless `/submodule`
/// is given; `/submodule`, or a path that is a gitlink (`gitlink` asks, and
/// only when needed), opens the Submodule Diff window.
pub fn diff_route(is_dir: bool, submodule: bool, gitlink: impl FnOnce() -> bool) -> DiffRoute {
    if submodule {
        DiffRoute::Submodule
    } else if is_dir {
        DiffRoute::RepoStatus
    } else if gitlink() {
        DiffRoute::Submodule
    } else {
        DiffRoute::File
    }
}

/// `/command:diff`. `ctx` is `None` outside a repository (two plain files).
pub fn diff(ctx: Option<&Context>, inv: &Invocation) -> DialogResult<i32> {
    let alternative = inv.has("alternative");
    let unified = inv.has("unified");
    let line = inv.get_long("line");
    let paths = inv.paths()?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let abs = |p: &Path| {
        if p.is_absolute() {
            p.to_owned()
        } else {
            cwd.join(p)
        }
    };
    let Some(path) = paths.first().map(|p| abs(p)) else {
        msgbox::error("KoopaGit", "No path given to diff.");
        return Ok(1);
    };
    let start = inv
        .get("startrev")
        .filter(|r| !r.is_empty() && !is_zero_rev(r));
    let end = inv
        .get("endrev")
        .filter(|r| !r.is_empty() && !is_zero_rev(r));
    let settings = ctx
        .map(|c| c.settings.clone())
        .unwrap_or_else(Settings::load_default);

    if let Some(path2) = inv.get_path("path2").map(|p| abs(&p)) {
        // Two repository paths at two revisions, else two files on disk.
        if let (Some(ctx), Some(s), Some(e)) = (ctx, start, end)
            && let (Some(r1), Some(r2)) = (
                ctx.repo.relative_path(&path).ok(),
                ctx.repo.relative_path(&path2).ok(),
            )
        {
            let left = ctx.repo.extract_blob(s, &r1)?;
            let right = ctx.repo.extract_blob(e, &r2)?;
            start_diff(
                &settings,
                &left,
                &right,
                &rev_title(&ctx.repo, &r1, s),
                &rev_title(&ctx.repo, &r2, e),
                alternative,
                line,
            );
            return Ok(0);
        }
        start_diff(
            &settings,
            &path,
            &path2,
            &path.to_string_lossy(),
            &path2.to_string_lossy(),
            alternative,
            line,
        );
        return Ok(0);
    }

    let Some(ctx) = ctx else {
        msgbox::error("KoopaGit", "No working directory found.");
        return Ok(1);
    };
    let repo = &ctx.repo;
    let route = diff_route(
        koopagit_core::repo::is_tree_dir(&path),
        inv.has("submodule"),
        || {
            repo.relative_path(&path).is_ok_and(|rel| {
                subdiff::is_gitlink(repo, &rel, None)
                    || start.is_some_and(|s| subdiff::is_gitlink(repo, &rel, Some(s)))
            })
        },
    );
    if route == DiffRoute::RepoStatus {
        spawn_launcher(&Invocation::new("repostatus").with_paths([path]));
        return Ok(0);
    }
    let rel = repo.relative_path(&path)?;
    // A unified diff of a submodule stays text (its "Subproject commit" lines).
    if route == DiffRoute::Submodule && !unified {
        return crate::subdiff::run(ctx, &rel, start, end);
    }
    if let (Some(s), Some(e)) = (start, end) {
        if unified {
            let text = unified_text(repo, &[s, e], Some(&rel), false)?;
            let title = format!("{rel}: {s}..{e}");
            show_unified_text(&settings, udiff_name(&rel), &title, &text, alternative)?;
        } else {
            let left = repo.extract_blob(s, &rel)?;
            let right = repo.extract_blob(e, &rel)?;
            start_diff(
                &settings,
                &left,
                &right,
                &rev_title(repo, &rel, s),
                &rev_title(repo, &rel, e),
                alternative,
                line,
            );
        }
        return Ok(0);
    }
    // Only a start revision: that revision against the working tree file
    // (file list "Compare with working tree", amend "Compare with base").
    if let (Some(s), None) = (start, end) {
        if unified {
            let text = unified_text(repo, &[s], Some(&rel), false)?;
            let title = wt_title(&rel);
            show_unified_text(&settings, udiff_name(&rel), &title, &text, alternative)?;
        } else {
            let Some((right, right_title)) = wt_side(&path, &rel) else {
                return Ok(0);
            };
            let left = repo.extract_blob(s, &rel)?;
            start_diff(
                &settings,
                &left,
                &right,
                &rev_title(repo, &rel, s),
                &right_title,
                alternative,
                line,
            );
        }
        return Ok(0);
    }
    if unified {
        let text = unified_text(repo, &["HEAD"], Some(&rel), false)?;
        let title = wt_title(&rel);
        show_unified_text(&settings, udiff_name(&rel), &title, &text, alternative)?;
        return Ok(0);
    }
    diff_with_head(ctx, &path, &rel, alternative, line)?;
    Ok(0)
}

/// Working tree file against HEAD; a new file is compared with its rename
/// source if git detects one, else with an empty file.
fn diff_with_head(
    ctx: &Context,
    path: &Path,
    rel: &str,
    alternative: bool,
    line: Option<i64>,
) -> DialogResult {
    let repo = &ctx.repo;
    let Some((right, right_title)) = wt_side(path, rel) else {
        return Ok(());
    };
    let has_head = repo.head_id()?.is_some();
    let in_head = has_head
        && repo
            .git()
            .output(["cat-file", "-e", &format!("HEAD:{rel}")])
            .is_ok_and(|o| o.success());
    let base_rel = if in_head || !has_head {
        rel.to_owned()
    } else {
        repo.rename_source(rel).unwrap_or_else(|| rel.to_owned())
    };
    let left = if has_head {
        repo.extract_blob("HEAD", &base_rel)?
    } else {
        koopagit_core::tempfiles::new_file("empty", "")?.0
    };
    let left_title = if has_head {
        rev_title(repo, &base_rel, "HEAD")
    } else {
        format!("{rel}: (empty)")
    };
    start_diff(
        &ctx.settings,
        &left,
        &right,
        &left_title,
        &right_title,
        alternative,
        line,
    );
    Ok(())
}

/// `/command:prevdiff`: working tree against the previous revision of the file.
pub fn prevdiff(ctx: &Context, inv: &Invocation) -> DialogResult<i32> {
    let Some(path) = ctx.paths.first().cloned() else {
        return Ok(1);
    };
    let repo = &ctx.repo;
    let rel = repo.relative_path(&path)?;
    if koopagit_core::repo::is_tree_dir(&path) {
        // PrevDiffCommand: a folder shows HEAD~1 against the working tree in
        // the Changed Files dialog.
        return crate::filediff::from_context(ctx, "HEAD~1", "");
    }
    let revs = repo.last_two_revisions(&rel)?;
    let Some(prev) = revs.get(1) else {
        msgbox::error("KoopaGit", "No previous revision found.");
        return Ok(1);
    };
    if inv.has("unified") {
        let text = unified_text(repo, &[prev], Some(&rel), false)?;
        show_unified_text(
            &ctx.settings,
            udiff_name(&rel),
            &wt_title(&rel),
            &text,
            inv.has("alternative"),
        )?;
        return Ok(0);
    }
    let left = repo.extract_blob(prev, &rel)?;
    start_diff(
        &ctx.settings,
        &left,
        &path,
        &rev_title(repo, &rel, prev),
        &wt_title(&rel),
        inv.has("alternative"),
        None,
    );
    Ok(0)
}

/// `/command:showcompare /revision1:<a> /revision2:<b> [/unified]`.
pub fn showcompare(ctx: &Context, inv: &Invocation) -> DialogResult<i32> {
    let repo = &ctx.repo;
    let rev1 = inv.get("revision1").unwrap_or("HEAD");
    let rev2 = inv.get("revision2").unwrap_or_default();
    let path = ctx.paths.first().cloned();
    let rel = path
        .as_ref()
        .map(|p| repo.relative_path(p))
        .transpose()?
        .unwrap_or_default();
    // An all-zero revision means the working tree.
    let wt = rev2.is_empty() || is_zero_rev(rev2);
    let is_file = path.as_ref().is_some_and(|p| p.is_file()) && !rel.is_empty();
    if !inv.has("unified") && is_file {
        let left = repo.extract_blob(rev1, &rel)?;
        let (right, right_title) = if wt {
            (repo.workdir().join(&rel), wt_title(&rel))
        } else {
            (repo.extract_blob(rev2, &rel)?, rev_title(repo, &rel, rev2))
        };
        start_diff(
            &ctx.settings,
            &left,
            &right,
            &rev_title(repo, &rel, rev1),
            &right_title,
            inv.has("alternative"),
            None,
        );
        return Ok(0);
    }
    if !inv.has("unified") {
        // A folder or the repository root opens the Changed Files dialog.
        return crate::filediff::from_context(ctx, rev1, if wt { "" } else { rev2 });
    }
    let revs: Vec<&str> = if wt { vec![rev1] } else { vec![rev1, rev2] };
    let text = unified_text(repo, &revs, Some(&rel), inv.has("noprefix"))?;
    let title = if wt {
        format!("{rev1}..Working Tree")
    } else {
        format!("{rev1}..{rev2}")
    };
    show_unified_text(
        &ctx.settings,
        udiff_name(&rel),
        &title,
        &text,
        inv.has("alternative"),
    )?;
    Ok(0)
}

/// `/command:conflicteditor` (`CAppUtils::ConflictEdit`). A delete/modify
/// conflict asks whether to keep or delete the file. Otherwise the BASE, LOCAL
/// and REMOTE stages are extracted and the merge tool opens: KoopaGitMerge
/// detached, or an external tool that this process waits for
/// (`StartExtMerge`), then removes the stage files and applies
/// `MergeBlockTrustBehavior`.
pub fn conflicteditor(ctx: &Context, inv: &Invocation) -> DialogResult<i32> {
    let Some(path) = ctx.paths.first().cloned() else {
        return Ok(1);
    };
    let repo = &ctx.repo;
    let rel = repo.relative_path(&path)?;
    let unmerged = repo
        .git()
        .run(["ls-files", "-u", "-z", "--", &rel])
        .unwrap_or_default();
    if unmerged.is_empty() {
        msgbox::info(
            "KoopaGit",
            &format!("\"{rel}\" is not in a conflicted state."),
        );
        return Ok(1);
    }
    let stages = tools::parse_conflict_stages(&unmerged);
    if stages.is_delete_conflict() {
        // "Abort" is the default button.
        let answer = msgbox::ask_default(
            "KoopaGit",
            &delete_conflict_text(&rel, stages),
            &delete_conflict_buttons(stages),
            2,
        );
        let choice = DeleteConflictChoice::from_answer(answer);
        return Ok(report(resolve_delete_conflict(repo, &rel, choice)));
    }
    let (base, mine, theirs) = repo.extract_stages(&rel)?;
    let mname = format!("Merged: {rel}");
    let (args, external) = merge_command(
        &ctx.settings,
        MergeFiles {
            base: &base,
            theirs: &theirs,
            mine: &mine,
            merged: &path,
        },
        MergeNames {
            base: "Base",
            theirs: "Theirs",
            mine: "Mine",
            merged: &mname,
        },
        inv.has("alternative"),
        &["saverequired", "deletebasetheirsmineonclose"],
        repo.workdir(),
    );
    if !external {
        spawn(&args);
        return Ok(0);
    }
    let block_trust = ctx.settings.dword("MergeBlockTrustBehavior", 0);
    Ok(run_external_merge(repo, &rel, &path, &args, block_trust))
}

/// Shows git's output of a failed command and gives exit code 1.
fn report(res: Result<i32, String>) -> i32 {
    res.unwrap_or_else(|text| {
        msgbox::error("KoopaGit", &text);
        1
    })
}

/// Runs one git command; `Err` holds git's output when it fails.
fn run_git(repo: &Repo, args: &[String]) -> Result<(), String> {
    match repo.git().output(args) {
        Ok(o) if o.success() => Ok(()),
        Ok(o) => {
            let text = [o.stderr.trim(), o.stdout.trim()]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            Err(if text.is_empty() {
                format!("git {} failed.", args.join(" "))
            } else {
                text
            })
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Starts the external merge tool, waits for it, then [`after_external_merge`].
/// This process shows no window while it waits, and its caller is another process.
fn run_external_merge(
    repo: &Repo,
    rel: &str,
    merged: &Path,
    args: &[String],
    block_trust: u32,
) -> i32 {
    let Some((exe, rest)) = args.split_first() else {
        tools::remove_merge_temp_files(merged);
        return 1;
    };
    let child = match std::process::Command::new(exe).args(rest).spawn() {
        Ok(child) => child,
        Err(e) => {
            msgbox::error(
                "KoopaGit",
                &format!("Could not start external merge program!\n\n{exe}\n\n{e}"),
            );
            tools::remove_merge_temp_files(merged);
            return 1;
        }
    };
    let waiter = match koopagit_core::process::reap(child) {
        Ok(waiter) => waiter,
        Err(e) => {
            // The tool runs on, unwatched: its input files must stay.
            msgbox::error(
                "KoopaGit",
                &format!(
                    "Could not wait for the external merge program:\n{exe}\n\n{e}\n\nThe files {}.BASE, .LOCAL and .REMOTE stay next to the file, and it stays conflicted.",
                    merged
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
            );
            return 1;
        }
    };
    let exit_ok = waiter
        .join()
        .ok()
        .and_then(Result::ok)
        .is_some_and(|status| status.success());
    let ask = || {
        msgbox::ask_default(
            "KoopaGit",
            &format!("Was the merge of\n{rel}\nsuccessful?"),
            &["&Resolved", "&No"],
            1,
        ) == Some(0)
    };
    report(after_external_merge(
        repo,
        rel,
        merged,
        block_trust,
        exit_ok,
        ask,
    ))
}

/// What `StartExtMerge` does once the external tool has exited: removes the
/// stage files, then resolves (`git add -f`), asks with `ask` (true means
/// "Resolved"), or leaves the file, as [`tools::after_merge`] decides.
/// `Err` holds git's output of a failed `git add`.
pub(crate) fn after_external_merge(
    repo: &Repo,
    rel: &str,
    merged: &Path,
    block_trust: u32,
    exit_ok: bool,
    ask: impl FnOnce() -> bool,
) -> Result<i32, String> {
    tools::remove_merge_temp_files(merged);
    let resolve = match tools::after_merge(block_trust, exit_ok) {
        tools::AfterMerge::Resolve => true,
        tools::AfterMerge::Ask => ask(),
        tools::AfterMerge::Leave => false,
    };
    if resolve {
        for cmd in koopagit_core::fileops::resolve(&[rel.to_owned()]) {
            run_git(repo, &cmd)?;
        }
    }
    Ok(0)
}

/// The answer to the delete/modify question (`CDeleteConflictDlg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteConflictChoice {
    /// "Modified" or "Created": `git add -- <file>`.
    Keep,
    /// "Delete": `git rm -- <file>`.
    Delete,
    /// "Abort", or the box was closed.
    Abort,
}

impl DeleteConflictChoice {
    /// The button of [`delete_conflict_buttons`] that was clicked.
    pub(crate) fn from_answer(answer: Option<usize>) -> Self {
        match answer {
            Some(0) => Self::Keep,
            Some(1) => Self::Delete,
            _ => Self::Abort,
        }
    }
}

/// The text of the delete/modify question, with the state of each side.
pub(crate) fn delete_conflict_text(rel: &str, stages: tools::ConflictStages) -> String {
    format!(
        "Delete/modify merge conflict\n{rel}\n\nMine: {}\nTheirs: {}",
        tools::conflict_side_state(stages.mine, stages.base),
        tools::conflict_side_state(stages.theirs, stages.base),
    )
}

/// "Modified" (or "Created" without a base stage), "Delete" and "Abort".
pub(crate) fn delete_conflict_buttons(stages: tools::ConflictStages) -> [&'static str; 3] {
    let keep = if stages.base { "Modified" } else { "Created" };
    [keep, "Delete", "Abort"]
}

/// Carries out the answer to the delete/modify question. "Abort" gives 1 and
/// changes nothing. `Err` holds git's output of a failed command.
pub(crate) fn resolve_delete_conflict(
    repo: &Repo,
    rel: &str,
    choice: DeleteConflictChoice,
) -> Result<i32, String> {
    let verb = match choice {
        DeleteConflictChoice::Keep => "add",
        DeleteConflictChoice::Delete => "rm",
        DeleteConflictChoice::Abort => return Ok(1),
    };
    run_git(repo, &[verb.to_owned(), "--".to_owned(), rel.to_owned()])?;
    Ok(0)
}

/// `/command:blame /path:<file> [/line:N] [/endrev:<rev>]`.
pub fn blame(ctx: &Context, inv: &Invocation) -> DialogResult<i32> {
    let Some(path) = ctx.paths.first().cloned() else {
        return Ok(1);
    };
    let rel = ctx.repo.relative_path(&path)?;
    if rel.is_empty() || koopagit_core::repo::is_tree_dir(&path) {
        msgbox::error("KoopaGit", "Blame needs a single file.");
        return Ok(1);
    }
    let rev = inv
        .get("endrev")
        .filter(|r| !r.is_empty() && !is_zero_rev(r));
    let line = inv.get_long("line").and_then(|l| usize::try_from(l).ok());
    viewers::run_blame(&ctx.repo, &rel, rev, line)?;
    Ok(0)
}

/// `IDS_COMMANDLINEHELP`, shown by `/?` and `/help`.
pub const HELP_TEXT: &str = "Valid command line options are:
/base:<path to base file>
/basename:<name to show on the view title>
/theirs:<path to their file>
/theirsname:<name to show on the view title>
/mine:<path to your file>
/minename:<name to show on the view title>
/merged:<path to resulting merged file>
/mergedname:<name to show on the view title>
/diff:<path to unified diff file>
/patchpath:<path to folder>
/saverequired
/saverequiredonconflicts
/oneway <forces the one-way view>
/line:<line number to jump to>";

const USAGE: &str = "Usage: koopagit-merge /base:<file> /mine:<file> [/theirs:<file> /merged:<file>]\n       koopagit-merge /diff:<patchfile>";

/// A patch file's text for display: decoded like KoopaGitMerge's files
/// (UTF-8, else Windows-1252; UTF-16 and UTF-32 by their BOM).
pub fn decode_patch(bytes: &[u8]) -> String {
    let file = koopagit_core::textfile::TextFile::load(bytes);
    file.lines
        .iter()
        .map(|l| format!("{}{}", l.text, l.eol.as_str()))
        .collect()
}

/// The save dialog's filters for a patch file.
pub const PATCH_FILTERS: &[(&str, &[&str])] =
    &[("Patchfiles", &["diff", "patch"]), ("All Files", &["*"])];

/// The `ContextLines` setting of KoopaGitMerge's patches (`u32::MAX`: git's
/// default).
pub fn patch_context_lines() -> u32 {
    Settings::load_default().dword(r"TortoiseGitMerge\ContextLines", u32::MAX)
}

/// Writes the patch from `orig` to `modified` into `out` with
/// `git diff --no-index [--unified=<context>]` (`CAppUtils::CreateUnifiedDiff`);
/// `--unified` is passed unless `context` is `u32::MAX`. With
/// `reflected = Some((base, mine))` the header shows those names
/// ([`koopagit_core::diff::reflect_headers`]). Git's exit codes 0 and 1 are
/// success, except an exit 1 with no patch and an error (a file git could
/// not read). The error is git's message.
pub fn create_patch(
    orig: &Path,
    modified: &Path,
    out: &Path,
    context: u32,
    reflected: Option<(&str, &str)>,
) -> Result<(), String> {
    let mut args: Vec<std::ffi::OsString> = vec!["diff".into(), "--no-index".into()];
    if context != u32::MAX {
        args.push(format!("--unified={context}").into());
    }
    args.extend(["--".into(), orig.into(), modified.into()]);
    let cwd = std::env::current_dir().unwrap_or_default();
    let res = koopagit_core::git_cli::Git::new(cwd)
        .command(args)
        .map_err(|e| e.to_string())?
        .output()
        .map_err(|e| format!("git diff: {e}"))?;
    let stderr = String::from_utf8_lossy(&res.stderr).trim().to_owned();
    let ok = match res.status.code() {
        Some(0) => true,
        Some(1) => !res.stdout.is_empty() || stderr.is_empty(),
        _ => false,
    };
    if !ok {
        return Err(if stderr.is_empty() {
            format!("git diff failed ({})", res.status)
        } else {
            stderr
        });
    }
    let patch = match reflected {
        Some((base, mine)) => koopagit_core::diff::reflect_headers(&res.stdout, base, mine),
        None => res.stdout,
    };
    std::fs::write(out, patch).map_err(|e| format!("{}: {e}", out.display()))
}

/// Entry point of the `koopagit-merge` binary (TortoiseGitMerge command line,
/// read by [`koopagit_core::mergeargs::parse`]). The result is the exit code.
pub fn merge_app(args: &MergeArgs) -> DialogResult<i32> {
    let name = |given: &Option<String>, file: &Option<PathBuf>| {
        given
            .clone()
            .or_else(|| file.as_ref().map(|f| f.display().to_string()))
            .unwrap_or_default()
    };
    let mode = args.mode();
    if mode == MergeMode::Help {
        msgbox::info("KoopaGitMerge", HELP_TEXT);
        return Ok(0);
    }
    if let MergeMode::CreateUnifiedDiff(u) = &mode {
        let out = u
            .out
            .clone()
            .or_else(|| crate::pick::save_file("Save as...", None, "", PATCH_FILTERS));
        let Some(out) = out else {
            // Cancelled: start as if the switch were absent.
            return merge_app(&MergeArgs {
                create_unified_diff: None,
                ..args.clone()
            });
        };
        return Ok(
            match create_patch(&u.orig, &u.modified, &out, patch_context_lines(), None) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Failed to create patch.\n{e}");
                    1
                }
            },
        );
    }
    let (base, mine, theirs) = (&args.base, &args.mine, &args.theirs);
    let patch = match &mode {
        MergeMode::ShowPatch { diff }
        | MergeMode::ReviewPatch {
            diff: Some(diff), ..
        } => Some(diff.clone()),
        _ => None,
    };
    // Keep the sessions of the inputs alive while they are shown, and delete
    // the inputs in the temp directory (and the others with the switch) on close.
    let root = tools::temp_dir();
    let _claims: Vec<_> = [base, mine, theirs, &patch]
        .into_iter()
        .flatten()
        .filter_map(|f| koopagit_core::tempfiles::claim(&root, f))
        .collect();
    let cleanup = delete_on_close(&root, &[base, mine, theirs], &patch, args.delete_on_close);
    let remove = |files: &[PathBuf]| {
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    };
    if let Some(patch) = patch {
        let title = args
            .title
            .clone()
            .unwrap_or_else(|| patch.display().to_string());
        let res = std::fs::read(&patch)
            .map_err(Into::into)
            .and_then(|bytes| viewers::run_udiff(&title, &decode_patch(&bytes)));
        remove(&cleanup);
        res?;
        return Ok(0);
    }
    match (mode, base, mine, theirs) {
        (MergeMode::ThreeWay, Some(b), Some(m), Some(t)) => {
            // Without /merged the merged file is mine (`LoadViews`).
            let (source, merged) = match &args.merged {
                Some(g) => (ConflictSource::Markers(g.clone()), g.clone()),
                None => (
                    ConflictSource::Files {
                        base: b.clone(),
                        mine: m.clone(),
                        theirs: t.clone(),
                    },
                    m.clone(),
                ),
            };
            viewers::run_conflict(ConflictArgs {
                source,
                base_title: name(&args.base_name, base),
                theirs_title: name(&args.theirs_name, theirs),
                mine_title: name(&args.mine_name, mine),
                merged_title: name(&args.merged_name, &Some(merged)),
                cleanup,
                read_only: args.read_only,
                save_required: args.save_required,
                save_required_on_conflicts: args.save_required_on_conflicts,
            })
        }
        (MergeMode::TwoWay, Some(b), Some(m), _) => {
            let res = viewers::run_diff(DiffArgs {
                left: b.clone(),
                right: m.clone(),
                left_title: name(&args.base_name, base),
                right_title: name(&args.mine_name, mine),
                line: args.line,
                merged: args.merged.clone(),
                read_only: args.read_only,
                save_required: args.save_required,
                create_patch: true,
                reflected: args.base_reflected.clone().zip(args.mine_reflected.clone()),
            });
            remove(&cleanup);
            res?;
            Ok(0)
        }
        _ => {
            msgbox::info("KoopaGitMerge", USAGE);
            Ok(1)
        }
    }
}

/// The inputs KoopaGitMerge deletes when its window closes: each of `sides`
/// (base, mine, theirs) and `patch` that lies inside the temp `root`, and with
/// `/deletebasetheirsmineonclose` every side wherever it is.
fn delete_on_close(
    root: &Path,
    sides: &[&Option<PathBuf>],
    patch: &Option<PathBuf>,
    switch: bool,
) -> Vec<PathBuf> {
    let sides = sides.iter().map(|f| (*f, switch));
    sides
        .chain([(patch, false)])
        .filter_map(|(f, any)| f.as_ref().map(|f| (f, any)))
        .filter(|(f, any)| *any || koopagit_core::tempfiles::is_inside(root, f))
        .map(|(f, _)| f.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_diff_args_add_no_prefix_after_no_color() {
        assert_eq!(
            unified_diff_args(&["HEAD"], Some("a.rs"), false),
            ["diff", "--no-color", "HEAD", "--", "a.rs"]
        );
        assert_eq!(
            unified_diff_args(&["a", "b"], None, true),
            ["diff", "--no-color", "--no-prefix", "a", "b", "--"]
        );
    }

    #[test]
    fn merge_deletes_temp_inputs_and_others_only_with_the_switch() {
        let root = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let tmp = root.path().join("a.000.rs");
        let wt = work.path().join("a.rs");
        let base = work.path().join("a.rs.BASE.rs");
        for f in [&tmp, &wt, &base] {
            std::fs::write(f, "").unwrap();
        }
        let none = None;
        let inputs = [&Some(tmp.clone()), &Some(wt.clone()), &none];
        assert_eq!(
            delete_on_close(root.path(), &inputs, &none, false),
            std::slice::from_ref(&tmp)
        );
        let conflict = [&Some(base.clone()), &Some(wt.clone()), &Some(tmp.clone())];
        assert_eq!(
            delete_on_close(root.path(), &conflict, &none, true),
            [base.clone(), wt.clone(), tmp.clone()]
        );
        let patch = Some(root.path().join("x.000.diff"));
        std::fs::write(patch.as_ref().unwrap(), "").unwrap();
        assert_eq!(
            delete_on_close(root.path(), &[&none, &none, &none], &patch, true),
            [patch.clone().unwrap()]
        );
    }

    /// A repository whose `a.txt` is in a merge conflict: both sides change it,
    /// or (`delete`) the merged branch deletes it.
    fn conflict_repo(delete: bool) -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let git = koopagit_core::git_cli::Git::new(dir.path());
        for c in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.name", "T"],
            vec!["config", "user.email", "t@e"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            git.run(c).unwrap();
        }
        std::fs::write(dir.path().join("a.txt"), "base\n").unwrap();
        git.run(["add", "a.txt"]).unwrap();
        git.run(["commit", "-qm", "base"]).unwrap();
        git.run(["checkout", "-qb", "side"]).unwrap();
        if delete {
            git.run(["rm", "-q", "a.txt"]).unwrap();
        } else {
            std::fs::write(dir.path().join("a.txt"), "theirs\n").unwrap();
        }
        git.run(["commit", "-qam", "side"]).unwrap();
        git.run(["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.path().join("a.txt"), "ours\n").unwrap();
        git.run(["commit", "-qam", "main"]).unwrap();
        assert!(!git.output(["merge", "side"]).unwrap().success());
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    fn unmerged(repo: &Repo) -> bool {
        !repo
            .git()
            .run(["ls-files", "-u", "--", "a.txt"])
            .unwrap()
            .is_empty()
    }

    #[test]
    fn trusted_exit_code_resolves_and_removes_the_stage_files() {
        let (_dir, repo) = conflict_repo(false);
        let merged = repo.workdir().join("a.txt");
        let (b, m, t) = repo.extract_stages("a.txt").unwrap();
        let asked = std::cell::Cell::new(false);
        let res = after_external_merge(&repo, "a.txt", &merged, 2, true, || {
            asked.set(true);
            false
        });
        assert_eq!(res, Ok(0));
        assert!(!asked.get());
        assert!(!unmerged(&repo));
        for f in [&b, &m, &t] {
            assert!(!f.exists(), "{}", f.display());
        }
    }

    #[test]
    fn untrusted_merge_leaves_the_conflict_but_removes_the_stage_files() {
        let (_dir, repo) = conflict_repo(false);
        let merged = repo.workdir().join("a.txt");
        let (b, m, t) = repo.extract_stages("a.txt").unwrap();
        let res = after_external_merge(&repo, "a.txt", &merged, 0, true, || {
            panic!("block-trust 0 never asks")
        });
        assert_eq!(res, Ok(0));
        assert!(unmerged(&repo));
        for f in [&b, &m, &t] {
            assert!(!f.exists(), "{}", f.display());
        }
        // Value 1 asks; "No" leaves the conflict, "Resolved" resolves it.
        assert_eq!(
            after_external_merge(&repo, "a.txt", &merged, 1, false, || false),
            Ok(0)
        );
        assert!(unmerged(&repo));
        assert_eq!(
            after_external_merge(&repo, "a.txt", &merged, 1, false, || true),
            Ok(0)
        );
        assert!(!unmerged(&repo));
    }

    #[test]
    fn delete_modify_question_text_and_buttons() {
        let stages = tools::ConflictStages {
            base: true,
            mine: true,
            theirs: false,
        };
        assert_eq!(
            delete_conflict_text("d/a.txt", stages),
            "Delete/modify merge conflict\nd/a.txt\n\nMine: Modified\nTheirs: Deleted"
        );
        assert_eq!(
            delete_conflict_buttons(stages),
            ["Modified", "Delete", "Abort"]
        );
        let no_base = tools::ConflictStages {
            base: false,
            mine: false,
            theirs: true,
        };
        assert_eq!(
            delete_conflict_buttons(no_base),
            ["Created", "Delete", "Abort"]
        );
        assert_eq!(
            DeleteConflictChoice::from_answer(Some(0)),
            DeleteConflictChoice::Keep
        );
        assert_eq!(
            DeleteConflictChoice::from_answer(Some(1)),
            DeleteConflictChoice::Delete
        );
        assert_eq!(
            DeleteConflictChoice::from_answer(Some(2)),
            DeleteConflictChoice::Abort
        );
        assert_eq!(
            DeleteConflictChoice::from_answer(None),
            DeleteConflictChoice::Abort
        );
    }

    #[test]
    fn delete_modify_choices() {
        let (_dir, repo) = conflict_repo(true);
        assert_eq!(
            resolve_delete_conflict(&repo, "a.txt", DeleteConflictChoice::Abort),
            Ok(1)
        );
        assert!(unmerged(&repo));

        assert_eq!(
            resolve_delete_conflict(&repo, "a.txt", DeleteConflictChoice::Delete),
            Ok(0)
        );
        assert!(!unmerged(&repo));
        assert!(!repo.workdir().join("a.txt").exists());
        assert!(
            repo.git()
                .run(["ls-files", "--", "a.txt"])
                .unwrap()
                .is_empty()
        );

        let (_dir, repo) = conflict_repo(true);
        assert_eq!(
            resolve_delete_conflict(&repo, "a.txt", DeleteConflictChoice::Keep),
            Ok(0)
        );
        assert!(!unmerged(&repo));
        assert!(repo.workdir().join("a.txt").exists());
        assert!(
            !repo
                .git()
                .run(["ls-files", "--", "a.txt"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn missing_working_tree_file_asks_for_another() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().join("here.txt");
        std::fs::write(&here, "x").unwrap();
        assert_eq!(missing_wt_question(&here), None);
        let gone = dir.path().join("gone.txt");
        assert_eq!(
            missing_wt_question(&gone).unwrap(),
            format!(
                "The file \"{}\" does not exist in your working tree.\nDo you want to select another file to diff?",
                gone.display()
            )
        );
    }

    #[test]
    fn folders_and_submodules_route_as_upstream() {
        let never = || panic!("no gitlink lookup needed");
        // A folder without /submodule: Check for modifications.
        assert_eq!(diff_route(true, false, never), DiffRoute::RepoStatus);
        // /submodule: the Submodule Diff window, folder or not.
        assert_eq!(diff_route(true, true, never), DiffRoute::Submodule);
        assert_eq!(diff_route(false, true, never), DiffRoute::Submodule);
        // A gitlink path without /submodule (a deleted submodule).
        assert_eq!(diff_route(false, false, || true), DiffRoute::Submodule);
        assert_eq!(diff_route(false, false, || false), DiffRoute::File);
    }

    #[test]
    fn a_patch_that_is_not_utf8_is_shown() {
        assert_eq!(
            decode_patch(b"+caf\xe9 \xff\n-x\r\n"),
            "+caf\u{e9} \u{ff}\n-x\r\n"
        );
        assert_eq!(decode_patch(b"+a\n+b"), "+a\n+b");
    }

    #[test]
    fn help_text_lists_upstreams_switches() {
        assert!(
            HELP_TEXT.starts_with("Valid command line options are:\n/base:<path to base file>")
        );
        assert!(HELP_TEXT.ends_with("/line:<line number to jump to>"));
        assert_eq!(HELP_TEXT.lines().count(), 15);
    }

    #[test]
    fn create_patch_runs_git_diff_no_index() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("o.txt"), "a\nb\nc\nd\ne\nf\ng\n").unwrap();
        std::fs::write(p("m.txt"), "a\nb\nc\nD\ne\nf\ng\n").unwrap();
        // Different files: git exits 1, which is success.
        create_patch(&p("o.txt"), &p("m.txt"), &p("out.diff"), u32::MAX, None).unwrap();
        let out = std::fs::read_to_string(p("out.diff")).unwrap();
        assert!(out.starts_with("diff --git "), "{out}");
        assert!(out.contains("\n@@ -1,7 +1,7 @@\n"), "{out}");
        // Context 0 passes --unified=0.
        create_patch(&p("o.txt"), &p("m.txt"), &p("zero.diff"), 0, None).unwrap();
        let zero = std::fs::read_to_string(p("zero.diff")).unwrap();
        assert!(zero.contains("\n@@ -4 +4 @@"), "{zero}");
        assert!(zero.ends_with("\n-d\n+D\n"), "{zero}");
        // Both reflected names rewrite the header.
        create_patch(
            &p("o.txt"),
            &p("m.txt"),
            &p("r.diff"),
            u32::MAX,
            Some(("src/o", "src/m")),
        )
        .unwrap();
        let r = std::fs::read_to_string(p("r.diff")).unwrap();
        assert!(r.starts_with("diff --git \"a/src/o\" \"b/src/m\"\n"), "{r}");
        assert!(r.contains("\n--- \"a/src/o\"\n+++ \"b/src/m\"\n"), "{r}");
        // A missing original returns git's error.
        let err =
            create_patch(&p("gone.txt"), &p("m.txt"), &p("e.diff"), u32::MAX, None).unwrap_err();
        assert!(err.contains("gone.txt"), "{err}");
    }

    #[test]
    fn unified_viewer_command_lines() {
        let mut s = Settings::default();
        let patch = Path::new("/t/a b.diff");
        let internal = unified_file_args(&s, patch, "a.txt", false);
        assert_eq!(internal.len(), 2);
        assert!(internal[0].contains("koopagit-merge"), "{internal:?}");
        assert_eq!(internal[1], "/diff:/t/a b.diff");
        s.set("DiffViewer", r#"viewer --title "%title""#);
        assert_eq!(
            unified_file_args(&s, patch, "a.txt: abc", false),
            ["viewer", "--title", "a.txt: abc", "/t/a b.diff"]
        );
        assert_eq!(
            unified_file_args(&s, patch, "x", true),
            internal,
            "the alternative switch picks the built-in viewer"
        );
    }

    #[test]
    fn zero_revisions_mean_working_tree() {
        assert!(is_zero_rev(&"0".repeat(40)));
        assert!(!is_zero_rev("HEAD"));
        assert!(!is_zero_rev(""));
    }
}
