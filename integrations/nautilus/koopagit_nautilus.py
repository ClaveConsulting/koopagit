"""koopagit Nautilus extension (nautilus-python 4.x).

Thin by design: every decision is made by the `koopagit-shell` helper.
- Context menus come from `koopagit-shell menu ... ` (JSON).
- Emblems come from `koopagit-shell status <paths...>`.
- Clicking an item runs `koopagit-shell invoke <invoke...>`, which starts the
  launcher detached, so a crash or hang never affects Nautilus.
"""

import json
import os
import shutil
import subprocess
import time
from urllib.parse import unquote_to_bytes, urlparse

from gi.repository import GObject, Nautilus

HELPER = os.environ.get("KOOPAGIT_SHELL") or shutil.which("koopagit-shell") or "koopagit-shell"
TIMEOUT = 5  # seconds; never block the file manager for long
STATUS_TTL = 2.0  # seconds a directory's status listing is reused

# Overlay ids printed by `koopagit-shell status` -> installed emblem icon names.
EMBLEMS = {
    "conflict": "emblem-koopagit-conflict",
    "modified": "emblem-koopagit-modified",
    "deleted": "emblem-koopagit-deleted",
    "readonly": "emblem-koopagit-readonly",
    "locked": "emblem-koopagit-locked",
    "added": "emblem-koopagit-added",
    "normal": "emblem-koopagit-normal",
    "ignored": "emblem-koopagit-ignored",
    "unversioned": "emblem-koopagit-unversioned",
}


def _local_path(file_info):
    uri = file_info.get_uri()
    if not uri.startswith("file://"):
        return None
    # Bytes, then the file-system decoding: a name that is not UTF-8 keeps its
    # bytes (as surrogate escapes), like the names os.listdir returns.
    return os.fsdecode(unquote_to_bytes(urlparse(uri).path))


def _run(args, binary=False):
    try:
        out = subprocess.run(
            [HELPER] + args,
            capture_output=True,
            text=not binary,
            timeout=TIMEOUT,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if out.returncode != 0:
        return None
    return out.stdout


def _invoke(args):
    try:
        subprocess.Popen(
            [HELPER, "invoke"] + list(args),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError:
        pass


def _activate(args):
    """The "activate" handler of a menu item: runs the helper's invoke command."""
    return lambda _item: _invoke(args)


class KoopaGitExtension(GObject.GObject, Nautilus.MenuProvider, Nautilus.InfoProvider):
    def __init__(self):
        super().__init__()
        # directory -> (timestamp, {path: overlay id})
        self._status_cache = {}

    # ---- emblems -----------------------------------------------------------

    def _dir_status(self, directory):
        cached = self._status_cache.get(directory)
        now = time.monotonic()
        if cached and now - cached[0] < STATUS_TTL:
            return cached[1]
        try:
            names = os.listdir(directory)
        except OSError:
            names = []
        paths = [os.path.join(directory, n) for n in names if n != ".git"]
        result = {}
        if paths:
            # NUL-terminated `<id>\t<path>` records with the path's raw bytes.
            out = _run(["status"] + paths, binary=True) or b""
            for record in out.split(b"\0"):
                if not record:
                    continue
                overlay, _, path = record.partition(b"\t")
                result[os.fsdecode(path)] = overlay.decode("ascii", "replace")
        self._status_cache[directory] = (now, result)
        return result

    def update_file_info(self, file):
        path = _local_path(file)
        if not path:
            return
        overlay = self._dir_status(os.path.dirname(path)).get(path)
        emblem = EMBLEMS.get(overlay or "")
        if emblem:
            file.add_emblem(emblem)

    # ---- context menu ------------------------------------------------------

    def _build_items(self, nodes, prefix):
        items = []
        for i, node in enumerate(nodes):
            kind = node.get("kind")
            if kind == "separator":
                # Nautilus menus have no separators; group boundaries are implicit.
                continue
            name = f"KoopaGit::{prefix}_{i}"
            item = Nautilus.MenuItem(name=name, label=node.get("label", ""), tip=node.get("help", ""))
            if kind == "submenu":
                sub = Nautilus.Menu()
                for child in self._build_items(node.get("children", []), f"{prefix}_{i}"):
                    sub.append_item(child)
                item.set_submenu(sub)
            else:
                item.connect("activate", _activate(node.get("invoke", [])))
            items.append(item)
        return items

    def _menu(self, args):
        out = _run(["menu"] + args)
        if not out:
            return []
        try:
            menu = json.loads(out)
        except ValueError:
            return []
        items = self._build_items(menu.get("top", []), "top")
        sub = menu.get("submenu", {})
        children = self._build_items(sub.get("children", []), "sub")
        if children:
            root = Nautilus.MenuItem(name="KoopaGit::submenu", label=sub.get("label", "KoopaGit"))
            submenu = Nautilus.Menu()
            for child in children:
                submenu.append_item(child)
            root.set_submenu(submenu)
            items.append(root)
        return items

    def get_file_items(self, files):
        paths = [p for p in (_local_path(f) for f in files) if p]
        if not paths or len(paths) != len(files):
            return []
        return self._menu(["--"] + paths)

    def get_background_items(self, folder):
        path = _local_path(folder)
        if not path:
            return []
        return self._menu(["--background", path])
