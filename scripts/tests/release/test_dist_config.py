"""Tests of the five text files of the install folder and of the build-time `--config` override (spec 08 5.3, spec 12 D11, I48, I52)."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import _paths

ROOT = _paths.ROOT
import dist
from _paths import codes, expected_install_files


class InstallConfigTests(unittest.TestCase):
    def test_the_closed_list_is_the_three_texts_and_the_guides_of_each_language(self) -> None:
        self.assertEqual(dist.INSTALL_TEXT_FILES, expected_install_files())
        self.assertLessEqual({"GOOGLE-SETUP.md", "USER-GUIDE.md", "GOOGLE-SETUP.fr.md", "USER-GUIDE.fr.md"}, set(dist.INSTALL_TEXT_FILES))

    def test_a_file_in_docs_adds_nothing_and_a_strange_locale_name_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in ("en.json", "fr.json", "README.md"):
                (folder / name).write_text("{}", encoding="utf-8")
            self.assertEqual(dist.language_codes(folder), ("en", "fr"))
            (folder / "fr copy.json").write_text("{}", encoding="utf-8")
            with self.assertRaises(dist.DistError):
                dist.language_codes(folder)
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(dist.DistError):
                dist.language_codes(Path(tmp))

    def test_the_message_names_the_badly_named_file_and_an_undeclared_code_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in ("en.json", "EN_us.json"):
                (folder / name).write_text("{}", encoding="utf-8")
            with self.assertRaisesRegex(dist.DistError, "not a list of languages: EN_us"):
                dist.language_codes(folder)
            (folder / "EN_us.json").unlink()
            (folder / "zz.json").write_text("{}", encoding="utf-8")
            with self.assertRaisesRegex(dist.DistError, "names no language of language.rs: zz"):
                dist.language_codes(folder)

    def test_the_declared_codes_are_read_strictly(self) -> None:
        self.assertEqual(list(dist.declared_codes()), codes())
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "language.rs"
            source.write_text('ui_languages! {\n    Fr => "fr",\n    En => "en",\n}\n', encoding="utf-8")
            self.assertEqual(dist.declared_codes(source), ("en", "fr"))
            for bad in ("", "ui_languages! {}\n", 'ui_languages! { Fr => "fr", other }\n', '// ui_languages! { Fr => "fr" }\n'):
                source.write_text(bad, encoding="utf-8")
                with self.assertRaisesRegex(dist.DistError, "no readable"):
                    dist.declared_codes(source)

    def test_a_missing_guide_and_a_copy_of_the_english_one_are_refused(self) -> None:
        self.assertEqual(dist.guide_problems(ROOT / "docs", dist.LANGUAGE_CODES), [])
        with tempfile.TemporaryDirectory() as tmp:
            docs = Path(tmp)
            (docs / "USER-GUIDE.md").write_text("English\n", encoding="utf-8")
            (docs / "GOOGLE-SETUP.md").write_text("English setup\n", encoding="utf-8")
            (docs / "USER-GUIDE.xx.md").write_text("English\r\n", encoding="utf-8")
            self.assertEqual(
                dist.guide_problems(docs, ("en", "xx")),
                ["GOOGLE-SETUP.xx.md is missing", "USER-GUIDE.xx.md is the English guide, not a translation"],
            )

    def test_the_override_carries_the_resources_map_and_nothing_else_when_unsigned(self) -> None:
        staging = Path("stage")
        resources = dist.install_resources(staging)
        self.assertEqual(list(resources.values()), list(dist.INSTALL_TEXT_FILES), "root of the install folder, no sub-folder")
        self.assertTrue(all(Path(k).parent == staging for k in resources))
        import os

        saved = {k: os.environ.pop(k, None) for k in (dist.SIGN_ENV, dist.APPLE_ENV)}
        try:
            command, _ = dist.installer_command(True, resources)
            config = json.loads(command[command.index("--config") + 1])
            self.assertEqual(config, {"bundle": {"active": True, "resources": resources}})
        except dist.DistError:
            self.skipTest("npm is not available")
        finally:
            for key, value in saved.items():
                if value is not None:
                    os.environ[key] = value

    def test_staging_writes_every_listed_file_non_empty_files_and_refuses_an_empty_one(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            notices = Path(tmp) / "N.md"
            notices.write_text("notices", encoding="utf-8")
            stage = Path(tmp) / "stage"
            resources = dist.stage_install_files(stage, notices, "source text")
            self.assertEqual(sorted(p.name for p in stage.iterdir()), sorted(dist.INSTALL_TEXT_FILES))
            self.assertTrue(all(Path(k).stat().st_size > 0 for k in resources))
            self.assertEqual((stage / "SOURCE.txt").read_text(encoding="utf-8"), "source text")
            notices.write_text("  \n", encoding="utf-8")
            with self.assertRaises(dist.DistError):
                dist.stage_install_files(stage, notices, "source text")

    def test_the_tracked_tauri_config_has_no_resources(self) -> None:
        config = json.loads((ROOT / "app" / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
        self.assertNotIn("resources", config.get("bundle", {}))

    def test_readme_txt_names_the_guides_and_not_a_readme_md(self) -> None:
        text = dist.readme_text("0.9.0")
        self.assertIn("USER-GUIDE.md", text)
        self.assertIn("GOOGLE-SETUP.md", text)
        self.assertNotIn("README.md", text)
        english, french = text.split("\nFran\u00e7ais\n")
        for name in dist.GUIDE_FILES:
            self.assertIn(name, english)
            if ".fr." in name:
                self.assertIn(name, french)
        self.assertNotIn("{translations}", text)
        self.assertIn("USER-GUIDE.xx.md", dist.readme_text("0.9.0", ("en", "fr", "xx")))

    def test_the_guides_have_no_link_a_package_reader_cannot_follow(self) -> None:
        import re

        for name in dist.GUIDE_FILES:
            text = (ROOT / "docs" / name).read_text(encoding="utf-8")
            for target in re.findall(r"\]\(([^)]+)\)", text):
                target = target.split("#")[0]
                if target and not target.startswith(("http://", "https://")):
                    self.assertIn(target, dist.INSTALL_TEXT_FILES, f"{name} links to {target}, which is not in the package")


    def test_the_staging_folder_is_dist_stage_and_the_override_has_no_other_key(self) -> None:
        self.assertEqual(dist.STAGE_FOLDER, "stage")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            notices = out / "N.md"
            notices.write_text("n", encoding="utf-8")
            resources = dist.stage_install_files(out / dist.STAGE_FOLDER, notices, "s")
            self.assertEqual(len(resources), len(expected_install_files()))
            for source, destination in resources.items():
                self.assertEqual(Path(source).parent, out / "stage", "no path outside the stage folder")
                self.assertNotIn("/", destination)
                self.assertNotIn("*", source + destination)
                self.assertTrue(Path(source).is_file())

    def test_the_archive_holds_the_closed_list_plus_readme_txt_and_the_installer_the_list(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            notices = folder / "N.md"
            notices.write_text("n", encoding="utf-8")
            contents = dist.archive_contents("0.9.0", folder, notices, "s", windows=False)
            self.assertLessEqual({*dist.INSTALL_TEXT_FILES, "README.txt"}, set(contents))
            self.assertNotIn("README.txt", dist.INSTALL_TEXT_FILES)


if __name__ == "__main__":
    unittest.main()
