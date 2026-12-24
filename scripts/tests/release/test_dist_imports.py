"""Tests of the DLL check of `dist.py` and of the CLI's static C runtime, on PE files built here (no real program)."""

from __future__ import annotations

import struct
import unittest

import _paths  # noqa: F401  (puts scripts/ on the path)
import dist


def fake_pe(imports: list[str], delayed: list[str] | None = None) -> bytes:
    """A minimal PE32+ file with one section holding the import and delay-import tables."""
    virtual, raw = 0x1000, 0x400
    body = bytearray()

    def table(names: list[str], size: int, name_field: int) -> int:
        offsets = []
        for name in names:
            offsets.append(virtual + len(body))
            body.extend(name.encode("ascii") + b"\0")
        start = virtual + len(body)
        for offset in offsets:
            entry = bytearray(size)
            struct.pack_into("<I", entry, name_field, offset)
            body.extend(entry)
        body.extend(bytes(size))
        return start

    first = table(imports, 20, 12)
    second = table(delayed, 32, 4) if delayed else 0
    header = bytearray(raw)
    header[:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, 0x80)
    header[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<H", header, 0x86, 1)  # one section
    struct.pack_into("<H", header, 0x94, 240)  # size of the optional header
    struct.pack_into("<H", header, 0x98, 0x20B)
    struct.pack_into("<I", header, 0x98 + 112 + 8 * 1, first)
    struct.pack_into("<I", header, 0x98 + 112 + 8 * 13, second)
    struct.pack_into("<IIII", header, 0x98 + 240 + 8, len(body), virtual, len(body), raw)
    return bytes(header) + bytes(body)


class ImportTests(unittest.TestCase):
    def test_both_tables_are_read(self) -> None:
        data = fake_pe(["KERNEL32.dll", "ws2_32.dll"], ["shell32.dll"])
        self.assertEqual(dist.pe_imports(data), ["kernel32.dll", "shell32.dll", "ws2_32.dll"])

    def test_windows_dlls_pass_and_the_visual_cpp_runtime_fails(self) -> None:
        good = fake_pe(["kernel32.dll", "api-ms-win-crt-heap-l1-1-0.dll"])
        self.assertEqual(dist.import_problems({"a.exe": good}), [])
        for bad in ("VCRUNTIME140.dll", "vcruntime140_1.dll", "MSVCP140.dll", "libcrypto-3.dll", "api-ms-win-crt-new-l1-1-0.dll"):
            problems = dist.import_problems({"a.exe": fake_pe(["kernel32.dll", bad])})
            self.assertEqual(len(problems), 1, bad)
            self.assertIn(bad.lower(), problems[0])
        self.assertTrue(dist.import_problems({"a.exe": fake_pe(["kernel32.dll"], ["vcruntime140.dll"])}))

    def test_an_unreadable_file_fails_closed(self) -> None:
        for data in (b"", b"MZ", b"not a program" * 20, fake_pe(["kernel32.dll"])[:0x300]):
            self.assertTrue(dist.import_problems({"a.exe": data}), data[:8])


class CliEnvTests(unittest.TestCase):
    def test_windows_adds_the_static_runtime_and_keeps_the_remapping(self) -> None:
        env = {"CARGO_ENCODED_RUSTFLAGS": "--remap-path-prefix=a b=/x", "CARGO_TARGET_DIR": "t"}
        made = dist.cli_env(env, True)
        self.assertEqual(made["CARGO_ENCODED_RUSTFLAGS"].split("\x1f"), ["--remap-path-prefix=a b=/x", "-C", "target-feature=+crt-static"])
        self.assertEqual(made["CARGO_TARGET_DIR"], str(dist.BUILD_TARGET / "cli"))
        self.assertEqual(env, {"CARGO_ENCODED_RUSTFLAGS": "--remap-path-prefix=a b=/x", "CARGO_TARGET_DIR": "t"})
        self.assertEqual(dist.cli_env({}, True)["CARGO_ENCODED_RUSTFLAGS"].split("\x1f"), ["-C", "target-feature=+crt-static"])

    def test_elsewhere_nothing_changes(self) -> None:
        env = {"CARGO_TARGET_DIR": "t"}
        self.assertIs(dist.cli_env(env, False), env)


if __name__ == "__main__":
    unittest.main()
