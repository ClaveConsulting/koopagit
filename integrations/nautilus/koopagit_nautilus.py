"""koopagit Nautilus extension (nautilus-python 4.x).

Thin by design: every decision is made by the `koopagit-shell` helper.
- Context menus come from `koopagit-shell menu --stdin` (selected paths on
  standard input) and `koopagit-shell menu --background <dir>` (JSON).
- Emblems come from `koopagit-shell status --stdin`, run once per folder on a
  worker thread, so a slow helper never blocks Nautilus's main thread.
- Clicking an item runs `koopagit-shell invoke <invoke...>`, which starts the
  launcher detached, so a crash or hang never affects Nautilus.
- Nautilus's menu API carries no key state, so Shift and Ctrl are read from
  GDK 4 (Nautilus 43+ runs GTK 4 in this process): Shift when the menu opens
  shows the Shift-only entries (`--extended`), and the keys held at the click
  pick `ctrlInvoke` / `shiftInvoke` over `invoke`. Where GDK cannot tell, the
  menu is always extended (as upstream's Windows 11 menu) and a click runs
  `invoke`.
- When a KoopaGit command that changes a working tree ends, the launcher emits
  the D-Bus signal `dev.koopagit.Shell.StatusChanged` (object path
  `/dev/koopagit/Shell`, body `(ay)`: the working tree's root as raw bytes) on
  the session bus. The extension drops the listings of that working tree and
  asks Nautilus to request the emblems of the files it showed again.
"""

import collections
import concurrent.futures
import json
import os
import shutil
import subprocess
import time
from urllib.parse import unquote_to_bytes, urlparse

import gi
from gi.repository import Gio, GLib, GObject, Nautilus

try:
    gi.require_version("Gdk", "4.0")
    from gi.repository import Gdk
except (ImportError, ValueError):
    Gdk = None

HELPER = os.environ.get("KOOPAGIT_SHELL") or shutil.which("koopagit-shell") or "koopagit-shell"
MENU_TIMEOUT = 5  # seconds; the menu runs on the main thread
STATUS_TIMEOUT = 10  # seconds; status runs in the background
STATUS_TTL = 2.0  # seconds a successful listing is reused, from when the helper returned
FAILURE_TTL = 30.0  # seconds a failed or timed-out listing is reused
CACHE_SIZE = 256  # most folders kept in the status cache

# The launcher's signal after a command that changed a working tree.
SIGNAL_INTERFACE = "dev.koopagit.Shell"
SIGNAL_MEMBER = "StatusChanged"
SIGNAL_PATH = "/dev/koopagit/Shell"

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


def _run(args, data=None, *, timeout):
    """Runs the helper and returns its output bytes, or None on failure.

    `data` goes to the helper's standard input; without it, standard input is
    /dev/null, so the helper never reads Nautilus's own.
    """
    stdin = {"input": data} if data is not None else {"stdin": subprocess.DEVNULL}
    try:
        out = subprocess.run(
            [HELPER] + list(args),
            capture_output=True,
            timeout=timeout,
            check=False,
            **stdin,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if out.returncode != 0:
        return None
    return out.stdout


def _path_list(paths):
    """Paths as the helper reads them with --stdin: raw bytes, each NUL-terminated."""
    return b"".join(os.fsencode(p) + b"\0" for p in paths)


class _StatusCache:
    """directory -> (expires, {path: overlay id}), bounded in time and size."""

    def __init__(self, clock=time.monotonic):
        self._clock = clock
        self._entries = collections.OrderedDict()

    def get(self, directory):
        """The listing while it has not expired, else None."""
        entry = self._entries.get(directory)
        if entry is None or entry[0] <= self._clock():
            return None
        self._entries.move_to_end(directory)
        return entry[1]

    def put(self, directory, ok, listing):
        """Stores a listing stamped now, which is when the helper returned."""
        now = self._clock()
        expires = now + (STATUS_TTL if ok else FAILURE_TTL)
        self._entries[directory] = (expires, listing if ok else {})
        self._entries.move_to_end(directory)
        for stale in [d for d, (exp, _) in self._entries.items() if exp <= now]:
            del self._entries[stale]
        while len(self._entries) > CACHE_SIZE:
            self._entries.popitem(last=False)

    def directories(self):
        """The folders with an entry, expired or not."""
        return list(self._entries)

    def drop(self, directory):
        """Forgets the listing of `directory`, so the next lookup misses."""
        self._entries.pop(directory, None)


def _roots(root):
    """The root as sent and its resolved form, so /tmp and /private/tmp both match."""
    root = root.rstrip(os.sep) or os.sep
    resolved = os.path.realpath(root)
    return [root] if resolved == root else [root, resolved]


def _affected(directory, roots):
    """Whether the listing of `directory` can change when the working tree at one
    of `roots` changes: the root, a folder under it, or the root's parent, which
    lists the root folder itself."""
    return any(
        directory == root
        or directory.startswith(root + os.sep)
        or directory == os.path.dirname(root)
        for root in roots
    )


def _fetch_status(directory):
    """(ok, {path: overlay id}) for the entries of `directory`.

    Runs on a worker thread: it never touches a Nautilus or GObject object.
    """
    try:
        names = os.listdir(directory)
    except OSError:
        return False, {}
    paths = [os.path.join(directory, n) for n in names if n != ".git"]
    if not paths:
        return True, {}
    out = _run(["status", "--stdin"], _path_list(paths), timeout=STATUS_TIMEOUT)
    if out is None:
        return False, {}
    result = {}
    # NUL-terminated `<id>\t<path>` records with the path's raw bytes.
    for record in out.split(b"\0"):
        if not record:
            continue
        overlay, _, path = record.partition(b"\t")
        result[os.fsdecode(path)] = overlay.decode("ascii", "replace")
    return True, result


def _add_emblem(file, overlay):
    emblem = EMBLEMS.get(overlay or "")
    if emblem:
        file.add_emblem(emblem)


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


def _keys():
    """(shift, ctrl) held now, or None when GDK cannot report the keyboard."""
    if Gdk is None:
        return None
    try:
        display = Gdk.Display.get_default()
        seat = display.get_default_seat() if display is not None else None
        keyboard = seat.get_keyboard() if seat is not None else None
        if keyboard is None:
            return None
        state = keyboard.get_modifier_state()
        return (
            bool(state & Gdk.ModifierType.SHIFT_MASK),
            bool(state & Gdk.ModifierType.CONTROL_MASK),
        )
    except Exception:  # noqa: BLE001 - any failure means "unknown"
        return None


def _extended_args():
    """`--extended` when Shift is held, or always when the keys are unknown."""
    keys = _keys()
    return ["--extended"] if keys is None or keys[0] else []


def _choose_invoke(node, keys):
    """The invoke array of `node` for the keys held at the click: Ctrl first,
    then Shift, else the default."""
    if keys is not None:
        shift, ctrl = keys
        if ctrl and "ctrlInvoke" in node:
            return node["ctrlInvoke"]
        if shift and "shiftInvoke" in node:
            return node["shiftInvoke"]
    return node.get("invoke", [])


def _activate(node):
    """The "activate" handler of a menu item: runs the helper's invoke command
    chosen by the keys held at the click."""
    return lambda _item: _invoke(_choose_invoke(node, _keys()))


class KoopaGitExtension(GObject.GObject, Nautilus.MenuProvider, Nautilus.InfoProvider):
    def __init__(self):
        super().__init__()
        self._cache = _StatusCache()
        # directory -> [(provider, handle, closure, file, path)] waiting for its listing.
        # A folder in here has a request in flight, so it is never submitted twice.
        self._pending = {}
        self._executor = concurrent.futures.ThreadPoolExecutor(max_workers=2)
        # directory -> {path} Nautilus asked about, least recently asked first.
        self._asked = collections.OrderedDict()
        # Folders whose pending listing was taken before the launcher's signal.
        self._stale = set()
        try:
            self._bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
            self._bus.signal_subscribe(
                None,
                SIGNAL_INTERFACE,
                SIGNAL_MEMBER,
                SIGNAL_PATH,
                None,
                Gio.DBusSignalFlags.NONE,
                self._on_status_changed,
            )
        except GLib.Error:
            self._bus = None  # no session bus: emblems refresh only when Nautilus asks

    # ---- emblems -----------------------------------------------------------

    def update_file_info_full(self, provider, handle, closure, file):
        path = _local_path(file)
        if not path or ".git" in path.split(os.sep):
            return Nautilus.OperationResult.COMPLETE
        directory = os.path.dirname(path)
        self._remember(directory, path)
        listing = self._cache.get(directory)
        if listing is not None:
            _add_emblem(file, listing.get(path))
            return Nautilus.OperationResult.COMPLETE
        waiters = self._pending.get(directory)
        if waiters is None:
            waiters = self._pending[directory] = []
            self._executor.submit(self._fetch_in_background, directory)
        waiters.append((provider, handle, closure, file, path))
        return Nautilus.OperationResult.IN_PROGRESS

    def cancel_update(self, provider, handle):
        # A list that becomes empty stays: its request still runs and fills the cache.
        for waiters in self._pending.values():
            waiters[:] = [w for w in waiters if w[1] != handle]

    def _fetch_in_background(self, directory):
        try:
            ok, listing = _fetch_status(directory)
        except Exception:  # noqa: BLE001 - never leave a waiter pending
            ok, listing = False, {}
        GLib.idle_add(self._finish_fetch, directory, ok, listing)

    def _finish_fetch(self, directory, ok, listing):
        """Main thread: caches the listing and completes every waiting file.

        A listing taken before the launcher's signal is not cached, and its files
        are invalidated, so Nautilus asks again and gets a fresh listing.
        """
        stale = directory in self._stale
        self._stale.discard(directory)
        if not stale:
            self._cache.put(directory, ok, listing)
        listing = listing if ok else {}
        waiters = self._pending.pop(directory, [])
        for provider, handle, closure, file, path in waiters:
            _add_emblem(file, listing.get(path))
            Nautilus.info_provider_update_complete_invoke(
                closure, provider, handle, Nautilus.OperationResult.COMPLETE
            )
        if stale:
            for waiter in waiters:
                waiter[3].invalidate_extension_info()
        return False

    def _remember(self, directory, path):
        """Records that Nautilus asked about `path`, bounded like the status cache."""
        paths = self._asked.get(directory)
        if paths is None:
            paths = self._asked[directory] = set()
        paths.add(path)
        self._asked.move_to_end(directory)
        while len(self._asked) > CACHE_SIZE:
            self._asked.popitem(last=False)

    def _on_status_changed(self, _connection, _sender, _path, _interface, _signal, params, *_):
        """Main thread: the launcher's signal, with the working tree's root as bytes."""
        try:
            raw = bytes(params.get_child_value(0).get_data_as_bytes().get_data())
        except (AttributeError, TypeError, ValueError):
            return
        if raw:
            self.refresh(os.fsdecode(raw))

    def refresh(self, root):
        """Drops the listings `root` affects and makes Nautilus ask again for the
        emblems of the files it showed there."""
        roots = _roots(root)
        for directory in self._cache.directories():
            if _affected(directory, roots):
                self._cache.drop(directory)
        self._stale.update(d for d in self._pending if _affected(d, roots))
        # Copies: an invalidated file may be asked about again at once.
        for directory, paths in list(self._asked.items()):
            if not _affected(directory, roots):
                continue
            for path in list(paths):
                file = Nautilus.FileInfo.lookup_for_uri(Gio.File.new_for_path(path).get_uri())
                if file is not None:
                    file.invalidate_extension_info()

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
                item.connect("activate", _activate(node))
            items.append(item)
        return items

    def _menu(self, args, data=None):
        out = _run(["menu"] + args, data, timeout=MENU_TIMEOUT)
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
        return self._menu(_extended_args() + ["--stdin"], _path_list(paths))

    def get_background_items(self, folder):
        path = _local_path(folder)
        if not path:
            return []
        return self._menu(_extended_args() + ["--background", path])
