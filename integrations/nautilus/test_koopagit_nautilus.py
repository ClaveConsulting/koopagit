"""Tests for the pure helpers of koopagit_nautilus.py.

They run without Nautilus: a fake `gi` package stands in for the GNOME
bindings, and a fake `koopagit-shell` script stands in for the helper.

    python3 -m unittest discover -s integrations/nautilus -p 'test_*.py' -v
"""

import os
import stat
import sys
import tempfile
import types
import unittest
from unittest import mock


class FakeMenuItem:
    def __init__(self, name="", label="", tip=""):
        self.name = name
        self.label = label
        self.tip = tip
        self.submenu = None
        self.connections = []

    def set_submenu(self, menu):
        self.submenu = menu

    def connect(self, signal, handler):
        self.connections.append((signal, handler))


class FakeMenu:
    def __init__(self):
        self.items = []

    def append_item(self, item):
        self.items.append(item)


class FakeFile:
    """A Nautilus.FileInfo with a URI and the emblems added to it."""

    def __init__(self, uri):
        self.uri = uri
        self.emblems = []

    def get_uri(self):
        return self.uri

    def add_emblem(self, name):
        self.emblems.append(name)


def _install_fake_gi():
    nautilus = types.SimpleNamespace(
        MenuProvider=type("MenuProvider", (), {}),
        InfoProvider=type("InfoProvider", (), {}),
        MenuItem=FakeMenuItem,
        Menu=FakeMenu,
    )
    gobject = types.SimpleNamespace(GObject=type("GObject", (), {}))
    repository = types.ModuleType("gi.repository")
    repository.GObject = gobject
    repository.Nautilus = nautilus
    gi = types.ModuleType("gi")
    gi.repository = repository
    sys.modules["gi"] = gi
    sys.modules["gi.repository"] = repository


def _write_helper(directory):
    """A fake `koopagit-shell`: prints the file named by $FAKE_OUT, or exits with $FAKE_EXIT."""
    path = os.path.join(directory, "koopagit-shell")
    with open(path, "w") as f:
        f.write('#!/bin/sh\nif [ -n "$FAKE_EXIT" ]; then exit "$FAKE_EXIT"; fi\ncat "$FAKE_OUT"\n')
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)
    return path


_TMP = tempfile.TemporaryDirectory()
_install_fake_gi()
os.environ["KOOPAGIT_SHELL"] = _write_helper(_TMP.name)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import koopagit_nautilus as ext


def tearDownModule():
    _TMP.cleanup()


class HelperOutputTestCase(unittest.TestCase):
    """Base class: the fake helper prints `self.output`, or exits with `self.exit_code`."""

    def setUp(self):
        self.out_path = os.path.join(_TMP.name, "out.bin")
        self.set_output(b"")
        env = {"FAKE_OUT": self.out_path}
        patcher = mock.patch.dict(os.environ, env)
        patcher.start()
        self.addCleanup(patcher.stop)
        os.environ.pop("FAKE_EXIT", None)

    def set_output(self, data):
        with open(self.out_path, "wb") as f:
            f.write(data)

    def set_exit(self, code):
        os.environ["FAKE_EXIT"] = str(code)


class LocalPathTest(unittest.TestCase):
    def test_file_uri_gives_the_path(self):
        self.assertEqual(ext._local_path(FakeFile("file:///home/me/a%20b.txt")), "/home/me/a b.txt")

    def test_other_schemes_give_none(self):
        self.assertIsNone(ext._local_path(FakeFile("sftp://host/home/me/a.txt")))

    def test_a_byte_that_is_not_utf8_keeps_its_bytes(self):
        path = ext._local_path(FakeFile("file:///tmp/bad%FFname"))
        self.assertEqual(path, os.fsdecode(b"/tmp/bad\xffname"))


class RunTest(HelperOutputTestCase):
    def test_run_returns_the_output(self):
        self.set_output(b"hello")
        self.assertEqual(ext._run(["x"]), "hello")

    def test_run_returns_none_when_the_helper_fails(self):
        self.set_exit(3)
        self.assertIsNone(ext._run(["x"]))


class DirStatusTest(HelperOutputTestCase):
    def setUp(self):
        super().setUp()
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        for name in ("a.txt", "b.txt", ".git"):
            open(os.path.join(self.dir.name, name), "w").close()
        self.extension = ext.KoopaGitExtension()

    def test_records_become_a_dictionary_without_dot_git(self):
        a = os.path.join(self.dir.name, "a.txt")
        b = os.path.join(self.dir.name, "b.txt")
        self.set_output(f"modified\t{a}\0added\t{b}\0".encode())
        status = self.extension._dir_status(self.dir.name)
        self.assertEqual(status, {a: "modified", b: "added"})
        # `.git` is never sent to the helper, so it is never in the answer.
        self.assertNotIn(os.path.join(self.dir.name, ".git"), status)

    def test_the_result_is_cached_within_the_ttl(self):
        a = os.path.join(self.dir.name, "a.txt")
        self.set_output(f"modified\t{a}\0".encode())
        first = self.extension._dir_status(self.dir.name)
        self.set_output(f"added\t{a}\0".encode())
        self.assertEqual(self.extension._dir_status(self.dir.name), first)
        self.assertGreater(ext.STATUS_TTL, 0)

    def test_the_result_is_fetched_again_after_the_ttl(self):
        a = os.path.join(self.dir.name, "a.txt")
        self.set_output(f"modified\t{a}\0".encode())
        self.extension._dir_status(self.dir.name)
        stamp, status = self.extension._status_cache[self.dir.name]
        self.extension._status_cache[self.dir.name] = (stamp - ext.STATUS_TTL - 1, status)
        self.set_output(f"added\t{a}\0".encode())
        self.assertEqual(self.extension._dir_status(self.dir.name), {a: "added"})


class UpdateFileInfoTest(HelperOutputTestCase):
    def setUp(self):
        super().setUp()
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.path = os.path.join(self.dir.name, "a.txt")
        open(self.path, "w").close()
        self.extension = ext.KoopaGitExtension()

    def uri(self):
        return "file://" + self.path

    def test_a_known_overlay_adds_its_emblem(self):
        self.set_output(f"modified\t{self.path}\0".encode())
        f = FakeFile(self.uri())
        self.extension.update_file_info(f)
        self.assertEqual(f.emblems, [ext.EMBLEMS["modified"]])

    def test_an_unknown_overlay_adds_no_emblem(self):
        self.set_output(f"mystery\t{self.path}\0".encode())
        f = FakeFile(self.uri())
        self.extension.update_file_info(f)
        self.assertEqual(f.emblems, [])

    def test_a_remote_file_adds_no_emblem(self):
        f = FakeFile("sftp://host/a.txt")
        self.extension.update_file_info(f)
        self.assertEqual(f.emblems, [])


class MenuTest(HelperOutputTestCase):
    MENU = (
        b'{"top": [{"kind": "item", "label": "Commit", "invoke": ["commit", "/r"]},'
        b' {"kind": "separator"}],'
        b' "submenu": {"label": "KoopaGit", "children": ['
        b'{"kind": "item", "label": "Log", "invoke": ["log", "/r"]},'
        b'{"kind": "separator"},'
        b'{"kind": "submenu", "label": "More", "children": ['
        b'{"kind": "item", "label": "Diff", "invoke": ["diff", "/r"]}]}]}}'
    )

    def setUp(self):
        super().setUp()
        self.extension = ext.KoopaGitExtension()

    def test_menu_has_the_top_items_and_one_submenu(self):
        self.set_output(self.MENU)
        items = self.extension._menu(["--", "/r"])
        self.assertEqual([i.label for i in items], ["Commit", "KoopaGit"])
        root = items[1]
        self.assertEqual(root.name, "KoopaGit::submenu")
        # The separator is skipped; the nested submenu keeps its children.
        self.assertEqual([i.label for i in root.submenu.items], ["Log", "More"])
        self.assertEqual([i.label for i in root.submenu.items[1].submenu.items], ["Diff"])

    def test_items_get_unique_names_and_an_activate_handler(self):
        self.set_output(self.MENU)
        items = self.extension._menu(["--", "/r"])
        self.assertEqual(items[0].name, "KoopaGit::top_0")
        self.assertEqual([signal for signal, _ in items[0].connections], ["activate"])
        with mock.patch.object(ext, "_invoke") as invoke:
            items[0].connections[0][1](items[0])
        invoke.assert_called_once_with(["commit", "/r"])

    def test_text_that_is_not_json_gives_an_empty_menu(self):
        self.set_output(b"not json at all")
        self.assertEqual(self.extension._menu(["--", "/r"]), [])

    def test_a_failing_helper_gives_an_empty_menu(self):
        self.set_exit(1)
        self.assertEqual(self.extension._menu(["--", "/r"]), [])

    def test_background_and_file_items_ask_for_a_menu(self):
        self.set_output(self.MENU)
        self.assertEqual(len(self.extension.get_background_items(FakeFile("file:///r"))), 2)
        self.assertEqual(len(self.extension.get_file_items([FakeFile("file:///r/a")])), 2)
        self.assertEqual(self.extension.get_file_items([FakeFile("sftp://h/a")]), [])


if __name__ == "__main__":
    unittest.main()
