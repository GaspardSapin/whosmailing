#!/usr/bin/env python3
"""Check the licenses of every npm package of app/package-lock.json (spec 02-ui.md section 12.2).

Reads the lockfile (version 3: `packages[...].license`, `dev`, `devOptional`); when a package has no
`license` there, falls back to `node_modules/<path>/package.json`. Standard library only.

Allow-list: MIT, ISC, BSD-2-Clause, BSD-3-Clause, Apache-2.0, 0BSD, CC0-1.0, BlueOak-1.0.0, Unlicense,
MPL-2.0 (dev tools such as lightningcss), and OFL-1.1 only for packages named `@fontsource*`.
One named exception: CC-BY-4.0 for `caniuse-lite` only, and only while the lockfile marks it `dev: true`
(see DEV_ONLY_EXCEPTIONS). An SPDX `A OR B` passes when either side is allowed, `A AND B` needs both, `X WITH exception` is judged
on `X`. An unknown or missing license fails. Adding a license needs the orchestrator and a line in
DEPENDANCE.md.

Usage:
    python app/scripts/check_npm_licenses.py [app_dir]

Exit code 0 when every package passes, 1 when one fails, 2 when the lockfile cannot be read.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ALLOWED = {
    "MIT", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Apache-2.0", "0BSD",
    "CC0-1.0", "BlueOak-1.0.0", "Unlicense", "MPL-2.0",
}
FONT_ONLY = {"OFL-1.1"}  # allowed only for packages named @fontsource*
# Named exceptions (orchestrator decision, 2026-12-04), never a blanket license: package -> license.
# `caniuse-lite` is the browserslist data table (browser-support statistics). CC-BY-4.0 asks for
# attribution only, and the package is build-time only: it comes in through eslint-plugin-react-hooks ->
# @babel/core -> browserslist, and is never bundled into the application. The exception therefore holds
# only while the lockfile flags the package `dev: true`; if it ever becomes a production dependency the
# check fails again. The attribution line is in DEPENDANCE.md.
DEV_ONLY_EXCEPTIONS = {"caniuse-lite": "CC-BY-4.0"}
TOKEN_RE = re.compile(r"\(|\)|[^\s()]+")


def package_name(path: str) -> str:
    """`node_modules/a/node_modules/@s/b` -> `@s/b`."""
    return path.rsplit("node_modules/", 1)[-1]


def license_of(path: str, entry: dict, app_dir: Path) -> str | None:
    value = entry.get("license")
    if value is None:
        manifest = app_dir / path / "package.json"
        try:
            data = json.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        value = data.get("license")
        if value is None and isinstance(data.get("licenses"), list):
            names = [x.get("type") for x in data["licenses"] if isinstance(x, dict) and x.get("type")]
            value = " OR ".join(names) or None
    if isinstance(value, dict):  # legacy {"type": "MIT"}
        value = value.get("type")
    return value if isinstance(value, str) and value.strip() else None


class SpdxError(ValueError):
    pass


def evaluate(expression: str, name: str, dev: bool = False) -> bool:
    """True when the SPDX expression is acceptable for the package `name` (`dev`: lockfile `dev: true`)."""
    tokens = TOKEN_RE.findall(expression)
    pos = 0

    def peek() -> str | None:
        return tokens[pos] if pos < len(tokens) else None

    def take() -> str:
        nonlocal pos
        if pos >= len(tokens):
            raise SpdxError(expression)
        pos += 1
        return tokens[pos - 1]

    def atom() -> bool:
        token = take()
        if token == "(":
            value = or_expr()
            if take() != ")":
                raise SpdxError(expression)
            return value
        if token in ("AND", "OR", "WITH", ")"):
            raise SpdxError(expression)
        if peek() == "WITH":  # license exception: judged on the license itself
            take()
            take()
        token = token.rstrip("+")
        if token in ALLOWED:
            return True
        if token in FONT_ONLY and name.startswith("@fontsource"):
            return True
        return dev and DEV_ONLY_EXCEPTIONS.get(name) == token

    def and_expr() -> bool:
        value = atom()
        while peek() == "AND":
            take()
            value = atom() and value
        return value

    def or_expr() -> bool:
        value = and_expr()
        while peek() == "OR":
            take()
            value = and_expr() or value
        return value

    result = or_expr()
    if pos != len(tokens):
        raise SpdxError(expression)
    return result


def main(argv: list[str]) -> int:
    app_dir = Path(argv[1]) if len(argv) > 1 else Path(__file__).resolve().parent.parent
    lockfile = app_dir / "package-lock.json"
    try:
        lock = json.loads(lockfile.read_text(encoding="utf-8"))
    except (OSError, ValueError) as err:
        print(f"npm licenses: cannot read {lockfile}: {err} (run `make ui-install`)", file=sys.stderr)
        return 2
    packages = lock.get("packages")
    if lock.get("lockfileVersion") != 3 or not isinstance(packages, dict):
        print("npm licenses: package-lock.json is not lockfileVersion 3", file=sys.stderr)
        return 2

    prod = dev = 0
    failures: list[str] = []
    for path, entry in sorted(packages.items()):
        if not path or not isinstance(entry, dict):
            continue  # the root project itself
        if entry.get("dev"):
            dev += 1
        else:
            prod += 1
        name = package_name(path)
        version = entry.get("version", "?")
        lic = license_of(path, entry, app_dir)
        if lic is None:
            failures.append(f"{name}@{version}: no license declared ({path})")
            continue
        try:
            ok = evaluate(lic, name, entry.get("dev") is True)
        except SpdxError:
            failures.append(f"{name}@{version}: unparseable license {lic!r} ({path})")
            continue
        if not ok:
            kind = "dev" if entry.get("dev") else "prod"
            failures.append(f"{name}@{version}: license {lic!r} is not allowed [{kind}] ({path})")

    print(f"npm licenses: {prod} production and {dev} development packages checked")
    for line in failures:
        print(f"  FAIL {line}")
    if failures:
        print(f"npm licenses: {len(failures)} package(s) failed; allow-list in {Path(__file__).name}")
        return 1
    print("npm licenses: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
