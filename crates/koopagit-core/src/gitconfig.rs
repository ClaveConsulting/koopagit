//! Reading and writing git configuration per level, as TortoiseGit's
//! `CGitSettings` does for the Git, Dialogs 3 and Remote settings pages.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::git_cli::{Git, GitOutput};
use crate::{Error, Result};

/// The "Config source" radio buttons (`CGitSettings::ConfigType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfigScope {
    /// Merged view of every level (read-only in the UI).
    Effective,
    /// `.git/config`.
    Local,
    /// `.tgitconfig` in the work-tree root (TortoiseGit project properties).
    Project,
    /// `~/.gitconfig` (or the XDG file).
    Global,
    /// The system-wide gitconfig.
    System,
}

impl ConfigScope {
    pub fn label(self) -> &'static str {
        match self {
            ConfigScope::Effective => "Effective",
            ConfigScope::Local => "Local",
            ConfigScope::Project => "Project",
            ConfigScope::Global => "Global",
            ConfigScope::System => "System",
        }
    }
}

/// The result of one `git config --list -z`: every key of a level (or of
/// the merged view) in memory, so a dialog reads many keys with one process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigMap {
    values: HashMap<String, String>,
    /// Every entry in output order, repeated keys included.
    entries: Vec<(String, String)>,
}

impl ConfigMap {
    /// Parses `git config --list -z` output: entries end with NUL, the key
    /// ends at the first newline, and a key without one has an empty value.
    /// A repeated key keeps its last value, as `git config --get` returns.
    pub fn parse(output: &str) -> Self {
        let entries: Vec<(String, String)> = output
            .split('\0')
            .filter(|e| !e.is_empty())
            .map(|e| match e.split_once('\n') {
                Some((k, v)) => (k.to_owned(), v.trim_end_matches('\n').to_owned()),
                None => (e.to_owned(), String::new()),
            })
            .collect();
        let values = entries.iter().cloned().collect();
        ConfigMap { values, entries }
    }

    /// The value of `key`, matched as git matches it: section and variable
    /// names ignore case, the subsection does not.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(&canonical_key(key)?).map(String::as_str)
    }

    /// Every `(key, value)`, in no order; keys as `git config --list` prints them.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The trimmed value, or `None` when it is missing or empty.
    pub fn non_empty(&self, key: &str) -> Option<String> {
        self.get(key)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    }

    /// Every entry as `(key, value)`, in output order and with every value of
    /// a repeated key, keys as `git config --list` prints them.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// Where the Project level of [`ProjectConfig`] comes from.
#[derive(Debug, Clone)]
pub enum ProjectSource {
    /// `.tgitconfig` in the work tree.
    File(PathBuf),
    /// `HEAD:.tgitconfig` of a bare repository.
    HeadBlob,
}

/// TortoiseGit's project properties (`ProjectProperties::ReadProps`): one
/// lookup over the repository's own config, then `.tgitconfig`, then the
/// merged rest (global, XDG, system).
#[derive(Debug)]
pub struct ProjectConfig {
    git: Git,
    envs: Vec<(OsString, OsString)>,
    source: ProjectSource,
    local: ConfigMap,
    /// Read only when a key is missing from the local config.
    project: std::cell::OnceCell<ConfigMap>,
    effective: ConfigMap,
}

impl ProjectConfig {
    /// Reads the Local and Effective maps of the repository `git` runs in.
    pub fn read(git: Git, source: ProjectSource) -> Self {
        Self::read_with_env(git, Vec::new(), source)
    }

    /// [`ProjectConfig::read`] with extra environment for every git call.
    pub fn read_with_env(git: Git, envs: Vec<(OsString, OsString)>, source: ProjectSource) -> Self {
        let mut pc = ProjectConfig {
            git,
            envs,
            source,
            local: ConfigMap::default(),
            project: std::cell::OnceCell::new(),
            effective: ConfigMap::default(),
        };
        pc.local = pc.list(&["config", "--local", "--list", "-z"]);
        pc.effective = pc.list(&["config", "--list", "-z"]);
        pc
    }

    /// One `git config ... --list -z`; empty when git fails.
    fn list(&self, args: &[&str]) -> ConfigMap {
        let Ok(mut cmd) = self.git.command(args.iter().copied()) else {
            return ConfigMap::default();
        };
        cmd.envs(self.envs.iter().map(|(k, v)| (k, v)));
        match cmd.output() {
            Ok(out) if out.status.success() => {
                ConfigMap::parse(&crate::git_cli::decode(out.stdout))
            }
            _ => ConfigMap::default(),
        }
    }

    /// The Project map, read on first use. Empty when there is no project file.
    pub fn project(&self) -> &ConfigMap {
        self.project.get_or_init(|| match &self.source {
            ProjectSource::File(f) if f.exists() => {
                let f = crate::git_cli::path_arg(f);
                self.list(&["config", "--file", &f, "--list", "-z"])
            }
            ProjectSource::File(_) => ConfigMap::default(),
            ProjectSource::HeadBlob => {
                self.list(&["config", "--blob", "HEAD:.tgitconfig", "--list", "-z"])
            }
        })
    }

    /// The first value of `key` found in Local, Project, Effective.
    pub fn get(&self, key: &str) -> Option<String> {
        self.local
            .get(key)
            .or_else(|| self.project().get(key))
            .or_else(|| self.effective.get(key))
            .map(str::to_owned)
    }

    /// Like [`ProjectConfig::get`], but an empty value at a level counts as
    /// missing there, and the result is trimmed.
    pub fn non_empty(&self, key: &str) -> Option<String> {
        self.local
            .non_empty(key)
            .or_else(|| self.project().non_empty(key))
            .or_else(|| self.effective.non_empty(key))
    }
}

/// `section.subsection.variable` with section and variable lower-cased, as
/// `git config --list` prints keys. `None` for a key without a `.`.
fn canonical_key(key: &str) -> Option<String> {
    let first = key.find('.')?;
    let last = key.rfind('.')?;
    Some(format!(
        "{}{}{}",
        key[..first].to_ascii_lowercase(),
        &key[first..last],
        key[last..].to_ascii_lowercase()
    ))
}

/// Access to git config levels for one working directory (or none).
#[derive(Debug, Clone)]
pub struct GitConfig {
    git: Git,
    workdir: Option<PathBuf>,
    envs: Vec<(OsString, OsString)>,
}

impl GitConfig {
    /// `workdir` is the work-tree root when the settings dialog runs inside a
    /// repository; otherwise only Effective/Global/System are available.
    pub fn new(workdir: Option<&Path>) -> Self {
        let dir = workdir
            .map(Path::to_owned)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        GitConfig {
            git: Git::new(dir),
            workdir: workdir.map(Path::to_owned),
            envs: Vec::new(),
        }
    }

    /// Extra environment for every git call (tests isolate the global config
    /// with `GIT_CONFIG_GLOBAL` / `GIT_CONFIG_NOSYSTEM`).
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.envs.push((key.into(), value.into()));
        self
    }

    pub fn has_repo(&self) -> bool {
        self.workdir.is_some()
    }

    pub fn workdir(&self) -> Option<&Path> {
        self.workdir.as_deref()
    }

    /// The `.tgitconfig` path of the work tree.
    pub fn project_file(&self) -> Option<PathBuf> {
        self.workdir.as_ref().map(|w| w.join(".tgitconfig"))
    }

    fn scope_args(&self, scope: ConfigScope) -> Result<Vec<String>> {
        Ok(match scope {
            ConfigScope::Effective => vec![],
            ConfigScope::Local => {
                if !self.has_repo() {
                    return Err(Error::InvalidCommandLine("no repository".into()));
                }
                vec!["--local".into()]
            }
            ConfigScope::Project => {
                let f = self
                    .project_file()
                    .ok_or_else(|| Error::InvalidCommandLine("no repository".into()))?;
                vec!["--file".into(), crate::git_cli::path_arg(&f)]
            }
            ConfigScope::Global => vec!["--global".into()],
            ConfigScope::System => vec!["--system".into()],
        })
    }

    fn output(&self, args: &[String]) -> Result<GitOutput> {
        let mut cmd = self.git.command(args)?;
        cmd.envs(self.envs.iter().map(|(k, v)| (k, v)));
        let out = cmd.output()?;
        Ok(GitOutput {
            code: out.status.code(),
            stdout: crate::git_cli::decode(out.stdout),
            stderr: crate::git_cli::decode(out.stderr),
        })
    }

    fn run(&self, args: &[String]) -> Result<String> {
        let out = self.output(args)?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(Error::GitFailed {
                args: args.join(" "),
                code: out.code,
                stderr: out.stderr,
            })
        }
    }

    /// The value of `key` at `scope`, or `None` when it is not set there.
    /// For Effective with `honor_project` (Dialogs 3 / Issue Tracker pages)
    /// the order is [`ProjectConfig`]'s: Local, then `.tgitconfig`, then the rest.
    pub fn get(&self, scope: ConfigScope, key: &str, honor_project: bool) -> Option<String> {
        if scope == ConfigScope::Effective && honor_project && self.has_repo() {
            return self
                .get(ConfigScope::Local, key, false)
                .or_else(|| self.get(ConfigScope::Project, key, false))
                .or_else(|| self.get(ConfigScope::Effective, key, false));
        }
        let mut args = vec!["config".to_owned()];
        args.extend(self.scope_args(scope).ok()?);
        args.extend(["--get".to_owned(), key.to_owned()]);
        match self.output(&args) {
            Ok(out) if out.success() => Some(out.stdout.trim_end_matches('\n').to_owned()),
            _ => None,
        }
    }

    /// Every key of `scope` in one `git config --list -z`. Effective merges
    /// every level. An unreadable level (no file, no repository) is empty.
    pub fn list(&self, scope: ConfigScope) -> ConfigMap {
        let Ok(scope_args) = self.scope_args(scope) else {
            return ConfigMap::default();
        };
        let mut args = vec!["config".to_owned()];
        args.extend(scope_args);
        args.extend(["--list".to_owned(), "-z".to_owned()]);
        match self.output(&args) {
            Ok(out) if out.success() => ConfigMap::parse(&out.stdout),
            _ => ConfigMap::default(),
        }
    }

    /// Writes `key = value` at `scope` (not Effective).
    pub fn set(&self, scope: ConfigScope, key: &str, value: &str) -> Result<()> {
        if scope == ConfigScope::Effective {
            return Err(Error::InvalidCommandLine(
                "cannot save to the effective configuration".into(),
            ));
        }
        let mut args = vec!["config".to_owned()];
        args.extend(self.scope_args(scope)?);
        args.extend([key.to_owned(), value.to_owned()]);
        self.run(&args).map(drop)
    }

    /// Removes `key` from `scope`; a key that is not set is not an error.
    pub fn unset(&self, scope: ConfigScope, key: &str) -> Result<()> {
        let mut args = vec!["config".to_owned()];
        args.extend(self.scope_args(scope)?);
        args.extend(["--unset-all".to_owned(), key.to_owned()]);
        let out = self.output(&args)?;
        // Exit code 5: the key was not set.
        if out.success() || out.code == Some(5) {
            Ok(())
        } else {
            Err(Error::GitFailed {
                args: args.join(" "),
                code: out.code,
                stderr: out.stderr,
            })
        }
    }

    /// Sets the value, or unsets it when `value` is `None` (inherit / empty /
    /// indeterminate), like `CGitSettings::Save(..., deleteKey)`.
    pub fn store(&self, scope: ConfigScope, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => self.set(scope, key, v),
            None => self.unset(scope, key),
        }
    }

    /// The path of the config file of a level, for the "Edit ..." buttons.
    pub fn file_of(&self, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            ConfigScope::Effective => None,
            ConfigScope::Local => self
                .run(&["rev-parse".into(), "--git-path".into(), "config".into()])
                .ok()
                .map(|p| {
                    let p = PathBuf::from(p.trim());
                    match &self.workdir {
                        Some(w) if p.is_relative() => w.join(p),
                        _ => p,
                    }
                }),
            ConfigScope::Project => self.project_file(),
            ConfigScope::Global => {
                if let Some(f) = self
                    .envs
                    .iter()
                    .find(|(k, _)| k == "GIT_CONFIG_GLOBAL")
                    .map(|(_, v)| PathBuf::from(v))
                {
                    return Some(f);
                }
                let home = home_dir()?;
                let classic = home.join(".gitconfig");
                let xdg = xdg_config_file();
                // Git writes to the XDG file if it exists and ~/.gitconfig doesn't.
                match xdg {
                    Some(x) if x.exists() && !classic.exists() => Some(x),
                    _ => Some(classic),
                }
            }
            ConfigScope::System => self
                .run(&[
                    "config".into(),
                    "--system".into(),
                    "--list".into(),
                    "--show-origin".into(),
                ])
                .ok()
                .and_then(|out| {
                    out.lines()
                        .next()
                        .and_then(|l| l.strip_prefix("file:"))
                        .and_then(|l| l.split('\t').next())
                        .map(PathBuf::from)
                }),
        }
    }

    /// The environment every git child of this config gets ("Show
    /// Environment Variables"), sorted by name.
    pub fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut env: std::collections::BTreeMap<OsString, OsString> =
            self.git.environment().into_iter().collect();
        env.extend(self.envs.iter().cloned());
        env.into_iter().collect()
    }

    /// The project properties of the work tree, read with this config's
    /// environment. `None` without a repository.
    pub fn project_config(&self) -> Option<ProjectConfig> {
        let file = self.project_file()?;
        Some(ProjectConfig::read_with_env(
            self.git.clone(),
            self.envs.clone(),
            ProjectSource::File(file),
        ))
    }

    /// `git config --show-origin -l` ("View effective config").
    pub fn effective_listing(&self) -> Result<String> {
        self.run(&["config".into(), "--show-origin".into(), "-l".into()])
    }

    /// Names of the configured remotes (`git remote`), sorted.
    pub fn remotes(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .run(&["remote".into()])
            .map(|o| o.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Runs a remote-management command line (`git remote add|rm|rename ...`).
    pub fn run_git(&self, args: &[String]) -> Result<String> {
        self.run(args)
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// `$XDG_CONFIG_HOME/git/config` or `~/.config/git/config`.
pub fn xdg_config_file() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".config")))
        .map(|d| d.join("git").join("config"))
}

/// Parses a git boolean (`true/yes/on/1`, `false/no/off/0`).
pub fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// The Git page's combo parsing rule (`SettingGitConfig.cpp:173-219`): a true
/// boolean shows `true`; a non-boolean equal (case-insensitively) to one of
/// `specials` shows that; anything else shows `false`.
pub fn normalize_combo(raw: &str, specials: &[&str]) -> String {
    match parse_bool(raw) {
        Some(true) => "true".to_owned(),
        Some(false) => "false".to_owned(),
        None => specials
            .iter()
            .find(|s| s.eq_ignore_ascii_case(raw.trim()))
            .map(|s| (*s).to_owned())
            .unwrap_or_else(|| "false".to_owned()),
    }
}

/// Tri-state checkbox value of a boolean key: `None` = unset (indeterminate).
pub fn tristate(raw: Option<&str>) -> Option<bool> {
    raw.and_then(parse_bool)
}

/// `remote.<name>.tagopt` <-> the Tags combo ("Reachable", "None", "All").
pub fn tagopt_index(raw: Option<&str>) -> usize {
    match raw.map(str::trim) {
        Some("--no-tags") => 1,
        Some("--tags") => 2,
        _ => 0,
    }
}

pub fn tagopt_value(index: usize) -> Option<&'static str> {
    match index {
        1 => Some("--no-tags"),
        2 => Some("--tags"),
        _ => None,
    }
}

/// `git remote add -- <name> <url>`.
pub fn remote_add(name: &str, url: &str) -> Vec<String> {
    vec![
        "remote".into(),
        "add".into(),
        "--".into(),
        name.into(),
        url.replace('\\', "/"),
    ]
}

/// The Remote page's check (`CSettingGitRemote::IsRemoteCollideWithRefspec`):
/// another remote's `fetch`, or an svn-remote's `fetch`, `branches` or `tags`,
/// in the Local config maps into `refs/remotes/<name>`.
pub fn remote_name_collides(local: &ConfigMap, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let own = format!("remote.{name}.fetch");
    let target = format!(":refs/remotes/{name}");
    local.iter().any(|(key, value)| {
        let refspec_key = (key.starts_with("remote.") && key.ends_with(".fetch"))
            || (key.starts_with("svn-remote.")
                && [".fetch", ".branches", ".tags"]
                    .iter()
                    .any(|s| key.ends_with(s)));
        refspec_key
            && key != own
            && value.match_indices(&target).any(|(i, m)| {
                let rest = &value[i + m.len()..];
                rest.is_empty() || rest.starts_with('/')
            })
    })
}

/// `git remote rm -- <name>`.
pub fn remote_remove(name: &str) -> Vec<String> {
    vec!["remote".into(), "rm".into(), "--".into(), name.into()]
}

/// `git remote rename -- <old> <new>`.
pub fn remote_rename(old: &str, new: &str) -> Vec<String> {
    vec![
        "remote".into(),
        "rename".into(),
        "--".into(),
        old.into(),
        new.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated() -> (tempfile::TempDir, GitConfig) {
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        std::fs::create_dir(&wt).unwrap();
        Git::new(&wt).run(["init", "-q"]).unwrap();
        let global = dir.path().join("global.gitconfig");
        std::fs::write(&global, "").unwrap();
        let cfg = GitConfig::new(Some(&wt))
            .with_env("GIT_CONFIG_GLOBAL", &global)
            .with_env("GIT_CONFIG_NOSYSTEM", "1");
        (dir, cfg)
    }

    #[test]
    fn levels_are_read_and_written_independently() {
        let (_dir, cfg) = isolated();
        cfg.set(ConfigScope::Global, "user.name", "Global Name")
            .unwrap();
        assert_eq!(
            cfg.get(ConfigScope::Effective, "user.name", false)
                .as_deref(),
            Some("Global Name")
        );
        assert_eq!(cfg.get(ConfigScope::Local, "user.name", false), None);
        cfg.set(ConfigScope::Local, "user.name", "Local Name")
            .unwrap();
        assert_eq!(
            cfg.get(ConfigScope::Effective, "user.name", false)
                .as_deref(),
            Some("Local Name")
        );
        cfg.store(ConfigScope::Local, "user.name", None).unwrap();
        cfg.unset(ConfigScope::Local, "user.name").unwrap();
        assert_eq!(
            cfg.get(ConfigScope::Effective, "user.name", false)
                .as_deref(),
            Some("Global Name")
        );
        assert!(cfg.set(ConfigScope::Effective, "a.b", "c").is_err());
        assert!(cfg.file_of(ConfigScope::Local).unwrap().ends_with("config"));
        assert!(
            cfg.file_of(ConfigScope::Global)
                .unwrap()
                .ends_with("global.gitconfig")
        );
    }

    #[test]
    fn project_file_is_a_fallback_for_effective() {
        let (_dir, cfg) = isolated();
        cfg.set(ConfigScope::Project, "tgit.logminsize", "10")
            .unwrap();
        assert!(cfg.project_file().unwrap().exists());
        assert_eq!(
            cfg.get(ConfigScope::Effective, "tgit.logminsize", true)
                .as_deref(),
            Some("10")
        );
        assert_eq!(
            cfg.get(ConfigScope::Effective, "tgit.logminsize", false),
            None
        );
        cfg.set(ConfigScope::Local, "tgit.logminsize", "3").unwrap();
        assert_eq!(
            cfg.get(ConfigScope::Effective, "tgit.logminsize", true)
                .as_deref(),
            Some("3")
        );
    }

    #[test]
    fn remotes_commands() {
        let (_dir, cfg) = isolated();
        cfg.run_git(&remote_add("origin", r"C:\x\y")).unwrap();
        assert_eq!(
            cfg.get(ConfigScope::Local, "remote.origin.url", false)
                .as_deref(),
            Some("C:/x/y")
        );
        cfg.run_git(&remote_rename("origin", "up")).unwrap();
        assert_eq!(cfg.remotes(), ["up"]);
        cfg.run_git(&remote_remove("up")).unwrap();
        assert!(cfg.remotes().is_empty());
    }

    #[test]
    fn config_map_parses_list_z_output() {
        let m = ConfigMap::parse(
            "core.bare\0user.name\nA\0user.name\nB\0x.msg\nline1\nline2\0x.empty\n\0",
        );
        assert_eq!(m.get("core.bare"), Some(""));
        assert_eq!(m.get("user.name"), Some("B"));
        assert_eq!(m.get("x.msg"), Some("line1\nline2"));
        assert_eq!(m.get("x.empty"), Some(""));
        assert_eq!(m.non_empty("x.empty"), None);
        assert_eq!(m.get("nodot"), None);
        assert_eq!(ConfigMap::parse(""), ConfigMap::default());
        assert_eq!(ConfigMap::parse("").get("user.name"), None);
    }

    #[test]
    fn config_map_iter_keeps_every_entry() {
        let m = ConfigMap::parse("a.b\n1\0a.b\n2\0c.d\n3\0");
        let all: Vec<_> = m.iter().collect();
        assert_eq!(all, [("a.b", "1"), ("a.b", "2"), ("c.d", "3")]);
    }

    #[test]
    fn remote_name_collision_rule() {
        let m = ConfigMap::parse(concat!(
            "remote.origin.fetch\n+refs/heads/*:refs/remotes/origin/*\0",
            "remote.up.fetch\n+refs/heads/a:refs/remotes/upx\0",
            "remote.up.fetch\n+refs/heads/*:refs/remotes/fork/*\0",
            "svn-remote.svn.branches\nbranches/*:refs/remotes/svnb/*\0",
            "svn-remote.svn.tags\ntags/*:refs/remotes/svnt\0",
            "remote.origin.url\nx:refs/remotes/byurl\0",
        ));
        // Another remote's fetch, from the second value of a repeated key.
        assert!(remote_name_collides(&m, "fork"));
        // Only origin's own fetch maps into refs/remotes/origin.
        assert!(!remote_name_collides(&m, "origin"));
        // svn-remote branches and tags; the name must end or be followed by `/`.
        assert!(remote_name_collides(&m, "svnb"));
        assert!(remote_name_collides(&m, "svnt"));
        assert!(remote_name_collides(&m, "upx"));
        assert!(!remote_name_collides(&m, "up"));
        assert!(!remote_name_collides(&m, "svn"));
        // Only refspec keys count.
        assert!(!remote_name_collides(&m, "byurl"));
        assert!(!remote_name_collides(&m, ""));
        // The remote's own fetch is skipped.
        let own = ConfigMap::parse("remote.origin.fetch\n+refs/heads/*:refs/remotes/origin/*\0");
        assert!(!remote_name_collides(&own, "origin"));
    }

    #[test]
    fn config_map_lookup_follows_git_case_rules() {
        let m = ConfigMap::parse("core.sshcommand\nssh\0remote.MyFork.url\nu\0");
        assert_eq!(m.get("core.sshCommand"), Some("ssh"));
        assert_eq!(m.get("CORE.SSHCOMMAND"), Some("ssh"));
        assert_eq!(m.get("Remote.MyFork.URL"), Some("u"));
        assert_eq!(m.get("remote.myfork.url"), None);
    }

    /// The Settings dialog's rule: a level's map, and for Effective with
    /// `honor_project` Local, then the project map, then Effective.
    fn batched(cfg: &GitConfig, scope: ConfigScope, key: &str, honor: bool) -> Option<String> {
        if scope == ConfigScope::Effective && honor {
            return [ConfigScope::Local, ConfigScope::Project, scope]
                .into_iter()
                .find_map(|s| cfg.list(s).get(key).map(str::to_owned));
        }
        cfg.list(scope).get(key).map(str::to_owned)
    }

    #[test]
    fn batched_read_equals_per_key_read() {
        let (dir, cfg) = isolated();
        cfg.set(ConfigScope::Local, "core.sshCommand", "ssh -v")
            .unwrap();
        cfg.set(ConfigScope::Local, "remote.MyFork.url", "/fork")
            .unwrap();
        cfg.set(ConfigScope::Global, "user.name", "Some  Body")
            .unwrap();
        cfg.set(ConfigScope::Global, "user.email", "").unwrap();
        cfg.set(ConfigScope::Project, "bugtraq.url", "http://x/%BUGID%")
            .unwrap();
        cfg.set(ConfigScope::Project, "user.name", "Project")
            .unwrap();
        let local = cfg.file_of(ConfigScope::Local).unwrap();
        let mut text = std::fs::read_to_string(&local).unwrap();
        text.push_str("[sec]\n\tflag\n\ttwice = 1\n\ttwice = 2\n");
        std::fs::write(&local, text).unwrap();
        let global = dir.path().join("global.gitconfig");
        let mut text = std::fs::read_to_string(&global).unwrap();
        text.push_str("[sec]\n\ttwice = g\n");
        std::fs::write(&global, text).unwrap();

        let keys = [
            "core.sshCommand",
            "core.sshcommand",
            "remote.MyFork.url",
            "remote.myfork.url",
            "user.name",
            "user.email",
            "bugtraq.url",
            "sec.flag",
            "sec.twice",
            "not.set",
        ];
        for scope in [
            ConfigScope::Effective,
            ConfigScope::Local,
            ConfigScope::Project,
            ConfigScope::Global,
            ConfigScope::System,
        ] {
            for honor in [false, true] {
                for key in keys {
                    assert_eq!(
                        batched(&cfg, scope, key, honor),
                        cfg.get(scope, key, honor),
                        "{scope:?} {key} honor={honor}"
                    );
                }
            }
        }
        assert_eq!(cfg.list(ConfigScope::Effective).get("sec.twice"), Some("2"));
    }

    #[test]
    fn project_config_order_local_project_global() {
        let (_dir, cfg) = isolated();
        for (scope, v) in [
            (ConfigScope::Local, "L"),
            (ConfigScope::Project, "P"),
            (ConfigScope::Global, "G"),
        ] {
            cfg.set(scope, "a.all", v).unwrap();
        }
        cfg.set(ConfigScope::Project, "a.pg", "P").unwrap();
        cfg.set(ConfigScope::Global, "a.pg", "G").unwrap();
        cfg.set(ConfigScope::Global, "a.g", "G").unwrap();
        cfg.set(ConfigScope::Local, "a.empty", "").unwrap();
        cfg.set(ConfigScope::Project, "a.empty", " P ").unwrap();
        let pc = cfg.project_config().unwrap();
        assert_eq!(pc.get("a.all").as_deref(), Some("L"));
        assert_eq!(pc.get("a.pg").as_deref(), Some("P"));
        assert_eq!(pc.get("a.g").as_deref(), Some("G"));
        assert_eq!(pc.get("a.none"), None);
        assert_eq!(pc.get("a.empty").as_deref(), Some(""));
        assert_eq!(pc.non_empty("a.empty").as_deref(), Some("P"));
        for key in ["a.all", "a.pg", "a.g", "a.none", "a.empty"] {
            assert_eq!(
                cfg.get(ConfigScope::Effective, key, true),
                pc.get(key),
                "{key}"
            );
        }
    }

    #[test]
    fn project_config_of_a_bare_repository_reads_head() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir(&src).unwrap();
        let git = Git::new(&src);
        git.run(["init", "-q"]).unwrap();
        let bare = dir.path().join("bare.git");
        let global = dir.path().join("global.gitconfig");
        std::fs::write(&global, "").unwrap();
        let envs: Vec<(OsString, OsString)> = vec![
            ("GIT_CONFIG_GLOBAL".into(), global.clone().into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ];
        let read =
            || ProjectConfig::read_with_env(Git::new(&bare), envs.clone(), ProjectSource::HeadBlob);
        git.run(["clone", "-q", "--bare", ".", "../bare.git"])
            .unwrap();
        assert_eq!(read().project(), &ConfigMap::default());
        std::fs::write(src.join(".tgitconfig"), "[tgit]\n\tlogminsize = 9\n").unwrap();
        git.run(["add", ".tgitconfig"]).unwrap();
        git.run([
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b",
            "commit",
            "-qm",
            "p",
        ])
        .unwrap();
        git.run(["push", "-q", "../bare.git", "HEAD"]).unwrap();
        assert_eq!(read().get("tgit.logminsize").as_deref(), Some("9"));
    }

    #[test]
    fn parsing_rules() {
        assert_eq!(normalize_combo("TRUE", &["input"]), "true");
        assert_eq!(normalize_combo("Input", &["input"]), "input");
        assert_eq!(normalize_combo("weird", &["warn"]), "false");
        assert_eq!(tristate(Some("off")), Some(false));
        assert_eq!(tristate(None), None);
        assert_eq!(tagopt_index(Some("--tags")), 2);
        assert_eq!(tagopt_value(1), Some("--no-tags"));
    }
}
