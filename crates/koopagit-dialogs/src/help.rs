//! The TortoiseGit manual page behind F1 and the Help button.
//!
//! `PAGES` is upstream's help table (`HIDD_<name>=<page>`), read from
//! TortoiseGit at commit `6f26b379dd9423c4f12e9eb1cb1c76dfd7144218`
//! (2026-12-02): the `<?dbhh topicname="HIDD_…"?>` marks in
//! `doc/source/en/TortoiseGit`, turned into lines by `doc/xsl/htmlchunk.xsl`.
//! A page is a chunk file, with `#<section id>` when the mark sits in a
//! section below the chunk. Dialogs send their upstream topic name; an
//! unknown or empty one opens the manual's front page, as
//! `CCommonAppUtils::StartHtmlHelp` does.

use crate::msgbox;

/// The online manual. KoopaGit ships no local copy (docs/divergences.md).
pub const MANUAL: &str = "https://tortoisegit.org/docs/tortoisegit/";

/// The manual's front page.
const FRONT_PAGE: &str = "index.html";

/// Upstream's help table, sorted by topic.
pub const PAGES: &[(&str, &str)] = &[
    ("HIDD_ABOUT", "tgit-introduction.html"),
    ("HIDD_ADD", "tgit-dug-add.html"),
    (
        "HIDD_ADD_REMOTE",
        "tgit-dug-settings.html#tgit-dug-settings-remote",
    ),
    ("HIDD_APPLY_PATCH_LIST", "tgit-dug-patch.html"),
    (
        "HIDD_AUTOTEXTTESTDLG",
        "tgit-dug-commit.html#tgit-dug-commit-log",
    ),
    ("HIDD_BISECTSTART", "tgit-dug-bisect.html"),
    ("HIDD_BROWSE_REFS", "tgit-dug-browse-ref.html"),
    (
        "HIDD_BUGTRAQREGEXTESTER",
        "tgit-dug-bugtracker.html#tgit-dug-bugtracker-link-regex",
    ),
    (
        "HIDD_CHANGEDFILES",
        "tgit-dug-wcstatus.html#tgit-dug-wcstatus-2",
    ),
    ("HIDD_CHECKFORUPDATES", "tgit-admins-upgradecheck.html"),
    ("HIDD_CLEAN", "tgit-dug-cleanup.html"),
    ("HIDD_CLONE", "tgit-dug-clone.html"),
    ("HIDD_COMMITDLG", "tgit-dug-commit.html"),
    ("HIDD_CREATECHANGELIST", "tgit-dug-changelists.html"),
    ("HIDD_CREATEREPO", "tgit-dug-create.html"),
    ("HIDD_DELETEREMOTETAG", "tgit-dug-browse-ref.html"),
    ("HIDD_DIFFFILES", "tgit-dug-diff.html#tgit-dug-compare-revs"),
    (
        "HIDD_DIFFSUBMODULE",
        "tgit-dug-diff.html#tgit-dug-submodulediff",
    ),
    ("HIDD_EXPORT", "tgit-dug-export.html"),
    (
        "HIDD_FIRSTSTARTWIZARD_AUTHENTICATION",
        "tgit-dug-general.html#tgit-dug-general-auth",
    ),
    (
        "HIDD_FIRSTSTARTWIZARD_GIT",
        "tgit-dug-settings.html#tgit-dug-settings-main",
    ),
    (
        "HIDD_FIRSTSTARTWIZARD_LANGUAGE",
        "tgit-intro-install.html#tgit-intro-install-lang",
    ),
    ("HIDD_FIRSTSTARTWIZARD_START", "index.html"),
    (
        "HIDD_FIRSTSTARTWIZARD_USER",
        "tgit-dug-settings.html#tgit-dug-settings-config",
    ),
    ("HIDD_FORMAT_PATCH", "tgit-dug-patch.html"),
    ("HIDD_GITPROGRESS", "tgit-dug.html"),
    ("HIDD_GITSWITCH", "tgit-dug-checkout.html"),
    (
        "HIDD_HISTORYDLG",
        "tgit-dug-commit.html#tgit-dug-commit-log",
    ),
    ("HIDD_IGNORE", "tgit-dug-ignore.html"),
    ("HIDD_INPUTDLG", "tgit-dug-ignore.html"),
    (
        "HIDD_LFS_LOCKS",
        "tgit-dug-lfslocking.html#tgit-dug-lfslocking-locks",
    ),
    ("HIDD_LOGMESSAGE", "tgit-dug-showlog.html"),
    ("HIDD_LOGORDERING", "tgit-dug-showlog.html"),
    ("HIDD_MERGE", "tgit-dug-merge.html"),
    ("HIDD_MERGEABORT", "tgit-dug-reset.html"),
    ("HIDD_NEW_BRANCH_TAG", "tgit-dug-branchtag.html"),
    ("HIDD_PULLFETCH", "tgit-dug-pull.html"),
    ("HIDD_PUSH", "tgit-dug-push.html"),
    ("HIDD_REBASE", "tgit-dug-rebase.html"),
    ("HIDD_REFLOG", "tgit-dug-reflog.html"),
    (
        "HIDD_RENAME",
        "tgit-dug-delete-copy-move.html#tgit-dug-delete-copy-move-move",
    ),
    ("HIDD_REPOSITORY_BROWSER", "tgit-dug-repobrowser.html"),
    ("HIDD_REQUESTPULL", "tgit-dug-patch.html"),
    ("HIDD_RESET", "tgit-dug-reset.html"),
    ("HIDD_RESOLVE", "tgit-dug-conflicts.html"),
    (
        "HIDD_RESOLVESUBMODULECONFLICT",
        "tgit-dug-conflicts.html#tgit-dug-conflicts-special-submodule",
    ),
    (
        "HIDD_RESOLVE_CONFLICT",
        "tgit-dug-conflicts.html#tgit-dug-conflicts-special-delete-modify",
    ),
    ("HIDD_REVERT", "tgit-dug-revert.html"),
    ("HIDD_REVISIONGRAPH", "tgit-dug-revgraph.html"),
    ("HIDD_SENDMAIL", "tgit-dug-patch.html"),
    (
        "HIDD_SETOVERLAYICONS",
        "tgit-dug-settings.html#tgit-dug-settings-icon-set",
    ),
    (
        "HIDD_SETTINGIT_CONFIG",
        "tgit-dug-settings.html#tgit-dug-settings-config",
    ),
    (
        "HIDD_SETTINGSBUGTRAQ",
        "tgit-dug-settings.html#tgit-dug-settings-hooks-issuetracker",
    ),
    (
        "HIDD_SETTINGSBUGTRAQADV",
        "tgit-dug-settings.html#tgit-dug-settings-hooks-issuetracker",
    ),
    ("HIDD_SETTINGSBUGTRAQ_CONFIG", "tgit-dug-bugtracker.html"),
    (
        "HIDD_SETTINGSCOLORS_1",
        "tgit-dug-settings.html#tgit-dug-settings-colours",
    ),
    (
        "HIDD_SETTINGSCOLORS_2",
        "tgit-dug-settings.html#tgit-dug-settings-colours2",
    ),
    (
        "HIDD_SETTINGSCOLORS_3",
        "tgit-dug-settings.html#tgit-dug-settings-colours3",
    ),
    (
        "HIDD_SETTINGSCREDENTIAL",
        "tgit-dug-settings.html#tgit-dug-settings-credential",
    ),
    (
        "HIDD_SETTINGSDIALOGS",
        "tgit-dug-settings.html#tgit-dug-settings-dialogs",
    ),
    (
        "HIDD_SETTINGSDIALOGS2",
        "tgit-dug-settings.html#tgit-dug-settings-dialogs2",
    ),
    (
        "HIDD_SETTINGSDIALOGS3",
        "tgit-dug-settings.html#tgit-dug-settings-dialogs3",
    ),
    (
        "HIDD_SETTINGSEXTMENU",
        "tgit-dug-settings.html#tgit-dug-settings-look-feel-extended",
    ),
    (
        "HIDD_SETTINGSHOOKCONFIG",
        "tgit-dug-settings.html#tgit-dug-settings-hooks",
    ),
    (
        "HIDD_SETTINGSHOOKS",
        "tgit-dug-settings.html#tgit-dug-settings-hooks",
    ),
    (
        "HIDD_SETTINGSLOOKANDFEEL",
        "tgit-dug-settings.html#tgit-dug-settings-look-feel",
    ),
    (
        "HIDD_SETTINGSMAIN",
        "tgit-dug-settings.html#tgit-dug-settings-main",
    ),
    (
        "HIDD_SETTINGSMTP",
        "tgit-dug-settings.html#tgit-dug-settings-network-email",
    ),
    (
        "HIDD_SETTINGSOVERLAY",
        "tgit-dug-settings.html#tgit-dug-settings-overlay",
    ),
    (
        "HIDD_SETTINGSOVERLAYHANDLERS",
        "tgit-dug-settings.html#tgit-dug-settings-overlay-handlers",
    ),
    (
        "HIDD_SETTINGSPROGSADV",
        "tgit-dug-settings.html#tgit-dug-settings-Progs-Adv",
    ),
    (
        "HIDD_SETTINGSPROGSALTERNATIVEEDITOR",
        "tgit-dug-settings.html#tgit-dug-settings-alternativeeditor",
    ),
    (
        "HIDD_SETTINGSPROGSDIFF",
        "tgit-dug-settings.html#tgit-dug-settings-Diff",
    ),
    (
        "HIDD_SETTINGSPROGSMERGE",
        "tgit-dug-settings.html#tgit-dug-settings-Merge",
    ),
    (
        "HIDD_SETTINGSPROXY",
        "tgit-dug-settings.html#tgit-dug-settings-network",
    ),
    (
        "HIDD_SETTINGSSAVEDDATA",
        "tgit-dug-settings.html#tgit-dug-settings-saved-data",
    ),
    (
        "HIDD_SETTINGSTBLAME",
        "tgit-dug-settings.html#tgit-dug-settings-tortoiseblame",
    ),
    (
        "HIDD_SETTINGSUDIFF",
        "tgit-dug-settings.html#tgit-dug-settings-tortoiseudiff",
    ),
    (
        "HIDD_SETTINGS_CONFIG",
        "tgit-dug-settings.html#tgit-dug-settings-registry",
    ),
    (
        "HIDD_SETTINREMOTE",
        "tgit-dug-settings.html#tgit-dug-settings-remote",
    ),
    ("HIDD_STASH", "tgit-dug-stash.html"),
    ("HIDD_STATGRAPH", "tgit-dug-showlog.html#tgit-dug-showlog-5"),
    ("HIDD_SUBMODULE_ADD", "tgit-dug-submodules.html"),
    ("HIDD_SUBMODULE_UPDATE", "tgit-dug-submodules.html"),
    ("HIDD_SVNDCOMMITTYPE", "tgit-dug-svn-dcommit.html"),
    ("HIDD_SVNPROGRESS", "tgit-dug.html"),
    ("HIDD_SYNC", "tgit-dug-sync.html"),
    (
        "HIDD_TOOLASSOC",
        "tgit-dug-settings.html#tgit-dug-settings-Progs-Adv",
    ),
    ("HIDD_URL", "tgit-dug.html"),
    (
        "HIDD_WORKTREE_CREATE",
        "tgit-dug-worktrees.html#tgit-dug-worktree-create",
    ),
    ("HIDD_WORKTREE_LIST", "tgit-dug-worktrees.html"),
];

/// The page of `topic`, or the front page for an unknown or empty topic.
pub fn page(topic: &str) -> &'static str {
    PAGES
        .binary_search_by_key(&topic, |&(t, _)| t)
        .map_or(FRONT_PAGE, |i| PAGES[i].1)
}

/// The address of `topic`'s page.
pub fn url(topic: &str) -> String {
    format!("{MANUAL}{}", page(topic))
}

/// Opens `topic`'s page in the default browser. When no browser can be
/// started, shows the address instead.
pub fn open(topic: &str) {
    let url = url(topic);
    if koopagit_core::process::spawn_detached(&mut crate::browser::browser_command(&url)).is_err() {
        msgbox::info("KoopaGit", &url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_topic_gives_its_page() {
        assert_eq!(page("HIDD_RESET"), "tgit-dug-reset.html");
        assert_eq!(
            page("HIDD_SETTINGSMAIN"),
            "tgit-dug-settings.html#tgit-dug-settings-main"
        );
    }

    #[test]
    fn an_unknown_or_empty_topic_gives_the_front_page() {
        assert_eq!(page(""), "index.html");
        assert_eq!(page("HIDD_NO_SUCH_THING"), "index.html");
    }

    #[test]
    fn the_url_joins_the_manual_and_the_page_keeping_the_anchor() {
        assert_eq!(
            url("HIDD_RESET"),
            "https://tortoisegit.org/docs/tortoisegit/tgit-dug-reset.html"
        );
        assert_eq!(
            url("HIDD_WORKTREE_CREATE"),
            "https://tortoisegit.org/docs/tortoisegit/tgit-dug-worktrees.html#tgit-dug-worktree-create"
        );
        assert_eq!(
            url(""),
            "https://tortoisegit.org/docs/tortoisegit/index.html"
        );
    }

    #[test]
    fn the_table_is_upstreams_91_sorted_topics_without_duplicates() {
        assert_eq!(PAGES.len(), 91);
        assert!(PAGES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(
            PAGES
                .iter()
                .all(|(t, p)| t.starts_with("HIDD_") && !p.is_empty())
        );
    }
}
