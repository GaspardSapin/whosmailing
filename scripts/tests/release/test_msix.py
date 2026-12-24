"""Tests of `msix.py` and of its hook in `dist.py` (spec 10 D2 to D11, I79 to I84): no SDK tool, no build, no network."""

from __future__ import annotations

import re
import tempfile
import unittest
import xml.etree.ElementTree
import zipfile
from pathlib import Path
from unittest import mock

import _paths

ROOT = _paths.ROOT
import dist
import msix
import set_version
import smoke_dist

REAL = {msix.ENV_NAME: "12345Example.WhosMailing", msix.ENV_PUBLISHER: "CN=00000000", msix.ENV_DISPLAY: 'Example <&"> publisher'}
EXE = b"MZ app of the Store variant: whosmailing-store-1\n WhosMailingStore"
NS = "{http://schemas.microsoft.com/appx/manifest/foundation/windows10}"


def make_zip(path: Path, exe: bytes = EXE, damage: str | None = None) -> None:
    """A portable zip shaped like the one of `dist.py`: the app, the CLI, the text files and their sums."""
    files = {name: f"text of {name}".encode() for name in _paths.expected_install_files()}
    files.update({"whosmailing-app.exe": exe, "whosmailing.exe": b"MZ cli", "README.txt": b"readme"})
    sums = dist.sums_text({name: dist.sha256_bytes(data) for name, data in files.items()})
    if damage:
        files[damage] = files[damage] + b"changed"
    with zipfile.ZipFile(path, "w") as packed:
        for name, data in {**files, "SHA256SUMS": sums.encode()}.items():
            packed.writestr(f"WhosMailing-1/{name}", data)


def fake_pack(command: list[str]) -> None:
    """Stands in for `makeappx pack` and `makepri new`."""
    if "pack" in command:
        layout, package = Path(command[command.index("/d") + 1]), Path(command[command.index("/p") + 1])
        with zipfile.ZipFile(package, "w") as packed:
            for path in sorted(layout.rglob("*")):
                if path.is_file():
                    packed.write(path, path.relative_to(layout).as_posix())
            packed.writestr("AppxBlockMap.xml", "map")
            packed.writestr("[Content_Types].xml", "types")
    else:
        Path(command[command.index("/of") + 1]).write_bytes(b"pri")


class VersionTests(unittest.TestCase):
    def test_the_package_version_is_strictly_monotonic_and_ends_in_zero(self) -> None:
        products = ["0.0.0", "0.9.9", "0.11.0", "0.11.1", "1.0.0", "1.0.1", "1.2.0", "1.10.0", "2.0.0", "10.0.0"]
        mapped = [tuple(int(part) for part in msix.version_map(v).split(".")) for v in products]
        self.assertTrue(all(a < b for a, b in zip(mapped, mapped[1:])))
        self.assertTrue(all(len(m) == 4 and m[3] == 0 for m in mapped))
        self.assertEqual(msix.version_map("1.0.0"), "1.0.0.0")

    def test_anything_else_is_refused(self) -> None:
        for bad in ("1.0", "1.0.0.0", "a.b.c", "65536.0.0", ""):
            with self.assertRaises(msix.MsixError, msg=bad):
                msix.version_map(bad)

    def test_a_0_x_version_with_a_real_identity_is_refused_as_a_usage_error(self) -> None:
        with self.assertRaises(msix.UsageError) as caught:
            msix.identity_for("0.11.0", REAL)
        self.assertIn("1.0.0", str(caught.exception))
        self.assertTrue(msix.identity_for("0.11.0", {}).placeholder)
        self.assertFalse(msix.identity_for("1.0.0", REAL).placeholder)
        with mock.patch.dict("os.environ", REAL), self.assertRaises(dist.DistError):
            dist.check_msix_identity("0.11.0")


class IdentityTests(unittest.TestCase):
    def test_all_three_or_none(self) -> None:
        self.assertEqual(msix.identity_from_env({}), msix.PLACEHOLDER)
        with self.assertRaises(msix.UsageError):
            msix.identity_from_env({msix.ENV_NAME: "a.name"})

    def test_a_bad_value_is_refused_without_being_printed(self) -> None:
        for key, value in ((msix.ENV_NAME, "bad name!"), (msix.ENV_PUBLISHER, "zzz-value"), (msix.ENV_DISPLAY, "two\nlines")):
            with self.assertRaises(msix.UsageError) as caught:
                msix.identity_from_env({**REAL, key: value})
            self.assertNotIn(value, str(caught.exception))


class ManifestTests(unittest.TestCase):
    def test_the_generated_manifest_is_the_closed_one(self) -> None:
        identity = msix.identity_from_env(REAL)
        text = msix.manifest_text(identity, "1.0.0.0")
        self.assertEqual(msix.manifest_problems(text), [])
        root = xml.etree.ElementTree.fromstring(text.encode())
        self.assertEqual(root.find(f"{NS}Identity").get("Name"), identity.name)
        self.assertEqual(root.find(f"{NS}Properties/{NS}PublisherDisplayName").text, identity.publisher_display)
        family = root.find(f"{NS}Dependencies/{NS}TargetDeviceFamily")
        self.assertEqual((family.get("Name"), family.get("MinVersion")), ("Windows.Desktop", "10.0.22000.0"))
        application = root.find(f"{NS}Applications/{NS}Application")
        self.assertEqual(application.get("Executable"), "whosmailing-app.exe")
        self.assertNotRegex(text, r"@[A-Z_]+@")

    def test_the_languages_are_the_app_s_english_first(self) -> None:
        root = xml.etree.ElementTree.fromstring(msix.manifest_text(msix.PLACEHOLDER, "0.1.0.0").encode())
        tags = [r.get("Language") for r in root.find(f"{NS}Resources")]
        self.assertEqual(tags[0], "en")
        self.assertEqual(sorted(tags), _paths.codes())
        self.assertEqual(msix.manifest_languages(("de", "en", "fr")), ["en", "de", "fr"])

    def test_the_application_and_every_element_and_attribute_are_closed(self) -> None:
        good = msix.manifest_text(msix.PLACEHOLDER, "0.1.0.0")
        probe = msix.manifest_text(msix.PLACEHOLDER, "0.1.0.0", probe=True)
        start, end = good.index("<Application "), good.index("</Application>") + len("</Application>")
        application = good[start:end]
        planted = {
            "a second application": good.replace(application, application + application.replace('Id="WhosMailing"', 'Id="Other"')),
            "the same application twice": good.replace(application, application + application),
            "no application": good.replace(application, ""),
            "another executable": good.replace('Executable="whosmailing-app.exe"', 'Executable="cmd.exe"'),
            "another id": good.replace('Id="WhosMailing"', 'Id="Other"'),
            "another entry point": good.replace("Windows.FullTrustApplication", "Other.EntryPoint"),
            "no entry point": good.replace(' EntryPoint="Windows.FullTrustApplication"', ""),
            "an unknown attribute": good.replace("<Application ", '<Application Extra="1" '),
            "a namespaced attribute": good.replace("<Application ", '<Application uap:Executable="cmd.exe" '),
            "an attribute on the root": good.replace("<Package", '<Package Extra="1"', 1),
            "an attribute on a text element": good.replace("<Logo>", '<Logo Extra="1">'),
            "a known element out of place": good.replace("<Properties>", '<Properties><Application Id="X" />'),
            "a known name in another namespace": good.replace("</Properties>", "<uap:Logo>x</uap:Logo></Properties>"),
            "a second identity": good.replace("<Properties>", '<Identity Name="x" /><Properties>'),
            "another device family": good.replace('Name="Windows.Desktop"', 'Name="Windows.Universal"'),
            "no device family name": good.replace(' Name="Windows.Desktop"', ""),
            "a document type": good.replace("<Package", "<!DOCTYPE Package><Package", 1),
        }
        for case, text in planted.items():
            self.assertNotEqual(text, good, case)
            self.assertTrue(msix.manifest_problems(text), case)
        self.assertEqual(msix.manifest_problems(probe, probe=True), [])
        self.assertTrue(msix.manifest_problems(probe, probe=False))
        self.assertTrue(msix.manifest_problems(good, probe=True))
        self.assertTrue(msix.manifest_problems(probe.replace('Executable="msix_probe.exe"', 'Executable="whosmailing-app.exe"')))

    def test_each_forbidden_addition_is_found(self) -> None:
        good = msix.manifest_text(msix.PLACEHOLDER, "0.1.0.0")
        for before, addition in (
            ("</Capabilities>", '<Capability Name="internetClientServer" />'),
            ("</Capabilities>", '<Capability Name="privateNetworkClientServer" />'),
            ("</Capabilities>", '<rescap:Capability Name="unvirtualizedResources" />'),
            ("</Capabilities>", '<rescap:Capability Name="broadFileSystemAccess" />'),
            ("</Capabilities>", '<DeviceCapability Name="webcam" />'),
            ("</Application>", "<Extensions />"),
            ("</Application>", '<uap:Extension Category="windows.protocol" />'),
        ):
            self.assertTrue(msix.manifest_problems(good.replace(before, addition + before)), addition)
        self.assertTrue(msix.manifest_problems(good.replace('<Capability Name="internetClient" />', "")))
        self.assertTrue(msix.manifest_problems("<Package>"))

    def test_the_probe_has_its_own_identity_and_the_rust_source_knows_it(self) -> None:
        text = msix.manifest_text(msix.PLACEHOLDER, "0.1.0.0", probe=True)
        self.assertEqual(msix.manifest_problems(text), [])
        self.assertIn(f'Name="{msix.PROBE_IDENTITY_NAME}"', text)
        self.assertIn('Executable="msix_probe.exe"', text)
        source = msix.PROBE_SOURCE.read_text(encoding="utf-8")
        self.assertIn(f'const PROBE_IDENTITY_NAME: &str = "{msix.PROBE_IDENTITY_NAME}";', source)
        services = re.findall(r'"(WhosMailing[^"]*test[^"]*)"', source)
        self.assertTrue(services and all(s.startswith("WhosMailing.test.") for s in services))
        self.assertNotRegex(source, r"KeyringStore::(new|default|for_)")


class AssetTests(unittest.TestCase):
    def test_png_round_trip_and_scaling_keeps_a_flat_color_and_ignores_transparent_color(self) -> None:
        rows = bytes((10, 20, 30, 255)) * 16
        self.assertEqual(msix.read_png(msix.write_png(4, 4, rows)), (4, 4, rows))
        self.assertEqual(msix.scale_square(4, rows, 3), bytes((10, 20, 30, 255)) * 9)
        half = bytes((200, 0, 0, 255)) + bytes((0, 250, 0, 0))
        self.assertEqual(msix.scale_square(2, half * 2, 1), bytes((200, 0, 0, 128)))

    def test_every_listed_asset_has_its_size_and_the_manifest_names_are_listed(self) -> None:
        with mock.patch.object(msix, "scale_square", side_effect=lambda size, rows, side: bytes(side * side * 4)):
            assets = msix.render_assets()
        for name, side in msix.asset_list():
            self.assertEqual(msix.read_png(assets[f"Assets/{name}"])[:2], (side, side), name)
        template = msix.MANIFEST_TEMPLATE.read_text(encoding="utf-8")
        for name in re.findall(r"Assets\\([A-Za-z0-9]+\.png)", template):
            self.assertIn(f"Assets/{name}", assets)

    def test_a_missing_icon_fails(self) -> None:
        with self.assertRaises(msix.MsixError):
            msix.render_assets(ROOT / "app" / "no-such-icon.png")


class BuildTests(unittest.TestCase):
    """The layout and the package with the SDK tools replaced."""

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.archive = self.base / "WhosMailing-1.0.0-windows-x86_64.zip"
        make_zip(self.archive)
        for name in ("makeappx.exe", "makepri.exe"):
            (self.base / name).write_bytes(b"")
        self.env = {msix.ENV_MAKEAPPX: str(self.base / "makeappx.exe")}
        for patch in (
            mock.patch.object(msix, "run_tool", fake_pack),
            mock.patch.object(msix, "render_assets", return_value={"Assets/StoreLogo.png": b"png"}),
            mock.patch.object(dist, "builder_needles", return_value=[b"planted-home-path"]),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def build(self, env: dict[str, str] | None = None, out: str = "out") -> msix.Built:
        return msix.build_release(self.archive, self.base / out, "1.0.0", self.env if env is None else env, self.base / "layout")

    def test_the_layout_is_the_closed_list_with_the_zip_s_executable(self) -> None:
        built = self.build()
        names = sorted(p.relative_to(built.layout).as_posix() for p in built.layout.rglob("*") if p.is_file())
        expected = ["AppxManifest.xml", "Assets/StoreLogo.png", "resources.pri", "whosmailing-app.exe", *_paths.expected_install_files(), "store-package"]
        self.assertEqual(names, sorted(expected))
        self.assertEqual(built.package.name, "WhosMailing_1.0.0_x64-unreserved.msix")
        with zipfile.ZipFile(built.package) as packed:
            self.assertEqual(packed.read("whosmailing-app.exe"), EXE)
            self.assertNotIn("whosmailing.exe", packed.namelist())
            self.assertEqual(packed.read("store-package"), b"whosmailing-store-1\n")

    def test_without_the_exact_marker_nothing_is_built(self) -> None:
        self.assertEqual(msix.marker_bytes(), b"whosmailing-store-1\n")
        for content in (None, b"", b"whosmailing-store-1\r\n"):
            marker = self.base / "store-package"
            if content is not None:
                marker.write_bytes(content)
            with mock.patch.object(msix, "MARKER", marker), self.assertRaisesRegex(msix.MsixError, "marker"):
                self.build()
        self.assertFalse((self.base / "layout").exists())

    def test_a_package_over_25_mb_fails(self) -> None:
        with mock.patch.object(dist, "GATE_ARTIFACT_BYTES", 10), self.assertRaisesRegex(msix.MsixError, "gate"):
            self.build()

    def test_the_zip_and_the_installer_never_hold_the_marker(self) -> None:
        self.assertNotIn("store-package", dist.INSTALL_TEXT_FILES)
        contents = dist.archive_contents("1.0.0", self.base, self.base / "n", "s", True)
        self.assertNotIn("store-package", contents)

    def test_a_placeholder_is_never_in_the_sums_and_a_real_package_is(self) -> None:
        out = self.base / "out"
        out.mkdir()
        (out / "SHA256SUMS").write_text("0" * 64 + "  other\n", encoding="utf-8")
        self.build()
        self.assertNotIn("msix", (out / "SHA256SUMS").read_text(encoding="utf-8"))
        real = self.build({**self.env, **REAL})
        self.assertEqual(real.package.name, "WhosMailing_1.0.0_x64.msix")
        self.assertIn(f"{dist.sha256_file(real.package)}  {real.package.name}\n", (out / "SHA256SUMS").read_text(encoding="utf-8"))
        record = real.package.with_suffix(".msix.json").read_text(encoding="utf-8")
        self.assertIn('"packageVersion": "1.0.0.0"', record)
        self.assertNotIn(REAL[msix.ENV_PUBLISHER], record)

    def test_without_makeappx_the_layout_is_complete_and_nothing_is_packed(self) -> None:
        built = self.build({})
        self.assertIsNone(built.package)
        self.assertTrue((built.layout / "whosmailing-app.exe").is_file())
        self.assertFalse((self.base / "out").exists())
        self.assertIsNone(msix.find_makeappx({}))

    def test_an_existing_package_and_a_foreign_file_in_the_layout_are_refused(self) -> None:
        self.build()
        with self.assertRaisesRegex(msix.MsixError, "exists already"):
            self.build()
        (self.base / "layout" / "whosmailing.exe").write_bytes(b"cli")
        with self.assertRaisesRegex(msix.MsixError, "not of the package"):
            self.build(out="other")

    def test_a_planted_home_path_and_a_damaged_zip_fail(self) -> None:
        make_zip(self.archive, exe=b"MZ Planted-Home-Path " + EXE)
        with self.assertRaisesRegex(msix.MsixError, "home folder"):
            self.build()
        make_zip(self.archive, damage="whosmailing-app.exe")
        with self.assertRaisesRegex(msix.MsixError, "SHA256SUMS"):
            self.build(out="other")

    def test_an_executable_without_the_store_names_is_refused_and_leaves_nothing(self) -> None:
        for exe in (b"MZ old build", b"MZ whosmailing-store-1\n", b"MZ WhosMailingStore"):
            make_zip(self.archive, exe=exe)
            with self.assertRaisesRegex(msix.MsixError, "Store marker"):
                self.build()
        self.assertEqual(list(self.base.glob("out/**/*")), [])
        channel = (_paths.ROOT / "app" / "src-tauri" / "src" / "channel.rs").read_text(encoding="utf-8")
        self.assertIn(f'const STORE_NAME: &str = "{msix.STORE_FOLDER_NAME.decode()}";', channel)

    def test_the_sums_next_to_an_archive_are_checked_and_needed_by_a_real_identity(self) -> None:
        msix.check_sums(self.archive, required=False)
        with self.assertRaises(msix.UsageError):
            msix.check_sums(self.archive, required=True)
        sums = self.base / "SHA256SUMS"
        for text in ("", f"{'0' * 64}  {self.archive.name}\n", f"{dist.sha256_file(self.archive)}  other.zip\n"):
            sums.write_text(text, encoding="utf-8")
            with self.assertRaisesRegex(msix.MsixError, "does not match"):
                msix.check_sums(self.archive, required=False)
        sums.write_text(f"{dist.sha256_file(self.archive)}  {self.archive.name}\n", encoding="utf-8")
        msix.check_sums(self.archive, required=True)

    def test_blank_and_reserved_identity_values_are_refused_early(self) -> None:
        for key, value in (
            (msix.ENV_PUBLISHER, "CN="), (msix.ENV_PUBLISHER, "CN=   "), (msix.ENV_PUBLISHER, "CN=, O=x"),
            (msix.ENV_DISPLAY, "   "), (msix.ENV_NAME, "CON"), (msix.ENV_NAME, "nul.app"), (msix.ENV_NAME, "Lpt1.x"),
            (msix.ENV_NAME, "abc."), (msix.ENV_NAME, "xn--abc"), (msix.ENV_NAME, "a.xn--b"),
        ):
            with self.assertRaises(msix.UsageError, msg=repr(value)):
                msix.identity_from_env({**REAL, key: value})
        msix.identity_from_env({**REAL, msix.ENV_NAME: "Console.App"})

    def test_the_probe_is_never_written_into_dist(self) -> None:
        exe = self.base / "msix_probe.exe"
        exe.write_bytes(b"MZ probe")
        patch = mock.patch.object(dist, "import_problems", return_value=[])
        patch.start()
        self.addCleanup(patch.stop)
        with self.assertRaises(msix.UsageError):
            msix.build_probe(dist.DEFAULT_OUT / "x", "1.0.0", exe, self.env)
        built = msix.build_probe(self.base / "probe", "1.0.0", exe, {**self.env, **REAL})
        self.assertTrue(built.placeholder)
        self.assertTrue(built.package.name.endswith("-probe-unreserved.msix"))


class DistHookTests(unittest.TestCase):
    def test_a_probe_file_among_the_artifacts_is_found_and_its_source_is_not(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            with zipfile.ZipFile(out / "a.zip", "w") as packed:
                packed.writestr("x/msix_probe.rs", "source")
            self.assertEqual(dist.probe_problems(out), [])
            with zipfile.ZipFile(out / "b.msix", "w") as packed:
                packed.writestr("msix_probe.exe", "MZ")
            (out / "WhosMailing-probe-unreserved.msix").write_bytes(b"PK\x05\x06" + bytes(18))
            self.assertEqual(len(dist.probe_problems(out)), 2)

    def test_the_path_scan_reads_the_members_of_an_msix(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            package = Path(tmp) / "a.msix"
            with zipfile.ZipFile(package, "w", zipfile.ZIP_DEFLATED) as packed:
                packed.writestr("member", b"xx planted-home-path " * 10)
            self.assertEqual([n for n, _ in dist.artifact_leaks(package, [b"planted-home-path"])], ["a.msix!member"])

    def test_without_makeappx_dist_says_so_and_goes_on(self) -> None:
        with mock.patch.object(msix, "find_makeappx", return_value=None), mock.patch("builtins.print") as printed:
            self.assertIsNone(dist.build_msix(Path("w"), Path("a.zip"), "1.0.0"))
        self.assertIn("no MSIX", printed.call_args[0][0])


class SmokeLayoutTests(unittest.TestCase):
    def test_the_layout_must_be_complete_and_hold_no_other_executable(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            layout = Path(tmp)
            self.assertTrue(smoke_dist.msix_layout_problems(layout))
            for name in ("AppxManifest.xml", "whosmailing-app.exe", "store-package", *_paths.expected_install_files()):
                (layout / name).write_bytes(b"x")
            self.assertEqual(smoke_dist.msix_layout_problems(layout), [])
            (layout / "whosmailing.exe").write_bytes(b"x")
            self.assertEqual(len(smoke_dist.msix_layout_problems(layout)), 1)

    def test_the_app_is_not_started_when_its_folders_cannot_be_moved(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(smoke_dist, "msix_layout_problems", return_value=[]), mock.patch.object(smoke_dist, "known_folders_under", return_value=False), mock.patch.object(smoke_dist, "watch_app") as app:
                self.assertIsNone(smoke_dist.check_layout(Path(tmp), 1, [], Path(tmp) / "scratch"))
            app.assert_not_called()

    def test_the_layout_environment_stays_inside_its_folder_and_names_no_database(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            env = smoke_dist.layout_env(Path(tmp))
            self.assertNotIn("WHOSMAILING_DB", env)
            for name in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "WEBVIEW2_USER_DATA_FOLDER"):
                self.assertTrue(env[name].startswith(tmp), name)
            self.assertTrue((Path(tmp) / "AppData" / "Roaming").is_dir())

    def test_layout_cannot_be_mixed_with_an_archive(self) -> None:
        with mock.patch("sys.stderr"):
            self.assertEqual(smoke_dist.main(["--layout", "d", "--archive", "a.zip"]), 2)


class ArgumentTests(unittest.TestCase):
    def test_usage(self) -> None:
        self.assertEqual(msix.parse_args(["--probe"]), {"--probe": "yes"})
        for bad in (["--probe", "--dist", "d"], ["--probe-exe", "e"], ["--out"], ["--nope"]):
            self.assertIsNone(msix.parse_args(bad), bad)

    def test_version_map_is_printed(self) -> None:
        with mock.patch("builtins.print") as printed:
            self.assertEqual(msix.main(["--version-map", "1.0.0"]), 0)
        printed.assert_called_once_with("1.0.0.0")
        self.assertTrue(set_version.is_valid_version("1.0.0"))


if __name__ == "__main__":
    unittest.main()
