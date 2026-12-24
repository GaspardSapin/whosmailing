"""Tests of `scripts/gen_notices.py` (spec 08 D9, I48): synthetic graphs and temporary package folders, no cargo."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import _paths  # noqa: F401
import gen_notices as gn

MIT = "MIT License\n\nCopyright (c) Someone\n\nPermission is hereby granted, free of charge...\n"
TEXTS = {
    "MPL-2.0": "Mozilla Public License Version 2.0\n==================================\n1. Definitions\n",
    "Unicode-3.0": "UNICODE LICENSE V3\n\nCOPYRIGHT AND PERMISSION NOTICE\n",
    "CDLA-Permissive-2.0": "Community Data License Agreement - Permissive, Version 2.0\n",
    "OFL-1.1": "SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007\n",
}


class Fixture(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.extra = self.root / "extra"
        self.extra.mkdir()

    def package(self, name: str, files: dict[str, str] | None = None, license: str = "MIT", eco: str = "cargo") -> gn.Package:
        folder = self.root / "pkgs" / f"{name}-1.0.0"
        folder.mkdir(parents=True, exist_ok=True)
        for file_name, text in (files or {}).items():
            (folder / file_name).write_text(text, encoding="utf-8", newline="")
        return gn.Package(eco, name, "1.0.0", license, folder)

    def required_packages(self) -> list[gn.Package]:
        return [
            self.package(f"req{i}", {"LICENSE": text}, license=spdx)
            for i, (spdx, text) in enumerate(TEXTS.items())
        ]


class LicenseTextTests(Fixture):
    def test_license_file_names(self) -> None:
        folder = self.root / "p"
        folder.mkdir()
        for name in ("LICENSE", "LICENSE-MIT", "license.txt", "COPYING", "NOTICE", "UNLICENSE", "LICENCE.md", "README.md", "licensing.rs", "src"):
            (folder / name).write_text("x", encoding="utf-8")
        found = {p.name for p in gn.find_license_files(folder)}
        self.assertEqual(found, {"LICENSE", "LICENSE-MIT", "license.txt", "COPYING", "NOTICE", "UNLICENSE", "LICENCE.md"})

    def test_manifest_license_file_is_used(self) -> None:
        package = self.package("a", {"terms.txt": "custom terms"})
        self.assertEqual([p.name for p in gn.find_license_files(package.directory, "terms.txt")], ["terms.txt"])

    def test_normalize_makes_crlf_and_trailing_blanks_equal(self) -> None:
        self.assertEqual(gn.normalize("a  \r\nb\r\n\r\n"), gn.normalize("a\nb"))

    def test_an_absent_folder_has_no_files(self) -> None:
        self.assertEqual(gn.find_license_files(None), [])
        self.assertEqual(gn.find_license_files(self.root / "missing"), [])


class BuildTests(Fixture):
    def test_a_package_without_a_license_file_fails_the_build(self) -> None:
        packages = self.required_packages() + [self.package("naked", {"README.md": "x"})]
        result = gn.build(packages, self.extra)
        self.assertEqual(len(result.problems), 1, result.problems)
        self.assertIn("naked 1.0.0", result.problems[0])
        self.assertIn("notices_extra/naked.txt", result.problems[0])

    def test_an_extra_entry_rescues_it(self) -> None:
        (self.extra / "naked.txt").write_text(MIT.replace("Someone", "Authors"), encoding="utf-8")
        packages = self.required_packages() + [self.package("naked", {})]
        result = gn.build(packages, self.extra)
        self.assertEqual(result.problems, [])
        self.assertIn("Copyright (c) Authors", result.text)

    def test_the_four_required_notices_are_found(self) -> None:
        result = gn.build(self.required_packages(), self.extra)
        self.assertEqual(result.problems, [])
        for spdx, _ in gn.REQUIRED:
            self.assertEqual(gn.missing_required(result.text), [])
            self.assertIn(spdx, result.text.split("## Packages")[0], "the header names every required notice")

    def test_each_missing_required_notice_is_reported_by_its_spdx_id(self) -> None:
        for dropped in TEXTS:
            packages = [
                self.package(f"r{i}", {"LICENSE": text}, license=spdx)
                for i, (spdx, text) in enumerate(TEXTS.items())
                if spdx != dropped
            ]
            result = gn.build(packages, self.extra)
            self.assertEqual(len(result.problems), 1, (dropped, result.problems))
            self.assertIn(dropped, result.problems[0])

    def test_two_identical_texts_are_listed_once_with_both_packages(self) -> None:
        packages = self.required_packages() + [self.package("one", {"LICENSE": MIT}), self.package("two", {"LICENSE-MIT": MIT.replace("\n", "\r\n")})]
        result = gn.build(packages, self.extra)
        self.assertEqual(result.text.count("Copyright (c) Someone"), 1)
        self.assertIn("Used by: one 1.0.0, two 1.0.0.", result.text)
        self.assertEqual(result.text.count("### License text"), 5)

    def test_the_package_list_names_every_package_and_its_license(self) -> None:
        result = gn.build(self.required_packages(), self.extra)
        self.assertIn("- req0 1.0.0 (cargo): MPL-2.0", result.text)

    def test_no_license_declared_is_said(self) -> None:
        result = gn.build([self.package("odd", {"LICENSE": MIT}, license="")], self.extra)
        self.assertIn("(not declared)", result.text)


class GraphTests(unittest.TestCase):
    def metadata(self) -> dict:
        def package(name: str) -> dict:
            return {"id": name, "name": name, "version": "1.0.0", "license": "MIT", "manifest_path": f"/r/{name}/Cargo.toml"}

        def node(name: str, deps: list[tuple[str, object]]) -> dict:
            return {"id": name, "deps": [{"pkg": d, "dep_kinds": [{"kind": k, "target": None}]} for d, k in deps]}

        return {
            "packages": [package(n) for n in ("whosmailing-app", "whosmailing-cli", "whosmailing-model", "normal", "builder", "devonly", "deep", "other")],
            "workspace_members": ["whosmailing-app", "whosmailing-cli", "whosmailing-model"],
            "resolve": {
                "nodes": [
                    node("whosmailing-app", [("whosmailing-model", None), ("normal", None), ("devonly", "dev")]),
                    node("whosmailing-cli", [("builder", "build")]),
                    node("whosmailing-model", []),
                    node("normal", [("deep", None)]),
                    node("builder", []),
                    node("devonly", []),
                    node("deep", []),
                    node("other", []),
                ]
            },
        }

    def test_normal_and_build_edges_are_followed_dev_and_unreachable_are_not(self) -> None:
        names = [p.name for p in gn.shipped_cargo_packages(self.metadata())]
        self.assertEqual(names, ["builder", "deep", "normal"])

    def test_workspace_crates_are_not_third_party(self) -> None:
        names = {p.name for p in gn.shipped_cargo_packages(self.metadata())}
        own = {"whosmailing-app", "whosmailing-cli", "whosmailing-model"}
        self.assertLessEqual(own, {p["name"] for p in self.metadata()["packages"]})  # positive control (spec 11 I98)
        self.assertFalse(names & own)

    def test_an_edge_that_is_dev_and_normal_counts(self) -> None:
        meta = self.metadata()
        meta["resolve"]["nodes"][0]["deps"].append({"pkg": "devonly", "dep_kinds": [{"kind": "dev"}, {"kind": None}]})
        self.assertIn("devonly", [p.name for p in gn.shipped_cargo_packages(meta)])


class NpmTests(unittest.TestCase):
    def test_dev_packages_and_the_root_are_left_out(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "app" / "node_modules" / "react").mkdir(parents=True)
            lock = {
                "packages": {
                    "": {"name": "whosmailing-app", "version": "0.1.0"},
                    "node_modules/react": {"version": "19.0.0", "license": "MIT"},
                    "node_modules/vite": {"version": "8.0.0", "license": "MIT", "dev": True},
                    "node_modules/@fontsource-variable/inter": {"version": "5.3.0", "license": "OFL-1.1"},
                }
            }
            (root / "app" / "package-lock.json").write_text(json.dumps(lock), encoding="utf-8")
            found = gn.shipped_npm_packages(root)
            self.assertEqual([p.name for p in found], ["@fontsource-variable/inter", "react"])
            self.assertIsNone(found[0].directory, "not installed here")
            self.assertEqual(found[1].directory, root / "app" / "node_modules" / "react")


class RealRepositoryTests(unittest.TestCase):
    def test_the_extra_entries_are_text_files_with_a_license_text(self) -> None:
        for path in gn.EXTRA_DIR.glob("*.txt"):
            text = path.read_text(encoding="utf-8")
            self.assertTrue("Permission is hereby granted" in text or "Mozilla Public License" in text, path.name)


if __name__ == "__main__":
    unittest.main()
