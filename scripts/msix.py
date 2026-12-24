#!/usr/bin/env python3
"""Lays out and packs the unsigned MSIX of the Microsoft Store channel (spec 10 D2 to D7, D10, D11), stdlib only, no network.

    python scripts/msix.py [--dist DIR] [--archive FILE] [--out DIR] [--layout DIR]
    python scripts/msix.py --probe [--out DIR] [--probe-exe FILE]
    python scripts/msix.py --version-map [X.Y.Z]

The package is made from the portable zip that `dist.py` wrote: `whosmailing-app.exe` and the text files of
`dist.INSTALL_TEXT_FILES` are read from it, so the executable is byte-identical to the zip's (I83) and nothing is
rebuilt. The layout holds exactly: `AppxManifest.xml` (from `msix/AppxManifest.xml.in`), `Assets/` (`msix/assets.txt`,
scaled from the app icon), `resources.pri` when `makepri.exe` is there, the executable, the text files and the marker
`msix/store-package` (the app then uses its own folders and keyring service; the probe does not hold it). The package is
at most 25 MB. `makeappx.exe`
packs it; the Store signs it, this script signs nothing and installs nothing.

`--probe` builds the probe package of D6 (`app/src-tauri/examples/msix_probe.rs`) with a placeholder identity into
`target/msix-probe/`; it is never a release file (I84).

Identity (D11), all three or none, read from the environment and written nowhere that is versioned:
`WHOSMAILING_MSIX_IDENTITY_NAME`, `WHOSMAILING_MSIX_PUBLISHER`, `WHOSMAILING_MSIX_PUBLISHER_DISPLAY`. Without them the
file is `*-unreserved.msix`. `WHOSMAILING_MAKEAPPX` names `makeappx.exe`; else the newest one of the Windows Kits.

Exit codes: 0 done, 1 a check or a step failed, 2 usage or a missing tool (the layout is complete when only
`makeappx.exe` is missing).
"""

from __future__ import annotations

import html
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree
import zipfile
import zlib
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path

import dist
import set_version

ROOT = Path(__file__).resolve().parent.parent
MSIX_DIR = Path(__file__).resolve().parent / "msix"
MANIFEST_TEMPLATE = MSIX_DIR / "AppxManifest.xml.in"
ASSET_LIST = MSIX_DIR / "assets.txt"
PRI_CONFIG = MSIX_DIR / "priconfig.xml"
MARKER = MSIX_DIR / "store-package"  # the shell embeds the same file (spec 10 section 2.3)
MARKER_BYTES = b"whosmailing-store-1\n"
ICON = ROOT / "app" / "src-tauri" / "icons" / "icon.png"
PROBE_SOURCE = ROOT / "app" / "src-tauri" / "examples" / "msix_probe.rs"
DEFAULT_LAYOUT = ROOT / "target" / "msix-layout"
PROBE_OUT = ROOT / "target" / "msix-probe"

ENV_NAME = "WHOSMAILING_MSIX_IDENTITY_NAME"
ENV_PUBLISHER = "WHOSMAILING_MSIX_PUBLISHER"
ENV_DISPLAY = "WHOSMAILING_MSIX_PUBLISHER_DISPLAY"
ENV_MAKEAPPX = "WHOSMAILING_MAKEAPPX"

APP_EXE = f"{dist.APP_NAME}.exe"
PROBE_EXE = "msix_probe.exe"
MANIFEST_NAME = "AppxManifest.xml"
PRI_NAME = "resources.pri"
ASSET_FOLDER = "Assets"
PRODUCT = "WhosMailing"
DESCRIPTION = "Who fills your Gmail mailbox, as a treemap"
PROBE_DISPLAY_NAME = "WhosMailing probe"
PROBE_IDENTITY_NAME = "WhosMailing.Probe"  # the probe looks for its package folder by this name (a test keeps them equal)
MIN_WINDOWS = "10.0.22000.0"  # Windows 11 (D3): ships the WebView2 runtime
MAX_TESTED_WINDOWS = "10.0.26100.0"  # required by the schema; the version of the SDK used here
MAX_VERSION_PART = 65535
CAPABILITIES = frozenset({("foundation", "internetClient"), ("rescap", "runFullTrust")})  # I80: a closed list
NS_FOUNDATION = "http://schemas.microsoft.com/appx/manifest/foundation/windows10"
NS_RESCAP = NS_FOUNDATION + "/restrictedcapabilities"
NS_UAP = "http://schemas.microsoft.com/appx/manifest/uap/windows10"
ENTRY_POINT = "Windows.FullTrustApplication"
# I80: the closed manifest. Every element by its path from the root, with the only attributes it may carry.
MANIFEST_SHAPE: dict[str, frozenset[str]] = {
    path: frozenset(attributes.split())
    for path, attributes in (
        ("Package", "IgnorableNamespaces"),
        ("Package/Identity", "Name Publisher Version ProcessorArchitecture"),
        ("Package/Properties", ""),
        ("Package/Properties/DisplayName", ""),
        ("Package/Properties/PublisherDisplayName", ""),
        ("Package/Properties/Logo", ""),
        ("Package/Dependencies", ""),
        ("Package/Dependencies/TargetDeviceFamily", "Name MinVersion MaxVersionTested"),
        ("Package/Resources", ""),
        ("Package/Resources/Resource", "Language"),
        ("Package/Applications", ""),
        ("Package/Applications/Application", "Id Executable EntryPoint"),
        ("Package/Applications/Application/uap:VisualElements",
         "DisplayName Description BackgroundColor Square150x150Logo Square44x44Logo"),
        ("Package/Capabilities", ""),
        ("Package/Capabilities/Capability", "Name"),
        ("Package/Capabilities/rescap:Capability", "Name"),
    )
}
# The only elements that may appear more than once.
MANIFEST_REPEATED = frozenset({"Package/Resources/Resource"})
# The name of the Store version's folders, as `app/src-tauri/src/channel.rs` spells it (a test keeps them equal).
STORE_FOLDER_NAME = b"WhosMailingStore"
# Identity names Windows keeps for devices, alone or before a dot.
RESERVED_NAMES = frozenset({"CON", "PRN", "AUX", "NUL", *(f"{kind}{n}" for kind in ("COM", "LPT") for n in range(10))})
# What makeappx adds to every package.
PACKAGE_OWN_MEMBERS = frozenset({"AppxBlockMap.xml", "[Content_Types].xml"})


class MsixError(Exception):
    """A step or a check that failed (exit 1)."""


class UsageError(MsixError):
    """A missing tool, value or input (exit 2)."""


@dataclass(frozen=True)
class Identity:
    """The three publication values of D11; `placeholder` marks a package that can never be a release file."""

    name: str
    publisher: str
    publisher_display: str
    placeholder: bool


PLACEHOLDER = Identity(f"{PRODUCT}.Unreserved", "CN=Unreserved", "Unreserved", True)


@dataclass(frozen=True)
class Built:
    """What `build_release` or `build_probe` made. `package` is `None` when `makeappx.exe` is missing."""

    layout: Path
    package: Path | None
    placeholder: bool
    has_pri: bool


def version_map(product: str) -> str:
    """Product `X.Y.Z` to package `X.Y.Z.0` (D10): the last part is the Store's. A first part 0 is only ever a trial
    package, which `identity_for` enforces.

    Raises `MsixError` on anything else than three numbers that fit."""
    if not set_version.is_valid_version(product):
        raise MsixError(f"the version `{product}` is not MAJOR.MINOR.PATCH")
    parts = [int(part) for part in product.split(".")]
    if any(part > MAX_VERSION_PART for part in parts):
        raise MsixError(f"a part of the version `{product}` is over {MAX_VERSION_PART}")
    return ".".join(str(part) for part in parts) + ".0"


def identity_from_env(env: Mapping[str, str]) -> Identity:
    """The identity of the three variables, or the placeholder when none is set.

    Raises `UsageError` when only some are set or a value cannot go into a manifest; the text never holds a value."""
    values = [env.get(key, "") for key in (ENV_NAME, ENV_PUBLISHER, ENV_DISPLAY)]
    if not any(values):
        return PLACEHOLDER
    if not all(values):
        raise UsageError(f"set all of {ENV_NAME}, {ENV_PUBLISHER} and {ENV_DISPLAY}, or none")
    name, publisher, display = values
    if not re.fullmatch(r"[A-Za-z0-9.-]{3,50}", name):
        raise UsageError(f"{ENV_NAME} must be 3 to 50 letters, digits, dots or dashes")
    if name.split(".")[0].upper() in RESERVED_NAMES or name.endswith(".") or f".{name}".lower().find(".xn--") >= 0:
        raise UsageError(f"{ENV_NAME} is a name Windows reserves (a device name, a final dot or xn--)")
    if not publisher.startswith("CN=") or not publisher[3:].strip() or publisher[3:].lstrip().startswith(",") or not publisher.isprintable():
        raise UsageError(f"{ENV_PUBLISHER} must be CN= followed by a name, with no control character")
    if not display.strip() or len(display) > 256 or not display.isprintable():
        raise UsageError(f"{ENV_DISPLAY} must be 1 to 256 printable characters, not only spaces")
    return Identity(name, publisher, display, False)


def identity_for(product: str, env: Mapping[str, str]) -> Identity:
    """`identity_from_env`, refusing a real identity for a 0.x version: the first upload is 1.0.0 (D10).

    Raises `UsageError`."""
    identity = identity_from_env(env)
    if not identity.placeholder and version_map(product).startswith("0."):
        raise UsageError(
            f"version {product} is never uploaded to the Store (the first public release is 1.0.0): unset {ENV_NAME}, "
            f"{ENV_PUBLISHER} and {ENV_DISPLAY} to build the trial package"
        )
    return identity


def manifest_languages(codes: tuple[str, ...] = dist.LANGUAGE_CODES) -> list[str]:
    """The `Resource Language` tags: the app's own codes, English (the default of the package) first."""
    return ["en", *sorted(code for code in codes if code != "en")]


def manifest_text(identity: Identity, version: str, *, probe: bool = False, codes: tuple[str, ...] = dist.LANGUAGE_CODES) -> str:
    """The `AppxManifest.xml` of the app or of the probe; `version` is the package version (four parts)."""
    display = PROBE_DISPLAY_NAME if probe else PRODUCT
    values = {
        "IDENTITY_NAME": PROBE_IDENTITY_NAME if probe else identity.name,
        "PUBLISHER": identity.publisher,
        "VERSION": version,
        "DISPLAY_NAME": display,
        "PUBLISHER_DISPLAY": identity.publisher_display,
        "MIN_VERSION": MIN_WINDOWS,
        "MAX_VERSION": MAX_TESTED_WINDOWS,
        "APPLICATION_ID": "Probe" if probe else PRODUCT,
        "EXECUTABLE": PROBE_EXE if probe else APP_EXE,
        "DESCRIPTION": DESCRIPTION,
    }
    text = MANIFEST_TEMPLATE.read_text(encoding="utf-8")
    text = text.replace("@RESOURCES@", "\n".join(f'    <Resource Language="{html.escape(code)}" />' for code in manifest_languages(codes)))
    # One pass: a value that looks like a placeholder is not replaced again.
    return re.sub(r"@([A-Z_]+)@", lambda m: html.escape(values[m.group(1)], quote=True), text)


def manifest_problems(text: str, *, probe: bool | None = None) -> list[str]:
    """What breaks I80: a manifest that does not parse, an element or attribute outside `MANIFEST_SHAPE`, a missing or
    second element, an `Application` other than the expected one, other capabilities.

    `probe` says which application is expected; `None` takes it from the identity name, and then also accepts the
    unfilled template (both placeholders, no `Resource` yet). No message repeats an attribute name or a value."""
    if "<!DOCTYPE" in text:
        return ["the manifest holds a document type declaration"]
    try:
        root = xml.etree.ElementTree.fromstring(text.encode("utf-8"))
    except xml.etree.ElementTree.ParseError:
        return ["the manifest is not well-formed XML"]
    prefixes = {NS_FOUNDATION: "", NS_UAP: "uap:", NS_RESCAP: "rescap:"}
    problems: list[str] = []
    found: dict[str, list[xml.etree.ElementTree.Element]] = {}
    capabilities = []

    def walk(element: xml.etree.ElementTree.Element, parent: str) -> None:
        namespace, _, local = element.tag[1:].partition("}") if element.tag.startswith("{") else ("", "", element.tag)
        path = parent + prefixes.get(namespace, "other:") + local
        if local.endswith("Capability"):
            kind = {NS_FOUNDATION: "foundation", NS_RESCAP: "rescap"}.get(namespace, "other")
            capabilities.append((kind, element.get("Name", "")))
        if path not in MANIFEST_SHAPE:
            problems.append(f"the manifest holds the element {local}, which is not in the closed list")
            return
        if set(element.attrib) - MANIFEST_SHAPE[path]:
            problems.append("the manifest holds an attribute that is not in the closed list")
        found.setdefault(path, []).append(element)
        for child in element:
            walk(child, path + "/")

    walk(root, "")
    applications = [
        (a.get("Id"), a.get("Executable"), a.get("EntryPoint")) for a in found.get("Package/Applications/Application", [])
    ]
    template = probe is None and applications == [("@APPLICATION_ID@", "@EXECUTABLE@", ENTRY_POINT)]
    for path in MANIFEST_SHAPE:
        count = len(found.get(path, []))
        if (count == 0 and not (template and path in MANIFEST_REPEATED)) or (count > 1 and path not in MANIFEST_REPEATED and not path.endswith("Capability")):
            problems.append("a required part of the manifest is missing or written twice")
            break
    if probe is None:
        probe = any(e.get("Name") == PROBE_IDENTITY_NAME for e in found.get("Package/Identity", []))
    if any(e.get("Name") != "Windows.Desktop" for e in found.get("Package/Dependencies/TargetDeviceFamily", [])):
        problems.append("the manifest targets a device family other than Windows.Desktop")
    expected = ("Probe", PROBE_EXE, ENTRY_POINT) if probe else (PRODUCT, APP_EXE, ENTRY_POINT)
    if not template and applications != [expected]:
        problems.append("the manifest does not declare exactly the expected application")
    if sorted(capabilities) != sorted(CAPABILITIES):
        problems.append("the capabilities are not exactly internetClient and runFullTrust")
    return problems


# --- visual assets (8-bit RGBA PNG in, scaled PNG out) -------------------------------------------------------------


def read_png(data: bytes) -> tuple[int, int, bytes]:
    """`(width, height, RGBA rows)` of an 8-bit RGBA, non-interlaced PNG. Raises `MsixError` on anything else."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise MsixError("the icon is not a PNG")
    position, header, packed = 8, None, b""
    while position + 8 <= len(data):
        length, kind = struct.unpack(">I4s", data[position : position + 8])
        body = data[position + 8 : position + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            packed += body
        position += 12 + length
    if header is None or header[2:4] != (8, 6) or header[6] != 0:
        raise MsixError("the icon must be 8-bit RGBA without interlace")
    width, height = header[0], header[1]
    raw, stride = zlib.decompress(packed), width * 4
    if len(raw) != height * (stride + 1):
        raise MsixError("the icon is cut short")
    out = bytearray()
    above = bytearray(stride)
    for row in range(height):
        start = row * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride):
            left = line[i - 4] if i >= 4 else 0
            up = above[i]
            corner = above[i - 4] if i >= 4 else 0
            if kind == 1:
                line[i] = (line[i] + left) & 255
            elif kind == 2:
                line[i] = (line[i] + up) & 255
            elif kind == 3:
                line[i] = (line[i] + (left + up) // 2) & 255
            elif kind == 4:
                guess = left + up - corner
                pa, pb, pc = abs(guess - left), abs(guess - up), abs(guess - corner)
                line[i] = (line[i] + (left if pa <= pb and pa <= pc else up if pb <= pc else corner)) & 255
        out += line
        above = line
    return width, height, bytes(out)


def write_png(width: int, height: int, rows: bytes) -> bytes:
    """An 8-bit RGBA PNG (no filter, no metadata)."""

    def chunk(kind: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    stride = width * 4
    raw = b"".join(b"\x00" + rows[y * stride : (y + 1) * stride] for y in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def spans(source: int, target: int) -> list[list[tuple[int, int]]]:
    """For each target pixel of one axis, the `(source pixel, weight)` it covers; the weights add up to `source`."""
    result = []
    for t in range(target):
        low, high = t * source, (t + 1) * source
        result.append([(s, min(high, (s + 1) * target) - max(low, s * target)) for s in range(low // target, -(-high // target))])
    return result


def scale_square(size: int, rows: bytes, target: int) -> bytes:
    """An area-average resize of a square RGBA image, colors weighted by their alpha."""
    weights = spans(size, target)
    # horizontal pass: premultiplied sums, then the vertical pass over them
    middle = []
    for y in range(size):
        line = rows[y * size * 4 : (y + 1) * size * 4]
        out = []
        for column in weights:
            r = g = b = a = 0
            for x, weight in column:
                i = x * 4
                alpha = line[i + 3] * weight
                r, g, b, a = r + line[i] * alpha, g + line[i + 1] * alpha, b + line[i + 2] * alpha, a + alpha
            out.append((r, g, b, a))
        middle.append(out)
    result = bytearray()
    for column in weights:
        for x in range(target):
            r = g = b = a = 0
            for y, weight in column:
                p = middle[y][x]
                r, g, b, a = r + p[0] * weight, g + p[1] * weight, b + p[2] * weight, a + p[3] * weight
            if a:
                result += bytes(((r + a // 2) // a, (g + a // 2) // a, (b + a // 2) // a, (a + size * size // 2) // (size * size)))
            else:
                result += b"\x00\x00\x00\x00"
    return bytes(result)


def asset_list(path: Path = ASSET_LIST) -> list[tuple[str, int]]:
    """`(file name, side in pixels)` of every asset. Raises `MsixError` on a malformed line."""
    found = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        match = re.fullmatch(r"([A-Za-z0-9._-]+\.png) (\d{1,4})", line.strip())
        if not match:
            raise MsixError(f"{path.name} holds a line that is not `name.png size`")
        found.append((match.group(1), int(match.group(2))))
    return found


def render_assets(icon: Path = ICON) -> dict[str, bytes]:
    """`Assets/<name>` to PNG bytes for every line of the asset list. Raises `MsixError` without a square icon."""
    if not icon.is_file():
        raise MsixError(f"the icon {icon.name} is missing")
    width, height, rows = read_png(icon.read_bytes())
    wanted = asset_list()
    if width != height or width < max(side for _, side in wanted):
        raise MsixError("the icon must be square and at least as large as the largest asset")
    scaled: dict[int, bytes] = {}
    for _, side in wanted:
        if side not in scaled:
            scaled[side] = write_png(side, side, scale_square(width, rows, side))
    return {f"{ASSET_FOLDER}/{name}": scaled[side] for name, side in wanted}


# --- the release zip -----------------------------------------------------------------------------------------------


def marker_bytes(path: Path = MARKER) -> bytes:
    """The Store marker, which makes the packaged app use its own folders (I114). Raises `MsixError` without it."""
    try:
        data = path.read_bytes()
    except OSError:
        raise MsixError(f"the marker {path.name} is missing: a package without it would open the direct version's data") from None
    if data != MARKER_BYTES:
        raise MsixError(f"the marker {path.name} does not hold its exact line (check the line ending)")
    return data


def archive_files(archive: Path) -> dict[str, bytes]:
    """`whosmailing-app.exe` and the text files of the portable zip, checked against the zip's own `SHA256SUMS`.

    Raises `MsixError` when one is missing or does not match."""
    wanted = (APP_EXE, *dist.INSTALL_TEXT_FILES)
    try:
        listed = dist.archive_member(archive, "SHA256SUMS")
        found = {name: dist.archive_member(archive, name) for name in wanted}
    except (OSError, zipfile.BadZipFile):
        raise MsixError(f"{archive.name} cannot be read as a zip") from None
    if listed is None:
        raise MsixError(f"{archive.name} has no SHA256SUMS")
    sums = dict(line.split("  ", 1)[::-1] for line in listed.decode("utf-8").splitlines() if "  " in line)
    for name, data in found.items():
        if data is None:
            raise MsixError(f"{archive.name} has no {name}")
        if sums.get(name) != dist.sha256_bytes(data):
            raise MsixError(f"{name} of {archive.name} does not match the archive's SHA256SUMS")
    return {name: data for name, data in found.items() if data is not None}


def store_executable_problem(data: bytes) -> str | None:
    """Why `data` cannot be the app of a Store package: it does not hold the marker's line and the Store folder name, so
    it was built before the Store variant and would open the direct version's data (I113). `None` when it holds both."""
    if MARKER_BYTES in data and STORE_FOLDER_NAME in data:
        return None
    return f"{APP_EXE} does not know the Store marker: it would open the direct version's data (build the archive again)"


def check_sums(archive: Path, required: bool) -> None:
    """Checks `archive` against the `SHA256SUMS` next to it. Without that file: says so, and raises `UsageError` when
    `required` (a real identity). Raises `MsixError` when the file does not list the archive with its digest."""
    sums = archive.parent / "SHA256SUMS"
    if not sums.is_file():
        if required:
            raise UsageError(f"no SHA256SUMS next to {archive.name}: a real identity needs the archive of `make dist`")
        print(f"msix: no SHA256SUMS next to {archive.name}: the archive is checked against its own list only")
        return
    lines = sums.read_text(encoding="utf-8", errors="replace").splitlines()
    listed = [line.split("  ", 1)[0] for line in lines if line.split("  ", 1)[1:] == [archive.name]]
    if listed != [dist.sha256_file(archive)]:
        raise MsixError(f"{archive.name} does not match the SHA256SUMS next to it")


def archive_in(folder: Path, version: str) -> Path:
    """The Windows x86-64 zip of `version` in `folder`."""
    archive = folder / f"{PRODUCT}-{version}-windows-x86_64.zip"
    if not archive.is_file():
        raise UsageError(f"{archive.name} is not there: run `make dist` first, or pass --archive")
    return archive


# --- tools and packing ---------------------------------------------------------------------------------------------


def find_makeappx(env: Mapping[str, str] = os.environ) -> Path | None:
    """`WHOSMAILING_MAKEAPPX`, else the newest `x64` `makeappx.exe` of the Windows Kits; `None` when there is none.

    Raises `UsageError` when the variable names a file that does not exist."""
    given = env.get(ENV_MAKEAPPX)
    if given:
        if not Path(given).is_file():
            raise UsageError(f"{ENV_MAKEAPPX} does not name a file")
        return Path(given)
    program_files = env.get("ProgramFiles(x86)")
    if not program_files:
        return None
    found = []
    for path in Path(program_files, "Windows Kits", "10", "bin").glob("*/x64/makeappx.exe"):
        version = path.parent.parent.name
        if re.fullmatch(r"\d+(\.\d+){3}", version):
            found.append((tuple(int(part) for part in version.split(".")), path))
    return max(found)[1] if found else None


def run_tool(command: list[str]) -> None:
    """Runs a packaging tool; a failure raises `MsixError` with the end of its output."""
    try:
        done = subprocess.run(command, capture_output=True, check=False)
    except OSError:
        raise MsixError(f"`{Path(command[0]).name}` cannot be run") from None
    if done.returncode != 0:
        tail = done.stdout.decode("utf-8", "replace").strip().splitlines()[-12:]
        raise MsixError(f"`{Path(command[0]).name}` failed with exit code {done.returncode}:\n  " + "\n  ".join(tail))


def write_layout(layout: Path, files: Mapping[str, bytes]) -> None:
    """Writes exactly `files` (relative names) into `layout`. Nothing is deleted: a file that is not one of them (other
    than a `resources.pri` of an earlier run, which is rewritten or refused) raises `MsixError`."""
    if layout.exists():
        allowed = set(files) | {PRI_NAME}
        extra = sorted(p.relative_to(layout).as_posix() for p in layout.rglob("*") if p.is_file() and p.relative_to(layout).as_posix() not in allowed)
        if extra:
            raise MsixError(f"the layout folder holds files that are not of the package ({', '.join(extra[:3])}): remove it by hand")
    for name, data in files.items():
        target = layout / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)


def make_pri(layout: Path, makepri: Path, assets: Mapping[str, bytes]) -> None:
    """`resources.pri` over the assets only, so that no text file is read as a language or scale variant."""
    with tempfile.TemporaryDirectory() as scratch:
        write_layout(Path(scratch), assets)
        run_tool([str(makepri), "new", "/pr", scratch, "/cf", str(PRI_CONFIG), "/mn", str(layout / MANIFEST_NAME), "/of", str(layout / PRI_NAME), "/o"])


def package_problems(package: Path, layout: Path) -> list[str]:
    """The packed members must be the files of the layout, with the same bytes, plus what makeappx adds (I83)."""
    on_disk = {p.relative_to(layout).as_posix(): p for p in layout.rglob("*") if p.is_file()}
    with zipfile.ZipFile(package) as packed:
        names = {info.filename.replace("\\", "/") for info in packed.infolist() if not info.is_dir()}
        problems = [f"the package lacks {name}" for name in sorted(set(on_disk) - names)]
        problems += [f"the package holds {name}, which is not in the layout" for name in sorted(names - set(on_disk) - PACKAGE_OWN_MEMBERS)]
        problems += [f"{name} in the package differs from the layout" for name in sorted(names & set(on_disk)) if packed.read(name) != on_disk[name].read_bytes()]
    return problems


def assemble(files: dict[str, bytes], manifest: str, layout: Path, package: Path, env: Mapping[str, str]) -> tuple[Path | None, bool]:
    """Lays out, indexes, packs and checks. Returns `(package or None without makeappx, whether resources.pri was made)`.

    Refuses an existing package file (nothing is overwritten). The package is packed under a temporary folder and takes
    its name only after every check: a refused one is not left behind."""
    problems = manifest_problems(manifest, probe=PROBE_EXE in files)
    if problems:
        raise MsixError("; ".join(problems))
    if package.exists():
        raise MsixError(f"{package.name} exists already: remove it by hand (this script deletes nothing)")
    assets = render_assets()
    makeappx = find_makeappx(env)
    write_layout(layout, {MANIFEST_NAME: manifest.encode("utf-8"), **assets, **files})
    makepri = makeappx.with_name("makepri.exe") if makeappx else None
    has_pri = bool(makepri and makepri.is_file())
    if has_pri and makepri is not None:
        make_pri(layout, makepri, assets)
    elif (layout / PRI_NAME).exists():
        raise MsixError(f"the layout holds an old {PRI_NAME} and makepri.exe is missing: remove it by hand")
    leaks = []
    needles = dist.builder_needles()
    for path in sorted(p for p in layout.rglob("*") if p.is_file()):
        if dist.count_leaks(path.read_bytes(), needles, dist.allowed_in(path.name)):
            leaks.append(path.relative_to(layout).as_posix())
    if leaks:
        raise MsixError("the builder's home folder or user name is in " + ", ".join(leaks) + " (text withheld)")
    if makeappx is None:
        return None, has_pri
    package.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".partial-", dir=package.parent) as scratch:
        partial = Path(scratch) / package.name  # the same suffix, so the member scan reads it as a zip
        run_tool([str(makeappx), "pack", "/d", str(layout), "/p", str(partial)])
        problems = package_problems(partial, layout)
        problems += [f"{name}: {count} occurrence(s) of the builder's home folder or user name" for name, count in dist.artifact_leaks(partial, needles)]
        if not problems and APP_EXE in files:
            with zipfile.ZipFile(partial) as packed:
                problems += [p for p in [store_executable_problem(packed.read(APP_EXE))] if p]
        size = partial.stat().st_size
        if size > dist.GATE_ARTIFACT_BYTES:
            problems.append(f"{package.name} is {size / dist.MB:.1f} MB, over the {dist.GATE_ARTIFACT_BYTES // dist.MB} MB gate")
        if problems:
            raise MsixError("; ".join(problems))
        os.replace(partial, package)
    return package, has_pri


def build_release(archive: Path, out: Path, version: str, env: Mapping[str, str], layout: Path) -> Built:
    """The app package of `version` from the portable zip, in `out`, with its `.msix.json` record.

    With a real identity the package's line is also written into `out/SHA256SUMS` when that file exists (I89); a
    placeholder package never is (D11)."""
    identity = identity_for(version, env)
    suffix = "-unreserved" if identity.placeholder else ""
    package = out / f"{PRODUCT}_{version}_x64{suffix}.msix"
    files = {**archive_files(archive), MARKER.name: marker_bytes(MARKER)}
    problem = store_executable_problem(files[APP_EXE])
    if problem:
        raise MsixError(problem)
    mapped = version_map(version)
    made, has_pri = assemble(files, manifest_text(identity, mapped), layout, package, env)
    if made is not None:
        record = {
            "productVersion": version,
            "packageVersion": mapped,
            "placeholderIdentity": identity.placeholder,
            "languages": manifest_languages(),
            "resourcesPri": has_pri,
            "sha256": dist.sha256_file(made),
            "layout": {p.relative_to(layout).as_posix(): dist.sha256_file(p) for p in sorted(layout.rglob("*")) if p.is_file()},
        }
        package.with_suffix(".msix.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8", newline="\n")
        if not identity.placeholder:
            add_to_sums(out / "SHA256SUMS", made)
    return Built(layout, made, identity.placeholder, has_pri)


def add_to_sums(sums: Path, package: Path) -> None:
    """Adds or replaces the line of `package` in an existing `SHA256SUMS`."""
    if not sums.is_file():
        return
    entries = {}
    for line in sums.read_text(encoding="utf-8").splitlines():
        digest, separator, name = line.partition("  ")
        if separator:
            entries[name] = digest
    entries[package.name] = dist.sha256_file(package)
    sums.write_text(dist.sums_text(entries), encoding="utf-8", newline="\n")


def build_probe_executable() -> Path:
    """`cargo build --release` of the probe example, into the release build folder with the builder's paths remapped."""
    try:
        env = dist.build_env(True)
        dist.run(["cargo", "build", "--release", "--locked", "-p", "whosmailing-app", "--example", "msix_probe"], env=env)
    except dist.DistError as error:
        raise MsixError(str(error)) from None
    return dist.BUILD_TARGET / "release" / "examples" / PROBE_EXE


def build_probe(out: Path, version: str, executable: Path, env: Mapping[str, str]) -> Built:
    """The probe package in `out` (never `dist/`, I84), always with the placeholder identity."""
    dist_folder = dist.DEFAULT_OUT.resolve()
    if out.resolve() == dist_folder or dist_folder in out.resolve().parents:
        raise UsageError("the probe package is never written into dist/")
    if not executable.is_file():
        raise UsageError(f"{executable.name} is not there")
    foreign = dist.import_problems({executable.name: executable.read_bytes()})  # it runs in a clean Sandbox
    if foreign:
        raise MsixError("; ".join(foreign))
    layout = out / "layout"
    package = out / f"{PRODUCT}-probe-unreserved.msix"
    made, has_pri = assemble({PROBE_EXE: executable.read_bytes()}, manifest_text(PLACEHOLDER, version_map(version), probe=True), layout, package, env)
    return Built(layout, made, True, has_pri)


def parse_args(argv: list[str]) -> dict[str, str] | None:
    """`{flag: value}` (`--probe` has the value `yes`), or `None` for a usage error."""
    found: dict[str, str] = {}
    i = 0
    while i < len(argv):
        flag = argv[i]
        if flag == "--probe":
            found[flag] = "yes"
            i += 1
        elif flag in ("--dist", "--archive", "--out", "--layout", "--probe-exe") and i + 1 < len(argv):
            found[flag] = argv[i + 1]
            i += 2
        else:
            return None
    probe = "--probe" in found
    if (probe and {"--dist", "--archive", "--layout"} & set(found)) or (not probe and "--probe-exe" in found):
        return None
    return found


def main(argv: list[str]) -> int:
    """Entry point."""
    try:
        version = set_version.read_all(ROOT)[set_version.CARGO_TOML]
        if argv[:1] == ["--version-map"] and len(argv) <= 2:
            print(version_map(argv[1] if len(argv) == 2 else version))
            return 0
        args = parse_args(argv)
        if args is None:
            print(__doc__, file=sys.stderr)
            return 2
        if "--probe" in args:
            executable = Path(args["--probe-exe"]) if "--probe-exe" in args else build_probe_executable()
            built = build_probe(Path(args.get("--out", PROBE_OUT)), version, executable, os.environ)
        else:
            folder = Path(args.get("--dist", dist.DEFAULT_OUT))
            archive = Path(args["--archive"]) if "--archive" in args else archive_in(folder, version)
            if f"-{version}-" not in archive.name:
                raise UsageError(f"{archive.name} is not the archive of version {version}")
            if not archive.is_file():
                raise UsageError(f"{archive.name} is not there")
            check_sums(archive, not identity_for(version, os.environ).placeholder)
            built = build_release(archive, Path(args.get("--out", folder)), version, os.environ, Path(args.get("--layout", DEFAULT_LAYOUT)))
    except UsageError as error:
        print(f"msix: {error}", file=sys.stderr)
        return 2
    except (MsixError, set_version.VersionError) as error:
        print(f"msix: {error}", file=sys.stderr)
        return 1
    print(f"msix: layout in {built.layout}")
    if not built.has_pri:
        print("msix: makepri.exe was not found: no resources.pri, only the base logos will be used")
    if built.package is None:
        print(f"msix: makeappx.exe was not found (Windows SDK, or set {ENV_MAKEAPPX}): the layout is complete, nothing was packed", file=sys.stderr)
        return 2
    print(f"msix: wrote {built.package} ({dist.sha256_file(built.package)})")
    if built.placeholder:
        print("msix: placeholder identity: this package is not a release file and is not listed in SHA256SUMS")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
