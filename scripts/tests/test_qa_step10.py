"""QA step 10 (spec 10): hostile inputs of `msix.py`, the site scripts, `publish_source.py` and the DLL check.

Fake data only. A test marked `defect` asserts the expected behaviour of a reproduced defect and is skipped until it is
fixed; `WHOSMAILING_QA_DEFECTS=1` runs those too. Remove the mark with the fix."""

from __future__ import annotations

import hashlib
import io
import os
import random
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import xml.etree.ElementTree
import zipfile
from pathlib import Path
from unittest import mock

import _paths
import dist
import msix
import publish_source
from publication import test_publish_source, test_site
from release import test_dist_imports, test_msix

ROOT = _paths.ROOT
NS = test_msix.NS


def defect(reason: str):
    return unittest.skipUnless(os.environ.get("WHOSMAILING_QA_DEFECTS"), f"QA: {reason}")


# --- msix.py ------------------------------------------------------------------------------------------------------


class QaIdentityTests(unittest.TestCase):
    def test_hostile_values_stay_values_in_the_manifest(self) -> None:
        for publisher, display in (
            ('CN=a&b "q" \'r\' <x>', 'P & "Co" </PublisherDisplayName><x/>'),
            ('CN="Acme, Inc." /><Capability Name="documentsLibrary', "@VERSION@ {x} $(y) %PATH%"),
            ("CN=Zo\u00e9 Zoe\u0308", "\u05d0\u05d1 \u6f22"),
        ):
            env = {msix.ENV_NAME: "abc.def", msix.ENV_PUBLISHER: publisher, msix.ENV_DISPLAY: display}
            text = msix.manifest_text(msix.identity_from_env(env), "1.0.0.0")
            self.assertEqual(msix.manifest_problems(text), [], publisher)
            root = xml.etree.ElementTree.fromstring(text.encode())
            self.assertEqual(root.find(f"{NS}Identity").get("Publisher"), publisher)
            self.assertEqual(root.find(f"{NS}Properties/{NS}PublisherDisplayName").text, display)

    def test_newlines_controls_invisibles_and_long_values_are_refused(self) -> None:
        good = {msix.ENV_NAME: "abc.def", msix.ENV_PUBLISHER: "CN=x", msix.ENV_DISPLAY: "x"}
        for key, value in (
            (msix.ENV_NAME, "abc\n"), (msix.ENV_NAME, "a" * 51), (msix.ENV_NAME, "ab"), (msix.ENV_NAME, "abc\u00e9"),
            (msix.ENV_NAME, 'a"b<c'), (msix.ENV_PUBLISHER, "CN=x\n"), (msix.ENV_PUBLISHER, "CN=x\r\ny"),
            (msix.ENV_PUBLISHER, "CN=x\u202e"), (msix.ENV_PUBLISHER, "cn=x"), (msix.ENV_PUBLISHER, " CN=x"),
            (msix.ENV_DISPLAY, "a" * 257), (msix.ENV_DISPLAY, "a\u200bb"), (msix.ENV_DISPLAY, "a\tb"),
        ):
            with self.assertRaises(msix.UsageError, msg=repr((key, value))):
                msix.identity_from_env({**good, key: value})

    def test_no_0_x_spelling_takes_a_real_identity(self) -> None:
        env = test_msix.REAL
        for version in ("0.0.1", "0.11.0", "00.1.0", "0.65535.65535"):
            with self.assertRaises(msix.MsixError, msg=version):
                msix.identity_for(version, env)

    def test_a_missing_sdk_tool_is_a_usage_error(self) -> None:
        with self.assertRaises(msix.UsageError):
            msix.find_makeappx({msix.ENV_MAKEAPPX: str(ROOT / "no-such-tool.exe")})
        self.assertIsNone(msix.find_makeappx({}))
        self.assertIsNone(msix.find_makeappx({"ProgramFiles(x86)": str(ROOT / "no-such-folder")}))


class QaArchiveTests(test_msix.BuildTests):
    """Altered inputs and refused outputs, with the SDK tools replaced."""

    # the inherited tests already run in `test_msix`
    test_the_layout_is_the_closed_list_with_the_zip_s_executable = None
    test_without_the_exact_marker_nothing_is_built = None
    test_a_package_over_25_mb_fails = None
    test_the_zip_and_the_installer_never_hold_the_marker = None
    test_a_placeholder_is_never_in_the_sums_and_a_real_package_is = None
    test_without_makeappx_the_layout_is_complete_and_nothing_is_packed = None
    test_an_existing_package_and_a_foreign_file_in_the_layout_are_refused = None
    test_a_planted_home_path_and_a_damaged_zip_fail = None
    test_the_probe_is_never_written_into_dist = None

    def test_a_truncated_or_foreign_archive_is_a_clear_failure_and_builds_nothing(self) -> None:
        whole = self.archive.read_bytes()
        for label, data in (("empty", b""), ("half", whole[: len(whole) // 2]), ("tail", whole[100:]), ("text", b"PK not a zip" * 9)):
            self.archive.write_bytes(data)
            with self.subTest(label), self.assertRaises(msix.MsixError):
                self.build()
        self.assertFalse((self.base / "layout").exists())

    def test_an_output_folder_that_is_there_keeps_its_other_files(self) -> None:
        (self.base / "out").mkdir()
        (self.base / "out" / "keep.txt").write_bytes(b"k")
        self.build()
        self.assertEqual((self.base / "out" / "keep.txt").read_bytes(), b"k")

    def test_a_package_over_the_gate_is_not_left_behind(self) -> None:
        with mock.patch.object(dist, "GATE_ARTIFACT_BYTES", 10), self.assertRaises(msix.MsixError):
            self.build()
        self.assertEqual(list((self.base / "out").glob("*.msix")), [])

    def test_an_altered_archive_given_by_name_is_refused(self) -> None:
        listed = dist.sha256_file(self.archive)
        test_msix.make_zip(self.archive, exe=b"MZ whosmailing-store-1\n altered")
        (self.base / "SHA256SUMS").write_text(f"{listed}  {self.archive.name}\n", encoding="utf-8")
        args = ["--dist", str(self.base), "--archive", str(self.archive), "--out", str(self.base / "o"), "--layout", str(self.base / "l")]
        with mock.patch.dict("os.environ", self.env), mock.patch.object(msix.set_version, "read_all", return_value={msix.set_version.CARGO_TOML: "1.0.0"}):
            self.assertNotEqual(msix.main(args), 0)

    def test_an_executable_that_does_not_know_the_marker_is_refused(self) -> None:
        # The bytes the shell embeds are `msix.MARKER_BYTES`; an executable without them never reads the marker.
        test_msix.make_zip(self.archive, exe=b"MZ a build from before the Store variant")
        with self.assertRaises(msix.MsixError):
            self.build()


# --- the site -----------------------------------------------------------------------------------------------------


class QaSiteTests(test_site.SiteTest):
    # the inherited tests already run in `test_site`
    for _name in [n for n in vars(test_site.SiteTest) if n.startswith("test_")]:
        locals()[_name] = None
    del _name

    def test_each_missing_publication_value_alone_refuses_a_release(self) -> None:
        for number, name in enumerate(test_site.FULL):
            with self.subTest(name):
                environ = {k: v for k, v in test_site.FULL.items() if k != name}
                out = self.temp / f"out{number}"
                values = self.build(environ, out)
                self.assertTrue(check_site_of(self, out, values, True), name)
                self.assertEqual(check_site_of(self, out, values, False), [])

    def test_a_host_without_a_telephone_is_released(self) -> None:
        values = self.build({**test_site.FULL, "WHOSMAILING_SITE_HOST_PHONE": "none"})
        self.assertEqual(self.check(values, release=True), [])

    def test_hostile_values_are_refused_or_stay_text(self) -> None:
        hostile = (
            '"><script>alert(1)</script>', "javascript:alert(1)", "http://example.org", "https://a@evil.example",
            "https://example.org/\nx", "https://example.org/\u202e", "https://ex\u00e4mple.org", "https://" + "a" * 5000,
            "x" * 100_000, "{contact} [a](store) **b** {{@store}}", "'; DROP", "\u0000",
        )
        refused = 0
        for name in test_site.FULL:
            for number, value in enumerate(hostile):
                with self.subTest(name=name, value=value[:40]):
                    try:
                        values = test_site.build_site.read_values({**test_site.FULL, name: value})
                    except test_site.build_site.SiteError as error:
                        self.assertIn(name, str(error))
                        self.assertNotIn("alert(1)", str(error))
                        refused += 1
                        continue
                    out = self.temp / f"h-{name}-{number}"
                    test_site.build_site.build(out, self.dist, values, self.site)
                    for page in out.rglob("*.html"):
                        self.assertNotIn("<script", page.read_text(encoding="utf-8").lower(), page.name)
        self.assertGreater(refused, 60)

    def test_every_link_and_anchor_resolves_and_each_page_is_titled(self) -> None:
        self.build()
        pages = {p.relative_to(self.out).as_posix(): p.read_text(encoding="utf-8") for p in self.out.rglob("*.html")}
        english = sorted(n[3:] for n in pages if n.startswith("en/"))
        self.assertEqual(english, sorted(n[3:] for n in pages if n.startswith("fr/")))
        for name, text in pages.items():
            folder = (self.out / name).parent
            if "/" in name:
                self.assertIn(f'<html lang="{name[:2]}">', text)
            self.assertEqual(len(re.findall(r"<title>[^<]+</title>", text)), 1, name)
            for target in re.findall(r'(?:href|src)="([^"]*)"', text):
                if re.match(r"[a-z]+:", target):
                    continue
                path, _, anchor = target.partition("#")
                goal = folder / path if path else self.out / name
                self.assertTrue(goal.is_file(), f"{name}: {target}")
                if anchor:
                    self.assertIn(f'id="{anchor}"', goal.read_text(encoding="utf-8"), f"{name}: {target}")

    def test_the_text_colors_and_the_example_picture_are_readable(self) -> None:
        css = (self.site / "assets" / "style.css").read_text(encoding="utf-8")
        light_block, dark_block = css.split("prefers-color-scheme: dark")
        light = dict(re.findall(r"--([a-z-]+):\s*(#[0-9a-f]{6})", light_block))
        dark = {**light, **dict(re.findall(r"--([a-z-]+):\s*(#[0-9a-f]{6})", dark_block.split("\n}")[0]))}
        pairs = [(i, g) for i in ("text", "muted", "link") for g in ("bg", "surface")] + [("accent-ink", "accent"), ("warn-ink", "warn-bg")]
        for theme in (light, dark):
            for ink, ground in pairs:
                self.assertGreaterEqual(ratio(theme[ink], theme[ground]), 4.5, (ink, ground))
        self.build()
        picture = (self.out / "en" / "index.html").read_text(encoding="utf-8")
        inks = set(re.findall(r'<text [^>]*fill="(#[0-9A-F]{6})"', picture))
        for fill in re.findall(r'<rect [^>]*fill="(#[0-9A-F]{6})"', picture):
            for ink in inks:
                self.assertGreaterEqual(ratio(ink.lower(), fill.lower()), 4.5, fill)

    def test_a_third_language_added_by_the_documented_steps(self) -> None:
        tree = self.add_language()
        for script in ("public/build_site.py", "public/check_site.py"):
            done = subprocess.run(
                [sys.executable, "-X", "utf8", str(tree / "scripts" / script), "--dist", str(self.dist)],
                capture_output=True, text=True, encoding="utf-8", env={**os.environ, **test_site.FULL}, check=False,
            )
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertTrue((tree / "target" / "site-out" / "it" / "privacy.html").is_file())

    def test_a_third_language_keeps_its_own_colon_spacing(self) -> None:
        tree = self.add_language()
        subprocess.run([sys.executable, str(tree / "scripts" / "public" / "build_site.py"), "--dist", str(self.dist)], capture_output=True, check=True)
        self.assertNotIn("</code>\u00a0:", (tree / "target" / "site-out" / "it" / "privacy.html").read_text(encoding="utf-8"))

    def add_language(self) -> Path:
        """A throwaway copy of what the site scripts read, plus Italian as `site/locale/README.md` says (English texts)."""
        tree = self.temp / "tree"
        for folder in ("scripts", "site", "app/src-tauri/locale", "app/src-tauri/icons"):
            shutil.copytree(ROOT / folder, tree / folder, ignore=shutil.ignore_patterns("__pycache__", "tests"))
        for file in ("crates/net/src/endpoints.rs", "crates/model/src/color.rs", "Cargo.toml", "CHANGELOG.md", "docs/USER-GUIDE.md", "docs/USER-GUIDE.fr.md"):
            (tree / file).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / file, tree / file)
        shutil.copy2(tree / "site/locale/en.json", tree / "site/locale/it.json")
        shutil.copy2(tree / "app/src-tauri/locale/en.json", tree / "app/src-tauri/locale/it.json")
        shutil.copy2(tree / "docs/USER-GUIDE.md", tree / "docs/USER-GUIDE.it.md")
        with open(tree / "scripts/public/check_site.py", "r+", encoding="utf-8", newline="\n") as handle:
            text = handle.read().replace(
                'PASSWORD_WORD = {"en": r"passwords?",', 'ALLOWED_PASSWORD["it"] = ALLOWED_PASSWORD["en"]\nPASSWORD_WORD = {"it": r"passwords?", "en": r"passwords?",'
            )
            handle.seek(0)
            handle.write(text)
        rules = tree / "scripts/locale_sheet.py"
        text = rules.read_text(encoding="utf-8").replace('\nif __name__ == "__main__":', '\nLANGUAGE_RULES["it"] = LANGUAGE_RULES["en"]\n\nif __name__ == "__main__":')
        rules.write_bytes(text.encode("utf-8"))
        return tree


def check_site_of(case, out: Path, values, release: bool) -> list[str]:
    return test_site.check_site.check(out, case.dist, values, release, case.site)


def ratio(first: str, second: str) -> float:
    high, low = sorted((test_site.check_site.luminance(first), test_site.check_site.luminance(second)), reverse=True)
    return (high + 0.05) / (low + 0.05)


# --- publish_source.py --------------------------------------------------------------------------------------------


class QaPublishTests(test_publish_source.PublishTest):
    # the inherited tests already run in `test_publish_source`
    for _name in [n for n in vars(test_publish_source.PublishTest) if n.startswith("test_")]:
        locals()[_name] = None
    del _name

    def test_every_unsafe_member_writes_nothing(self) -> None:
        prefix = test_publish_source.PREFIX
        outside = self.root / "outside.txt"
        names = (
            "../outside.txt", f"{prefix}/../../outside.txt", "/abs.txt", "C:/abs.txt", f"{prefix}/c:d", f"{prefix}\\..\\x",
            f"{prefix}/.git/config", f"{prefix}/a/.GIT/x", f"{prefix}/.git./x", f"{prefix}/.git /x", f"{prefix}//x",
            f"{prefix}/./x", "other/x", f"{prefix}x/y",
        )
        for name in names:
            with self.subTest(name):
                self.archive({**self.good(), name: b"x"})
                with self.assertRaises(publish_source.build_site.SiteError):
                    self.publish()
                self.assertFalse(self.out.exists())
                self.assertFalse(outside.exists())
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.FIFOTYPE, tarfile.CHRTYPE):
            with self.subTest(kind):
                with tarfile.open(self.dist / test_publish_source.NAME, "w:gz") as packed:
                    info = tarfile.TarInfo(f"{prefix}/link")
                    info.type, info.linkname = kind, "../../outside.txt"
                    packed.addfile(info)
                digest = hashlib.sha256((self.dist / test_publish_source.NAME).read_bytes()).hexdigest()
                (self.dist / "SHA256SUMS").write_bytes(f"{digest}  {test_publish_source.NAME}\n".encode())
                with self.assertRaises(publish_source.build_site.SiteError):
                    self.publish()
                self.assertFalse(self.out.exists())

    def test_a_non_empty_folder_and_its_files_are_left_alone(self) -> None:
        self.archive(self.good())
        self.out.mkdir(parents=True)
        (self.out / "README.md").write_bytes(b"mine")
        with self.assertRaises(publish_source.build_site.SiteError):
            self.publish()
        self.assertEqual([(p.name, p.read_bytes()) for p in self.out.iterdir()], [("README.md", b"mine")])

    def test_forbidden_words_are_found_in_names_and_texts(self) -> None:
        prefix = test_publish_source.PREFIX
        self.archive({**self.good(), f"{prefix}/a/Jane Roe.txt": b"x", f"{prefix}/b.json": b'{"by": "JANE ROE"}', f"{prefix}/c.md": "Zo\u00e9".encode()})
        bad = self.publish(forbid=["jane roe", "zo\u00e9"])[0]
        self.assertEqual(sorted(bad), ["a/Jane Roe.txt", "b.json", "c.md"])

    def test_a_short_forbidden_word_is_not_silently_ignored(self) -> None:
        self.archive({**self.good(), f"{test_publish_source.PREFIX}/a.md": b"by Li"})
        try:
            bad = self.publish(forbid=["Li"])[0]
        except publish_source.build_site.SiteError:
            return
        self.assertEqual(bad, ["a.md"])

    def test_a_forbidden_name_is_found_in_the_other_unicode_form(self) -> None:
        self.archive({**self.good(), f"{test_publish_source.PREFIX}/a.md": "Zoe\u0308".encode()})
        self.assertEqual(self.publish(forbid=["Zo\u00eb"])[0], ["a.md"])


# --- the DLL check of dist.py -------------------------------------------------------------------------------------


class QaImportTests(unittest.TestCase):
    def test_a_foreign_delay_import_alone_is_named(self) -> None:
        data = test_dist_imports.fake_pe([], ["Evil.DLL"])
        problems = dist.import_problems({"a.exe": data})
        self.assertEqual(len(problems), 1)
        self.assertIn("evil.dll", problems[0])

    def test_damaged_files_never_raise_anything_but_a_problem(self) -> None:
        good = test_dist_imports.fake_pe(["kernel32.dll", "ws2_32.dll"], ["shell32.dll"])
        rng = random.Random(10)
        for round_number in range(4000):
            data = bytearray(good)
            for _ in range(rng.randint(1, 6)):
                at = rng.choice((0x3C, 0x86, 0x94, 0x98, 0x110, 0x170, rng.randrange(0x80, len(data))))
                data[at] = rng.randrange(256)
            if round_number % 3 == 0:
                del data[rng.randrange(len(data)) :]
            try:
                self.assertIsInstance(dist.pe_imports(bytes(data)), list)
            except dist.DistError:
                pass


if __name__ == "__main__":
    unittest.main()
