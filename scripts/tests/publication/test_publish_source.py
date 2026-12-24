"""`publish_source.py`: the hash of the archive, what may be written where, hostile entries, forbidden words."""

from __future__ import annotations

import hashlib
import io
import tarfile
import tempfile
import unittest
from pathlib import Path

from _paths import ROOT  # noqa: F401  (puts scripts/ on the path)

import build_site
import publish_source

VERSION = build_site.product_version()
PREFIX = f"whosmailing-{VERSION}"
NAME = f"{PREFIX}-source.tar.gz"
README = b"Inspired by https://github.com/louis49/purgatorius by louis49.\n"


class PublicFolderTest(unittest.TestCase):
    def test_broken_relative_links_are_reported_and_others_are_not(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "docs").mkdir()
            (root / "docs" / "A b.md").write_text("[up](../README.md#x) [web](https://example.com) [top](#t) [r](../../releases/latest)", encoding="utf-8")
            (root / "README.md").write_text(
                '[a](docs/A%20b.md) [dir](docs/) `[code](no.md)`\n```\n[c](no.md)\n```\n[bad](docs/a b.md "t")\n'
                "[gone](docs/GONE.md)\n[case](Docs)\n[out](../x) [r](../../releases/latest)\n[ref]: nowhere.md\n<img src=\"no.png\">\n",
                encoding="utf-8",
            )
            targets = [line.split(": ", 1)[1] for line in publish_source.broken_links(root)]
            self.assertEqual(targets, ["../../releases/latest", "docs/GONE.md", "Docs", "../x", "nowhere.md", "no.png"])

    def test_the_excluded_paths_and_the_refused_ones_agree(self):
        lines = (ROOT / ".gitattributes").read_text(encoding="utf-8").splitlines()
        patterns = [line.split()[0].lstrip("/") for line in lines if line.endswith(" export-ignore")]
        self.assertEqual(len(patterns), 9)
        for pattern in patterns:
            self.assertTrue(publish_source.PRIVATE.match(pattern.replace("*", ".fr")), pattern)
        for kept in ("README.md", "docs/RELEASE.md", "docs/bench/x.json", "crates/claude.md.rs", "SECURITY.md"):
            self.assertIsNone(publish_source.PRIVATE.match(kept), kept)


class PublishTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.out = self.root / "target" / "public-source"

    def archive(self, entries: dict[str, bytes], link: str | None = None):
        with tarfile.open(self.dist / NAME, "w:gz") as archive:
            for name, data in entries.items():
                info = tarfile.TarInfo(name)
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
            if link:
                info = tarfile.TarInfo(link)
                info.type, info.linkname = tarfile.SYMTYPE, "README.md"
                archive.addfile(info)
        digest = hashlib.sha256((self.dist / NAME).read_bytes()).hexdigest()
        (self.dist / "SHA256SUMS").write_bytes(f"{digest}  {NAME}\n".encode())
        return digest

    def publish(self, forbid=(), out=None):
        return publish_source.publish(out or self.out, self.dist, list(forbid), None, self.root)

    def good(self):
        return {f"{PREFIX}/README.md": README, f"{PREFIX}/SECURITY.md": b"notes", f"{PREFIX}/docs/bench/a.json": b"{}"}

    def test_writes_the_folder_and_lists_what_to_read(self):
        digest = self.archive(self.good())
        bad, read, _ = self.publish()
        self.assertEqual(bad, [])
        self.assertEqual(read, ["docs/bench/", "SECURITY.md"])
        self.assertIn(digest, (self.out / publish_source.OFFER_NAME).read_text(encoding="utf-8"))
        self.assertFalse(list(self.out.rglob(".git")))

    def test_a_working_note_in_the_archive_writes_nothing(self):
        for name in ("CLAUDE.md", ".claude/agents/a.md", "docs/specs/01.md", "docs/PUBLISHING.fr.md"):
            with self.subTest(name):
                self.archive({**self.good(), f"{PREFIX}/{name}": b"x"})
                with self.assertRaises(build_site.SiteError):
                    self.publish()
                self.assertFalse(self.out.exists())

    def test_the_root_readme_must_be_the_front_page(self):
        no_readme = {k: v for k, v in self.good().items() if k != f"{PREFIX}/README.md"}
        rivals = [{**self.good(), f"{PREFIX}/.github/{n}": b"x"} for n in ("README.md", "readme.rst", "README")]
        for members, word in [(no_readme, "no root README.md"), *((r, "front page") for r in rivals)]:
            with self.subTest(word):
                self.archive(members)
                with self.assertRaisesRegex(build_site.SiteError, word):
                    self.publish()
                self.assertFalse(self.out.exists())
        kept = ["README.md", "docs/README.md", ".github/workflows/README.md"]
        self.assertEqual(publish_source.front_page_problems(kept), [])

    def test_a_wrong_hash(self):
        self.archive(self.good())
        (self.dist / "SHA256SUMS").write_bytes(f"{'0' * 64}  {NAME}\n".encode())
        with self.assertRaises(build_site.SiteError):
            self.publish()
        self.assertFalse(self.out.exists())

    def test_hostile_entries_write_nothing(self):
        for name in (f"{PREFIX}/.git/config", f"{PREFIX}/../x", "other/x", f"{PREFIX}/.GIT/x", f"{PREFIX}/a\\b"):
            with self.subTest(name):
                self.archive({**self.good(), name: b"x"})
                with self.assertRaises(build_site.SiteError):
                    self.publish()
                self.assertFalse(self.out.exists())
        self.archive(self.good(), link=f"{PREFIX}/link")
        with self.assertRaises(build_site.SiteError):
            self.publish()

    def test_where_it_may_write(self):
        self.archive(self.good())
        with self.assertRaises(build_site.SiteError):
            self.publish(out=self.root / "new-outside-target")
        taken = self.root / "taken"
        taken.mkdir()
        (taken / "mine").write_bytes(b"x")
        with self.assertRaises(build_site.SiteError):
            self.publish(out=taken)
        self.assertEqual([p.name for p in taken.iterdir()], ["mine"])
        empty = self.root / "empty"
        empty.mkdir()
        self.publish(out=empty)

    def test_forbidden_words_and_home_folder(self):
        home = str(Path.home()).encode()
        self.archive({**self.good(), f"{PREFIX}/a.txt": b"by Zebulon Example", f"{PREFIX}/b.txt": home})
        bad, _, _ = self.publish(forbid=["zebulon example"])
        self.assertEqual(sorted(bad), ["a.txt", "b.txt"])

    def test_forbidden_words_alone_glued_accented_and_in_utf16(self):
        self.archive(
            {
                **self.good(),
                f"{PREFIX}/surname.txt": b"signed Quillfeather",
                f"{PREFIX}/glued.txt": b"x_zorbelinefeather",
                f"{PREFIX}/accent.txt": "Zorb\u00e9line".encode(),
                f"{PREFIX}/wide.txt": "by Quillfeather".encode("utf-16"),
            }
        )
        bad, _, _ = self.publish(forbid=["Zorbeline Quillfeather"])
        self.assertEqual(sorted(bad), ["accent.txt", "glued.txt", "surname.txt", "wide.txt"])

    def test_a_short_word_is_refused_before_writing(self):
        self.archive(self.good())
        with self.assertRaises(build_site.SiteError):
            self.publish(forbid=["ab"])
        self.assertFalse(self.out.exists())

    def test_the_credit_is_required(self):
        self.archive({f"{PREFIX}/README.md": b"nothing"})
        with self.assertRaises(build_site.SiteError):
            self.publish()


if __name__ == "__main__":
    unittest.main()
