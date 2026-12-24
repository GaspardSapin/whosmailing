"""`make clean` refuses while `target/real*` exists, and `make clean-bench` keeps it (spec 08 I57, section 15 item 14).

Everything happens in a temporary folder with a copy of the Makefile. The `clean` recipe runs `$(CARGO_CLEAN)`; the tests
replace it with an `echo` on the command line, so `cargo clean` is never run, by these tests or by a broken guard.
The temporary tree holds a sentinel that stands for the user's database: it must be byte-identical after every run.
"""

from __future__ import annotations

import hashlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import _paths

MAKEFILE = _paths.ROOT / "Makefile"
SENTINEL_BYTES = b"stands for a database: never read, never moved, never deleted\n"
MARKER = "CARGO-CLEAN-WOULD-RUN"


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


@unittest.skipUnless(shutil.which("make") and shutil.which("sh"), "make and sh are needed")
class CleanGuardTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        shutil.copy(MAKEFILE, self.root / "Makefile")
        (self.root / "target").mkdir()

    def make(self, *args: str) -> subprocess.CompletedProcess:
        # The folder is a fresh temporary one; CARGO_CLEAN is always replaced, so cargo never runs.
        self.assertTrue(str(self.root).startswith(str(Path(tempfile.gettempdir()).resolve())) or str(self.root).startswith(tempfile.gettempdir()))
        return subprocess.run(
            ["make", "-C", str(self.root), *args, f"CARGO_CLEAN=echo {MARKER}"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=60,
        )

    def test_clean_refuses_while_a_real_database_exists_and_leaves_it_untouched(self) -> None:
        for name in ("real.db", "real.db-wal", "real-copy.db.bak"):
            with self.subTest(name):
                sentinel = self.root / "target" / name
                sentinel.write_bytes(SENTINEL_BYTES)
                before = digest(sentinel)
                done = self.make("clean")
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn(MARKER, done.stdout + done.stderr, "cargo clean must not run")
                self.assertIn("target", done.stderr)
                self.assertIn(name, done.stderr, "the refusal names the file")
                self.assertEqual(digest(sentinel), before)
                sentinel.unlink()

    def test_clean_runs_when_nothing_matches(self) -> None:
        (self.root / "target" / "debug").mkdir()
        (self.root / "target" / "demo.db").write_bytes(b"x")
        done = self.make("clean")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(MARKER, done.stdout)

    def test_clean_bench_removes_scratch_and_keeps_real_data_and_release(self) -> None:
        target = self.root / "target"
        sentinel = target / "real.db"
        sentinel.write_bytes(SENTINEL_BYTES)
        kept = [target / "release" / "whosmailing.exe", target / "real.db-wal", target / "debug" / "x"]
        for path in kept:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"keep")
        scratch = [target / "bench-scan" / "a", target / "demo.db", target / "demo.db-wal", target / "run.log", target / "out.json", target / "x.err"]
        for path in scratch:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"scratch")
        before = digest(sentinel)
        done = self.make("clean-bench", f"TARGET_DIR={target}")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(digest(sentinel), before)
        for path in kept:
            self.assertTrue(path.exists(), path)
        for path in scratch:
            self.assertFalse(path.exists(), path)
        self.assertNotIn("real", "".join(line for line in done.stdout.splitlines() if line.startswith("removed")))

    def test_clean_bench_refuses_a_dangerous_target_dir(self) -> None:
        for value in ("/", ".", ".."):
            done = self.make("clean-bench", f"TARGET_DIR={value}")
            self.assertNotEqual(done.returncode, 0, value)

    def test_the_disk_script_never_names_the_real_database(self) -> None:
        source = (_paths.SCRIPTS / "disk.py").read_text(encoding="utf-8")
        self.assertNotIn("real" + ".db", source)


if __name__ == "__main__":
    unittest.main()
