//! The `TortoiseGitMerge` command line (`TortoiseMerge.cpp`, `InitInstance`),
//! read into [`MergeArgs`] by a pure function, and the view it asks for
//! ([`MergeArgs::mode`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::launcher::Invocation;

/// `/createunifieddiff /origfile: /modifiedfile: [/outfile:]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnifiedDiffArgs {
    pub orig: PathBuf,
    pub modified: PathBuf,
    /// Asked for with a save dialog when absent.
    pub out: Option<PathBuf>,
}

/// Every switch TortoiseGitMerge reads, except the Windows window messages
/// (`/groupuuid:`, `/resolvemsg*`), which are ignored like unknown keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergeArgs {
    pub base: Option<PathBuf>,
    pub mine: Option<PathBuf>,
    pub theirs: Option<PathBuf>,
    pub merged: Option<PathBuf>,
    pub base_name: Option<String>,
    pub mine_name: Option<String>,
    pub theirs_name: Option<String>,
    pub merged_name: Option<String>,
    pub base_reflected: Option<String>,
    pub mine_reflected: Option<String>,
    pub theirs_reflected: Option<String>,
    pub merged_reflected: Option<String>,
    /// `/diff:` (or its alias `/patchfile:`).
    pub diff: Option<PathBuf>,
    pub patch_path: Option<PathBuf>,
    pub patch_original: Option<String>,
    pub patch_patched: Option<String>,
    /// `/title:`, KoopaGit's only switch of its own: the window title of the
    /// `/diff:` viewer (the patch file's path without it).
    pub title: Option<String>,
    pub wc: bool,
    /// `/oneway`; a `/diff:` turns it off again.
    pub one_way: bool,
    pub reversed_patch: bool,
    pub save_required: bool,
    pub save_required_on_conflicts: bool,
    pub delete_on_close: bool,
    /// `/readonly`, or `/blame`.
    pub read_only: bool,
    pub blame: bool,
    /// 1-based; `/line:` below 1 is absent.
    pub line: Option<usize>,
    /// Set only when `/createunifieddiff`, `/origfile` and `/modifiedfile` are
    /// all given.
    pub create_unified_diff: Option<UnifiedDiffArgs>,
    /// `/?` or `/help`.
    pub help: bool,
}

/// What `koopagit-merge` shows, in `InitInstance`'s order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeMode {
    Help,
    CreateUnifiedDiff(UnifiedDiffArgs),
    /// `/diff:` alone: the unified-diff viewer (KoopaGitUDiff).
    ShowPatch {
        diff: PathBuf,
    },
    /// `diff: None` asks for the patch file; `folder` is where it applies.
    ReviewPatch {
        diff: Option<PathBuf>,
        folder: PathBuf,
    },
    /// Base, mine and theirs; merged optional.
    ThreeWay,
    /// Base and mine; merged optional.
    TwoWay,
    /// The Open dialog, "My file" filled from `mine`.
    Open,
}

/// Parses `koopagit-merge`'s arguments (program name excluded). `exists`
/// answers the bare-argument rule's file checks, so this does no I/O.
///
/// When every argument is bare, TortoiseGitMerge's `base mine [theirs]` form
/// applies: with 2 or 3 the first is base and the second mine (both must
/// exist, else neither is set) and the third is theirs when it exists; with 1
/// it is mine; with more it sets nothing. Otherwise the arguments use the
/// launcher grammar, where a bare
/// argument is an error.
pub fn parse(args: &[OsString], exists: impl Fn(&Path) -> bool) -> Result<MergeArgs> {
    let is_switch = |a: &OsString| {
        let b = a.as_encoded_bytes();
        b.starts_with(b"/") || b.starts_with(b"-")
    };
    if !args.is_empty() && !args.iter().any(is_switch) {
        let paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
        let mut out = MergeArgs::default();
        if let [mine] = paths.as_slice() {
            out.mine = Some(mine.clone());
        } else if paths.len() <= 3 && exists(&paths[0]) && exists(&paths[1]) {
            out.base = Some(paths[0].clone());
            out.mine = Some(paths[1].clone());
            out.theirs = paths.get(2).filter(|t| exists(t)).cloned();
        }
        return Ok(out);
    }
    let inv = Invocation::parse(args.iter().cloned())?;
    let path = |k: &str| inv.get_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let text = |k: &str| inv.get(k).filter(|v| !v.is_empty()).map(str::to_owned);
    let diff = path("diff").or_else(|| path("patchfile"));
    let blame = inv.has("blame");
    let create_unified_diff = match (
        inv.has("createunifieddiff"),
        path("origfile"),
        path("modifiedfile"),
    ) {
        (true, Some(orig), Some(modified)) => Some(UnifiedDiffArgs {
            orig,
            modified,
            out: path("outfile"),
        }),
        _ => None,
    };
    Ok(MergeArgs {
        base: path("base"),
        mine: path("mine"),
        theirs: path("theirs"),
        merged: path("merged"),
        base_name: text("basename"),
        mine_name: text("minename"),
        theirs_name: text("theirsname"),
        merged_name: text("mergedname"),
        base_reflected: text("basereflectedname"),
        mine_reflected: text("minereflectedname"),
        theirs_reflected: text("theirsreflectedname"),
        merged_reflected: text("mergedreflectedname"),
        one_way: inv.has("oneway") && diff.is_none(),
        diff,
        patch_path: path("patchpath"),
        patch_original: text("patchoriginal"),
        patch_patched: text("patchpatched"),
        title: text("title"),
        wc: inv.has("wc"),
        reversed_patch: inv.has("reversedpatch"),
        save_required: inv.has("saverequired"),
        save_required_on_conflicts: inv.has("saverequiredonconflicts"),
        delete_on_close: inv.has("deletebasetheirsmineonclose"),
        read_only: inv.has("readonly") || blame,
        blame,
        line: inv
            .get_long("line")
            .filter(|l| *l >= 1)
            .and_then(|l| usize::try_from(l).ok()),
        create_unified_diff,
        help: inv.has("?") || inv.has("help"),
    })
}

impl MergeArgs {
    /// The view to show, in `InitInstance`'s order.
    pub fn mode(&self) -> MergeMode {
        if self.help {
            return MergeMode::Help;
        }
        if let Some(u) = &self.create_unified_diff {
            return MergeMode::CreateUnifiedDiff(u.clone());
        }
        if let Some(diff) = &self.diff {
            if let Some(folder) = &self.patch_path {
                return MergeMode::ReviewPatch {
                    diff: Some(diff.clone()),
                    folder: folder.clone(),
                };
            }
            if self.wc {
                let folder = diff
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
                return MergeMode::ReviewPatch {
                    diff: Some(diff.clone()),
                    folder,
                };
            }
            return MergeMode::ShowPatch { diff: diff.clone() };
        }
        if let Some(folder) = &self.patch_path {
            return MergeMode::ReviewPatch {
                diff: None,
                folder: folder.clone(),
            };
        }
        match (&self.base, &self.mine, &self.theirs) {
            (Some(_), Some(_), Some(_)) => MergeMode::ThreeWay,
            (Some(_), Some(_), None) => MergeMode::TwoWay,
            _ => MergeMode::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn parsed(list: &[&str]) -> MergeArgs {
        parse(&args(list), |_| true).unwrap()
    }

    fn p(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_owned())
    }

    #[test]
    fn every_switch_sets_its_field() {
        let d = MergeArgs::default();
        let cases: Vec<(&str, MergeArgs)> = vec![
            (
                "/?",
                MergeArgs {
                    help: true,
                    ..d.clone()
                },
            ),
            (
                "/help",
                MergeArgs {
                    help: true,
                    ..d.clone()
                },
            ),
            (
                "/base:b",
                MergeArgs {
                    base: p("b"),
                    ..d.clone()
                },
            ),
            (
                "/basename:B",
                MergeArgs {
                    base_name: s("B"),
                    ..d.clone()
                },
            ),
            (
                "/basereflectedname:x/b",
                MergeArgs {
                    base_reflected: s("x/b"),
                    ..d.clone()
                },
            ),
            (
                "/theirs:t",
                MergeArgs {
                    theirs: p("t"),
                    ..d.clone()
                },
            ),
            (
                "/theirsname:T",
                MergeArgs {
                    theirs_name: s("T"),
                    ..d.clone()
                },
            ),
            (
                "/theirsreflectedname:x/t",
                MergeArgs {
                    theirs_reflected: s("x/t"),
                    ..d.clone()
                },
            ),
            (
                "/mine:m",
                MergeArgs {
                    mine: p("m"),
                    ..d.clone()
                },
            ),
            (
                "/minename:M",
                MergeArgs {
                    mine_name: s("M"),
                    ..d.clone()
                },
            ),
            (
                "/minereflectedname:x/m",
                MergeArgs {
                    mine_reflected: s("x/m"),
                    ..d.clone()
                },
            ),
            (
                "/merged:g",
                MergeArgs {
                    merged: p("g"),
                    ..d.clone()
                },
            ),
            (
                "/mergedname:G",
                MergeArgs {
                    merged_name: s("G"),
                    ..d.clone()
                },
            ),
            (
                "/mergedreflectedname:x/g",
                MergeArgs {
                    merged_reflected: s("x/g"),
                    ..d.clone()
                },
            ),
            (
                "/patchpath:dir",
                MergeArgs {
                    patch_path: p("dir"),
                    ..d.clone()
                },
            ),
            (
                "/patchoriginal:orig",
                MergeArgs {
                    patch_original: s("orig"),
                    ..d.clone()
                },
            ),
            (
                "/patchpatched:new",
                MergeArgs {
                    patch_patched: s("new"),
                    ..d.clone()
                },
            ),
            (
                "/diff:x.diff",
                MergeArgs {
                    diff: p("x.diff"),
                    ..d.clone()
                },
            ),
            (
                "/patchfile:x.diff",
                MergeArgs {
                    diff: p("x.diff"),
                    ..d.clone()
                },
            ),
            (
                "/oneway",
                MergeArgs {
                    one_way: true,
                    ..d.clone()
                },
            ),
            (
                "/reversedpatch",
                MergeArgs {
                    reversed_patch: true,
                    ..d.clone()
                },
            ),
            (
                "/saverequired",
                MergeArgs {
                    save_required: true,
                    ..d.clone()
                },
            ),
            (
                "/saverequiredonconflicts",
                MergeArgs {
                    save_required_on_conflicts: true,
                    ..d.clone()
                },
            ),
            (
                "/deletebasetheirsmineonclose",
                MergeArgs {
                    delete_on_close: true,
                    ..d.clone()
                },
            ),
            (
                "/wc",
                MergeArgs {
                    wc: true,
                    ..d.clone()
                },
            ),
            (
                "/line:42",
                MergeArgs {
                    line: Some(42),
                    ..d.clone()
                },
            ),
            ("/line:0", d.clone()),
            ("/line:-3", d.clone()),
            (
                "/readonly",
                MergeArgs {
                    read_only: true,
                    ..d.clone()
                },
            ),
            (
                "/blame",
                MergeArgs {
                    read_only: true,
                    blame: true,
                    ..d.clone()
                },
            ),
            // `/createunifieddiff` alone, or with only one file, is not set.
            ("/createunifieddiff", d.clone()),
            ("/origfile:a", d.clone()),
            ("/modifiedfile:b", d.clone()),
            ("/outfile:o", d.clone()),
            // KoopaGit's own `/title:` for the `/diff:` viewer.
            (
                "/title:Hello",
                MergeArgs {
                    title: s("Hello"),
                    ..d.clone()
                },
            ),
            // Keys TortoiseGitMerge does not read are ignored.
            ("/nosvnresolve", d.clone()),
            ("/yourname:Y", d.clone()),
            ("/theirname:T", d.clone()),
            ("/groupuuid:abc", d.clone()),
            ("/resolvemsghwnd:12", d.clone()),
            ("/resolvemsgwparam:1", d.clone()),
            ("/resolvemsglparam:2", d.clone()),
            // Empty values count as absent.
            ("/base:", d.clone()),
            ("/minename:", d.clone()),
            ("/title:", d.clone()),
            ("/diff:", d.clone()),
            ("/patchpath:", d.clone()),
        ];
        for (arg, want) in cases {
            assert_eq!(parsed(&[arg]), want, "{arg}");
        }
        // Keys are case-insensitive, like `CCmdLineParser`; `-` works as `/`.
        assert!(parsed(&["-ReadOnly"]).read_only);
    }

    #[test]
    fn create_unified_diff_needs_both_files() {
        let a = parsed(&["/createunifieddiff", "/origfile:a", "/modifiedfile:b"]);
        assert_eq!(
            a.create_unified_diff,
            Some(UnifiedDiffArgs {
                orig: PathBuf::from("a"),
                modified: PathBuf::from("b"),
                out: None,
            })
        );
        let a = parsed(&[
            "/createunifieddiff",
            "/origfile:a",
            "/modifiedfile:b",
            "/outfile:o.diff",
        ]);
        assert_eq!(a.create_unified_diff.unwrap().out, p("o.diff"));
        // The key is `/outfile`, not `/outputfile`.
        let a = parsed(&[
            "/createunifieddiff",
            "/origfile:a",
            "/modifiedfile:b",
            "/outputfile:o.diff",
        ]);
        assert_eq!(a.create_unified_diff.unwrap().out, None);
    }

    #[test]
    fn modes_follow_init_instance_order() {
        use MergeMode as M;
        let mode = |list: &[&str]| parsed(list).mode();
        assert_eq!(mode(&["/?", "/base:b", "/mine:m"]), M::Help);
        assert_eq!(
            mode(&[
                "/createunifieddiff",
                "/origfile:a",
                "/modifiedfile:b",
                "/diff:x"
            ]),
            M::CreateUnifiedDiff(UnifiedDiffArgs {
                orig: PathBuf::from("a"),
                modified: PathBuf::from("b"),
                out: None,
            })
        );
        // Without /modifiedfile it falls through to the next rule.
        assert_eq!(
            mode(&["/createunifieddiff", "/origfile:a", "/base:b", "/mine:m"]),
            M::TwoWay
        );
        assert_eq!(
            mode(&["/diff:p/x.diff"]),
            M::ShowPatch {
                diff: PathBuf::from("p/x.diff")
            }
        );
        assert_eq!(
            mode(&["/diff:p/x.diff", "/patchpath:wt"]),
            M::ReviewPatch {
                diff: p("p/x.diff"),
                folder: PathBuf::from("wt"),
            }
        );
        assert_eq!(
            mode(&["/diff:p/x.diff", "/wc"]),
            M::ReviewPatch {
                diff: p("p/x.diff"),
                folder: PathBuf::from("p"),
            }
        );
        assert_eq!(
            mode(&["/diff:x.diff", "/wc"]),
            M::ReviewPatch {
                diff: p("x.diff"),
                folder: PathBuf::from("."),
            }
        );
        assert_eq!(
            mode(&["/patchpath:wt"]),
            M::ReviewPatch {
                diff: None,
                folder: PathBuf::from("wt"),
            }
        );
        assert_eq!(mode(&["/base:b", "/mine:m", "/theirs:t"]), M::ThreeWay);
        assert_eq!(
            mode(&["/base:b", "/mine:m", "/theirs:t", "/merged:g"]),
            M::ThreeWay
        );
        assert_eq!(mode(&["/base:b", "/mine:m"]), M::TwoWay);
        assert_eq!(mode(&["/base:b", "/mine:m", "/merged:g"]), M::TwoWay);
        assert_eq!(mode(&["/mine:m"]), M::Open);
        assert_eq!(mode(&[]), M::Open);
        assert_eq!(parse(&[], |_| true).unwrap(), MergeArgs::default());
        // A /diff: turns /oneway off again.
        assert!(parsed(&["/oneway", "/base:b", "/mine:m"]).one_way);
        assert!(!parsed(&["/oneway", "/diff:x.diff"]).one_way);
    }

    #[test]
    fn bare_arguments_follow_upstream() {
        let only =
            |yes: &'static [&'static str]| move |p: &Path| yes.iter().any(|y| p == Path::new(y));
        let one = parse(&args(&["m"]), only(&[])).unwrap();
        assert_eq!(
            one,
            MergeArgs {
                mine: p("m"),
                ..Default::default()
            }
        );
        assert_eq!(one.mode(), MergeMode::Open);

        let two = parse(&args(&["b", "m"]), only(&["b", "m"])).unwrap();
        assert_eq!((two.base, two.mine, two.theirs), (p("b"), p("m"), None));
        // Both must exist, else neither is set.
        let missing = parse(&args(&["b", "m"]), only(&["b"])).unwrap();
        assert_eq!(missing, MergeArgs::default());

        let three = parse(&args(&["b", "m", "t"]), only(&["b", "m", "t"])).unwrap();
        assert_eq!(
            (three.base, three.mine, three.theirs),
            (p("b"), p("m"), p("t"))
        );
        assert_eq!(
            parse(&args(&["b", "m", "t"]), only(&["b", "m", "t"]))
                .unwrap()
                .mode(),
            MergeMode::ThreeWay
        );
        // The third is theirs only when it exists.
        let no_theirs = parse(&args(&["b", "m", "t"]), only(&["b", "m"])).unwrap();
        assert_eq!(no_theirs.theirs, None);
        assert_eq!(no_theirs.mode(), MergeMode::TwoWay);

        // Four or more bare arguments set nothing: the Open dialog.
        let four = parse(&args(&["a", "b", "c", "d"]), |_| true).unwrap();
        assert_eq!(four, MergeArgs::default());

        // A bare argument mixed with switches is an error.
        assert!(parse(&args(&["/base:b", "m"]), |_| true).is_err());
        assert!(parse(&args(&["b", "/mine:m"]), |_| true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn path_values_that_are_not_utf8_are_kept() {
        use std::os::unix::ffi::OsStringExt;
        for key in [
            "base",
            "mine",
            "theirs",
            "merged",
            "diff",
            "patchfile",
            "patchpath",
            "origfile",
            "modifiedfile",
            "outfile",
        ] {
            let mut arg = format!("/{key}:").into_bytes();
            arg.extend_from_slice(b"f\xff");
            let mut list = vec![OsString::from_vec(arg)];
            if key.ends_with("file") && key != "patchfile" {
                list.extend(args(&[
                    "/createunifieddiff",
                    "/origfile:a",
                    "/modifiedfile:b",
                ]));
            }
            let a = parse(&list, |_| true).unwrap_or_else(|e| panic!("{key}: {e}"));
            let want = PathBuf::from(OsString::from_vec(b"f\xff".to_vec()));
            let got = match key {
                "base" => a.base,
                "mine" => a.mine,
                "theirs" => a.theirs,
                "merged" => a.merged,
                "diff" | "patchfile" => a.diff,
                "patchpath" => a.patch_path,
                "origfile" => a.create_unified_diff.map(|u| u.orig),
                "modifiedfile" => a.create_unified_diff.map(|u| u.modified),
                _ => a.create_unified_diff.and_then(|u| u.out),
            };
            assert_eq!(got, Some(want), "{key}");
        }
    }
}
