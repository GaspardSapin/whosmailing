"""The icon follows the product's palette and ships every size the bundle config names (spec 08 P2, section 8).

`icons/whosmailing-mark.svg` is the source of every icon (drawn by the shell stream, replaceable by the user with any square
SVG). This test reads it with the standard library only: every fill is one of the eleven pastel entries of
`crates/model/src/color.rs` (or `none`), nothing in it can load or run anything (`<image`, `<text`, `<script`, `href`,
`url(` in a style, gradients, filters), and every file that `bundle.icon` of `tauri.conf.json` names exists with the
size its name promises. The checks are functions, tried below on small SVGs of their own, then run on the real files.
While `whosmailing-mark.svg` does not exist yet the real-file test is skipped with a message that says so.
"""

from __future__ import annotations

import json
import re
import struct
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

import _paths

ICONS = _paths.ROOT / "app" / "src-tauri" / "icons"
SVG = ICONS / "whosmailing-mark.svg"
TAURI_CONF = _paths.ROOT / "app" / "src-tauri" / "tauri.conf.json"
COLOR_RS = _paths.ROOT / "crates" / "model" / "src" / "color.rs"
VIEW_BOX = "0 0 1024 1024"
FORBIDDEN_ELEMENTS = {
    "image", "text", "tspan", "script", "foreignobject", "use", "lineargradient", "radialgradient", "pattern", "filter", "style", "animate", "set",
}
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
ICO_MAGIC = b"\x00\x00\x01\x00"
ICNS_MAGIC = b"icns"


def palette(color_rs: str) -> set[str]:
    """The lower-case `#rrggbb` of the `PALETTE` array of `color.rs` (the eleven pastel entries)."""
    match = re.search(r"PALETTE[^=]*=\s*\[(.*?)\];", color_rs, re.DOTALL)
    if match is None:
        raise AssertionError("color.rs: no PALETTE array")
    found = {f"#{int(h, 16):06x}" for h in re.findall(r"Color\(0x([0-9A-Fa-f]{6})\)", match.group(1))}
    return found


def local(tag: str) -> str:
    """An element or attribute name without its namespace, lower case."""
    return tag.rsplit("}", 1)[-1].lower()


def svg_problems(text: str, colors: set[str]) -> list[str]:
    """What is wrong with an SVG (empty list: it follows the rules)."""
    try:
        root = ET.fromstring(text)
    except ET.ParseError:
        return ["not well-formed XML"]
    problems = []
    if local(root.tag) != "svg":
        problems.append("the root is not <svg>")
    if root.get("viewBox") != VIEW_BOX:
        problems.append(f"viewBox must be `{VIEW_BOX}`")
    shapes = 0
    for element in root.iter():
        name = local(element.tag)
        if name in FORBIDDEN_ELEMENTS:
            problems.append(f"<{name}> is not allowed")
        if name in ("rect", "path", "circle", "ellipse", "polygon"):
            shapes += 1
        for attribute, value in element.attrib.items():
            key = local(attribute)
            if key == "href" or key.startswith("on"):
                problems.append(f"the attribute `{key}` is not allowed")
            if "url(" in value.lower():
                problems.append(f"`{key}` refers to something with url()")
            if key == "fill":
                problems += fill_problems(value, colors)
            if key == "style":
                problems += style_problems(value, colors)
    if shapes == 0:
        problems.append("no shape")
    return problems


def fill_problems(value: str, colors: set[str]) -> list[str]:
    """A `fill` value must be `none` or a palette color."""
    value = value.strip().lower()
    if value == "none" or value in colors:
        return []
    return [f"fill `{value}` is not in the palette"]


def style_problems(value: str, colors: set[str]) -> list[str]:
    """A `style` may only set `fill` to a palette color (and `opacity`); anything else is refused."""
    problems = []
    for declaration in filter(None, (d.strip() for d in value.split(";"))):
        name, _, setting = declaration.partition(":")
        name = name.strip().lower()
        if name == "fill":
            problems += fill_problems(setting, colors)
        elif name not in ("opacity", "fill-opacity"):
            problems.append(f"style property `{name}` is not allowed")
    return problems


def png_size(data: bytes) -> tuple[int, int] | None:
    """(width, height) of a PNG from its header, `None` when it is not one."""
    if len(data) < 24 or not data.startswith(PNG_MAGIC) or data[12:16] != b"IHDR":
        return None
    return struct.unpack(">II", data[16:24])


def expected_png_size(name: str) -> int | None:
    """The side a file name promises: `32x32.png` is 32, `128x128@2x.png` is 256, `icon.png` has no promise."""
    match = re.fullmatch(r"(\d+)x\1(@2x)?\.png", name)
    if match is None:
        return None
    return int(match.group(1)) * (2 if match.group(2) else 1)


def icon_problems(folder: Path, config_icons: list[str]) -> list[str]:
    """Every file `bundle.icon` names must exist and be what its name says."""
    problems = []
    for entry in config_icons:
        path = folder.parent / entry
        if not path.is_file():
            problems.append(f"{entry} is named by the bundle config but missing")
            continue
        data = path.read_bytes()
        if path.suffix == ".png":
            size = png_size(data)
            wanted = expected_png_size(path.name)
            if size is None:
                problems.append(f"{entry} is not a PNG")
            elif size[0] != size[1] or (wanted is not None and size[0] != wanted):
                problems.append(f"{entry} is {size[0]}x{size[1]}")
        elif path.suffix == ".ico" and not data.startswith(ICO_MAGIC):
            problems.append(f"{entry} is not an ICO")
        elif path.suffix == ".icns" and not data.startswith(ICNS_MAGIC):
            problems.append(f"{entry} is not an ICNS")
    return problems


GOOD = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">'
    '<rect width="1024" height="1024" rx="200" fill="#7aa5f1"/>'
    '<rect x="64" y="64" width="500" height="900" rx="40" fill="#75d0c0"/>'
    '<rect x="588" y="64" width="372" height="400" rx="40" style="fill:#e07b75"/></svg>'
)


class SvgRuleTests(unittest.TestCase):
    colors = {"#7aa5f1", "#75d0c0", "#e07b75", "#ecc04c"}

    def test_a_good_mark_passes(self) -> None:
        self.assertEqual(svg_problems(GOOD, self.colors), [])

    def test_each_rule_fails(self) -> None:
        cases = {
            "a color outside the palette": GOOD.replace("#75d0c0", "#ff0000"),
            "a short color": GOOD.replace("#75d0c0", "#fff"),
            "an image": GOOD.replace("</svg>", '<image width="1" height="1"/></svg>'),
            "a text": GOOD.replace("</svg>", "<text>x</text></svg>"),
            "a script": GOOD.replace("</svg>", "<script>alert(1)</script></svg>"),
            "an href": GOOD.replace("</svg>", '<a href="https://example.org"><rect width="1" height="1" fill="none"/></a></svg>'),
            "a namespaced href": GOOD.replace("</svg>", '<use xmlns:x="http://www.w3.org/1999/xlink" x:href="#a"/></svg>'),
            "a url() in a style": GOOD.replace("fill:#e07b75", "fill:url(#g)"),
            "a gradient fill": GOOD.replace('fill="#75d0c0"', 'fill="url(#g)"'),
            "a gradient element": GOOD.replace("</svg>", '<linearGradient id="g"/></svg>'),
            "a filter": GOOD.replace("</svg>", '<filter id="f"/></svg>'),
            "an event attribute": GOOD.replace("<svg ", '<svg onload="x()" '),
            "another style property": GOOD.replace("fill:#e07b75", "fill:#e07b75;filter:blur(2px)"),
            "a wrong viewBox": GOOD.replace("0 0 1024 1024", "0 0 512 512"),
            "no shape": '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024"></svg>',
            "broken xml": "<svg",
            "another root": GOOD.replace("svg", "html"),
        }
        for label, text in cases.items():
            with self.subTest(label):
                self.assertNotEqual(svg_problems(text, self.colors), [], label)

    def test_transparent_and_upper_case_are_fine(self) -> None:
        self.assertEqual(svg_problems(GOOD.replace("#7aa5f1", "none").replace("#75d0c0", "#75D0C0"), self.colors), [])


class PaletteTests(unittest.TestCase):
    def test_the_eleven_entries_are_read_from_color_rs(self) -> None:
        colors = palette(COLOR_RS.read_text(encoding="utf-8"))
        self.assertEqual(len(colors), 11)
        self.assertLessEqual({"#7aa5f1", "#75d0c0", "#e07b75", "#ecc04c", "#a491f3"}, colors)
        self.assertNotIn("#a8adb7", colors, "the Others grey is not a pastel entry")


class FileTests(unittest.TestCase):
    def test_png_names_and_sizes(self) -> None:
        self.assertEqual(expected_png_size("32x32.png"), 32)
        self.assertEqual(expected_png_size("128x128@2x.png"), 256)
        self.assertIsNone(expected_png_size("icon.png"))
        header = PNG_MAGIC + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", 32, 32)
        self.assertEqual(png_size(header), (32, 32))
        self.assertIsNone(png_size(b"not a png at all, just text........"))

    def test_icon_problems_in_a_temporary_folder(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            icons = Path(tmp) / "icons"
            icons.mkdir()
            png = lambda n: PNG_MAGIC + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", n, n) + b"\x00" * 8  # noqa: E731
            (icons / "32x32.png").write_bytes(png(32))
            (icons / "128x128.png").write_bytes(png(64))
            (icons / "icon.ico").write_bytes(ICO_MAGIC + b"\x01\x00")
            entries = ["icons/32x32.png", "icons/128x128.png", "icons/icon.ico", "icons/icon.icns"]
            self.assertEqual(icon_problems(icons, entries), ["icons/128x128.png is 64x64", "icons/icon.icns is named by the bundle config but missing"])


class RealFilesTests(unittest.TestCase):
    def test_every_file_the_bundle_config_names_exists_with_its_size(self) -> None:
        config = json.loads(TAURI_CONF.read_text(encoding="utf-8"))
        names = config["bundle"]["icon"]
        self.assertEqual(icon_problems(ICONS, names), [])

    def test_the_mark_follows_the_palette(self) -> None:
        if not SVG.is_file():
            self.skipTest("app/src-tauri/icons/whosmailing-mark.svg does not exist yet (spec 08 P2, shell stream)")
        colors = palette(COLOR_RS.read_text(encoding="utf-8"))
        self.assertEqual(svg_problems(SVG.read_text(encoding="utf-8"), colors), [])


if __name__ == "__main__":
    unittest.main()
