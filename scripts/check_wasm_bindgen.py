#!/usr/bin/env python3
"""Check that the wasm-bindgen CLI matches the wasm-bindgen crate (spec 02-ui.md section 12.1).

A CLI and a crate of different versions fail only at run time, with an obscure "schema version"
error. This script compares four values and exits 1 with an explicit message when they disagree:

  1. the `wasm-bindgen --version` of the installed CLI;
  2. `WASM_BINDGEN_VERSION` in the Makefile (what `make install` installs);
  3. the `wasm-bindgen` entry of Cargo.lock (what the crate compiles);
  4. the `wasm-bindgen = "=X.Y.Z"` pin of the root Cargo.toml.

Usage:
    python scripts/check_wasm_bindgen.py [root] [--no-cli]

--no-cli skips value 1 (for a machine without the CLI that still wants the three file checks).
Standard library only. Exit code 0 when they all agree, 1 on a mismatch or a missing value.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
from pathlib import Path


def cli_version() -> tuple[str | None, str]:
    exe = shutil.which("wasm-bindgen")
    if exe is None:
        return None, "wasm-bindgen is not on PATH (run `make install`)"
    try:
        out = subprocess.run([exe, "--version"], capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.SubprocessError) as err:
        return None, f"`wasm-bindgen --version` failed: {err}"
    match = re.search(r"wasm-bindgen (\d+\.\d+\.\d+)", out.stdout)
    if not match:
        return None, f"unexpected `wasm-bindgen --version` output: {out.stdout.strip()!r}"
    return match.group(1), ""


def makefile_version(root: Path) -> tuple[str | None, str]:
    text = (root / "Makefile").read_text(encoding="utf-8")
    match = re.search(r"^WASM_BINDGEN_VERSION\s*[:?]?=\s*(\d+\.\d+\.\d+)\s*$", text, re.MULTILINE)
    return (match.group(1), "") if match else (None, "WASM_BINDGEN_VERSION not found in the Makefile")


def lock_version(root: Path) -> tuple[str | None, str]:
    text = (root / "Cargo.lock").read_text(encoding="utf-8")
    versions = re.findall(r'^name = "wasm-bindgen"\r?\nversion = "([^"]+)"', text, re.MULTILINE)
    if len(versions) != 1:
        return None, f"expected one wasm-bindgen entry in Cargo.lock, found {len(versions)}"
    return versions[0], ""


def manifest_pin(root: Path) -> tuple[str | None, str]:
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^wasm-bindgen\s*=\s*"=(\d+\.\d+\.\d+)"', text, re.MULTILINE)
    return (match.group(1), "") if match else (None, 'no exact pin `wasm-bindgen = "=X.Y.Z"` in Cargo.toml')


def main(argv: list[str]) -> int:
    args = [a for a in argv[1:] if not a.startswith("--")]
    root = Path(args[0]).resolve() if args else Path(__file__).resolve().parent.parent
    checks = [
        ("Makefile WASM_BINDGEN_VERSION", makefile_version(root)),
        ("Cargo.lock wasm-bindgen", lock_version(root)),
        ("Cargo.toml pin", manifest_pin(root)),
    ]
    if "--no-cli" not in argv:
        checks.insert(0, ("wasm-bindgen CLI", cli_version()))

    problems = [f"{label}: {why}" for label, (value, why) in checks if value is None]
    values = {label: value for label, (value, _) in checks if value is not None}
    if len(set(values.values())) > 1:
        problems.append(
            "versions disagree: " + ", ".join(f"{label} = {value}" for label, value in values.items())
        )
    if problems:
        print("wasm-bindgen version check FAILED:", file=sys.stderr)
        for line in problems:
            print(f"  - {line}", file=sys.stderr)
        print(
            "Fix: keep the Makefile variable, the `=` pin in Cargo.toml and Cargo.lock equal, then run "
            "`make install` to install the matching CLI.",
            file=sys.stderr,
        )
        return 1
    print(f"wasm-bindgen {next(iter(values.values()))}: CLI, Makefile, Cargo.toml and Cargo.lock agree")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
