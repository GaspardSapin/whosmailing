"""`dist.py` and the version's tag, on a scratch git repository (no git command touches this one)."""

from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import _paths  # noqa: F401  (puts scripts/ on the path)
import dist


class SourceTagTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name)
        # Git variables of a hook or a caller would point these commands at another repository.
        clean = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        clean.update({"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"})
        patch = mock.patch.dict(os.environ, clean, clear=True)
        patch.start()
        self.addCleanup(patch.stop)
        self.git("init", "--quiet")
        self.commit("first")

    def git(self, *args: str) -> None:
        identity = ["-c", "user.name=test", "-c", "user.email=test@example.com"]
        subprocess.run(["git", *identity, *args], cwd=self.repo, check=True, capture_output=True)

    def commit(self, text: str) -> None:
        (self.repo / "file.txt").write_text(text, encoding="utf-8")
        self.git("add", "file.txt")
        self.git("commit", "--quiet", "-m", text)

    def test_no_tag_or_a_tag_on_the_current_commit_passes(self) -> None:
        dist.check_source_tag("1.0.0", self.repo)
        self.git("tag", "v1.0.0")
        dist.check_source_tag("1.0.0", self.repo)
        self.git("tag", "-a", "-m", "annotated", "v1.0.1")
        dist.check_source_tag("1.0.1", self.repo)

    def test_a_tag_on_another_commit_is_refused(self) -> None:
        self.git("tag", "v1.0.0")
        self.git("tag", "-a", "-m", "annotated", "v1.0.1")
        self.commit("a correction")
        for version in ("1.0.0", "1.0.1"):
            with self.assertRaisesRegex(dist.DistError, "not the current commit"):
                dist.check_source_tag(version, self.repo)
        dist.check_source_tag("1.0.2", self.repo)


if __name__ == "__main__":
    unittest.main()
