"""Tests of `scripts/set_version.py` (spec 08 D13, I51): reading, writing and checking in a temporary tree."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import _paths  # noqa: F401
import set_version as sv

CARGO = '[workspace]\nmembers = ["a"]\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2024"\n\n[workspace.dependencies]\nserde = { version = "1.0.230" }\n'
TAURI = '{\n  "productName": "WhosMailing",\n  "version": "0.1.0",\n  "bundle": { "version": "keep" }\n}\n'
PACKAGE = '{\n  "name": "whosmailing-app",\n  "version": "0.1.0",\n  "scripts": {}\n}\n'
LOCK = (
    '{\n  "name": "whosmailing-app",\n  "version": "0.1.0",\n  "lockfileVersion": 3,\n  "requires": true,\n'
    '  "packages": {\n    "": {\n      "name": "whosmailing-app",\n      "version": "0.1.0",\n      "license": "AGPL-3.0-only"\n    },\n'
    '    "node_modules/react": {\n      "version": "19.0.0"\n    }\n  }\n}\n'
)
CHANGELOG = "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - 2026-01-01\n\n- first\n"


def make_tree(root: Path, **overrides: str) -> None:
    files = {
        sv.CARGO_TOML: CARGO,
        sv.TAURI_CONF: TAURI,
        sv.PACKAGE_JSON: PACKAGE,
        sv.PACKAGE_LOCK: LOCK,
        sv.CHANGELOG: CHANGELOG,
    }
    files.update(overrides)
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="")


class VersionTextTests(unittest.TestCase):
    def test_valid_versions(self) -> None:
        for good in ("0.9.0", "1.0.0", "10.20.30"):
            self.assertTrue(sv.is_valid_version(good), good)
        for bad in ("1.0", "1.0.0-rc1", "01.0.0", "v1.0.0", "1.0.0.0", "", "1.0.x"):
            self.assertFalse(sv.is_valid_version(bad), bad)

    def test_cargo_version_reads_only_the_workspace_package(self) -> None:
        self.assertEqual(sv.cargo_version(CARGO), "0.1.0")
        with self.assertRaises(sv.VersionError):
            sv.cargo_version('[package]\nversion = "1.2.3"\n')

    def test_cargo_edit_touches_one_line(self) -> None:
        out = sv.with_cargo_version(CARGO, "0.9.0")
        self.assertEqual(out, CARGO.replace('version = "0.1.0"', 'version = "0.9.0"'))
        self.assertIn('serde = { version = "1.0.230" }', out)

    def test_json_edit_changes_the_top_level_version_only(self) -> None:
        out = sv.with_json_version(TAURI, "0.9.0", "t")
        self.assertEqual(json.loads(out)["version"], "0.9.0")
        self.assertEqual(json.loads(out)["bundle"]["version"], "keep")

    def test_lock_edit_changes_both_fields_and_no_dependency(self) -> None:
        out = sv.with_lock_version(LOCK, "0.9.0")
        data = json.loads(out)
        self.assertEqual(data["version"], "0.9.0")
        self.assertEqual(data["packages"][""]["version"], "0.9.0")
        self.assertEqual(data["packages"]["node_modules/react"]["version"], "19.0.0")

    def test_changelog_top(self) -> None:
        self.assertEqual(sv.changelog_top(CHANGELOG), ("0.1.0", True))
        self.assertEqual(sv.changelog_top("## [0.9.0] - x\n## [0.1.0] - y\n"), ("0.9.0", False))
        self.assertEqual(sv.changelog_top("# nothing\n"), (None, False))


class CheckAndWriteTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_consistent_tree_passes(self) -> None:
        make_tree(self.root)
        self.assertEqual(sv.check(self.root), [])

    def test_each_place_that_disagrees_is_named(self) -> None:
        for rel, wrong in (
            (sv.TAURI_CONF, TAURI.replace('"version": "0.1.0"', '"version": "0.2.0"')),
            (sv.PACKAGE_JSON, PACKAGE.replace("0.1.0", "0.3.0")),
            (sv.PACKAGE_LOCK, LOCK.replace('"version": "0.1.0",\n      "license"', '"version": "0.4.0",\n      "license"')),
        ):
            make_tree(self.root, **{rel: wrong})
            problems = sv.check(self.root)
            self.assertEqual(len(problems), 1, (rel, problems))
            self.assertTrue(problems[0].startswith(rel), problems)

    def test_a_missing_file_is_a_problem_not_a_crash(self) -> None:
        make_tree(self.root)
        (self.root / sv.PACKAGE_JSON).unlink()
        self.assertTrue(sv.check(self.root)[0].startswith(sv.PACKAGE_JSON))

    def test_changelog_rules(self) -> None:
        make_tree(self.root, **{sv.CHANGELOG: "## [0.5.0] - x\n"})
        self.assertEqual(len(sv.check(self.root)), 1)
        make_tree(self.root, **{sv.CHANGELOG: "## [Unreleased]\n## [0.5.0] - x\n"})
        self.assertEqual(sv.check(self.root), [], "an Unreleased section above an older entry is a work in progress")
        # A release needs the version as the top entry, with nothing unreleased above it.
        self.assertEqual(len(sv.check(self.root, release=True)), 1)
        make_tree(self.root, **{sv.CHANGELOG: "## [0.1.0] - x\n"})
        self.assertEqual(sv.check(self.root, release=True), [])

    def test_write_all_sets_every_place_and_leaves_the_rest(self) -> None:
        make_tree(self.root)
        sv.write_all(self.root, "0.9.0")
        found = sv.read_all(self.root)
        self.assertEqual(set(found.values()), {"0.9.0"})
        self.assertEqual((self.root / sv.TAURI_CONF).read_text(encoding="utf-8"), TAURI.replace('"version": "0.1.0"', '"version": "0.9.0"'))
        self.assertEqual(sv.check(self.root), [])

    def test_write_all_refuses_a_bad_version_and_writes_nothing(self) -> None:
        make_tree(self.root)
        with self.assertRaises(sv.VersionError):
            sv.write_all(self.root, "1.0.0-rc1")
        self.assertEqual((self.root / sv.CARGO_TOML).read_text(encoding="utf-8"), CARGO)

    def test_a_failing_edit_leaves_every_file_untouched(self) -> None:
        make_tree(self.root, **{sv.PACKAGE_JSON: '{ "name": "x" }'})
        with self.assertRaises(sv.VersionError):
            sv.write_all(self.root, "0.9.0")
        self.assertEqual((self.root / sv.CARGO_TOML).read_text(encoding="utf-8"), CARGO)

    def test_the_real_repository_is_consistent(self) -> None:
        self.assertEqual(sv.check(_paths.ROOT), [])


if __name__ == "__main__":
    unittest.main()
