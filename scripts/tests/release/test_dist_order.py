"""Tests of the order of `dist.py`: one `tauri build`, staged files first, nothing finished when a check fails (build commands mocked)."""

from __future__ import annotations

import io
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import _paths

ROOT = _paths.ROOT
import dist
import gen_notices

UNK = b"MZ" + b"__TAURI_BUNDLE_TYPE_VAR_UNK" + b"\x00body"
NSS = b"MZ" + b"__TAURI_BUNDLE_TYPE_VAR_NSS" + b"\x00body"


class FakeBuild:
    """Stands in for `dist.run`: records every command and writes what the real one would leave in the build folder."""

    def __init__(self, target: Path, version: str, exe_bytes: bytes = UNK) -> None:
        self.target, self.version, self.exe_bytes = target, version, exe_bytes
        self.commands: list[list[str]] = []
        self.stage_seen: list[str] = []
        self.work: Path | None = None

    def __call__(self, command: list[str], cwd: Path = ROOT, env: dict[str, str] | None = None) -> None:
        self.commands.append(command)
        if "whosmailing-cli" in command:  # the CLI is built in its own target folder on Windows
            built = Path((env or {})["CARGO_TARGET_DIR"]) / "release"
            built.mkdir(parents=True, exist_ok=True)
            (built / "whosmailing.exe").write_bytes(self.exe_bytes)
        if "tauri" in command:
            if self.work is not None and (self.work / dist.STAGE_FOLDER).is_dir():
                self.stage_seen = sorted(p.name for p in (self.work / dist.STAGE_FOLDER).iterdir())
            release = self.target / "release"
            release.mkdir(parents=True, exist_ok=True)
            for name in ("whosmailing-app.exe",):
                (release / name).write_bytes(self.exe_bytes)
            if "--bundles" in command:
                folder = release / "bundle" / "nsis"
                folder.mkdir(parents=True, exist_ok=True)
                (folder / f"WhosMailing_{self.version}_x64-setup.exe").write_bytes(b"installer")


class AssembleOrderTests(unittest.TestCase):
    def run_assemble(self, extra: list[str], exe_bytes: bytes = UNK, needles: list[bytes] | None = None):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        version = dist.set_version.read_all(ROOT)[dist.set_version.CARGO_TOML]
        fake = FakeBuild(base / "build", version, exe_bytes)
        out = base / "out"
        fake.work = base / ("out" + dist.PARTIAL_SUFFIX)

        def source_archive(work: Path, ver: str) -> Path:
            target = work / f"whosmailing-{ver}-source.tar.gz"
            with tarfile.open(target, "w:gz") as packed:
                info = tarfile.TarInfo(f"whosmailing-{ver}/README")
                info.size = 2
                packed.addfile(info, io.BytesIO(b"hi"))
            return target

        patches = [
            mock.patch.object(dist, "run", fake),
            mock.patch.object(dist, "BUILD_TARGET", base / "build"),
            mock.patch.object(dist, "BENCH_DIR", base / "bench"),
            mock.patch.object(dist, "host_os", return_value="windows"),
            mock.patch.object(dist, "build_env", return_value={}),
            mock.patch.object(dist, "npm_command", return_value=["npm"]),
            mock.patch.object(dist, "source_epoch", return_value=0),
            mock.patch.object(dist, "version_time_ms", return_value=1.0),
            mock.patch.object(dist, "build_source_archive", side_effect=source_archive),
            mock.patch.object(dist, "check_source_tag"),  # test_dist_tag.py
            mock.patch.object(dist, "builder_needles", return_value=needles or []),
            mock.patch.object(dist, "secret_problems", return_value=[]),
            mock.patch.object(dist, "import_problems", return_value=[]),  # test_dist_imports.py
            mock.patch.object(dist, "build_msix", return_value=None),  # the hook has its own tests (test_msix.py)
            mock.patch.object(dist.gen_notices, "collect", return_value=gen_notices.Result(text="notices text\n")),
        ]
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)
        flags = {f: False for f in ("--skip-release-check", "--no-installer", "--no-smoke", "--no-build", "--clean-install")}
        flags.update({"--skip-release-check": True, "--no-smoke": True})
        flags.update({f: True for f in extra})
        with mock.patch("builtins.print"):
            try:
                code = dist.assemble(flags, out)
                error = None
            except dist.DistError as problem:
                code, error = None, problem
        return code, error, fake, out, base

    def tauri_commands(self, fake: FakeBuild) -> list[list[str]]:
        return [c for c in fake.commands if "tauri" in c]

    def test_with_an_installer_there_is_one_tauri_build_and_it_bundles(self) -> None:
        code, error, fake, out, _ = self.run_assemble([])
        self.assertIsNone(error)
        self.assertEqual(code, 0)
        builds = self.tauri_commands(fake)
        self.assertEqual(len(builds), 1, fake.commands)
        self.assertIn("--bundles", builds[0])
        self.assertNotIn("--no-bundle", builds[0])
        self.assertEqual(fake.stage_seen, sorted(dist.INSTALL_TEXT_FILES), "the text files exist before the build starts")
        names = sorted(p.name for p in out.iterdir())
        self.assertTrue(any(n.endswith("-setup.exe") for n in names), names)
        self.assertTrue(any(n.endswith(".zip") for n in names), names)
        self.assertIn("SHA256SUMS", names)
        self.assertFalse(out.with_name("out" + dist.PARTIAL_SUFFIX).exists())

    def test_without_an_installer_the_build_has_no_bundle(self) -> None:
        code, error, fake, out, _ = self.run_assemble(["--no-installer"])
        self.assertEqual((code, error), (0, None))
        builds = self.tauri_commands(fake)
        self.assertEqual(len(builds), 1)
        self.assertIn("--no-bundle", builds[0])
        self.assertNotIn("--bundles", builds[0])
        self.assertFalse(any(p.name.endswith("-setup.exe") for p in out.iterdir()))

    def test_the_zip_holds_the_executable_the_build_left(self) -> None:
        _, _, fake, out, _ = self.run_assemble([])
        archive = next(out.glob("*.zip"))
        with zipfile.ZipFile(archive) as packed:
            member = next(n for n in packed.namelist() if n.endswith("/whosmailing-app.exe"))
            self.assertEqual(packed.read(member), UNK)

    def test_a_failed_check_finishes_nothing(self) -> None:
        code, error, _, out, base = self.run_assemble([], exe_bytes=UNK + b"LEAKED-NAME", needles=[b"leaked-name"])
        self.assertIsNotNone(error)
        self.assertIn("builder's home folder", str(error))
        self.assertFalse(out.exists(), "no finished folder")
        self.assertTrue((base / ("out" + dist.PARTIAL_SUFFIX)).is_dir())

    def test_a_partial_folder_from_an_earlier_run_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / ("out" + dist.PARTIAL_SUFFIX)).mkdir()
            with mock.patch.object(dist, "validate_repository_url", return_value=None), mock.patch("builtins.print"):
                with self.assertRaises(dist.DistError):
                    dist.assemble({"--skip-release-check": True, "--no-installer": True, "--no-smoke": True, "--no-build": True, "--clean-install": False}, Path(tmp) / "out")

    def test_no_build_builds_no_installer(self) -> None:
        # nothing exists in the mocked build folder, so the run stops at the missing executables, before any command
        _, error, fake, _, _ = self.run_assemble(["--no-build"])
        self.assertIn("is missing", str(error))
        self.assertEqual(fake.commands, [])


class ArchiveExecutableTests(unittest.TestCase):
    def archives(self, tmp: Path, data: bytes) -> list[Path]:
        zipped = tmp / "a.zip"
        with zipfile.ZipFile(zipped, "w") as packed:
            packed.writestr("WhosMailing-1.0.0/app.exe", data)
        tarred = tmp / "a.tar.gz"
        with tarfile.open(tarred, "w:gz") as packed:
            info = tarfile.TarInfo("WhosMailing-1.0.0/app.exe")
            info.size = len(data)
            packed.addfile(info, io.BytesIO(data))
        return [zipped, tarred]

    def test_equal_differing_only_by_bundle_type_and_different(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            (tmp / "app.exe").write_bytes(UNK)
            for archive in self.archives(tmp, UNK):
                self.assertEqual(dist.archive_executable_problems(archive, tmp, ["app.exe"]), ([], []))
            for archive in self.archives(tmp, NSS):
                problems, notes = dist.archive_executable_problems(archive, tmp, ["app.exe"])
                self.assertEqual((problems, len(notes)), ([], 1))
            for archive in self.archives(tmp, UNK + b"other"):
                problems, _ = dist.archive_executable_problems(archive, tmp, ["app.exe"])
                self.assertEqual(len(problems), 1)
            problems, _ = dist.archive_executable_problems(self.archives(tmp, UNK)[0], tmp, ["missing.exe"])
            self.assertEqual(len(problems), 1)


if __name__ == "__main__":
    unittest.main()
