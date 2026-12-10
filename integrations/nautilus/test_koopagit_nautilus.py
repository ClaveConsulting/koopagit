"""Unit tests for koopagit_nautilus.py, with Nautilus and GLib stubbed.

Run: python3 -m unittest discover -s integrations/nautilus
"""

import json
import os
import sys
import tempfile
import types
import unittest
from typing import ClassVar
from urllib.parse import quote

# ---- stub gi modules, installed before the script is imported ---------------


class _Recorder:
    """What the stubs saw: idle callbacks and completed operations."""

    def __init__(self):
        self.reset()

    def reset(self):
        self.idle = []
        self.completed = []


REC = _Recorder()


class _OperationResult:
    COMPLETE = "complete"
    FAILED = "failed"
    IN_PROGRESS = "in-progress"


class _MenuItem:
    def __init__(self, name="", label="", tip=""):
        self.name = name
        self.label = label
        self.tip = tip
        self.submenu = None
        self.connections = []

    def connect(self, signal, callback):
        self.connections.append((signal, callback))

    def set_submenu(self, submenu):
        self.submenu = submenu


class _Menu:
    def __init__(self):
        self.items = []

    def append_item(self, item):
        self.items.append(item)


def _complete(closure, provider, handle, result):
    REC.completed.append((closure, provider, handle, result))


def _idle_add(fn, *args):
    REC.idle.append((fn, args))
    return len(REC.idle)


class _ModifierType:
    SHIFT_MASK = 1
    CONTROL_MASK = 4


class _GdkState:
    """The keyboard the stub GDK reports: its modifier bits, or no display."""

    def __init__(self):
        self.reset()

    def reset(self):
        self.modifiers = 0
        self.display = True


GDK = _GdkState()
_keyboard = types.SimpleNamespace(get_modifier_state=lambda: GDK.modifiers)
_seat = types.SimpleNamespace(get_keyboard=lambda: _keyboard)
_display = types.SimpleNamespace(get_default_seat=lambda: _seat)
_Gdk = types.SimpleNamespace(
    ModifierType=_ModifierType,
    Display=types.SimpleNamespace(get_default=lambda: _display if GDK.display else None),
)

_gi = types.ModuleType("gi")
_gi.require_version = lambda _name, _version: None
_repo = types.ModuleType("gi.repository")
_repo.Gdk = _Gdk
_repo.GObject = types.SimpleNamespace(GObject=type("GObject", (), {}))
_repo.GLib = types.SimpleNamespace(idle_add=_idle_add)
_repo.Nautilus = types.SimpleNamespace(
    MenuProvider=type("MenuProvider", (), {}),
    InfoProvider=type("InfoProvider", (), {}),
    OperationResult=_OperationResult,
    info_provider_update_complete_invoke=_complete,
    MenuItem=_MenuItem,
    Menu=_Menu,
)
_gi.repository = _repo
sys.modules["gi"] = _gi
sys.modules["gi.repository"] = _repo

import koopagit_nautilus as kn

COMPLETE = _OperationResult.COMPLETE
IN_PROGRESS = _OperationResult.IN_PROGRESS


# ---- helpers ----------------------------------------------------------------


class FakeClock:
    def __init__(self, now=1000.0):
        self.now = now

    def __call__(self):
        return self.now


class FakeExecutor:
    def __init__(self):
        self.jobs = []

    def submit(self, fn, *args):
        self.jobs.append((fn, args))

    def run_all(self):
        jobs, self.jobs = self.jobs, []
        for fn, args in jobs:
            fn(*args)


class FakeFile:
    def __init__(self, path):
        self.uri = "file://" + quote(os.fsencode(path))
        self.emblems = []

    def get_uri(self):
        return self.uri

    def add_emblem(self, emblem):
        self.emblems.append(emblem)


class HelperStub:
    """Stands in for `_run`: records calls and answers from a callback."""

    def __init__(self, answer):
        self.calls = []
        self.answer = answer

    def __call__(self, args, data=None, *, timeout):
        self.calls.append((args, data, timeout))
        return self.answer(args, data)


def status_answer(statuses):
    """A `status --stdin` answer: the overlay id for each path, else none."""

    def answer(_args, data):
        paths = [p for p in data.split(b"\0") if p]
        return b"".join(statuses.get(p, b"none") + b"\t" + p + b"\0" for p in paths)

    return answer


def run_idle():
    calls, REC.idle = REC.idle, []
    for fn, args in calls:
        assert fn(*args) is False


class Base(unittest.TestCase):
    def setUp(self):
        REC.reset()
        GDK.reset()
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = self.tmp.name
        self.clock = FakeClock()
        self.ext = kn.KoopaGitExtension()
        self.ext._cache = kn._StatusCache(clock=self.clock)
        self.ext._executor = FakeExecutor()
        self.real_run = kn._run

    def tearDown(self):
        kn._run = self.real_run
        self.tmp.cleanup()

    def touch(self, name):
        path = os.path.join(self.dir, name)
        with open(path, "w"):
            pass
        return path

    def request(self, file, handle):
        return self.ext.update_file_info_full(self.ext, handle, f"closure-{handle}", file)


# ---- the cache --------------------------------------------------------------


class StatusCacheTest(unittest.TestCase):
    def setUp(self):
        self.clock = FakeClock()
        self.cache = kn._StatusCache(clock=self.clock)

    def test_success_expires_after_status_ttl(self):
        self.cache.put("/d", True, {"/d/a": "modified"})
        self.clock.now += kn.STATUS_TTL - 0.01
        self.assertEqual(self.cache.get("/d"), {"/d/a": "modified"})
        self.clock.now += 0.02
        self.assertIsNone(self.cache.get("/d"))

    def test_failure_expires_after_failure_ttl(self):
        self.cache.put("/d", False, {"/d/a": "modified"})
        self.clock.now += kn.FAILURE_TTL - 0.01
        self.assertEqual(self.cache.get("/d"), {})
        self.clock.now += 0.02
        self.assertIsNone(self.cache.get("/d"))

    def test_put_drops_expired_entries(self):
        self.cache.put("/old", True, {})
        self.clock.now += kn.STATUS_TTL + 1
        self.cache.put("/new", True, {})
        self.assertEqual(list(self.cache._entries), ["/new"])

    def test_size_is_capped_and_least_recently_used_goes_first(self):
        for i in range(kn.CACHE_SIZE):
            self.cache.put(f"/d{i}", True, {})
        self.assertIsNotNone(self.cache.get("/d0"))  # now most recently used
        self.cache.put("/extra", True, {})
        self.assertEqual(len(self.cache._entries), kn.CACHE_SIZE)
        self.assertIsNotNone(self.cache.get("/d0"))
        self.assertIsNone(self.cache.get("/d1"))
        for i in range(kn.CACHE_SIZE * 2):
            self.cache.put(f"/more{i}", True, {})
            self.assertLessEqual(len(self.cache._entries), kn.CACHE_SIZE)


# ---- emblems in the background ----------------------------------------------


class EmblemTest(Base):
    def test_entry_is_stamped_when_the_helper_returns(self):
        a = self.touch("a")
        b = self.touch("b")

        def slow(args, data):
            self.clock.now += kn.STATUS_TTL * 3
            return status_answer({os.fsencode(a): b"modified"})(args, data)

        kn._run = helper = HelperStub(slow)
        self.assertEqual(self.request(FakeFile(a), 1), IN_PROGRESS)
        self.ext._executor.run_all()
        run_idle()
        # Right after the slow fetch, the next file of the folder is a hit.
        fb = FakeFile(b)
        self.assertEqual(self.request(fb, 2), COMPLETE)
        self.assertEqual(fb.emblems, [])
        self.assertEqual(len(helper.calls), 1)

    def test_one_request_per_folder_completes_every_waiter(self):
        a = self.touch("a")
        b = self.touch("b")
        kn._run = helper = HelperStub(
            status_answer({os.fsencode(a): b"modified", os.fsencode(b): b"added"})
        )
        fa, fb = FakeFile(a), FakeFile(b)
        self.assertEqual(self.request(fa, 1), IN_PROGRESS)
        self.assertEqual(self.request(fb, 2), IN_PROGRESS)
        self.assertEqual(len(self.ext._executor.jobs), 1)
        self.ext._executor.run_all()
        self.assertEqual(fa.emblems, [])  # nothing touched off the main thread
        self.assertEqual(REC.completed, [])
        run_idle()
        self.assertEqual(len(helper.calls), 1)
        self.assertEqual(fa.emblems, ["emblem-koopagit-modified"])
        self.assertEqual(fb.emblems, ["emblem-koopagit-added"])
        self.assertEqual(
            sorted(REC.completed),
            [("closure-1", self.ext, 1, COMPLETE), ("closure-2", self.ext, 2, COMPLETE)],
        )
        # The listing is cached now.
        fa2 = FakeFile(a)
        self.assertEqual(self.request(fa2, 3), COMPLETE)
        self.assertEqual(fa2.emblems, ["emblem-koopagit-modified"])
        self.assertEqual(len(helper.calls), 1)

    def test_cancelled_waiter_is_not_completed(self):
        a = self.touch("a")
        b = self.touch("b")
        kn._run = HelperStub(status_answer({}))
        fa, fb = FakeFile(a), FakeFile(b)
        self.request(fa, 1)
        self.request(fb, 2)
        self.ext.cancel_update(self.ext, 1)
        self.ext._executor.run_all()
        run_idle()
        self.assertEqual(REC.completed, [("closure-2", self.ext, 2, COMPLETE)])
        self.assertEqual(fa.emblems, [])
        self.assertEqual(fb.emblems, [])

    def test_all_cancelled_folder_is_not_submitted_twice(self):
        a = self.touch("a")
        kn._run = helper = HelperStub(status_answer({os.fsencode(a): b"modified"}))
        self.request(FakeFile(a), 1)
        self.ext.cancel_update(self.ext, 1)
        fa = FakeFile(a)
        self.assertEqual(self.request(fa, 2), IN_PROGRESS)
        self.assertEqual(len(self.ext._executor.jobs), 1)
        self.ext._executor.run_all()
        run_idle()
        self.assertEqual(len(helper.calls), 1)
        self.assertEqual(REC.completed, [("closure-2", self.ext, 2, COMPLETE)])
        self.assertEqual(fa.emblems, ["emblem-koopagit-modified"])

    def test_failed_helper_completes_every_waiter_without_emblem(self):
        a = self.touch("a")
        b = self.touch("b")
        kn._run = helper = HelperStub(lambda _args, _data: None)
        fa, fb = FakeFile(a), FakeFile(b)
        self.request(fa, 1)
        self.request(fb, 2)
        self.ext._executor.run_all()
        run_idle()
        self.assertEqual(len(REC.completed), 2)
        self.assertTrue(all(c[3] == COMPLETE for c in REC.completed))
        self.assertEqual(fa.emblems + fb.emblems, [])
        # The failure is cached for FAILURE_TTL.
        self.clock.now += kn.FAILURE_TTL - 1
        self.assertEqual(self.request(FakeFile(a), 3), COMPLETE)
        self.assertEqual(len(helper.calls), 1)
        self.clock.now += 2
        self.assertEqual(self.request(FakeFile(a), 4), IN_PROGRESS)

    def test_worker_exception_completes_every_waiter(self):
        a = self.touch("a")

        def boom(_args, _data):
            raise RuntimeError("boom")

        kn._run = HelperStub(boom)
        fa = FakeFile(a)
        self.request(fa, 1)
        self.ext._executor.run_all()
        run_idle()
        self.assertEqual(REC.completed, [("closure-1", self.ext, 1, COMPLETE)])
        self.assertEqual(fa.emblems, [])

    def test_git_dir_and_remote_files_get_nothing(self):
        kn._run = helper = HelperStub(status_answer({}))
        inside = FakeFile(os.path.join(self.dir, ".git", "config"))
        self.assertEqual(self.request(inside, 1), COMPLETE)
        remote = FakeFile("/x")
        remote.uri = "sftp://host/x"
        self.assertEqual(self.request(remote, 2), COMPLETE)
        self.assertEqual(self.ext._executor.jobs, [])
        self.assertEqual(helper.calls, [])


# ---- the helper's input -----------------------------------------------------


class HelperInputTest(Base):
    def test_status_gets_nul_terminated_paths_on_stdin(self):
        names = [b"plain", b"new\nline"]
        try:
            open(os.path.join(os.fsencode(self.dir), b"caf\xe9"), "w").close()
            names.append(b"caf\xe9")
        except OSError:
            pass  # this file system refuses a name that is not UTF-8
        for n in names[:2]:
            open(os.path.join(os.fsencode(self.dir), n), "w").close()
        os.mkdir(os.path.join(self.dir, ".git"))
        wanted = {os.path.join(os.fsencode(self.dir), n): b"modified" for n in names}
        kn._run = helper = HelperStub(status_answer(wanted))
        ok, listing = kn._fetch_status(self.dir)
        self.assertTrue(ok)
        [(args, data, timeout)] = helper.calls
        self.assertEqual(args, ["status", "--stdin"])
        self.assertEqual(timeout, kn.STATUS_TIMEOUT)
        self.assertTrue(data.endswith(b"\0"))
        self.assertEqual(sorted(data[:-1].split(b"\0")), sorted(wanted))
        self.assertEqual(
            listing, {os.fsdecode(p): "modified" for p in wanted}
        )

    def test_empty_folder_runs_no_helper(self):
        kn._run = helper = HelperStub(status_answer({}))
        self.assertEqual(kn._fetch_status(self.dir), (True, {}))
        self.assertEqual(helper.calls, [])

    def test_folder_that_cannot_be_listed_fails(self):
        kn._run = HelperStub(status_answer({}))
        self.assertEqual(kn._fetch_status(os.path.join(self.dir, "missing")), (False, {}))

    def test_file_menu_sends_selection_on_stdin(self):
        a = self.touch("a")
        b = self.touch("new\nline")
        menu = b'{"top":[{"kind":"item","label":"Commit","invoke":["launch"]}],' \
               b'"submenu":{"label":"KoopaGit","children":[]}}'
        kn._run = helper = HelperStub(lambda _args, _data: menu)
        items = self.ext.get_file_items([FakeFile(a), FakeFile(b)])
        [(args, data, timeout)] = helper.calls
        self.assertEqual(args, ["menu", "--stdin"])
        self.assertEqual(data, os.fsencode(a) + b"\0" + os.fsencode(b) + b"\0")
        self.assertEqual(timeout, kn.MENU_TIMEOUT)
        self.assertEqual([i.label for i in items], ["Commit"])

    def test_background_menu_keeps_its_argument(self):
        kn._run = helper = HelperStub(lambda _args, _data: b'{"top":[]}')
        self.ext.get_background_items(FakeFile(self.dir))
        self.assertEqual(helper.calls, [(["menu", "--background", self.dir], None, kn.MENU_TIMEOUT)])


# ---- local paths ------------------------------------------------------------


def uri_file(uri):
    file = FakeFile("/")
    file.uri = uri
    return file


class LocalPathTest(unittest.TestCase):
    def test_file_uri_gives_the_path(self):
        self.assertEqual(kn._local_path(uri_file("file:///home/me/a%20b.txt")), "/home/me/a b.txt")

    def test_other_schemes_give_none(self):
        self.assertIsNone(kn._local_path(uri_file("sftp://host/home/me/a.txt")))

    def test_a_byte_that_is_not_utf8_keeps_its_bytes(self):
        path = kn._local_path(uri_file("file:///tmp/bad%FFname"))
        self.assertEqual(path, os.fsdecode(b"/tmp/bad\xffname"))


# ---- the menu ---------------------------------------------------------------


class MenuTest(Base):
    MENU = (
        b'{"top": [{"kind": "item", "label": "Commit", "invoke": ["commit", "/r"]},'
        b' {"kind": "separator"}],'
        b' "submenu": {"label": "KoopaGit", "children": ['
        b'{"kind": "item", "label": "Log", "invoke": ["log", "/r"]},'
        b'{"kind": "separator"},'
        b'{"kind": "submenu", "label": "More", "children": ['
        b'{"kind": "item", "label": "Diff", "invoke": ["diff", "/r"]}]}]}}'
    )

    def answer(self, out):
        kn._run = HelperStub(lambda _args, _data: out)

    def test_menu_has_the_top_items_and_one_submenu(self):
        self.answer(self.MENU)
        items = self.ext._menu(["--background", "/r"])
        self.assertEqual([i.label for i in items], ["Commit", "KoopaGit"])
        root = items[1]
        self.assertEqual(root.name, "KoopaGit::submenu")
        # The separator is skipped; the nested submenu keeps its children.
        self.assertEqual([i.label for i in root.submenu.items], ["Log", "More"])
        self.assertEqual([i.label for i in root.submenu.items[1].submenu.items], ["Diff"])

    def test_items_get_unique_names_and_an_activate_handler(self):
        self.answer(self.MENU)
        items = self.ext._menu(["--background", "/r"])
        self.assertEqual(items[0].name, "KoopaGit::top_0")
        self.assertEqual([signal for signal, _ in items[0].connections], ["activate"])
        real_invoke = kn._invoke
        calls = []
        kn._invoke = calls.append
        try:
            items[0].connections[0][1](items[0])
        finally:
            kn._invoke = real_invoke
        self.assertEqual(calls, [["commit", "/r"]])

    def test_text_that_is_not_json_gives_an_empty_menu(self):
        self.answer(b"not json at all")
        self.assertEqual(self.ext._menu(["--background", "/r"]), [])

    def test_a_failing_helper_gives_an_empty_menu(self):
        self.answer(None)
        self.assertEqual(self.ext._menu(["--background", "/r"]), [])

    def test_background_and_file_items_ask_for_a_menu(self):
        self.answer(self.MENU)
        self.assertEqual(len(self.ext.get_background_items(FakeFile("/r"))), 2)
        self.assertEqual(len(self.ext.get_file_items([FakeFile("/r/a")])), 2)
        self.assertEqual(self.ext.get_file_items([uri_file("sftp://h/a")]), [])


class KeysTest(Base):
    NODE: ClassVar[dict] = {
        "kind": "item",
        "label": "Diff later",
        "invoke": ["remember-diff", "/r/a"],
        "shiftInvoke": ["shift"],
        "ctrlInvoke": ["forget-diff"],
    }

    def tearDown(self):
        kn.Gdk = _Gdk
        super().tearDown()

    def menu_args(self, files=None):
        kn._run = helper = HelperStub(lambda _args, _data: b'{"top":[]}')
        if files is None:
            self.ext.get_background_items(FakeFile(self.dir))
        else:
            self.ext.get_file_items(files)
        [(args, _data, _timeout)] = helper.calls
        return args

    def clicked(self, node):
        """The invoke array a click on `node` runs, with the stub's keys held now."""
        kn._run = HelperStub(
            lambda _a, _d: json.dumps({"top": [node], "submenu": {"children": []}}).encode()
        )
        [item] = self.ext._menu(["--background", "/r"])
        real_invoke = kn._invoke
        calls = []
        kn._invoke = calls.append
        try:
            item.connections[0][1](item)
        finally:
            kn._invoke = real_invoke
        return calls[0]

    def test_shift_sends_extended(self):
        GDK.modifiers = _ModifierType.SHIFT_MASK
        self.assertEqual(self.menu_args(), ["menu", "--extended", "--background", self.dir])
        a = self.touch("a")
        self.assertEqual(self.menu_args([FakeFile(a)]), ["menu", "--extended", "--stdin"])

    def test_no_key_sends_neither(self):
        self.assertEqual(self.menu_args(), ["menu", "--background", self.dir])
        GDK.modifiers = _ModifierType.CONTROL_MASK
        self.assertEqual(self.menu_args(), ["menu", "--background", self.dir])

    def test_without_gdk_the_menu_is_always_extended(self):
        kn.Gdk = None
        self.assertIsNone(kn._keys())
        self.assertEqual(self.menu_args(), ["menu", "--extended", "--background", self.dir])
        kn.Gdk = _Gdk
        GDK.display = False
        self.assertIsNone(kn._keys())
        self.assertEqual(self.menu_args(), ["menu", "--extended", "--background", self.dir])

    def test_a_gdk_error_counts_as_no_gdk(self):
        def boom():
            raise RuntimeError("no seat")

        kn.Gdk = types.SimpleNamespace(
            ModifierType=_ModifierType,
            Display=types.SimpleNamespace(get_default=boom),
        )
        self.assertIsNone(kn._keys())

    def test_click_picks_the_array_for_the_keys_held(self):
        self.assertEqual(self.clicked(self.NODE), ["remember-diff", "/r/a"])
        GDK.modifiers = _ModifierType.CONTROL_MASK
        self.assertEqual(self.clicked(self.NODE), ["forget-diff"])
        GDK.modifiers = _ModifierType.SHIFT_MASK
        self.assertEqual(self.clicked(self.NODE), ["shift"])
        # Ctrl wins over Shift.
        GDK.modifiers = _ModifierType.SHIFT_MASK | _ModifierType.CONTROL_MASK
        self.assertEqual(self.clicked(self.NODE), ["forget-diff"])

    def test_a_missing_array_falls_back_to_invoke(self):
        plain = {"kind": "item", "label": "Log", "invoke": ["launch", "/command:log"]}
        GDK.modifiers = _ModifierType.SHIFT_MASK | _ModifierType.CONTROL_MASK
        self.assertEqual(self.clicked(plain), ["launch", "/command:log"])

    def test_without_gdk_the_click_uses_invoke(self):
        GDK.display = False
        self.assertEqual(self.clicked(self.NODE), ["remember-diff", "/r/a"])


class RunTest(unittest.TestCase):
    """`_run` against a real child process."""

    def setUp(self):
        self.helper = kn.HELPER
        kn.HELPER = sys.executable

    def tearDown(self):
        kn.HELPER = self.helper

    def test_passes_stdin_and_returns_bytes(self):
        code = "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read())"
        self.assertEqual(kn._run(["-c", code], b"a\0\xff\0", timeout=10), b"a\0\xff\0")

    def test_no_data_means_empty_stdin(self):
        code = "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read())"
        self.assertEqual(kn._run(["-c", code], timeout=10), b"")

    def test_failure_timeout_and_missing_helper_return_none(self):
        self.assertIsNone(kn._run(["-c", "raise SystemExit(3)"], timeout=10))
        self.assertIsNone(kn._run(["-c", "import time; time.sleep(30)"], timeout=0.3))
        kn.HELPER = os.path.join(tempfile.gettempdir(), "no-such-koopagit-shell")
        self.assertIsNone(kn._run(["status"], timeout=10))


if __name__ == "__main__":
    unittest.main()
