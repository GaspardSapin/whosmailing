"""The builder's home folder and user name never reach an artifact (spec 08 I59, S8-1) and `dist.py` prints no secret.

All homes and names in the tests are invented. The one test that reads real data looks at `dist.py` itself, to prove that
no literal home path of the builder is written in a tracked file.
"""

from __future__ import annotations

import io
import json
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import _paths  # noqa: F401
import dist

HOMES = ["D:\\people\\alice", "D:/people/alice"]
NAMES = ["alice"]
NEEDLES = dist.leak_needles(HOMES, NAMES)


def utf16(text: str) -> bytes:
    return text.encode("utf-16-le")


class RemapTests(unittest.TestCase):
    def test_the_order_is_general_first_and_the_specific_prefixes_come_last(self) -> None:
        pairs = dist.remap_pairs(Path("C:/work/Code Info/WhosMailing"), Path("D:/people/alice/.cargo"), Path("D:/people/alice/.rustup/toolchains/t"), ["D:\\people\\alice"])
        sources = [a for a, _ in pairs]
        self.assertEqual(sources[0], "D:\\people\\alice", "the home folder is the most general prefix, so it comes first (the last match wins)")
        self.assertEqual([b for _, b in pairs][1:], [dist.REMAP_CARGO, dist.REMAP_TOOLCHAIN, dist.REMAP_ROOT])
        self.assertEqual(dist.remap_pairs(Path("x"), Path("x"), Path("y"), ["x", "x"]), [("x", dist.REMAP_HOME), ("y", dist.REMAP_TOOLCHAIN)], "no duplicate source")

    def test_flags_keep_the_users_own_and_add_the_pdb_rule_on_msvc_only(self) -> None:
        pairs = [("C:\\a b", "/whosmailing")]
        flags = dist.rustflags(pairs, True, ["-Ctarget-cpu=native"])
        self.assertEqual(flags[0], "-Ctarget-cpu=native")
        self.assertIn("--remap-path-prefix=C:\\a b=/whosmailing", flags, "one argument, the space is not a separator in the encoded variable")
        self.assertEqual(flags[-2:], ["-C", "link-arg=/PDBALTPATH:%_PDB%"])
        self.assertNotIn("link-arg=/PDBALTPATH:%_PDB%", dist.rustflags(pairs, False, []))

    def test_c_flags_follow_the_compiler_dialect(self) -> None:
        pairs = [("C:\\home", "/home"), ("C:\\a b", "/whosmailing")]
        self.assertEqual(dist.c_flags(pairs, True), "/d1trimfile:C:\\home")
        self.assertEqual(dist.c_flags(pairs, False), "-ffile-prefix-map=C:\\home=/home", "a prefix with a space cannot travel in CFLAGS")

    def test_the_build_env_uses_the_private_target_folder_and_the_encoded_variable(self) -> None:
        env = dist.build_env(False)
        self.assertEqual(Path(env["CARGO_TARGET_DIR"]), dist.BUILD_TARGET)
        self.assertEqual(dist.BUILD_TARGET.name, "dist-build")
        self.assertNotIn("RUSTFLAGS", env)
        self.assertTrue(any(p.startswith("--remap-path-prefix=") for p in env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")))

    def test_no_tracked_script_names_the_builders_home_folder(self) -> None:
        homes, names = dist.home_folders(), dist.user_names(dist.home_folders())
        needles = dist.leak_needles(homes, names)
        for name in ("dist.py", "smoke_dist.py", "gen_notices.py", "set_version.py", "locale_sheet.py"):
            data = (_paths.SCRIPTS / name).read_bytes()
            self.assertEqual(dist.count_leaks(data, needles), 0, f"{name} holds a home path")


class RepositoryAddressTests(unittest.TestCase):
    """The owner's handle may hold the builder's user name: the whole address passes, where it is meant to be."""

    URL = "https://github.com/zorvak/whosmailing"  # invented: the handle is the user name itself

    def scan(self, name: str, data: bytes, url: str = URL) -> int:
        needles = dist.leak_needles([], ["zorvak"])
        with mock.patch.dict("os.environ", {dist.REPOSITORY_ENV: url}):
            return dist.count_leaks(data, needles, dist.allowed_in(name))

    def test_the_whole_address_passes_in_its_carriers_only(self) -> None:
        line = f"Repository: {self.URL}\n".encode()
        for name in ("SOURCE.txt", "README.txt", "WhosMailing-1.0.0/whosmailing.exe", "whosmailing-app.exe"):
            self.assertEqual(self.scan(name, line), 0, name)
            self.assertEqual(self.scan(name, self.URL.encode("utf-16-le")), 0, name)
        for name in ("LICENSE", "other.exe", "AppxManifest.xml"):
            self.assertGreater(self.scan(name, line), 0, name)

    def test_a_longer_address_a_bare_owner_or_a_path_as_value_still_fails(self) -> None:
        for longer in (f"{self.URL}-private/x", f"{self.URL}.old", f"{self.URL}2"):
            self.assertGreater(self.scan("SOURCE.txt", longer.encode()), 0, longer)
            self.assertGreater(self.scan("SOURCE.txt", longer.encode("utf-16-le")), 0, longer)
        owner = "https://github.com/zorvak"
        self.assertGreater(self.scan("SOURCE.txt", f"{owner}/other".encode(), url=owner), 0)
        path = "\\".join(("https://github.com/a", "C:", "Users", "zorvak"))
        self.assertGreater(self.scan("SOURCE.txt", path.encode(), url=path), 0)
        for following in ("", "\n", " ", "/issues", ")"):
            self.assertEqual(self.scan("SOURCE.txt", f"{self.URL}{following}".encode()), 0, following)
            self.assertEqual(self.scan("SOURCE.txt", f"{self.URL}{following}".encode("utf-16-le")), 0, following)

    def test_a_path_the_handle_alone_or_another_address_still_fails(self) -> None:
        for text in ("\\".join(("C:", "Users", "zorvak", "x")), "/zorvak/", "github.com/zorvak/whosmailing", "https://github.com/zorvak/other"):
            self.assertGreater(self.scan("SOURCE.txt", text.encode()), 0, text)
        both = "/".join((f"{self.URL} and ", "home", "zorvak")).encode()
        self.assertGreater(self.scan("SOURCE.txt", both), 0)
        self.assertGreater(self.scan("SOURCE.txt", self.URL.encode(), url=""), 0)
        self.assertGreater(self.scan("SOURCE.txt", b"/zorvak/", url="/zorvak/"), 0)  # not a valid address


class ScanTests(unittest.TestCase):
    def test_ascii_and_utf16_and_both_slashes_are_found_and_a_clean_file_passes(self) -> None:
        cases = [
            b"panic at D:\\people\\alice\\.cargo\\registry\\src\\x.rs",
            b"panic at D:/people/alice/.cargo/registry/src/x.rs",
            b"panic at D:\\PEOPLE\\ALICE\\.cargo",
            utf16("D:\\people\\alice\\.cargo\\registry"),
            utf16("/alice/src"),
            b"D:\\data\\alice\\src\\lib.rs",
            b"\\\\?\\D:\\people\\alice",
        ]
        for data in cases:
            self.assertGreater(dist.count_leaks(b"\x00MZ" + data + b"\x00", NEEDLES), 0, data)
        clean = [b"panic at /cargo/registry/src/x.rs", b"alicemail and malice", utf16("/cargo/registry"), b"D:\\people\\bob\\x"]
        for data in clean:
            self.assertEqual(dist.count_leaks(data, NEEDLES), 0, data)

    def test_a_short_name_is_not_searched_alone(self) -> None:
        needles = dist.leak_needles(["D:\\people\\al"], ["al"])
        self.assertEqual(dist.count_leaks(b"/al/ and \\al\\", needles), 0)
        self.assertGreater(dist.count_leaks(b"D:\\people\\al\\x", needles), 0)

    def test_archive_members_are_read_and_the_text_is_never_printed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            with zipfile.ZipFile(out / "a.zip", "w", zipfile.ZIP_DEFLATED) as archive:
                archive.writestr("WhosMailing-1/whosmailing.exe", b"MZ" + b"D:\\people\\alice\\x" * 3)
                archive.writestr("WhosMailing-1/README.txt", b"hello")
            with tarfile.open(out / "b.tar.gz", "w:gz") as archive:
                data = utf16("/srv/x/alice/y/alice/")
                info = tarfile.TarInfo("m/bin")
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
            (out / "setup.exe").write_bytes(b"clean installer bytes")
            (out / "stage").mkdir()
            (out / "stage" / "SOURCE.txt").write_bytes(b"from D:/people/alice/x")
            problems = dist.leak_problems(out, NEEDLES)
            self.assertEqual(len(problems), 3, problems)
            joined = "\n".join(problems)
            self.assertIn("a.zip!WhosMailing-1/whosmailing.exe: ", joined)
            self.assertIn("b.tar.gz!m/bin", joined)
            self.assertIn("stage/SOURCE.txt", joined)
            self.assertNotIn("alice", joined)
            self.assertNotIn("README.txt", joined)
            self.assertNotIn("setup.exe", joined)

    def test_a_clean_folder_has_no_problem(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "x.bin").write_bytes(b"/cargo/registry")
            self.assertEqual(dist.leak_problems(Path(tmp), NEEDLES), [])


class MoreSpellingsTests(unittest.TestCase):
    def test_percent_encoded_paths_and_other_cases_are_found(self) -> None:
        needles = dist.leak_needles(["D:\\people\\alice"], ["alice"])
        for data in (b"file:///D:/people/alice/x", b"D%3A%2Fpeople%2Falice%2Fx", b"D%3A%5Cpeople%5Calice", b"/PEOPLE/ALICE/", b"\\Alice\\"):
            self.assertGreater(dist.count_leaks(data, needles), 0, data)

    def test_a_non_ascii_name_is_found_in_every_case_and_encoded(self) -> None:
        needles = dist.leak_needles(["D:\\people\\\u00e9lodie"], ["\u00e9lodie"])
        for text in ("\\\u00e9lodie\\", "\\\u00c9LODIE\\", "\\\u00c9lodie\\", "/\u00e9lodie/"):
            self.assertGreater(dist.count_leaks(text.encode("utf-8"), needles), 0, text)
            self.assertGreater(dist.count_leaks(text.encode("utf-16-le"), needles), 0, text)
        self.assertGreater(dist.count_leaks(b"%c3%a9lodie", needles) + dist.count_leaks(b"/%C3%A9lodie/", needles), 0)

    def test_the_bare_name_at_the_end_of_a_path_counts_only_after_a_users_folder(self) -> None:
        needles = dist.leak_needles(["D:\\people\\alice"], ["alice"])
        for data in (b"root=E:\\users\\" + b"alice", b"/ho" + b"me/alice", utf16("E:\\USERS" + "\\ALICE"), b"/user" + b"s/alice\x00"):
            self.assertGreater(dist.count_leaks(data, needles), 0, data)
        for data in (b"my friend alice", b"/data/alice", b"alice"):
            self.assertEqual(dist.count_leaks(data, needles), 0, data)

    def test_the_short_form_is_computed_not_written_and_is_used_as_a_home(self) -> None:
        import unittest.mock as mock

        with mock.patch.object(dist, "home_folders", return_value=["D:\\people\\a-long-name"]), mock.patch.object(dist, "short_forms", return_value=["D:\\people\\A-LONG~1"]):
            needles = dist.builder_needles()
        self.assertGreater(dist.count_leaks(b"D:\\people\\a-long~1\\.cargo", needles), 0)
        self.assertGreater(dist.count_leaks(utf16("\\A-LONG~1\\registry"), needles), 0)
        self.assertEqual(dist.short_forms([]), [])


class ExecutableChangeTests(unittest.TestCase):
    def test_only_the_bundle_type_may_differ_and_it_is_a_note(self) -> None:
        unpatched = b"MZ" + b"__TAURI_BUNDLE_TYPE_VAR_UNK" + b"\x00rest"
        patched = b"MZ" + b"__TAURI_BUNDLE_TYPE_VAR_NSS" + b"\x00rest"
        before = {"app.exe": dist.exe_fingerprint(unpatched)}
        self.assertEqual(before["app.exe"][2], ["UNK"])
        problems, notes = dist.exe_change_problems(before, {"app.exe": dist.exe_fingerprint(patched)})
        self.assertEqual(problems, [])
        self.assertEqual(len(notes), 1)
        self.assertIn("UNK -> NSS", notes[0])
        self.assertIn("installed copy is scanned", notes[0])

    def test_a_rebuilt_executable_is_a_problem(self) -> None:
        before = {"app.exe": dist.exe_fingerprint(b"MZ__TAURI_BUNDLE_TYPE_VAR_UNK one")}
        rebuilt = dist.exe_fingerprint(b"MZ__TAURI_BUNDLE_TYPE_VAR_NSS two")
        problems, notes = dist.exe_change_problems(before, {"app.exe": rebuilt})
        self.assertEqual(notes, [])
        self.assertEqual(len(problems), 1)
        self.assertIn("more than its bundle type", problems[0])
        self.assertEqual(dist.exe_change_problems(before, {})[0], ["app.exe is gone from the build folder"])

    def test_an_unchanged_executable_says_nothing_and_the_build_folder_is_scanned(self) -> None:
        data = b"MZ clean"
        before = {"a.exe": dist.exe_fingerprint(data)}
        self.assertEqual(dist.exe_change_problems(before, {"a.exe": dist.exe_fingerprint(data)}), ([], []))
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "a.exe").write_bytes(b"MZ D:\\people\\alice\\x")
            (Path(tmp) / "b.exe").write_bytes(b"MZ clean")
            found = dist.executable_leak_problems(Path(tmp), ["a.exe", "b.exe"], NEEDLES)
            self.assertEqual(len(found), 1)
            self.assertNotIn("alice", found[0])


class SecretsAndPrintingTests(unittest.TestCase):
    def test_the_secret_scan_runs_on_the_finished_folder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            self.assertEqual(dist.secret_problems(out), [])
            (out / "notes.txt").write_text("a token " + "ya" + "29." + "a0AfH6SMB" + "x" * 30, encoding="utf-8")
            found = dist.secret_problems(out)
            self.assertEqual(len(found), 1)
            self.assertNotIn("a0AfH6SMB", found[0])

    def test_a_signing_command_is_never_printed(self) -> None:
        sentinel = "sign.exe --password SENTINEL-PASSWORD-123"
        overrides = json.dumps({"bundle": {"windows": {"signCommand": sentinel}}})
        for command in (["npm", "run", "tauri", "--", "build", "--config", overrides], ["tauri", f"--config={overrides}"]):
            shown = dist.describe(command)
            self.assertNotIn("SENTINEL", shown)
            self.assertIn("<withheld>", shown)
        self.assertEqual(dist.describe(["cargo", "build"]), "cargo build")

    def test_the_failure_text_of_run_does_not_hold_the_config(self) -> None:
        import contextlib
        import sys

        overrides = json.dumps({"bundle": {"windows": {"signCommand": "SENTINEL-SECRET"}}})
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            with self.assertRaises(dist.DistError) as caught:
                dist.run([sys.executable, "-c", "import sys; sys.exit(3)", "--config", overrides])
        self.assertNotIn("SENTINEL", printed.getvalue() + str(caught.exception))


if __name__ == "__main__":
    unittest.main()
