"""QA step 10 (spec 10 section 2.3, D4, I113, I114): the Store marker against a REAL built shell executable.

Opt-in, never run by default: set `WHOSMAILING_QA_APP_EXE` to a built `whosmailing-app.exe` that holds the channel code.
It starts that program (a window appears for the runs that must start), with every per-user folder redirected into a
temporary folder as `smoke_dist.py --layout` does; a child process first proves the redirection. Only the processes this
test started are stopped. No keyring entry is read: the redirected databases hold demo data or do not exist."""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from _paths import ROOT  # noqa: F401

import smoke_dist

APP = os.environ.get("WHOSMAILING_QA_APP_EXE", "")
CLI = os.environ.get("WHOSMAILING_QA_CLI_EXE", "")
MARKER = b"whosmailing-store-1\n"
RUN_SECONDS = 20


def scratch_root() -> Path:
    """Under `target/`, not under AppData: a Microsoft Store Python redirects what it creates there."""
    folder = ROOT / "target" / "tmp"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def snapshot(folder: Path) -> list[str]:
    return sorted(p.relative_to(folder).as_posix() for p in folder.rglob("*"))


@unittest.skipUnless(os.name == "nt" and APP and Path(APP).is_file(), "WHOSMAILING_QA_APP_EXE is not set")
class StoreMarkerExecutableTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory(prefix="qa-marker-", dir=scratch_root(), ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.tmp = Path(temp.name)
        self.layout = self.tmp / "layout"
        self.layout.mkdir()
        self.exe = self.layout / "whosmailing-app.exe"
        shutil.copy2(APP, self.exe)
        self.home = self.tmp / "home"
        self.env = smoke_dist.layout_env(self.home)
        self.env["WHOSMAILING_DEMO_COUNT"] = "1000"
        self.assertTrue(smoke_dist.known_folders_under(self.home, self.env), "folders not redirected: nothing started")
        self.roaming = self.home / "AppData" / "Roaming"
        self.local = self.home / "AppData" / "Local"
        self.real_before = [p.exists() for p in smoke_dist.real_store_folders()]

    def tearDown(self) -> None:
        self.assertEqual([p.exists() for p in smoke_dist.real_store_folders()], self.real_before, "a real Store folder appeared")

    # --- the marker fails closed ----------------------------------------------------------------------------------

    def refused(self, extra_env: dict[str, str] | None = None) -> None:
        before = snapshot(self.home), snapshot(self.layout) if self.layout.exists() else []
        process = subprocess.Popen([str(self.exe)], env={**self.env, **(extra_env or {})}, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        try:
            _, error = process.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            smoke_dist.kill_tree(process)
            self.fail("the program kept running")
        self.assertEqual(process.returncode, 1, error)
        self.assertEqual((snapshot(self.home), snapshot(self.layout)), before, "something was created")
        self.assertNotIn(str(self.tmp).encode(), error, "a path is printed")

    def test_malformed_contents_are_refused(self) -> None:
        cases = {
            "crlf": b"whosmailing-store-1\r\n", "bom": b"\xef\xbb\xbf" + MARKER, "trailing space": b"whosmailing-store-1 \n",
            "no line break": b"whosmailing-store-1", "empty": b"", "65 bytes": b"a" * 65, "64 bytes": b"a" * 64,
            "padded to 65": MARKER + b"\0" * 45, "upper case": MARKER.upper(), "utf-16": MARKER.decode().encode("utf-16"),
            "two lines": MARKER * 2, "one MiB": MARKER + b"x" * (1 << 20),
        }
        for label, content in cases.items():
            with self.subTest(label):
                (self.layout / "store-package").write_bytes(content)
                self.refused()

    def test_a_folder_of_that_name_is_refused(self) -> None:
        (self.layout / "store-package").mkdir()
        self.refused()

    def test_a_junction_of_that_name_is_refused(self) -> None:
        import _winapi

        target = self.tmp / "elsewhere"
        target.mkdir()
        _winapi.CreateJunction(str(target), str(self.layout / "store-package"))
        try:
            self.refused()
        finally:
            os.rmdir(self.layout / "store-package")

    def test_a_link_is_refused_even_to_the_exact_bytes_or_to_nothing(self) -> None:
        target = self.tmp / "real-marker"
        target.write_bytes(MARKER)
        for label, to in (("to the marker", target), ("dangling", self.tmp / "absent")):
            with self.subTest(label):
                link = self.layout / "store-package"
                try:
                    os.symlink(to, link)
                except OSError:
                    self.skipTest("this account may not create symbolic links")
                try:
                    self.refused()
                finally:
                    link.unlink()

    def test_an_unreadable_marker_is_refused(self) -> None:
        import msvcrt

        marker = self.layout / "store-package"
        marker.write_bytes(MARKER)
        with open(marker, "r+b") as held:  # a byte-range lock: reading then fails
            msvcrt.locking(held.fileno(), msvcrt.LK_NBLCK, len(MARKER))
            try:
                process = subprocess.run([str(self.exe)], env=self.env, capture_output=True, timeout=10, check=False)
                self.assertEqual(process.returncode, 1)
            finally:
                held.seek(0)
                msvcrt.locking(held.fileno(), msvcrt.LK_UNLCK, len(MARKER))
        self.assertEqual(snapshot(self.local), [])

    def test_the_web_view_variable_may_not_name_a_direct_folder(self) -> None:
        (self.layout / "store-package").write_bytes(MARKER)
        for folder in (self.local / "local.whosmailing.desktop", self.roaming / "WHOSMAILING" / "x", self.local / "LOCAL.WhosMailing.Desktop" / "EBWebView"):
            with self.subTest(folder.name):
                self.refused({"WEBVIEW2_USER_DATA_FOLDER": str(folder)})

    # --- the two versions use their own names ----------------------------------------------------------------------

    def run_app(self, args: list[str], env: dict[str, str], database: Path | None) -> tuple[bool, bool]:
        """Runs the app for RUN_SECONDS; returns (still running at the end, a side file of `database` was seen)."""
        process = subprocess.Popen([str(self.exe), *args], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        opened = False
        try:
            deadline = time.monotonic() + RUN_SECONDS
            while time.monotonic() < deadline and process.poll() is None:
                if database is not None and any(Path(f"{database}{s}").exists() for s in ("-wal", "-shm")):
                    opened = True
                time.sleep(0.1)
            alive = process.poll() is None
            smoke_dist.close_politely(process)
        finally:
            smoke_dist.kill_tree(process)
        time.sleep(3)  # the web view's own processes end after the app
        return alive, opened

    def plant(self) -> Path:
        """A file at the direct version's default database path (not a database: opening it changes nothing)."""
        database = self.roaming / "WhosMailing" / "WhosMailing" / "data" / "whosmailing.db"
        database.parent.mkdir(parents=True)
        if CLI and Path(CLI).is_file():
            subprocess.run([CLI, "demo", "generate", "--db", str(database), "--count", "500"], env=self.env, check=True, capture_output=True)
        else:
            database.write_bytes(b"not a database")
        return database

    def profile_env(self) -> dict[str, str]:
        env = dict(self.env)
        env.pop("WEBVIEW2_USER_DATA_FOLDER")  # so that the folder the program asks for is the one used
        return env

    def test_with_the_marker_only_store_names_are_used_whatever_is_asked(self) -> None:
        (self.layout / "store-package").write_bytes(MARKER)
        database = self.plant()
        before = database.read_bytes(), snapshot(self.roaming / "WhosMailing")
        env = {**self.profile_env(), "WHOSMAILING_DB": str(database)}
        alive, opened = self.run_app(["--db", str(database)], env, database)
        self.assertTrue(alive)
        self.assertFalse(opened, "the Store version opened the direct database")
        self.assertEqual((database.read_bytes(), snapshot(self.roaming / "WhosMailing")), before)
        self.assertTrue(list((self.local / "WhosMailingStore").rglob("EBWebView")), snapshot(self.local)[:20])
        self.assertFalse((self.local / "local.whosmailing.desktop").exists())

    def test_without_the_marker_the_direct_names_are_used(self) -> None:
        database = self.plant()
        alive, opened = self.run_app([], self.profile_env(), database)
        self.assertTrue(alive)
        if CLI:
            self.assertTrue(opened, "the direct version did not open its default database")
        self.assertTrue((self.local / "local.whosmailing.desktop" / "EBWebView").is_dir(), snapshot(self.local)[:20])
        self.assertFalse((self.local / "WhosMailingStore").exists())
        self.assertFalse((self.roaming / "WhosMailingStore").exists())

    def test_a_direct_folder_written_with_a_trailing_dot_is_refused_too(self) -> None:
        """Windows drops a trailing dot or space of a folder name, so this IS the direct version's profile folder."""
        (self.layout / "store-package").write_bytes(MARKER)
        folder = str(self.local / "local.whosmailing.desktop") + "."
        process = subprocess.Popen([str(self.exe)], env={**self.env, "WEBVIEW2_USER_DATA_FOLDER": folder}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            code = process.wait(timeout=12)
        except subprocess.TimeoutExpired:
            code = None
            smoke_dist.close_politely(process)
        finally:
            smoke_dist.kill_tree(process)
        time.sleep(3)
        used = snapshot(self.local / "local.whosmailing.desktop")[:3] if (self.local / "local.whosmailing.desktop").exists() else []
        self.assertEqual((code, used), (1, []))


if __name__ == "__main__":
    unittest.main()
