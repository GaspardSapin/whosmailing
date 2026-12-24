"""Tests of the assembly helpers of `scripts/dist.py` (spec 08 D1, D2, D14, I48, section 11): archives, sums, gates."""

from __future__ import annotations

import gzip
import json
import tarfile
import tempfile
import unittest
import zipfile
from datetime import date
from pathlib import Path

import _paths
ROOT = _paths.ROOT  # noqa: F401
import dist
from _paths import expected_install_files

EPOCH = 1_766_300_000  # 2025-12-21


class ArchiveTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.exe = self.root / "app.exe"
        self.exe.write_bytes(b"app bytes")
        self.files = {"b.txt": b"beta", "a.txt": self.exe, "c.txt": b"gamma"}

    def test_the_zip_is_byte_identical_for_the_same_input(self) -> None:
        one, two = self.root / "1.zip", self.root / "2.zip"
        dist.write_zip(one, self.files, EPOCH, "top")
        dist.write_zip(two, dict(reversed(list(self.files.items()))), EPOCH, "top")
        self.assertEqual(one.read_bytes(), two.read_bytes())

    def test_the_zip_has_sorted_entries_under_one_folder_and_a_fixed_time(self) -> None:
        target = self.root / "z.zip"
        dist.write_zip(target, self.files, EPOCH, "top", executable=frozenset({"a.txt"}))
        with zipfile.ZipFile(target) as archive:
            self.assertEqual(archive.namelist(), ["top/a.txt", "top/b.txt", "top/c.txt"])
            self.assertEqual(len({i.date_time for i in archive.infolist()}), 1)
            self.assertEqual(archive.read("top/a.txt"), b"app bytes")
            modes = {i.filename: i.external_attr >> 16 for i in archive.infolist()}
            self.assertEqual((modes["top/a.txt"], modes["top/b.txt"]), (0o755, 0o644))

    def test_the_targz_is_byte_identical_and_anonymous(self) -> None:
        one, two = self.root / "1.tar.gz", self.root / "2.tar.gz"
        dist.write_targz(one, self.files, EPOCH, "top")
        dist.write_targz(two, dict(reversed(list(self.files.items()))), EPOCH, "top")
        self.assertEqual(one.read_bytes(), two.read_bytes())
        with tarfile.open(one) as archive:
            members = archive.getmembers()
            self.assertEqual([m.name for m in members], ["top/a.txt", "top/b.txt", "top/c.txt"])
            self.assertTrue(all(m.mtime == EPOCH and m.uid == 0 and m.uname == "" for m in members))
        with open(one, "rb") as handle:
            header = handle.read(10)
        self.assertEqual(header[4:8], b"\x00\x00\x00\x00", "no gzip timestamp")
        self.assertTrue(gzip.decompress(one.read_bytes()))

    def test_zip_time_never_precedes_1980_and_has_even_seconds(self) -> None:
        self.assertEqual(dist.zip_time(0)[0], 1980)
        self.assertEqual(dist.zip_time(EPOCH)[5] % 2, 0)

    def test_inner_sums_cover_every_file_and_match(self) -> None:
        files = dist.with_inner_sums({"x": b"1", "y": b"2"})
        text = files["SHA256SUMS"].decode("utf-8")
        self.assertEqual(text.splitlines()[0].split("  ")[1], "x")
        self.assertEqual(text.splitlines()[0].split("  ")[0], dist.sha256_bytes(b"1"))
        self.assertEqual(len(text.splitlines()), 2)

    def test_sums_text_is_sorted(self) -> None:
        self.assertEqual(dist.sums_text({"b": "2", "a": "1"}), "1  a\n2  b\n")


class ContentsTests(unittest.TestCase):
    def test_the_archive_carries_the_licenses_and_the_source_text(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in ("whosmailing-app.exe", "whosmailing.exe"):
                (folder / name).write_bytes(b"x")
            notices = folder / "N.md"
            notices.write_text("notices", encoding="utf-8")
            contents = dist.archive_contents("0.9.0", folder, notices, "source", windows=True)
            self.assertEqual(dist.missing_license_files(set(contents)), [])
            self.assertEqual(set(contents), {"whosmailing-app.exe", "whosmailing.exe", "README.txt", *expected_install_files()})
            lowered = [n.lower() for n in contents]
            self.assertEqual(len(lowered), len(set(lowered)), "no two names differ only by case (NTFS)")

    def test_a_missing_license_file_is_named(self) -> None:
        self.assertEqual(dist.missing_license_files({"LICENSE"}), list(expected_install_files()[1:]))


class GateTests(unittest.TestCase):
    def test_gates_hold_at_the_limit_and_fail_above(self) -> None:
        mb = dist.MB
        self.assertEqual(dist.size_problems({"whosmailing-app.exe": 20 * mb, "WhosMailing-0.9.0-windows-x86_64.zip": 25 * mb}), [])
        problems = dist.size_problems({"whosmailing-app.exe": 20 * mb + 1, "WhosMailing_0.9.0_x64-setup.exe": 25 * mb + 1})
        self.assertEqual(len(problems), 2)
        self.assertIn("B1", problems[0])
        self.assertIn("B2", problems[1])

    def test_the_source_archive_is_not_size_gated_and_an_empty_file_fails(self) -> None:
        self.assertEqual(dist.size_problems({"whosmailing-0.9.0-source.tar.gz": 100 * dist.MB}), [])
        self.assertEqual(dist.size_problems({"x.zip": 0}), ["x.zip is empty"])

    def test_the_bench_record_is_plain_json(self) -> None:
        record = dist.bench_record("0.9.0", {"b": 2, "a": 1}, 41.234, "passed", date(2026, 12, 21))
        self.assertEqual(list(json.loads(json.dumps(record))["sizesBytes"]), ["a", "b"])
        self.assertEqual(record["versionMs"], 41.2)
        self.assertEqual(dist.bench_record("0.9.0", {}, None, "not run", date(2026, 12, 21))["versionMs"], None)


class ArgumentTests(unittest.TestCase):
    def test_flags_and_unknown_arguments(self) -> None:
        parsed = dist.parse_args(["--no-installer", "--out", "x"])
        self.assertIsNotNone(parsed)
        flags, out = parsed
        self.assertTrue(flags["--no-installer"])
        self.assertFalse(flags["--no-smoke"])
        self.assertEqual(out, Path("x"))
        self.assertIsNone(dist.parse_args(["--surprise"]))
        self.assertIsNone(dist.parse_args(["--out"]))

    def test_the_sign_switches_are_off_unless_set_explicitly(self) -> None:
        import os

        saved = {k: os.environ.pop(k, None) for k in (dist.SIGN_ENV, dist.APPLE_ENV)}
        try:
            command, _ = dist.installer_command(True)
            config = json.loads(command[command.index("--config") + 1])
            self.assertEqual(config, {"bundle": {"active": True}})
            os.environ[dist.SIGN_ENV] = "sign-it"
            if dist.host_os() == "windows":
                command, _ = dist.installer_command(True)
                config = json.loads(command[command.index("--config") + 1])
                self.assertEqual(config["bundle"]["windows"], {"signCommand": "sign-it"})
        except dist.DistError:
            self.skipTest("npm is not available")
        finally:
            for key, value in saved.items():
                os.environ.pop(key, None)
                if value is not None:
                    os.environ[key] = value


if __name__ == "__main__":
    unittest.main()
