# KoopaGit for Nautilus (GNOME Files)

A nautilus-python 4.x extension providing a context menu and status emblems
modelled on TortoiseGit's. It is deliberately thin: it shells out to
`koopagit-shell` for menus and statuses, and `koopagit-shell invoke` starts
`koopagit-proc` detached.

## Install

```sh
cargo install --path crates/koopagit-shell   # koopagit-shell
cargo install --path crates/koopagit-proc    # koopagit-proc (dialogs)
cargo install --path crates/koopagit-merge   # koopagit-merge (KoopaGitMerge)
cargo install --path crates/koopagit-askpass # koopagit-askpass (credential prompt)
sudo apt install python3-nautilus            # or: dnf install nautilus-python
./integrations/nautilus/install.sh
nautilus -q
```

`koopagit-proc` and `koopagit-merge` must sit next to `koopagit-shell` or be
found via `KOOPAGIT_PROC` / `KOOPAGIT_MERGE`. `koopagit-askpass` must sit next to
`koopagit-proc` (or be named by `KOOPAGIT_ASKPASS`) for git to ask for credentials. Set `KOOPAGIT_SHELL` if the helper is not on Nautilus's PATH.

## Refresh after a command

When a KoopaGit command that changes a working tree ends, `koopagit-proc` emits
the D-Bus signal `dev.koopagit.Shell.StatusChanged` on the session bus, and the
extension asks Nautilus for the emblems of that working tree again.

## Tests

The script has standard-library unit tests that stub Nautilus and GLib. Run
them from the repository root:

```sh
python3 -m unittest discover -s integrations/nautilus
```

## Differences from Explorer

See `docs/divergences.md`: Nautilus shows emblems (several may stack, we add
one) instead of overlay icons, has no menu separators, and the top-level vs
"KoopaGit" submenu split follows the same `ContextMenuEntries` setting. Shift and Ctrl are read from GTK's keyboard
state when the menu opens and when an entry is clicked; where GTK cannot report
them, the menu always shows the Shift-only entries.
