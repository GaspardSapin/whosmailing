"""The clean guards ignore case, look into subfolders and never take `TARGET_DIR` from the environment (audit S8-8).

Complements `test_clean_guard.py`. Everything happens in a temporary folder with a copy of the Makefile and throwaway
files; `CARGO_CLEAN` is replaced by an `echo`, so cargo never runs. Nothing here touches the repository's `target/`.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import _paths

MAKEFILE = _paths.ROOT / "Makefile"
MARKER = "CARGO-CLEAN-WOULD-RUN"
KEEP = b"stands for a database: must survive\n"


@unittest.skipUnless(shutil.which("make") and shutil.which("sh") and shutil.which("find"), "make, sh and find are needed")
class CleanGuardNameTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        shutil.copy(MAKEFILE, self.root / "Makefile")
        self.target = self.root / "target"
        self.target.mkdir()

    def put(self, rel: str, data: bytes = KEEP) -> Path:
        path = self.target / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def make(self, *args: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
        self.assertTrue(Path(tempfile.gettempdir()).resolve() in Path(self.root).resolve().parents)
        return subprocess.run(
            ["make", "-C", str(self.root), *args, f"CARGO_CLEAN=echo {MARKER}"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=60,
            env={**os.environ, **(env or {})},
        )

    def test_clean_refuses_for_any_case_and_any_depth(self) -> None:
        for rel in ("Real.db", "REAL.DB-wal", "sub/real.db", "a/b/c/Real-copy.db.bak", "debug/deps/real.db.lock"):
            with self.subTest(rel):
                path = self.put(rel)
                done = self.make("clean")
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn(MARKER, done.stdout + done.stderr)
                self.assertIn(path.name, done.stderr)
                self.assertEqual(path.read_bytes(), KEEP)
                path.unlink()

    def test_clean_runs_without_real_data_and_ignores_similar_names(self) -> None:
        self.put("demo.db")
        self.put("unreal.db")  # does not start with `real`
        self.put("sub/real.txt")  # only the top level is checked for names without `.db`
        done = self.make("clean")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(MARKER, done.stdout)

    def test_clean_bench_keeps_every_spelling_and_the_folders_that_hold_one(self) -> None:
        kept = [
            self.put("Real.db"),
            self.put("REAL.db-wal"),
            self.put("bench-x/deep/sub/real.db"),
            self.put("bench-x/other.bin"),
            self.put("release/whosmailing.exe"),
            self.put("debug/deps/x"),
        ]
        gone = [self.put("demo.db"), self.put("run.log"), self.put("out.json"), self.put("bench-y/a/b.bin")]
        done = self.make("clean-bench", f"TARGET_DIR={self.target}")
        self.assertEqual(done.returncode, 0, done.stderr)
        for path in kept:
            self.assertEqual(path.read_bytes(), KEEP, path)
        for path in gone:
            self.assertFalse(path.exists(), path)
        self.assertIn("holds real data", done.stdout)

    def test_the_environment_cannot_redirect_the_deletions(self) -> None:
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir()
        victim = elsewhere / "demo.db"
        victim.write_bytes(KEEP)
        decoy = self.put("demo.db")
        for flags in ((), ("-e",)):
            with self.subTest(flags=flags):
                decoy.write_bytes(KEEP)
                done = self.make(*flags, "clean-bench", env={"TARGET_DIR": str(elsewhere)})
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertEqual(victim.read_bytes(), KEEP, "the folder named by the environment was touched")
                self.assertFalse(decoy.exists(), "the Makefile's own target/ is the one cleaned")
        # The guard of `clean` also looks at ./target whatever the environment says.
        self.put("Real.db")
        done = self.make("clean", env={"TARGET_DIR": str(elsewhere)})
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn(MARKER, done.stdout + done.stderr)

    def test_clean_ignores_a_command_line_target_dir_and_searches_the_real_target(self) -> None:
        other = self.root / "other"
        other.mkdir()
        path = self.put("real.db")
        done = self.make("clean", f"TARGET_DIR={other}")
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn(MARKER, done.stdout + done.stderr)
        self.assertEqual(path.read_bytes(), KEEP)

    def test_clean_also_searches_cargo_target_dir_when_set(self) -> None:
        elsewhere = self.root / "elsewhere" / "deep"
        elsewhere.mkdir(parents=True)
        path = elsewhere / "Real.db"
        path.write_bytes(KEEP)
        done = self.make("clean", env={"CARGO_TARGET_DIR": str(elsewhere)})
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn(MARKER, done.stdout + done.stderr)
        self.assertIn("Real.db", done.stderr)
        self.assertEqual(path.read_bytes(), KEEP)
        # A folder without real data, or a variable that names nothing, does not block.
        path.unlink()
        for value in (str(elsewhere), str(self.root / "missing"), ""):
            done = self.make("clean", env={"CARGO_TARGET_DIR": value})
            self.assertEqual(done.returncode, 0, (value, done.stderr))
            self.assertIn(MARKER, done.stdout)

    def test_clean_runs_when_target_does_not_exist(self) -> None:
        self.target.rmdir()
        done = self.make("clean")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(MARKER, done.stdout)
        self.assertNotIn("could not be searched", done.stderr)

    @unittest.skipIf(os.name == "nt" or (hasattr(os, "geteuid") and os.geteuid() == 0), "needs POSIX permissions and a non-root user")
    def test_clean_refuses_when_the_search_really_fails(self) -> None:
        locked = self.target / "locked"
        locked.mkdir()
        locked.chmod(0)
        self.addCleanup(locked.chmod, 0o700)
        done = self.make("clean")
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn(MARKER, done.stdout + done.stderr)
        self.assertIn("could not be searched", done.stderr)

    def test_clean_refuses_for_a_top_level_real_entry_of_any_extension_or_kind(self) -> None:
        for rel in ("real.txt", "REAL", "realdata.bin", "real-notes"):
            with self.subTest(file=rel):
                path = self.put(rel)
                done = self.make("clean")
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn(MARKER, done.stdout + done.stderr)
                self.assertEqual(path.read_bytes(), KEEP)
                path.unlink()
        folder = self.target / "Real-folder"
        folder.mkdir()
        done = self.make("clean")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("Real-folder", done.stderr)
        folder.rmdir()
        # Only the top level: a deeper `real.txt`, or a name that merely contains `real`, does not block.
        self.put("sub/real.txt")
        self.put("unreal.txt")
        self.assertEqual(self.make("clean").returncode, 0)

    def test_clean_bench_refuses_every_spelling_of_the_repository_root_and_its_parents(self) -> None:
        (self.root / "scratch.json").write_bytes(b"x")
        for bad in ("./", "./.", "target/..", "target/../", str(self.root), str(self.root.parent), "../"):
            with self.subTest(target=bad):
                done = self.make("clean-bench", f"TARGET_DIR={bad}")
                self.assertNotEqual(done.returncode, 0)
                self.assertIn("refused", done.stderr)
                self.assertTrue((self.root / "scratch.json").exists())
        # A folder inside the repository, or beside it, is still allowed.
        self.assertEqual(self.make("clean-bench", "TARGET_DIR=target/").returncode, 0)

    def test_the_command_line_still_chooses_the_folder(self) -> None:
        other = self.root / "other"
        other.mkdir()
        (other / "x.log").write_bytes(b"x")
        done = self.make("clean-bench", f"TARGET_DIR={other}")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertFalse((other / "x.log").exists())


if __name__ == "__main__":
    unittest.main()
