//! The extension's CLSIDs and every registry key it writes and removes
//! (`DllRegisterServer`, `DllInstall`). Platform-neutral, so it is tested on
//! every platform; `com.rs` applies the lists to the real registry.

use koopagit_shell::overlay::Overlay;

/// CLSID of the context-menu handler (the `{5e1a8f00-...}` block is KoopaGit's own).
pub const CONTEXT_MENU_CLSID: u128 = 0x5e1a8f00_6b4c_4d1f_9a2e_7c0d3b1e4a00;

/// CLSIDs of the overlay handlers, in [`Overlay::ALL`] order.
pub const OVERLAY_CLSIDS: [u128; 9] = [
    0x5e1a8f01_6b4c_4d1f_9a2e_7c0d3b1e4a01,
    0x5e1a8f02_6b4c_4d1f_9a2e_7c0d3b1e4a02,
    0x5e1a8f03_6b4c_4d1f_9a2e_7c0d3b1e4a03,
    0x5e1a8f04_6b4c_4d1f_9a2e_7c0d3b1e4a04,
    0x5e1a8f05_6b4c_4d1f_9a2e_7c0d3b1e4a05,
    0x5e1a8f06_6b4c_4d1f_9a2e_7c0d3b1e4a06,
    0x5e1a8f07_6b4c_4d1f_9a2e_7c0d3b1e4a07,
    0x5e1a8f08_6b4c_4d1f_9a2e_7c0d3b1e4a08,
    0x5e1a8f09_6b4c_4d1f_9a2e_7c0d3b1e4a09,
];

/// The shell classes the context menu is registered for, as upstream's installer.
pub const MENU_CLASSES: [&str; 9] = [
    "*",
    "Directory",
    "Directory\\Background",
    "Drive",
    "Folder",
    "lnkfile",
    "InternetShortcut",
    "LibraryFolder",
    "LibraryFolder\\background",
];

const OVERLAY_IDENTIFIERS: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ShellIconOverlayIdentifiers";
const APPROVED: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Approved";

/// Who a registration is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every user (HKLM, needs admin rights): `DllRegisterServer`.
    Machine,
    /// The current user (HKCU, no admin rights): `DllInstall` with `user`.
    User,
}

/// A registry root key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    LocalMachine,
    CurrentUser,
}

/// A key to create, with its `REG_SZ` values (`""` names the default value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub root: Root,
    pub path: String,
    pub values: Vec<(String, String)>,
}

/// Something to remove when unregistering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// Delete this key and everything under it.
    Tree { root: Root, path: String },
    /// Delete one value, keep the key.
    Value {
        root: Root,
        path: String,
        name: String,
    },
}

/// The scope a `DllInstall` command line asks for (`regsvr32 /n /i:<cmdline>`):
/// `user` (any case) is [`Scope::User`]; nothing, empty or `machine` is
/// [`Scope::Machine`]; anything else is `None`.
pub fn install_scope(cmdline: Option<&str>) -> Option<Scope> {
    match cmdline.unwrap_or_default() {
        "" => Some(Scope::Machine),
        c if c.eq_ignore_ascii_case("machine") => Some(Scope::Machine),
        c if c.eq_ignore_ascii_case("user") => Some(Scope::User),
        _ => None,
    }
}

/// `{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}`: the registry form of a CLSID.
pub fn clsid_string(clsid: u128) -> String {
    let h = format!("{clsid:032x}");
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

fn root(scope: Scope) -> Root {
    match scope {
        Scope::Machine => Root::LocalMachine,
        Scope::User => Root::CurrentUser,
    }
}

/// Every CLSID with its display name: the menu first, then the overlays.
fn classes() -> Vec<(u128, String)> {
    let mut all = vec![(CONTEXT_MENU_CLSID, "KoopaGit context menu".to_owned())];
    for (clsid, overlay) in OVERLAY_CLSIDS.iter().zip(Overlay::ALL) {
        all.push((*clsid, format!("KoopaGit {} overlay", overlay.icon_name())));
    }
    all
}

fn clsid_key(clsid: u128) -> String {
    format!("Software\\Classes\\CLSID\\{}", clsid_string(clsid))
}

fn menu_handler_key(class: &str) -> String {
    format!("Software\\Classes\\{class}\\shellex\\ContextMenuHandlers\\koopagit")
}

fn overlay_key(i: usize, overlay: Overlay) -> String {
    // The leading spaces sort the handlers early: Explorer loads only the
    // first 15 overlay handlers of all programs.
    format!(
        "{OVERLAY_IDENTIFIERS}\\  koopagit{}{}",
        i + 1,
        overlay.icon_name()
    )
}

fn default_value(data: String) -> Vec<(String, String)> {
    vec![(String::new(), data)]
}

/// The keys to create for `scope`, with `dll` as the in-process server.
pub fn register_keys(scope: Scope, dll: &str) -> Vec<Key> {
    let root = root(scope);
    let key = |path: String, values: Vec<(String, String)>| Key { root, path, values };
    let mut keys = Vec::new();
    for (clsid, name) in classes() {
        keys.push(key(clsid_key(clsid), default_value(name)));
        keys.push(key(
            format!("{}\\InprocServer32", clsid_key(clsid)),
            vec![
                (String::new(), dll.to_owned()),
                ("ThreadingModel".to_owned(), "Apartment".to_owned()),
            ],
        ));
    }
    for class in MENU_CLASSES {
        keys.push(key(
            menu_handler_key(class),
            default_value(clsid_string(CONTEXT_MENU_CLSID)),
        ));
    }
    for (i, (overlay, clsid)) in Overlay::ALL.iter().zip(OVERLAY_CLSIDS).enumerate() {
        keys.push(key(
            overlay_key(i, *overlay),
            default_value(clsid_string(clsid)),
        ));
    }
    keys.push(key(
        APPROVED.to_owned(),
        classes()
            .into_iter()
            .map(|(clsid, name)| (clsid_string(clsid), name))
            .collect(),
    ));
    keys
}

/// What to remove for `scope`. Shared parent keys (`ContextMenuHandlers`,
/// `ShellIconOverlayIdentifiers`, `Approved`) are kept.
pub fn unregister_keys(scope: Scope) -> Vec<Removal> {
    let root = root(scope);
    let tree = |path: String| Removal::Tree { root, path };
    let mut removals = Vec::new();
    for (clsid, _) in classes() {
        removals.push(tree(clsid_key(clsid)));
    }
    for class in MENU_CLASSES {
        removals.push(tree(menu_handler_key(class)));
    }
    for (i, overlay) in Overlay::ALL.iter().enumerate() {
        removals.push(tree(overlay_key(i, *overlay)));
    }
    for (clsid, _) in classes() {
        removals.push(Removal::Value {
            root,
            path: APPROVED.to_owned(),
            name: clsid_string(clsid),
        });
    }
    removals
}

#[cfg(test)]
mod tests {
    use super::*;

    const DLL: &str = "C:\\KoopaGit\\koopagit_explorer.dll";

    fn default_of(key: &Key) -> Option<&str> {
        key.values
            .iter()
            .find(|(name, _)| name.is_empty())
            .map(|(_, data)| data.as_str())
    }

    fn find<'a>(keys: &'a [Key], path: &str) -> &'a Key {
        keys.iter()
            .find(|k| k.path == path)
            .unwrap_or_else(|| panic!("no key {path}"))
    }

    #[test]
    fn install_scope_reads_the_command_line() {
        assert_eq!(install_scope(None), Some(Scope::Machine));
        assert_eq!(install_scope(Some("")), Some(Scope::Machine));
        assert_eq!(install_scope(Some("machine")), Some(Scope::Machine));
        assert_eq!(install_scope(Some("user")), Some(Scope::User));
        assert_eq!(install_scope(Some("USER")), Some(Scope::User));
        assert_eq!(install_scope(Some("everyone")), None);
    }

    #[test]
    fn clsid_string_is_the_registry_form() {
        assert_eq!(
            clsid_string(CONTEXT_MENU_CLSID),
            "{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}"
        );
        assert_eq!(
            clsid_string(OVERLAY_CLSIDS[8]),
            "{5e1a8f09-6b4c-4d1f-9a2e-7c0d3b1e4a09}"
        );
    }

    #[test]
    fn each_scope_uses_its_own_root() {
        for (scope, root) in [
            (Scope::Machine, Root::LocalMachine),
            (Scope::User, Root::CurrentUser),
        ] {
            assert!(register_keys(scope, DLL).iter().all(|k| k.root == root));
            assert!(unregister_keys(scope).iter().all(|r| match r {
                Removal::Tree { root: r, .. } | Removal::Value { root: r, .. } => *r == root,
            }));
        }
    }

    #[test]
    fn class_keys_live_under_software_classes() {
        let keys = register_keys(Scope::Machine, DLL);
        let class_keys: Vec<&Key> = keys
            .iter()
            .filter(|k| k.path.contains("CLSID\\") || k.path.contains("\\shellex\\"))
            .collect();
        assert_eq!(class_keys.len(), 10 * 2 + MENU_CLASSES.len());
        assert!(
            class_keys
                .iter()
                .all(|k| k.path.starts_with("Software\\Classes\\"))
        );
    }

    #[test]
    fn every_menu_class_has_the_handler() {
        let keys = register_keys(Scope::User, DLL);
        for class in MENU_CLASSES {
            let path =
                format!("Software\\Classes\\{class}\\shellex\\ContextMenuHandlers\\koopagit");
            assert_eq!(
                default_of(find(&keys, &path)),
                Some("{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}")
            );
        }
    }

    #[test]
    fn every_server_key_names_the_dll_and_apartment() {
        let keys = register_keys(Scope::Machine, DLL);
        let servers: Vec<&Key> = keys
            .iter()
            .filter(|k| k.path.ends_with("\\InprocServer32"))
            .collect();
        assert_eq!(servers.len(), 10);
        for k in servers {
            assert_eq!(default_of(k), Some(DLL));
            assert!(
                k.values
                    .contains(&("ThreadingModel".to_owned(), "Apartment".to_owned()))
            );
        }
        let menu = find(&keys, &clsid_key(CONTEXT_MENU_CLSID));
        assert_eq!(default_of(menu), Some("KoopaGit context menu"));
        let conflict = find(&keys, &clsid_key(OVERLAY_CLSIDS[0]));
        assert_eq!(default_of(conflict), Some("KoopaGit Conflict overlay"));
    }

    #[test]
    fn overlay_keys_are_numbered_in_priority_order() {
        let keys = register_keys(Scope::Machine, DLL);
        let overlays: Vec<&Key> = keys
            .iter()
            .filter(|k| k.path.starts_with(OVERLAY_IDENTIFIERS))
            .collect();
        let names: Vec<&str> = overlays
            .iter()
            .map(|k| &k.path[OVERLAY_IDENTIFIERS.len() + 1..])
            .collect();
        assert_eq!(
            names,
            [
                "  koopagit1Conflict",
                "  koopagit2Modified",
                "  koopagit3Deleted",
                "  koopagit4ReadOnly",
                "  koopagit5Locked",
                "  koopagit6Added",
                "  koopagit7Normal",
                "  koopagit8Ignored",
                "  koopagit9Unversioned",
            ]
        );
        for (k, clsid) in overlays.iter().zip(OVERLAY_CLSIDS) {
            assert_eq!(default_of(k), Some(clsid_string(clsid).as_str()));
        }
    }

    #[test]
    fn approved_lists_all_ten_classes() {
        let keys = register_keys(Scope::Machine, DLL);
        let approved = find(&keys, APPROVED);
        assert_eq!(approved.values.len(), 10);
        assert!(approved.values.contains(&(
            clsid_string(CONTEXT_MENU_CLSID),
            "KoopaGit context menu".to_owned()
        )));
    }

    #[test]
    fn unregister_removes_everything_and_no_shared_parent() {
        for scope in [Scope::Machine, Scope::User] {
            let removals = unregister_keys(scope);
            let trees: Vec<&str> = removals
                .iter()
                .filter_map(|r| match r {
                    Removal::Tree { path, .. } => Some(path.as_str()),
                    Removal::Value { .. } => None,
                })
                .collect();
            for key in register_keys(scope, DLL) {
                if key.path == APPROVED {
                    for (name, _) in &key.values {
                        assert!(
                            removals.iter().any(|r| matches!(r,
                            Removal::Value { path, name: n, .. } if path == APPROVED && n == name))
                        );
                    }
                } else {
                    assert!(
                        trees
                            .iter()
                            .any(|t| key.path == *t || key.path.starts_with(&format!("{t}\\"))),
                        "{} is not removed",
                        key.path
                    );
                }
            }
            for shared in [
                OVERLAY_IDENTIFIERS,
                APPROVED,
                "Software\\Classes\\CLSID",
                "Software\\Classes\\*\\shellex\\ContextMenuHandlers",
            ] {
                assert!(!trees.contains(&shared));
            }
            assert!(trees.iter().all(|t| !t.ends_with("ContextMenuHandlers")
                && !t.ends_with("ShellIconOverlayIdentifiers")
                && !t.ends_with("Approved")));
        }
    }
}
