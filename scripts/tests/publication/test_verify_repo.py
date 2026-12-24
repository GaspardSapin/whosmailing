"""`verify_repo.py` on throwaway repositories with invented names: each check fails on its own planted fault."""

from __future__ import annotations

import hashlib
import io
import os
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from _paths import ROOT  # noqa: F401  (puts scripts/ on the path)

import build_site
import publish_source
import verify_repo

VERSION = build_site.product_version()
EMAIL = "1+zorvak@users.noreply.github.com"
OTHER = "someone@example.com"
URL = "https://github.com/zorvak/whosmailing"
FILES = {"README.md": b"# x\n", "src/a.txt": b"a\n"}


class VerifyRepoTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name).resolve()
        # no setting of this computer (hooks, signing, rewriting rules) reaches the throwaway repositories
        isolated = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "WHOSMAILING_REPOSITORY_URL": URL}
        patch = mock.patch.dict(os.environ, isolated)
        patch.start()
        self.addCleanup(patch.stop)
        self.dist = self.temp / "dist"
        self.dist.mkdir()
        name = f"whosmailing-{VERSION}-source.tar.gz"
        with tarfile.open(self.dist / name, "w:gz") as archive:
            for path, data in FILES.items():
                info = tarfile.TarInfo(f"whosmailing-{VERSION}/{path}")
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
        digest = hashlib.sha256((self.dist / name).read_bytes()).hexdigest()
        (self.dist / "SHA256SUMS").write_bytes(f"{digest}  {name}\n".encode())
        self.folder = self.temp / "public"
        for path, data in FILES.items():
            (self.folder / path).parent.mkdir(parents=True, exist_ok=True)
            (self.folder / path).write_bytes(data)
        offer = publish_source.offer_text(VERSION, name, digest, None, URL)
        (self.folder / publish_source.OFFER_NAME).write_bytes(offer.encode())
        self.run_git("init", "-q")
        self.commit()

    def run_git(self, *args, author=EMAIL, committer=EMAIL):
        env = {**os.environ, "GIT_AUTHOR_NAME": "z", "GIT_AUTHOR_EMAIL": author, "GIT_COMMITTER_NAME": "z", "GIT_COMMITTER_EMAIL": committer}
        subprocess.run(["git", "-C", str(self.folder), "-c", "core.autocrlf=false", *args], env=env, check=True, capture_output=True)

    def commit(self, **who):
        self.run_git("add", "-A")
        self.run_git("commit", "-q", "--allow-empty", "-m", "c", **who)

    def found(self, commits=1):
        return "\n".join(verify_repo.verify(self.folder, self.dist, EMAIL, commits, None, URL))

    def test_a_right_repository_passes_and_is_not_changed(self):
        self.run_git("remote", "add", "origin", URL + ".git")
        self.run_git("tag", "-a", f"v{VERSION}", "-m", "t")
        before = {p: p.read_bytes() for p in self.folder.rglob("*") if p.is_file()}
        self.assertEqual(self.found(), "")
        self.assertEqual(before, {p: p.read_bytes() for p in self.folder.rglob("*") if p.is_file()})

    def test_a_wrong_author_or_committer_is_told_without_the_address(self):
        for who in ({"author": OTHER}, {"committer": OTHER}):
            with self.subTest(who):
                self.run_git("commit", "-q", "--amend", "--reset-author", "--allow-empty", "-m", "c", **who)
                found = self.found()
                self.assertIn("address is wrong", found)
                self.assertNotIn(OTHER, found)

    def test_one_commit_too_many(self):
        self.commit()
        self.assertIn("2 commit(s), 1 expected", self.found())
        self.assertEqual(self.found(commits=2), "")

    def test_a_file_more_less_or_different(self):
        for path, data, word in (("extra.txt", b"x", "not in the archive"), ("src/a.txt", b"changed\n", "changed"), ("src/a.txt", None, "not committed")):
            with self.subTest(word):
                target = self.folder / path
                if data is None:
                    target.unlink()
                else:
                    target.write_bytes(data)
                self.run_git("add", "-A")
                self.run_git("commit", "-q", "--amend", "-m", "c")
                self.assertIn(word, self.found())

    def test_another_remote_another_push_address_or_another_tag(self):
        self.run_git("remote", "add", "origin", URL)
        self.run_git("remote", "set-url", "--push", "origin", URL + "-private")
        self.assertIn("a remote is not", self.found())
        self.run_git("remote", "remove", "origin")
        self.run_git("tag", "v0.0.1")
        self.assertIn("a tag other than", self.found())

    def test_bad_inputs(self):
        with self.assertRaises(build_site.SiteError):
            verify_repo.verify(self.folder, self.dist, OTHER, 1, None, URL)
        with self.assertRaises(build_site.SiteError):
            verify_repo.verify(self.folder, self.dist, EMAIL, 1, None, URL + "/")
        with self.assertRaises(build_site.SiteError):
            verify_repo.git(self.folder, "commit")
        with self.assertRaises(build_site.SiteError):
            verify_repo.git(self.folder, "remote", "add", "x", URL)

    def test_this_repository_and_a_folder_without_its_own_git_are_refused(self):
        self.assertIn("this repository", verify_repo.location_problems(ROOT.resolve(), ROOT.resolve())[0])
        self.assertIn("this repository", verify_repo.location_problems((ROOT / "docs").resolve(), ROOT.resolve())[0])
        self.assertIn("no .git", verify_repo.location_problems(self.dist, ROOT.resolve())[0])


if __name__ == "__main__":
    unittest.main()
