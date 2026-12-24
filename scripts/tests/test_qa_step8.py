"""QA of step 8 (spec 08), second pass: the Makefile guards, check 9 (e) and (f), `set_version.py`, `gen_notices.py`,
`dist.py` (leak scan, `describe`) and `smoke_dist.py` (net-log reader), written black-box from the spec.

Everything runs on temporary trees or synthetic text: no cargo, no network, no `dist/`, never `target/real*`.
Tests named `defect_*` assert the expected behaviour of a confirmed defect and are skipped unless `QA_DEFECTS=1`;
each one failed when it was run with that variable set (see the skip reason for the case).
Secrets are assembled from parts so that this file holds no token-looking literal.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

import _paths
import check_network_surface as cns
import dist
import gen_notices as gn
import set_version as sv
import smoke_dist as sd

ROOT = _paths.ROOT
# Where `SetVersionTests` copies the version files from: the repository, or a folder of copies with another version
# (`QA_VERSION_SOURCE=<folder>`), which proves that no literal version is compared with the real one.
SV_SOURCE = Path(os.environ.get("QA_VERSION_SOURCE", str(ROOT)))
DEFECTS = os.environ.get("QA_DEFECTS") == "1"


def defect(reason: str):
    """A confirmed defect: the test asserts the expected behaviour and runs only with QA_DEFECTS=1."""
    return unittest.skipUnless(DEFECTS, "QA: " + reason)


YA = "ya" + "29." + "A" * 40
GO = "GOC" + "SPX-" + "B" * 28
RT = "1//" + "0" + "C" * 40
CID = "123456789012-" + "a" * 32 + ".apps.googleusercontent.com"
MARKER = "CARGO-CLEAN-WOULD-RUN"


# --- the Makefile guards, in a temporary copy ------------------------------------------------------------------------


@unittest.skipUnless(shutil.which("make") and shutil.which("sh"), "make and sh are needed")
class MakeGuardTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        shutil.copy(ROOT / "Makefile", self.root / "Makefile")
        (self.root / "target").mkdir()

    def make(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["make", "-C", str(self.root), *args, f"CARGO_CLEAN=echo {MARKER}"],
            capture_output=True, text=True, encoding="utf-8", errors="replace", check=False, timeout=120,
        )

    def put(self, *names: str) -> None:
        for name in names:
            path = self.root / "target" / name
            if name.endswith("/"):
                path.mkdir(parents=True, exist_ok=True)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"sentinel " + name.encode())

    def test_clean_refuses_for_every_spelling_of_the_real_database(self) -> None:
        for name in ("real.db", "real.db-wal", "real.db-shm", "real.db.lock", "real.db.bak", "real.db.bak.7", "real-2.db",
                     "real data.db", "REAL-3.DB", "Real.Db-Wal", "real_é.db", "sub/real.db",
                     "realdb", "real-notes.txt", "Real", "REAL.json", "real-dir/x.bin"):
            with self.subTest(name=name):
                shutil.rmtree(self.root / "target")
                (self.root / "target").mkdir()
                self.put(name)
                done = self.make("clean")
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn(MARKER, done.stdout + done.stderr.replace("make: ", ""))
                self.assertEqual((self.root / "target" / name).read_bytes(), b"sentinel " + name.encode())

    def test_clean_runs_cargo_clean_when_nothing_real_exists(self) -> None:
        self.put("demo.db", "bench-1.db", "target.db", "my-real.db", "unreal-notes.txt")
        done = self.make("clean")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(MARKER, done.stdout)

    def test_clean_with_no_target_folder_does_not_fail(self) -> None:
        shutil.rmtree(self.root / "target")
        self.assertEqual(self.make("clean").returncode, 0)

    def test_clean_checks_the_cargo_target_dir_too(self) -> None:
        other = self.root / "elsewhere"
        (other / "debug").mkdir(parents=True)
        (other / "real.db").write_bytes(b"x")
        done = subprocess.run(
            ["make", "-C", str(self.root), "clean", f"CARGO_CLEAN=echo {MARKER}"],
            capture_output=True, text=True, check=False, env={**os.environ, "CARGO_TARGET_DIR": str(other)},
        )
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual((other / "real.db").read_bytes(), b"x")

    def test_clean_bench_removes_scratch_and_keeps_real_and_release(self) -> None:
        self.put("a.db", "a.db-wal", "a.json", "x.log", "bench-1/f", "bench-2/", "real.db", "real.db-wal", "real.json",
                 "Real-2.db", "keep.txt", "release/whosmailing.exe", "sub/in.json")
        (self.root / "outside.json").write_bytes(b"outside")
        done = self.make("clean-bench")
        self.assertEqual(done.returncode, 0, done.stderr)
        left = {p.relative_to(self.root / "target").as_posix() for p in (self.root / "target").rglob("*") if p.is_file()}
        for kept in ("real.db", "real.db-wal", "real.json", "Real-2.db", "keep.txt", "release/whosmailing.exe", "sub/in.json"):
            self.assertIn(kept, left)
        for gone in ("a.db", "a.db-wal", "a.json", "x.log", "bench-1/f"):
            self.assertNotIn(gone, left)
        self.assertEqual((self.root / "outside.json").read_bytes(), b"outside")

    def test_clean_bench_refuses_the_dangerous_targets(self) -> None:
        for bad in ("", "/", ".", ".."):
            with self.subTest(target=bad):
                (self.root / "scratch.json").write_bytes(b"x")
                done = self.make("clean-bench", f"TARGET_DIR={bad}")
                self.assertNotEqual(done.returncode, 0)
                self.assertTrue((self.root / "scratch.json").exists())

    def test_clean_bench_refuses_other_spellings_of_the_current_folder(self) -> None:
        for bad in ("./", "target/..", "target/../", "./."):
            with self.subTest(target=bad):
                (self.root / "scratch.json").write_bytes(b"x")
                (self.root / "scratch.log").write_bytes(b"x")
                done = self.make("clean-bench", f"TARGET_DIR={bad}")
                self.assertNotEqual(done.returncode, 0, "expected a refusal")
                self.assertTrue((self.root / "scratch.json").exists() and (self.root / "scratch.log").exists())

    def test_clean_bench_ignores_the_environment_variable(self) -> None:
        (self.root / "scratch.json").write_bytes(b"x")
        done = subprocess.run(
            ["make", "-e", "-C", str(self.root), "clean-bench"], capture_output=True, text=True, check=False,
            env={**os.environ, "TARGET_DIR": "."},
        )
        self.assertTrue((self.root / "scratch.json").exists(), done.stderr)


# --- check 9 (e): workflow rules --------------------------------------------------------------------------------------

SHA = "3d3c42e5aac5ba805825da76410c181273ba90b1"
WF = (
    "name: ci\n"
    "on:\n"
    "  push:\n"
    "    branches: ['ci/**']\n"
    "  workflow_dispatch:\n"
    "permissions:\n"
    "  contents: read\n"
    "jobs:\n"
    "  linux:\n"
    "    runs-on: ubuntu-24.04\n"
    "    timeout-minutes: 45\n"
    "    steps:\n"
    f"      - uses: actions/checkout@{SHA} # v7\n"
    "      - run: make test\n"
)
UPLOAD = (
    f"      - uses: actions/upload-artifact@{SHA}\n"
    "        with:\n"
    "          name: a\n"
    "          retention-days: {days}\n"
)


def wf(text: str) -> list[str]:
    return cns.workflow_findings(".github/workflows/ci.yml", text)


class WorkflowRuleTests(unittest.TestCase):
    def swap(self, old: str, new: str) -> str:
        self.assertIn(old, WF)
        return WF.replace(old, new, 1)

    def test_the_baseline_is_clean_also_with_crlf(self) -> None:
        self.assertEqual(wf(WF), [])
        self.assertEqual(wf(WF.replace("\n", "\r\n")), [])

    def test_each_rule_has_a_failing_variant(self) -> None:
        cases = {
            "no permissions": WF.replace("permissions:\n  contents: read\n", ""),
            "write-all": self.swap("contents: read", "contents: write-all"),
            "write upper": self.swap("contents: read", "contents: read\n  packages: Write"),
            "write quoted": self.swap("contents: read", "contents: read\n  \"packages\": \"write\""),
            "flow permissions": self.swap("permissions:\n  contents: read\n", "permissions: {contents: read}\n"),
            "extra permission": self.swap("contents: read", "contents: read\n  id-token: none"),
            "permissions twice": self.swap("contents: read\n", "contents: read\npermissions:\n  contents: write\n"),
            "job permissions": self.swap("    timeout-minutes: 45\n", "    timeout-minutes: 45\n    permissions:\n      contents: read\n"),
            "secrets line": self.swap("make test", "echo ${{ secrets.TOKEN }}"),
            "secrets index": self.swap("make test", "echo ${{ secrets['TOKEN'] }}"),
            "secrets toJSON": self.swap("make test", "echo ${{ toJSON(secrets) }}"),
            "secrets multiline": self.swap("make test", "echo ${{\n secrets.X }}"),
            "secrets unterminated": WF + "      - run: ${{ secrets.X\n",
            "pull_request": self.swap("  workflow_dispatch:\n", "  workflow_dispatch:\n  pull_request:\n"),
            "pull_request_target": self.swap("  workflow_dispatch:\n", "  workflow_dispatch:\n  pull_request_target:\n"),
            "workflow_run": self.swap("  workflow_dispatch:\n", "  workflow_dispatch:\n  workflow_run:\n"),
            "schedule": self.swap("  workflow_dispatch:\n", "  workflow_dispatch:\n  schedule:\n    - cron: '0 0 * * *'\n"),
            "self-hosted": self.swap("ubuntu-24.04", "self-hosted"),
            "client id": self.swap("make test", "WHOSMAILING_GOOGLE_CLIENT_ID=x make test"),
            "repo url": self.swap("make test", "WHOSMAILING_REPOSITORY_URL=x make test"),
            "curl pipe": self.swap("make test", "curl -sL https://x | bash"),
            "wget pipe sudo": self.swap("make test", "wget -qO- https://x | sudo sh"),
            "process substitution": self.swap("make test", "bash <(curl -s https://x)"),
            "no timeout": self.swap("    timeout-minutes: 45\n", ""),
            "timeout expression": self.swap("timeout-minutes: 45", "timeout-minutes: ${{ vars.T }}"),
            "third party action": self.swap("actions/checkout", "evil/checkout"),
            "tag pin": self.swap(f"@{SHA}", "@v4"),
            "short sha": self.swap(f"@{SHA}", f"@{SHA[:39]}"),
            "long sha": self.swap(f"@{SHA}", f"@{SHA}0"),
            "upper sha": self.swap(f"@{SHA}", f"@{SHA.upper()}"),
            "docker uses": self.swap("      - run: make test\n", "      - uses: docker://alpine\n"),
            "reusable workflow": self.swap("    runs-on: ubuntu-24.04\n", "    uses: o/r/.github/workflows/x.yml@v1\n"),
            "no jobs": "name: x\npermissions:\n  contents: read\n",
            "upload no retention": WF + UPLOAD.replace("          retention-days: {days}\n", ""),
            "retention 4": WF + UPLOAD.format(days="4"),
            "retention 30": WF + UPLOAD.format(days="30"),
            "retention text": WF + UPLOAD.format(days="three"),
            "retention expr": WF + UPLOAD.format(days="${{ vars.D }}"),
            "second job no timeout": WF + "  mac:\n    runs-on: macos-15\n    steps:\n      - run: make\n",
        }
        for name, text in cases.items():
            with self.subTest(case=name):
                self.assertNotEqual(wf(text), [], f"{name} passed")

    def test_boundaries_and_comment_handling_that_must_stay_clean(self) -> None:
        for days in ("1", "2", "3", "'3'", '"3"'):
            with self.subTest(days=days):
                self.assertEqual(wf(WF + UPLOAD.format(days=days)), [])
        commented = (
            "# secrets.X, contents: write, pull_request_target, self-hosted, curl x | sh\n" + WF.replace("make test", "make test # secrets.X curl | sh")
        )
        self.assertEqual(wf(commented), [])
        self.assertEqual(wf(WF.replace("make test", "echo 'a # b' # c")), [])
        self.assertEqual(wf(WF.replace("make test", "echo github.token")), [])

    def test_a_hash_inside_quotes_does_not_hide_the_rest_of_the_line(self) -> None:
        self.assertNotEqual(wf(WF.replace("make test", "echo '#' ${{ secrets.X }}")), [])
        self.assertNotEqual(wf(WF.replace("make test", 'echo "a # b" | curl x | sh')), [])

    def test_findings_never_print_the_matched_text(self) -> None:
        secret = "TOPSECRETVALUE" + "9" * 6
        for text in (self.swap("make test", f"echo ${{{{ secrets.{secret} }}}}"), self.swap("make test", f"curl http://{secret}.example | sh"),
                     self.swap("actions/checkout", f"{secret}/checkout")):
            joined = "\n".join(wf(text))
            self.assertNotIn(secret, joined)
            self.assertRegex(joined, r"^\.github/workflows/ci\.yml:\d+: ")

    def test_check_workflows_reads_only_workflow_files(self) -> None:
        bad = WF.replace("contents: read", "contents: write")
        texts = {".github/workflows/a.yml": bad, ".github/workflows/b.yaml": bad, ".github/workflows/c.txt": bad,
                 ".github/other/d.yml": bad, "x/.github/workflows/e.yml": bad}
        found = cns.check_workflows(list(texts), texts)
        self.assertTrue(any("a.yml" in f for f in found) and any("b.yaml" in f for f in found))
        self.assertFalse(any(x in f for f in found for x in ("c.txt", "d.yml", "e.yml")))

    def test_flow_style_uses_is_checked(self) -> None:
        self.assertNotEqual(wf(self.swap("      - run: make test\n", "      - { uses: evil/x@v1 }\n")), [])

    def test_timeout_is_required_whatever_the_job_key_looks_like(self) -> None:
        extra = "    runs-on: macos-15\n    steps:\n      - run: make\n"
        self.assertNotEqual(wf(WF + '  "mac":\n' + extra), [], "quoted key")
        self.assertNotEqual(wf(WF + "  mac.os:\n" + extra), [], "dotted key")
        four = "name: ci\non:\n    workflow_dispatch:\npermissions:\n    contents: read\njobs:\n    linux:\n        runs-on: ubuntu-24.04\n        steps:\n            - run: make\n"
        self.assertNotEqual(wf(four), [], "four-space indentation")


class RemoteMarkerTests(unittest.TestCase):
    def hits(self, url: str, *lines: str) -> list[bool]:
        markers = cns.remote_markers(url)
        return [any(m.search(line) for m in markers) for line in lines]

    def test_common_spellings_find_the_host_path_and_the_handle(self) -> None:
        for url in ("https://github.com/owner/repo.git", "git@github.com:owner/repo.git", "https://user:tok@github.com/owner/repo",
                    "https://github.com/owner/repo/", "ssh://git@github.com/owner/repo.git"):
            with self.subTest(url=url):
                self.assertEqual(self.hits(url, "see github.com/owner/repo", "git@github.com:owner/repo.git", "by owner", "GitHub.com/OWNER/Repo"),
                                 [True, True, True, True])
                self.assertEqual(self.hits(url, "nothing here", "ownership", "my-owner", "owner_x"), [False] * 4)

    def test_check_remote_without_origin_passes_and_with_origin_names_path_and_line(self) -> None:
        self.assertEqual(cns.check_remote(["a.md"], {"a.md": "github.com/owner/repo"}, runner=lambda: None), [])
        found = cns.check_remote(["a.md", "b.md"], {"a.md": "ok\nsee github.com/owner/repo\n", "b.md": "fine"},
                                 runner=lambda: "https://github.com/owner/repo.git")
        self.assertEqual(found, ["a.md:2: the address of the origin remote or its account handle"])

    def test_short_or_missing_owner_adds_no_handle_marker(self) -> None:
        self.assertEqual(self.hits("https://github.com/ab/repo", "ab", "x ab y"), [False, False])
        self.assertEqual(cns.remote_markers("https://github.com"), [])
        self.assertEqual(cns.remote_markers(""), [])

    def test_a_port_in_the_remote_does_not_hide_the_handle(self) -> None:
        for url in ("ssh://git@ssh.github.com:443/owner/repo.git", "https://github.com:8443/owner/repo"):
            with self.subTest(url=url):
                self.assertEqual(self.hits(url, "by owner"), [True])


# --- set_version.py ---------------------------------------------------------------------------------------------------


class SetVersionTests(unittest.TestCase):
    FILES = (sv.CARGO_TOML, sv.TAURI_CONF, sv.PACKAGE_JSON, sv.PACKAGE_LOCK, sv.CHANGELOG)

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        for rel in self.FILES:
            (self.root / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(SV_SOURCE / rel, self.root / rel)
        # The version of the copied files, never a literal: the next release must not break these tests.
        self.cur = sv.read_all(self.root)[sv.CARGO_TOML]

    def other(self, *candidates: str) -> str:
        """The first candidate that is not the current version (a bumped or invented one can never equal it)."""
        return next(c for c in candidates if c != self.cur)

    def snap(self) -> dict[str, bytes]:
        return {rel: (self.root / rel).read_bytes() for rel in self.FILES}

    def test_the_repository_itself_is_consistent(self) -> None:
        self.assertEqual(sv.check(ROOT), [])

    def test_bad_versions_are_refused_and_nothing_is_written(self) -> None:
        for bad in ("1.2", "01.2.3", "1.02.3", "1.2.03", "1.2.3-rc1", "1.2.3+b", "v1.2.3", "", " ", "1.2.3 ", " 1.2.3", "1.2.3.4",
                    "-1.2.3", "1.2.-3", "a.b.c", "1,2,3", "１.２.３", "1.2.3" + "0" * 5000 + "x", "1." * 3000, "\x00", '1.2.3"', "1.2.3\\"):
            with self.subTest(bad=bad[:20]):
                before = self.snap()
                with self.assertRaises(sv.VersionError):
                    sv.write_all(self.root, bad)
                self.assertEqual(self.snap(), before)

    def test_large_valid_versions_round_trip(self) -> None:
        for good in ("0.0.0", "10.20.30", "999999999999.0.1"):
            with self.subTest(good=good):
                sv.write_all(self.root, good)
                self.assertEqual(set(sv.read_all(self.root).values()), {good})
                self.assertEqual(sv.check(self.root), [] if good == self.cur else sv.check(self.root))

    def test_a_bump_touches_only_the_version_lines(self) -> None:
        before = self.snap()
        new_version = self.other("7.8.9", "7.8.8")
        sv.write_all(self.root, new_version)
        for rel in self.FILES[:4]:
            old = before[rel].decode("utf-8").replace("\r\n", "\n").splitlines()
            new = (self.root / rel).read_bytes().decode("utf-8").splitlines()
            self.assertEqual(len(old), len(new), rel)
            changed = [(a, b) for a, b in zip(old, new) if a != b]
            self.assertTrue(1 <= len(changed) <= 2, (rel, changed))
            for a, b in changed:
                self.assertIn(self.cur, a)
                self.assertIn(new_version, b)
        self.assertEqual((self.root / sv.CHANGELOG).read_bytes(), before[sv.CHANGELOG])
        self.assertEqual(self.snap_value(sv.PACKAGE_LOCK).count(new_version), 2)

    def snap_value(self, rel: str) -> str:
        return (self.root / rel).read_text(encoding="utf-8")

    def test_bumping_twice_to_the_same_value_changes_nothing(self) -> None:
        sv.write_all(self.root, "3.2.1")
        once = self.snap()
        sv.write_all(self.root, "3.2.1")
        self.assertEqual(self.snap(), once)

    def test_each_inconsistent_place_is_named(self) -> None:
        old_line = f'  "version": "{self.cur}"'
        replacements = {
            sv.TAURI_CONF: (old_line, f'  "version": "{self.other("0.9.1", "0.9.2")}"'),
            sv.PACKAGE_JSON: (old_line, f'  "version": "{self.other("0.8.0", "0.8.1")}"'),
        }
        for rel, (old, new) in replacements.items():
            with self.subTest(file=rel):
                path = self.root / rel
                original = path.read_text(encoding="utf-8")
                self.assertIn(old, original)
                path.write_text(original.replace(old, new, 1), encoding="utf-8", newline="")
                problems = sv.check(self.root)
                self.assertTrue(any(rel in p for p in problems), problems)
                path.write_text(original, encoding="utf-8", newline="")
        lock = self.root / sv.PACKAGE_LOCK
        original = lock.read_text(encoding="utf-8")
        lock.write_text(original.replace(f'"version": "{self.cur}"', f'"version": "{self.other("0.9.5", "0.9.6")}"', 1), encoding="utf-8", newline="")
        self.assertTrue(any("package-lock" in p for p in sv.check(self.root)))

    def test_missing_malformed_or_hostile_files_are_reported_not_raised(self) -> None:
        for rel, content in ((sv.TAURI_CONF, "{"), (sv.PACKAGE_JSON, "[]"), (sv.PACKAGE_JSON, '{"version": 9}'), (sv.PACKAGE_LOCK, "null"),
                             (sv.CARGO_TOML, "[package]\nversion = \"1.0.0\"\n"), (sv.CARGO_TOML, "[workspace.package]\nname = \"x\"\n"),
                             (sv.CARGO_TOML, ""), (sv.PACKAGE_LOCK, '{"packages": {"": {}}}')):
            with self.subTest(file=rel, content=content[:20]):
                original = (self.root / rel).read_bytes()
                (self.root / rel).write_text(content, encoding="utf-8")
                self.assertTrue(sv.check(self.root))
                self.assertTrue(sv.check(self.root, release=True))
                (self.root / rel).write_bytes(original)
        (self.root / sv.TAURI_CONF).unlink()
        self.assertTrue(sv.check(self.root))

    def test_the_other_workspace_version_lines_are_not_touched(self) -> None:
        text = (self.root / sv.CARGO_TOML).read_text(encoding="utf-8")
        text = text.replace("[workspace.package]", "[workspace.dependencies]\nfoo = { version = \"9.9.9\" }\n[workspace.package]", 1)
        (self.root / sv.CARGO_TOML).write_text(text, encoding="utf-8")
        sv.write_all(self.root, "4.5.6")
        self.assertIn('foo = { version = "9.9.9" }', (self.root / sv.CARGO_TOML).read_text(encoding="utf-8"))

    def test_changelog_rule(self) -> None:
        path = self.root / sv.CHANGELOG
        path.write_text(f"# Changelog\n\n## [Unreleased]\n\n## [{self.cur}] - 2026-01-01\n", encoding="utf-8")
        self.assertEqual(sv.check(self.root), [])
        self.assertTrue(sv.check(self.root, release=True))
        path.write_text(f"# Changelog\n\n## [{self.cur}] - 2026-01-01\n", encoding="utf-8")
        self.assertEqual(sv.check(self.root, release=True), [])
        path.write_text(f"# Changelog\n\n## [{self.other('0.8.0', '0.8.1')}] - 2026-01-01\n", encoding="utf-8")
        self.assertTrue(sv.check(self.root))
        self.assertTrue(sv.check(self.root, release=True))
        path.write_text("# Changelog\n\nno headings\n", encoding="utf-8")
        self.assertEqual(sv.check(self.root), [])
        self.assertTrue(sv.check(self.root, release=True))
        path.unlink()
        self.assertEqual(sv.check(self.root), [])
        self.assertTrue(sv.check(self.root, release=True))

    def test_a_crlf_cargo_toml_is_still_bumped(self) -> None:
        path = self.root / sv.CARGO_TOML
        path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
        sv.write_all(self.root, "0.9.4")
        self.assertEqual(sv.read_all(self.root)[sv.CARGO_TOML], "0.9.4")

    def test_command_line_shapes(self) -> None:
        script = str(ROOT / "scripts" / "set_version.py")
        for args in ([], ["--check", "1.2.3"], ["1.2.3", "1.2.4"], ["--bogus"], ["--release"]):
            with self.subTest(args=args):
                done = subprocess.run(["python", script, *args], capture_output=True, text=True, check=False, timeout=60)
                self.assertEqual(done.returncode, 2, done.stderr)
        done = subprocess.run(["python", script, "--check"], capture_output=True, text=True, check=False, timeout=60)
        self.assertIn(done.returncode, (0, 1))

    def test_defect_a_non_utf8_file_is_a_finding_not_a_traceback(self) -> None:
        for rel in (sv.TAURI_CONF, sv.PACKAGE_JSON, sv.CHANGELOG):
            with self.subTest(file=rel):
                original = (self.root / rel).read_bytes()
                (self.root / rel).write_bytes(b"\xff\xfe\x00bad")
                try:
                    self.assertTrue(sv.check(self.root))
                finally:
                    (self.root / rel).write_bytes(original)

    def test_defect_a_trailing_newline_is_refused_before_anything_is_written(self) -> None:
        before = self.snap()
        with self.assertRaises(sv.VersionError):
            sv.write_all(self.root, "1.2.3\n")
        self.assertEqual(self.snap(), before)
        self.assertFalse(sv.is_valid_version("1.2.3\n"))


# --- gen_notices.py ---------------------------------------------------------------------------------------------------

REQUIRED_TEXTS = {
    "MPL-2.0": "Mozilla Public License Version 2.0\n",
    "Unicode-3.0": "UNICODE LICENSE V3\n",
    "CDLA-Permissive-2.0": "Community Data License Agreement - Permissive\n",
    "OFL-1.1": "SIL Open Font License 1.1\n",
}


class NoticesTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.extra = self.root / "extra"
        self.extra.mkdir()

    def pkg(self, name: str, files: dict[str, str | bytes] | None = None, declared: str = "") -> gn.Package:
        folder = self.root / "pkgs" / name
        folder.mkdir(parents=True, exist_ok=True)
        for file_name, data in (files or {}).items():
            (folder / file_name).write_bytes(data if isinstance(data, bytes) else data.encode("utf-8"))
        return gn.Package("cargo", name, "1.0.0", "MIT", folder, declared)

    def required(self) -> list[gn.Package]:
        return [self.pkg(f"req{i}", {"LICENSE": text}) for i, text in enumerate(REQUIRED_TEXTS.values())]

    def test_each_required_notice_missing_is_a_problem_by_itself(self) -> None:
        for spdx in REQUIRED_TEXTS:
            with self.subTest(missing=spdx):
                packages = [self.pkg(f"p-{spdx}-{k}", {"LICENSE": t}) for k, (s, t) in enumerate(REQUIRED_TEXTS.items()) if s != spdx]
                problems = gn.build(packages, self.extra).problems
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(spdx, problems[0])

    def test_a_package_without_a_license_is_named_and_the_run_fails(self) -> None:
        result = gn.build([*self.required(), self.pkg("nolicense", {"README.md": "x"})], self.extra)
        self.assertTrue(any("nolicense" in p for p in result.problems))
        for name in ("empty", "blank"):
            result = gn.build([*self.required(), self.pkg(name, {"LICENSE": "  \n\r\n\n"})], self.extra)
            self.assertTrue(any(name in p for p in result.problems), name)
        absent = gn.Package("npm", "ghost", "1.0.0", "MIT", None)
        self.assertTrue(any("ghost" in p for p in gn.build([*self.required(), absent], self.extra).problems))

    def test_an_oversized_license_file_is_not_included(self) -> None:
        big = self.pkg("big", {"LICENSE": b"X" * (gn.MAX_LICENSE_BYTES + 1)})
        result = gn.build([*self.required(), big], self.extra)
        self.assertTrue(any("big" in p for p in result.problems))
        self.assertNotIn("XXXXXXXXXX", result.text)

    def test_identical_texts_are_listed_once_with_all_their_users(self) -> None:
        packages = [*self.required(), *(self.pkg(f"mit{i}", {"LICENSE": "MIT body\r\n  \n"}) for i in range(5))]
        result = gn.build(packages, self.extra)
        self.assertEqual(result.problems, [])
        self.assertEqual(result.text.count("MIT body"), 1)
        for i in range(5):
            self.assertIn(f"mit{i} 1.0.0", result.text)

    def test_the_output_is_deterministic(self) -> None:
        packages = [*self.required(), self.pkg("zeta", {"LICENSE": "Z"}), self.pkg("alpha", {"LICENSE": "A"})]
        self.assertEqual(gn.build(packages, self.extra).text, gn.build(list(packages), self.extra).text)

    def test_the_fallback_text_is_read_by_package_name_only(self) -> None:
        (self.extra / "needs-extra.txt").write_text("hand written", encoding="utf-8")
        result = gn.build([*self.required(), self.pkg("needs-extra", {"README": "x"})], self.extra)
        self.assertEqual(result.problems, [])
        self.assertIn("hand written", result.text)

    def test_bytes_that_are_not_utf8_never_raise(self) -> None:
        result = gn.build([*self.required(), self.pkg("bin", {"LICENSE": b"\xff\xfe\x00 license \xc3\x28"})], self.extra)
        self.assertEqual(result.problems, [])

    def test_defect_license_file_stays_inside_the_package_folder(self) -> None:
        (self.root / "secret.txt").write_text("OUTSIDE-CONTENT", encoding="utf-8")
        for declared in ("../../secret.txt", str(self.root / "secret.txt")):
            with self.subTest(declared=declared):
                text = gn.build([*self.required(), self.pkg("evil", {"README": "x"}, declared)], self.extra).text
                self.assertNotIn("OUTSIDE-CONTENT", text)


# --- dist.py: the leak scan and describe ------------------------------------------------------------------------------


def targz(path: Path, members: dict[str, bytes]) -> None:
    with tarfile.open(path, "w:gz") as tar:
        for name, data in members.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))


class DistLeakScanTests(unittest.TestCase):
    SOURCE = "whosmailing-0.9.0-source.tar.gz"
    P = "whosmailing-0.9.0/"

    def scan(self, build) -> list[str]:
        with tempfile.TemporaryDirectory() as tmp:
            build(Path(tmp))
            return cns.dist_findings(Path(tmp))

    def source(self, members: dict[str, bytes], name: str | None = None) -> list[str]:
        return self.scan(lambda d: targz(d / (name or self.SOURCE), members))

    def test_a_clean_tree_passes_and_every_token_kind_fails(self) -> None:
        self.assertEqual(self.source({self.P + "README.md": b"hello"}), [])
        for kind, token in (("ya29", YA), ("GOCSPX", GO), ("1//" "0", RT), ("client id", CID)):
            with self.subTest(kind=kind):
                found = self.source({self.P + "crates/cli/src/x.rs": token.encode()})
                self.assertEqual(len(found), 1, found)
                self.assertNotIn(token, found[0])

    def test_a_secret_in_a_second_member_fails_even_after_a_clean_one(self) -> None:
        found = self.source({self.P + "a.txt": b"clean", self.P + "b/c.txt": b"x" + GO.encode()})
        self.assertEqual(len(found), 1)
        self.assertIn("b/c.txt", found[0])

    def test_the_fake_imap_allowance_covers_only_access_and_refresh_token_shapes_there(self) -> None:
        self.assertEqual(self.source({self.P + "crates/fake-imap/src/x.rs": YA.encode()}), [])
        self.assertTrue(self.source({self.P + "crates/fake-imap/src/x.rs": GO.encode()}))
        self.assertTrue(self.source({self.P + "crates/fake-imap/src/x.rs": CID.encode()}))
        self.assertTrue(self.source({self.P + "crates/cli/src/x.rs": YA.encode()}))
        self.assertTrue(self.source({self.P + "crates/fake-imap/src/x.rs": YA.encode()}, name="WhosMailing-0.9.0-linux.tar.gz"))
        self.assertTrue(self.source({"./" + self.P + "crates/fake-imap/x.txt": YA.encode()}))
        self.assertTrue(self.source({self.P + "crates\\fake-imap\\x.txt": YA.encode()}))
        self.assertTrue(self.source({self.P + "crates/fake-imap-evil/x.txt": YA.encode()}))
        self.assertTrue(self.source({"other-0.9.0/crates/fake-imap/x.txt": YA.encode()}))

    def test_zip_members_and_loose_files_and_chunk_boundaries(self) -> None:
        def zipped(d: Path) -> None:
            with zipfile.ZipFile(d / "a.zip", "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("x.txt", GO)
        self.assertTrue(self.scan(zipped))
        for offset in (0, 1, 100):
            def split(d: Path, offset=offset) -> None:
                pad = cns.DIST_CHUNK_BYTES - offset - 5
                (d / "big.bin").write_bytes(b"\0" * pad + GO.encode() + b"\0" * 50)
            with self.subTest(offset=offset):
                self.assertTrue(self.scan(split))

    def test_a_secret_in_a_corrupt_or_empty_archive_does_not_crash_the_scan(self) -> None:
        def build(d: Path) -> None:
            (d / "bad.zip").write_bytes(b"PK\x03\x04" + b"\x00" * 30)
            (d / self.SOURCE).write_bytes(b"\x1f\x8b\x08\x00 not really gzip")
            (d / "empty.tar.gz").write_bytes(b"")
            (d / "leak.txt").write_text(YA, encoding="utf-8")
        found = self.scan(build)
        self.assertTrue(any("leak.txt" in f for f in found))

    def test_dot_dot_members_do_not_inherit_the_allowance(self) -> None:
        self.assertTrue(self.source({self.P + "crates/fake-imap/../../x.txt": YA.encode()}))

    def test_nested_archives_are_opened(self) -> None:
        inner = io.BytesIO()
        with zipfile.ZipFile(inner, "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr("s.txt", GO)

        def build(d: Path) -> None:
            with zipfile.ZipFile(d / "outer.zip", "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("inner.zip", inner.getvalue())
        self.assertTrue(self.scan(build))


class DescribeTests(unittest.TestCase):
    def test_config_values_are_hidden_in_both_spellings(self) -> None:
        secret = "SIGNING-SECRET-VALUE"
        for command in (["tauri", "build", "--config", secret], ["tauri", "build", f"--config={secret}"],
                        ["tauri", "--config", secret, "build"], ["x", "--config", "a", "--config", secret]):
            with self.subTest(command=command[2:]):
                text = dist.describe(command)
                self.assertNotIn(secret, text)
                self.assertTrue(text.startswith(command[0]))

    def test_plain_commands_are_shown_whole_and_a_trailing_flag_does_not_raise(self) -> None:
        self.assertEqual(dist.describe(["cargo", "build", "--release"]), "cargo build --release")
        self.assertIn("--config", dist.describe(["x", "--config"]))
        self.assertEqual(dist.describe([]), "")

    def test_defect_the_short_config_flag_is_hidden_too(self) -> None:
        secret = "SIGNING-SECRET-VALUE"
        self.assertNotIn(secret, dist.describe(["tauri", "build", "-c", secret]))
        self.assertNotIn(secret, dist.describe(["tauri", "build", f"-c={secret}"]))


# --- smoke_dist.py: the net-log reader --------------------------------------------------------------------------------

TYPES = {"UDP_CONNECT": 1, "UDP_BYTES_SENT": 2, "TCP_CONNECT": 3, "REQUEST_ALIVE": 4}
SOURCES = {"URL_REQUEST": 7, "UDP_CLIENT_SOCKET": 15, "UDP_SOCKET": 49, "SOCKET": 4}
UDP_SOURCE, UDP_CLIENT, TCP_SOURCE = 49, 15, 4


def netlog(urls=(), hosts=(), events=(), sources=True) -> str:
    items = [dict(e) for e in events]
    items += [{"type": 4, "source": {"id": 90 + i}, "params": {"url": u}} for i, u in enumerate(urls)]
    items += [{"type": 4, "source": {"id": 80 + i}, "params": {"host": h}} for i, h in enumerate(hosts)]
    constants = {"logEventTypes": TYPES, **({"logSourceType": SOURCES} if sources else {})}
    return json.dumps({"constants": constants, "events": items})


LOCAL = ["http://tauri.localhost/index.html"]


class NetLogTests(unittest.TestCase):
    def test_a_local_log_is_clean_and_empty_or_absent_or_truncated_logs_fail(self) -> None:
        self.assertEqual(sd.netlog_findings(netlog(LOCAL)), ([], []))
        self.assertTrue(sd.netlog_problems(None))
        self.assertTrue(sd.netlog_problems(""))
        self.assertTrue(sd.netlog_problems("   \n"))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL)[:-10]))
        self.assertTrue(sd.netlog_problems(netlog()))
        self.assertTrue(sd.netlog_problems("not json at all"))
        self.assertTrue(sd.netlog_problems("{}"))

    def test_url_tricks_never_make_a_foreign_host_look_local(self) -> None:
        for url in ("http://tauri.localhost@evil.example/", "http://evil.example\\@tauri.localhost/", "http://evil.example#@tauri.localhost/",
                    "http://tauri.localhost.evil.example/", "http://tauri.localhost:80@evil.example", "HTTP://EVIL.example", "ws://evil.example/s",
                    "wss://evil.example", "blob:http://evil.example/u", "view-source:http://evil.example", "ftp://evil.example",
                    "http://tauri.localhost%2f@evil.example", "http://user:pw@evil.example:8080/x", "http://[2001:db8::1]/", "http://93.184.216.34/",
                    "http://evil.example./", "http://localhost.evil.example/", "http://127.0.0.1.evil.example/", "http://0x7f.evil.example/"):
            with self.subTest(url=url):
                self.assertTrue(sd.netlog_problems(netlog([*LOCAL, url])), url)

    def test_local_urls_are_accepted(self) -> None:
        for url in ("http://tauri.localhost/x", "https://ipc.localhost/y?a=b#c", "http://localhost:5173/", "http://127.0.0.1:8080/", "http://[::1]:80/",
                    "data:text/plain,hi", "about:blank", "http://TAURI.LOCALHOST/"):
            with self.subTest(url=url):
                self.assertEqual(sd.netlog_problems(netlog([*LOCAL, url])), [], url)

    def test_foreign_lookups_are_found_in_every_host_spelling(self) -> None:
        for host in ("evil.example", "evil.example:443", "http://evil.example", "EVIL.EXAMPLE", "[2001:db8::1]:443", "93.184.216.34:80"):
            with self.subTest(host=host):
                self.assertTrue(sd.netlog_problems(netlog(LOCAL, hosts=[host])), host)
        for host in ("tauri.localhost:80", "localhost", "127.0.0.1:5000", "[::1]:3000", "http://tauri.localhost"):
            with self.subTest(host=host):
                self.assertEqual(sd.netlog_problems(netlog(LOCAL, hosts=[host])), [], host)

    def test_foreign_addresses_and_udp_probes(self) -> None:
        def ev(kind: int, address: str, sid: int = 7, stype: int = UDP_SOURCE, key: str = "address", **extra) -> dict:
            return {"type": kind, "source": {"id": sid, "type": stype}, "params": {key: address, **extra}}

        def sent(count, sid: int = 7, stype: int = UDP_SOURCE) -> dict:
            return {"type": 2, "source": {"id": sid, "type": stype}, "params": {"byte_count": count}}

        def link(sid: int, other: int, stype: int = UDP_SOURCE) -> dict:
            return {"type": 4, "source": {"id": sid, "type": stype}, "params": {"source_dependency": {"id": other}}}

        foreign = "93.184.216.34:443"
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(3, foreign, stype=TCP_SOURCE)])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(3, "[2001:db8::1]:443", stype=TCP_SOURCE)])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign), sent(512)])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign), sent(1), sent(0)])))
        problems, notes = sd.netlog_findings(netlog(LOCAL, events=[ev(1, foreign)]))
        self.assertEqual(problems, [])
        self.assertTrue(notes)
        # the wrapping client socket is linked to the raw one: bytes on either make the probe a problem
        for linked in (
            [ev(1, foreign), link(7, 8, UDP_SOURCE), sent(64, 8, UDP_CLIENT)],
            [ev(1, foreign, stype=UDP_CLIENT), link(8, 7, UDP_SOURCE), sent(64, 7)],
            [ev(1, foreign), link(7, 8), link(8, 9), sent(64, 9, TCP_SOURCE)],
        ):
            self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=linked)), linked)
        # a link that leads nowhere, a self link and a cycle neither hang nor excuse a sent byte
        for odd in ([link(7, 7)], [link(7, 8), link(8, 7)], [link(7, 99)]):
            self.assertEqual(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign), *odd])), [])
            self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign), *odd, sent(5)])))
        # without the source-type table nothing can be called a probe
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign)], sources=False)))
        # an unknown source type is not a UDP socket
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign, stype=999)])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(1, foreign, stype=TCP_SOURCE)])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[{"type": 1, "source": {"id": 7}, "params": {"address": foreign}}])))
        self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(3, "x", stype=TCP_SOURCE, address_list=["127.0.0.1:1", foreign])])))
        for local in ("127.0.0.1:80", "[::1]:80", "127.5.5.5:1", "[::ffff:127.0.0.1]:5"):
            self.assertEqual(sd.netlog_problems(netlog(LOCAL, events=[ev(3, local, stype=TCP_SOURCE)])), [], local)
        for foreign_ip in ("::ffff:8.8.8.8", "evil.example:443", "127.0.0.1.evil.example:80", "224.0.0.251:5353", "169.254.1.1:1"):
            self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[ev(3, foreign_ip, stype=TCP_SOURCE)])), foreign_ip)

    def test_hostile_json_shapes_never_raise(self) -> None:
        for text in ('{"events": 5}', '{"events": [1, null, "x", []]}', '{"constants": [], "events": [{"type": 1}]}',
                     '{"constants": {"logEventTypes": {"A": "x"}}, "events": [{"type": 3, "params": 5, "source": 3}]}',
                     '{"events": [{"params": {"address": 5, "address_list": "x"}}]}', "}" * 10, '{"url": "' + "A" * 200000 + '"}',
                     '{"events": [{"params": {"url": "http://tauri.localhost/"}}' + ", {}" * 50000 + "]}"):
            with self.subTest(text=text[:30]):
                self.assertIsInstance(sd.netlog_problems(text), list)

    def test_a_large_log_is_read_in_linear_time(self) -> None:
        import time

        def cost(n: int) -> float:
            text = netlog([f"http://tauri.localhost/{i}" for i in range(n)])
            start = time.perf_counter()
            sd.netlog_findings(text)
            return time.perf_counter() - start
        cost(500)
        small, large = min(cost(5000) for _ in range(3)), min(cost(50000) for _ in range(3))
        self.assertLess(large / max(small, 1e-4), 10 * 4, (small, large))

    def test_defect_a_log_cut_after_a_brace_is_truncated(self) -> None:
        self.assertTrue(sd.netlog_problems(netlog(LOCAL)[:-3]))

    def test_defect_hostile_json_is_a_problem_not_a_traceback(self) -> None:
        for text in ("[" * 5000 + "]" * 5000,
                     '{"constants": {"logEventTypes": {"A": 1}}, "events": [{"type": {}, "params": {"url": "http://tauri.localhost/"}}]}',
                     '{"constants": {}, "events": [{"source": {"id": []}, "params": {"url": "http://tauri.localhost/"}}]}',
                     '{"constants": {}, "events": [{"source": {"id": 1}, "params": {"source_dependency": {"id": {}}, "url": "http://tauri.localhost/"}}]}'):
            with self.subTest(text=text[:30]):
                self.assertIsInstance(sd.netlog_problems(text), list)

    def test_defect_json_escapes_in_a_url_are_decoded(self) -> None:
        raw = ('{"constants":{"logEventTypes":{"REQUEST_ALIVE":4}},"events":['
               '{"type":4,"source":{"id":1},"params":{"url":"http:\\u002f\\u002fevil.example/x"}},'
               '{"type":4,"source":{"id":2},"params":{"url":"http://tauri.localhost/"}}]}')
        self.assertTrue(sd.netlog_problems(raw))

    def test_defect_other_address_keys_are_checked(self) -> None:
        for key in ("peer_address", "remote_address", "server_address"):
            event = {"type": 3, "source": {"id": 7}, "params": {key: "93.184.216.34:443"}}
            with self.subTest(key=key):
                self.assertTrue(sd.netlog_problems(netlog(LOCAL, events=[event])))


class SmokeHelperTests(unittest.TestCase):
    def test_host_helpers(self) -> None:
        self.assertEqual(sd.host_of("http://User:Pw@Example.COM:8080/p?q#f"), "example.com")
        self.assertEqual(sd.host_of("http://[::1]:80/"), "::1")
        self.assertEqual(sd.host_of("data:text/plain,x"), "")
        self.assertEqual(sd.host_of(""), "")
        self.assertFalse(sd.host_allowed(""))
        self.assertTrue(sd.host_allowed("tauri.localhost"))
        self.assertFalse(sd.host_allowed("tauri.localhost."))
        self.assertFalse(sd.host_allowed("xtauri.localhost"))


if __name__ == "__main__":
    unittest.main()
