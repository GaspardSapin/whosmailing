#!/usr/bin/env python3
"""Checks `site/` and a built site (spec 10 I81, I82, I86, I89 to I92), stdlib only. No network.

Sources: identical keys and the languages of the app, typography, "app password" never shortened to "password", no address
or URL written in `site/`, the screenshot manifest, the contrast of the colors. Output: every required honest statement in
every language; no script, form, frame or external resource; outgoing links from a closed list; internal links and
anchors resolve; images have an `alt`; headings in order; the destinations are those of `endpoints.rs`; every path named
is in the user guide; every hash is the one of `dist/SHA256SUMS` and matches the file; no home folder or user name.

`--release` also refuses any "to be set" mark left by `build_site.py`.

The publication-time variables are read from the environment, so run it with the same ones as `build_site.py`.

Usage: python scripts/public/check_site.py [--out DIR] [--dist DIR] [--release]
Exit codes: 0 ok, 1 a check failed (findings are printed), 2 usage, a missing file or an invalid value.
"""

from __future__ import annotations

import argparse
import getpass
import hashlib
import os
import re
import sys
from html.parser import HTMLParser
from pathlib import Path

import build_site

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # scripts/, for locale_sheet

import locale_sheet

# The statements a visitor must be able to read, in every language (I90).
REQUIRED = (
    "say.appPassword.access",
    "say.affiliation",
    "say.author",
    "say.whoCannot",
    "say.smartscreen",
    "say.storeUpdates",
    "say.dataStays",
    "say.webview",
    "say.gmailTrash",
    "say.deleteAll",
)
# Outgoing links (I91), besides the Store, repository and download addresses of the environment. Held here on purpose
# apart from `build_site.LINKS`: a new link must be added twice.
ALLOWED_LINKS = frozenset(
    {
        "https://myaccount.google.com/apppasswords",
        "https://myaccount.google.com/permissions",
        "https://support.google.com/accounts/answer/185833",
        "https://policies.google.com/privacy",
        "https://privacy.microsoft.com/privacystatement",
        "https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement",
        "https://github.com/louis49/purgatorius",
        "https://github.com/louis49",
    }
)
FORBIDDEN_TAGS = frozenset({"script", "form", "input", "button", "iframe", "frame", "object", "embed", "video", "audio", "base", "style"})
# "password" is only allowed as part of these (lower case, apostrophes and no-break spaces normalized).
ALLOWED_PASSWORD = {
    "en": (r"app passwords?", r"google password", r"password store", r"app-passwords?"),
    "fr": (r"mots? de passe d'application", r"mot de passe google", r"coffre de mots de passe", r"mot-de-passe-d-application"),
}
PASSWORD_WORD = {"en": r"passwords?", "fr": r"mots? de passe"}
COLOR_PAIRS = (
    ("text", "bg"),
    ("text", "surface"),
    ("muted", "bg"),
    ("muted", "surface"),
    ("link", "bg"),
    ("link", "surface"),
    ("accent-ink", "accent"),
    ("warn-ink", "warn-bg"),
)
MIN_CONTRAST = 4.5
TEXT_SUFFIXES = (".html", ".css", ".svg", "")


class Document(HTMLParser):
    """What the checks need from one page."""

    def __init__(self, text: str):
        super().__init__(convert_charrefs=True)
        self.tags: list[tuple[str, dict[str, str]]] = []
        self.words: list[str] = []
        self.codes: list[str] = []
        self._in_code = False
        self.feed(text)
        self.close()

    def handle_starttag(self, tag, attrs):
        self.tags.append((tag, {name: value or "" for name, value in attrs}))
        if tag == "code":
            self._in_code = True
            self.codes.append("")

    def handle_endtag(self, tag):
        if tag == "code":
            self._in_code = False

    def handle_data(self, data):
        self.words.append(data)
        if self._in_code:
            self.codes[-1] += data

    @property
    def text(self) -> str:
        return " ".join("".join(self.words).split())


def visible(text: str) -> str:
    """A locale text without its marks: what a reader sees (link targets and code removed)."""
    text = re.sub(r"\]\([^)]*\)", "", text).replace("[", "").replace("**", "")
    return re.sub(r"`[^`]*`", "X", text)


def plain(text: str) -> str:
    """A locale text as the page shows it, white space collapsed."""
    text = re.sub(r"\]\([^)]*\)", "", text).replace("[", "").replace("**", "").replace("`", "")
    return " ".join(text.split())


def password_findings(code: str, key: str, value: str) -> list[str]:
    """Uses of the word "password" that do not say which one."""
    if code not in PASSWORD_WORD:
        return [f"{code}: no password rule for this language (check_site.PASSWORD_WORD)"]
    text = visible(value).lower().replace("\u2019", "'").replace("\u00a0", " ")
    for allowed in ALLOWED_PASSWORD[code]:
        text = re.sub(allowed, "", text)
    return [f"{code}.json `{key}`: says only \"password\""] if re.search(PASSWORD_WORD[code], text) else []


def luminance(color: str) -> float:
    channels = [int(color[i : i + 2], 16) / 255 for i in (1, 3, 5)]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]


def contrast_findings(css: str) -> list[str]:
    """WCAG contrast of each pair, light and dark (the dark block overrides the light values)."""
    dark_at = css.find("prefers-color-scheme: dark")
    light = dict(re.findall(r"--([a-z-]+):\s*(#[0-9a-f]{6})", css[:dark_at]))
    dark = {**light, **dict(re.findall(r"--([a-z-]+):\s*(#[0-9a-f]{6})", css[dark_at : css.find("}\n}", dark_at)]))}
    found = []
    for theme, colors in (("light", light), ("dark", dark)):
        for ink, ground in COLOR_PAIRS:
            high, low = sorted((luminance(colors[ink]), luminance(colors[ground])), reverse=True)
            ratio = (high + 0.05) / (low + 0.05)
            if ratio < MIN_CONTRAST:
                found.append(f"style.css: {theme} --{ink} on --{ground} has contrast {ratio:.1f}, under {MIN_CONTRAST}")
    if re.search(r"@import|url\(", css):
        found.append("style.css: loads another resource")
    return found


def source_findings(site: Path, locales: dict[str, dict[str, str]]) -> list[str]:
    """The checks over the sources."""
    found = []
    app = sorted(p.stem for p in (build_site.ROOT / "app" / "src-tauri" / "locale").glob("*.json"))
    if sorted(locales) != app:
        found.append(f"site languages {sorted(locales)} are not the app's {app}")
    for code, texts in locales.items():
        for key, value in texts.items():
            entry = locale_sheet.Entry("ui", key, visible(value), code)
            found += [f"{code}.json `{key}`: {p}" for p in locale_sheet.typography_findings(entry) if key not in ("site.decimal", "site.colon")]
            found += password_findings(code, key, value)
        if code not in locale_sheet.LANGUAGE_RULES:
            found.append(f"no typography rules for `{code}`")
        found += [f"{code}.json: required statement `{key}` is missing" for key in REQUIRED if key not in texts]
    for path in sorted(p for p in site.rglob("*") if p.is_file() and p.suffix in (".json", ".html", ".css", ".md")):
        text = path.read_text(encoding="utf-8")
        if re.search(r"https?://|[A-Za-z0-9._+-]+@[A-Za-z0-9-]+\.[A-Za-z]{2,}", text):
            found.append(f"{path.relative_to(site).as_posix()}: holds an address or a URL (I81)")

    screens = build_site.screens_manifest(site)
    listed = {name for slot in screens for name in slot.get("files", {}).values()}
    present = {p.name for p in (site / "assets" / "screens").iterdir()} - {"MANIFEST.json", "README.md"}
    found += [f"screens/{n}: not listed in MANIFEST.json" for n in sorted(present - listed)]
    found += [f"screens/{n}: listed but absent" for n in sorted(listed - present)]
    for slot in screens:
        found += [f"{c}.json: no alt text for screenshot `{slot['id']}`" for c, t in locales.items() if f"screens.{slot['id']}.alt" not in t]
    return found + contrast_findings((site / "assets" / "style.css").read_text(encoding="utf-8"))


def page_findings(name: str, page: Document, out: Path, path: Path, ids: dict[Path, set[str]], values) -> list[str]:
    """Structure, resources and links of one page (I91)."""
    found = []
    allowed = set(ALLOWED_LINKS) | {u for u in (values.store, values.repository) if u}
    if values.contact:
        allowed.add(f"mailto:{values.contact}")
    headings = [int(tag[1]) for tag, _ in page.tags if re.fullmatch(r"h[1-6]", tag)]
    if headings.count(1) != 1 or any(b > a + 1 for a, b in zip(headings, headings[1:])):
        found.append(f"{name}: headings need one h1 and no skipped level")
    if not any(tag == "html" and attrs.get("lang") for tag, attrs in page.tags):
        found.append(f"{name}: no language on <html>")
    for tag, attrs in page.tags:
        if tag in FORBIDDEN_TAGS or any(a.startswith("on") or a == "style" for a in attrs) or "http-equiv" in attrs:
            found.append(f"{name}: forbidden element or attribute on <{tag}>")
        if tag == "img" and "alt" not in attrs:
            found.append(f"{name}: an image without alt")
        for attribute in ("src", "href", "srcset", "action", "data", "poster"):
            target = attrs.get(attribute)
            if target is None:
                continue
            external = re.match(r"[A-Za-z][A-Za-z0-9+.-]*:|//", target)
            if tag == "link" and attrs.get("rel") in ("canonical", "alternate"):
                if not (values.site and target.startswith(values.site + "/")):
                    found.append(f"{name}: a canonical or language link outside the site address")
            elif external:
                download = values.download and target.startswith(values.download + "/")
                if tag != "a" or not (target in allowed or download):
                    found.append(f"{name}: external {'link' if tag == 'a' else 'resource'} not on the allow-list")
            else:
                relative, _, anchor = target.partition("#")
                goal = (path.parent / relative).resolve() if relative else path.resolve()
                if out.resolve() not in goal.parents or not goal.is_file():
                    found.append(f"{name}: broken link {target}")
                elif anchor and anchor not in ids.get(goal, set()):
                    found.append(f"{name}: no anchor #{anchor} in {goal.name}")
    return found


def output_findings(out: Path, dist: Path, locales: dict, values, release: bool, site: Path) -> list[str]:
    """The checks over a built site."""
    found = []
    paths = sorted(p for p in out.rglob("*.html"))
    pages = {p: Document(p.read_text(encoding="utf-8")) for p in paths}
    ids = {p.resolve(): {a["id"] for _, a in d.tags if "id" in a} for p, d in pages.items()}

    expected = {build_site.MARKER, ".nojekyll", "index.html", "assets/style.css"}
    expected |= {f"assets/{n}" for n in build_site.ICON_FILES.values()}
    expected |= {f"{c}/{n}.html" for c in locales for n in build_site.PAGES}
    expected |= {f"assets/screens/{n}" for s in build_site.screens_manifest(site) for n in s.get("files", {}).values()}
    actual = {p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file()}
    found += [f"{n}: not produced by this build (stale file)" for n in sorted(actual - expected)]
    found += [f"{n}: missing from the output" for n in sorted(expected - actual)]

    for path, page in pages.items():
        found += page_findings(path.relative_to(out).as_posix(), page, out, path, ids, values)

    ends = build_site.destinations()
    sums = build_site.read_sums(dist)
    for code, texts in locales.items():
        mine = {p.name: d for p, d in pages.items() if p.parent.name == code}
        everything = " ".join(d.text for d in mine.values())
        found += [f"{code}: required statement `{k}` is on no page" for k in REQUIRED if k in texts and plain(texts[k]) not in everything]

        privacy = mine.get("privacy.html")
        shown = [a["data-destination"] for _, a in privacy.tags if "data-destination" in a] if privacy else []
        codes = " ".join(privacy.codes) if privacy else ""
        if sorted(shown) != sorted(e[0] for e in ends) or any(address not in codes for _, address, _ in ends):
            found.append(f"{code}/privacy.html: the destinations are not those of endpoints.rs ({len(ends)} expected)")

        guide = build_site.ROOT / "docs" / ("USER-GUIDE.md" if code == "en" else f"USER-GUIDE.{code}.md")
        guide_text = guide.read_text(encoding="utf-8")
        for name, page in mine.items():
            found += [f"{code}/{name}: path not in the user guide: {c}" for c in page.codes if ("\\" in c or c.startswith(("%", "~/"))) and c not in guide_text]

    for path, page in pages.items():
        name = path.relative_to(out).as_posix()
        found += [f"{name}: a SHA-256 that is not in SHA256SUMS" for h in re.findall(r"\b[0-9a-fA-F]{64}\b", page.text) if h not in sums.values()]
        for _, attrs in page.tags:
            target = attrs.get("href", "")
            if values.download and target.startswith(values.download + "/"):
                file = target[len(values.download) + 1 :]
                if (file not in sums and file != "SHA256SUMS") or not (dist / file).is_file():
                    found.append(f"{name}: offers {file}, absent from the dist folder")
    for file, _, _, _ in build_site.release_files(dist, build_site.product_version()):
        if sums[file] not in pages.get(out / "en" / "source.html", Document("")).text:
            found.append(f"en/source.html: the hash of {file} is not shown")

    home = os.path.expanduser("~")
    needles = [home, home.replace("\\", "/")]
    user = getpass.getuser()
    for path in (p for p in out.rglob("*") if p.is_file() and p.suffix in TEXT_SUFFIXES):
        text = path.read_text(encoding="utf-8", errors="replace").lower()
        if any(n.lower() in text for n in needles if len(n) > 3) or (len(user) >= 4 and re.search(rf"(?<![\w-]){re.escape(user.lower())}(?![\w-])", text)):
            found.append(f"{path.relative_to(out).as_posix()}: holds the home folder or user name of this computer")

    if release:
        for path, page in pages.items():
            marks = sorted({a["data-tbd"] for _, a in page.tags if "data-tbd" in a})
            marks += [a["content"] for t, a in page.tags if t == "meta" and a.get("name") == "whosmailing-tbd"]
            if marks:
                found.append(f"{path.relative_to(out).as_posix()}: still to be set: {', '.join(marks)}")
    return found


def check(out: Path, dist: Path, values, release: bool = False, site: Path = build_site.SITE) -> list[str]:
    """Every finding over the sources and the built site."""
    locales = build_site.load_locales(site)
    out = out.resolve()
    if not (out / build_site.MARKER).is_file():
        raise build_site.SiteError("no built site in the output folder (run build_site.py)")
    return source_findings(site, locales) + output_findings(out, dist, locales, values, release, site)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check the static site.")
    parser.add_argument("--out", type=Path, default=build_site.DEFAULT_OUT)
    parser.add_argument("--dist", type=Path, default=build_site.DEFAULT_DIST)
    parser.add_argument("--release", action="store_true", help="also refuse every value left to be set")
    args = parser.parse_args(argv)
    try:
        found = check(args.out, args.dist, build_site.read_values(dict(os.environ)), args.release)
    except (build_site.SiteError, OSError, KeyError, ValueError) as error:
        print(f"check_site: {error}", file=sys.stderr)
        return 2
    for item in found:
        print(item)
    print(f"check_site: {len(found)} finding(s)" if found else "check_site: ok")
    return 1 if found else 0


if __name__ == "__main__":
    raise SystemExit(main())
