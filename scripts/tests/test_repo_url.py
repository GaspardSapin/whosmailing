"""Tests of the repository URL rules of `scripts/dist.py` (spec 08 D10, I55): validation, SOURCE.txt, nothing versioned."""

from __future__ import annotations

import subprocess
import unittest

import _paths  # noqa: F401
import dist


class ValidateTests(unittest.TestCase):
    def test_unset_and_empty_are_the_neutral_case(self) -> None:
        self.assertIsNone(dist.validate_repository_url(None))
        self.assertIsNone(dist.validate_repository_url(""))

    def test_a_github_repository_address_passes(self) -> None:
        for good in ("https://github.com/owner/project", "https://github.com/a-b/c_d.e-f"):
            self.assertEqual(dist.validate_repository_url(good), good)

    def test_anything_else_is_refused(self) -> None:
        bad = (
            "http://github.com/a/b", "github.com/a/b", "https://example.org/a/b", "https://github.com", "https://github.com/owner",
            "https://github.com/a/b/", "https://github.com/a/b/c", "https://github.com/a/b.git", "https://github.com/a/b?x=1",
            "https://github.com/a/b#x", "https://github.com/a/b c", "https://github.com/a/b\\c", "https://github.com/a/..",
            "https://github.com/a/b..c", "https://github.com/a/.", "https://user@github.com/a/b", "https://github.com:443/a/b",
            "https://github.com/a_b/c", "https://github.com/a/caf\u00e9", "https://github.com/a/b\n",
            "https://github.com/a/" + "\\".join(("C:", "Users", "x")),
        )
        for value in bad:
            with self.subTest(value):
                with self.assertRaises(dist.DistError):
                    dist.validate_repository_url(value)

    def test_the_boundary_is_200_bytes(self) -> None:
        start = f"https://github.com/{'o' * 39}/{'r' * 100}"
        self.assertEqual(dist.validate_repository_url(start), start)
        with self.assertRaises(dist.DistError):
            dist.validate_repository_url(start + "r")

    def test_the_error_names_the_variable_and_not_the_value(self) -> None:
        secret = "https://user:hunter2@example.org/a"
        with self.assertRaises(dist.DistError) as caught:
            dist.validate_repository_url(secret)
        self.assertIn(dist.REPOSITORY_ENV, str(caught.exception))
        self.assertNotIn("hunter2", str(caught.exception))


class SourceTextTests(unittest.TestCase):
    def test_neutral_text_without_a_url(self) -> None:
        text = dist.source_text("0.9.0", None)
        self.assertIn("whosmailing-0.9.0-source.tar.gz distributed with this program", text)
        self.assertIn("ask whoever gave you this program for it", text)
        self.assertNotIn("https://", text)
        self.assertIn("AGPL", text)

    def test_a_url_is_a_convenience_never_the_offer(self) -> None:
        text = dist.source_text("0.9.0", "https://github.com/a/b")
        self.assertIn("https://github.com/a/b", text)
        self.assertIn("Tag: v0.9.0", text)
        self.assertIn("whosmailing-0.9.0-source.tar.gz distributed with this program", text, "the archive stays the offer")

    def test_the_readme_text_has_the_version_and_the_unsigned_note(self) -> None:
        text = dist.readme_text("0.9.0")
        self.assertIn("0.9.0", text)
        self.assertIn("not signed", text)


class NothingVersionedTests(unittest.TestCase):
    def test_no_tracked_file_holds_the_origin_url(self) -> None:
        try:
            origin = subprocess.run(
                ["git", "remote", "get-url", "origin"], cwd=_paths.ROOT, capture_output=True, check=False, timeout=20
            ).stdout.decode("utf-8", "replace").strip()
            tracked = subprocess.run(["git", "ls-files"], cwd=_paths.ROOT, capture_output=True, check=False, timeout=60).stdout.decode("utf-8", "replace").splitlines()
        except (OSError, subprocess.TimeoutExpired):
            self.skipTest("git is not available")
        if not origin or not tracked:
            self.skipTest("no origin remote")
        needle = origin.removesuffix(".git")
        offenders = []
        for rel in tracked:
            path = _paths.ROOT / rel
            if not path.is_file() or path.stat().st_size > 5_000_000:
                continue
            try:
                if needle in path.read_text(encoding="utf-8", errors="ignore"):
                    offenders.append(rel)
            except OSError:
                continue
        self.assertEqual(offenders, [], "the origin URL is in a tracked file (paths shown, not the text)")


if __name__ == "__main__":
    unittest.main()
