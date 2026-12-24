#!/usr/bin/env python3
"""`make site`: builds the static public site (French, English) from `site/` into a local folder (spec 10 D9), stdlib only.

No network, no JavaScript, nothing is published. Languages are the files `site/locale/<code>.json`; a page is
`site/templates/<page>.html`. In a template `{{some.key}}` is a text of the locale file and `{{@name}}` a fragment built
here. A locale text is plain text (always escaped) with four marks only: `**bold**`, `` `code` ``, `[label](target)`
and `{variable}`. A target is `page:<name>[#anchor]`, a name of `LINKS`, or `repository` / `store`.

Facts that are not prose are read from their source and never typed here: the destinations from
`crates/net/src/endpoints.rs` (I86), the version from `Cargo.toml`, the hashes and sizes from `dist/` (I89).

Publication-time values come only from the environment (I81); a missing one gives a visible "to be set" mark that
`check_site.py --release` refuses:
    WHOSMAILING_CONTACT_EMAIL       the project mailbox
    WHOSMAILING_SITE_BASE_URL       where the site will live (canonical and language links)
    WHOSMAILING_STORE_URL           the Microsoft Store page
    WHOSMAILING_DOWNLOAD_BASE_URL   the folder the release files are downloaded from
    WHOSMAILING_REPOSITORY_URL      the public source repository
    WHOSMAILING_SITE_HOST_ADDRESS   the postal address of the host, copied from the host's own legal page
    WHOSMAILING_SITE_HOST_PHONE     the telephone number of the host, from the same place; `none` when it publishes none
    WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER  `yes` once the publisher has given the host their identity (never asked here)
    WHOSMAILING_PUBLISHER_STATUS    default `non-professional` (the publisher's decision): the only status a legal
                                    notice is written for; its wording is still to be confirmed on official pages

Usage: python scripts/public/build_site.py [--out DIR] [--dist DIR]     (default: target/site-out, dist)
Exit codes: 0 built, 2 usage, a missing file or an invalid value.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import json
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SITE = ROOT / "site"
DEFAULT_OUT = ROOT / "target" / "site-out"
DEFAULT_DIST = ROOT / "dist"
ENDPOINTS = ROOT / "crates" / "net" / "src" / "endpoints.rs"
ICONS = ROOT / "app" / "src-tauri" / "icons"
ICON_FILES = {"whosmailing-mark.svg": "icon.svg", "32x32.png": "icon-32.png"}
MARKER = ".whosmailing-site"  # a folder holding it was written by this script and may be written again
DEFAULT_LANGUAGE = "en"
HEADER_PAGES = ("index", "install", "app-password", "privacy", "support")
FOOTER_PAGES = ("legal", "source", "changelog")
PAGES = HEADER_PAGES + FOOTER_PAGES
COLORS = ROOT / "crates" / "model" / "src" / "color.rs"
# The example picture: (label, x, y, width, height, palette index; None = the color of "others"). Invented senders only.
EXAMPLE_TILES = (
    ("shop.example", 0, 0, 204, 148, 0),
    ("news.example", 207, 0, 153, 148, 1),
    ("travel.example", 0, 151, 135, 89, 10),
    ("bank.example", 138, 151, 120, 89, 8),
    (None, 261, 151, 99, 89, None),
)
PUBLISHER_STATUS = "non-professional"  # free, no ads, no donation: the one build-time value of this choice
PUBLISHER_STATUSES = (PUBLISHER_STATUS,)  # the statuses a legal text is written for
MAX_URL_BYTES = 200
NO_PHONE = "none"  # the host publishes no telephone number

ENV = {
    "contact": "WHOSMAILING_CONTACT_EMAIL",
    "site": "WHOSMAILING_SITE_BASE_URL",
    "store": "WHOSMAILING_STORE_URL",
    "download": "WHOSMAILING_DOWNLOAD_BASE_URL",
    "repository": "WHOSMAILING_REPOSITORY_URL",
    "host": "WHOSMAILING_SITE_HOST_ADDRESS",
    "phone": "WHOSMAILING_SITE_HOST_PHONE",
    "knows": "WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER",
    "status": "WHOSMAILING_PUBLISHER_STATUS",
}

# Fixed outgoing links. `check_site.py` holds its own copy of the allow-list: adding one is a deliberate two-file change.
# Those that are not in the code or the user guide are to be opened by a person before publication (site/README.md).
LINKS = {
    "google-apppasswords": "https://myaccount.google.com/apppasswords",
    "google-permissions": "https://myaccount.google.com/permissions",
    "google-help-apppasswords": "https://support.google.com/accounts/answer/185833",
    "google-privacy": "https://policies.google.com/privacy",
    "microsoft-privacy": "https://privacy.microsoft.com/privacystatement",
    "github-privacy": "https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement",
    "purgatorius": "https://github.com/louis49/purgatorius",
    "louis49": "https://github.com/louis49",
}

# The constants of `endpoints.rs` that name a destination, and who opens it. The scope constant is not one.
DESTINATIONS = {
    "IMAP_HOST": "app",
    "TOKEN_URL": "app",
    "REVOCATION_URL": "app",
    "AUTH_URL": "browser",
    "APP_PASSWORDS_URL": "browser",
}
NOT_DESTINATIONS = ("GMAIL_SCOPE",)

# The release files the download table offers, which are every file `SHA256SUMS` lists (so that checking all the sums
# succeeds), `SHA256SUMS` itself being offered besides. The one listed file not offered is the Store package: (pattern of the name with the version, locale key of its description).
DOWNLOADS = (
    ("WhosMailing_{version}_x64-setup.exe", "download.installer"),
    ("WhosMailing-{version}-windows-x86_64.zip", "download.zip"),
    ("whosmailing-{version}-source.tar.gz", "download.source"),
    ("THIRD-PARTY-NOTICES.md", "download.notices"),
)


class SiteError(Exception):
    """A missing or inconsistent input, or an invalid value; the text says which."""


@dataclass(frozen=True)
class Values:
    """The publication-time values; `None` means not set."""

    contact: str | None = None
    site: str | None = None
    store: str | None = None
    download: str | None = None
    repository: str | None = None
    host: str | None = None
    phone: str | None = None
    knows: str | None = None
    status: str = PUBLISHER_STATUS


def _https(name: str, value: str, query: bool = False) -> str:
    """`value` when it is a plain https address, else `SiteError` naming the variable (never the value)."""
    forbidden = "\"'<>`\\" + ("#" if query else "?#")
    authority = value[len("https://") :].split("/", 1)[0]
    ascii_ok = all(0x20 < ord(c) < 0x7F and c not in forbidden for c in value)
    if not (value.startswith("https://") and authority and "@" not in authority and ascii_ok and len(value) <= MAX_URL_BYTES):
        raise SiteError(f"{name} is not a plain https address")
    return value.rstrip("/")


def read_values(environ: dict[str, str]) -> Values:
    """The values of `ENV` from `environ`, validated. Raises `SiteError` on an invalid one."""
    raw = {key: environ.get(name, "").strip() or None for key, name in ENV.items()}
    if raw["contact"] and not re.fullmatch(r"[A-Za-z0-9._+-]{1,64}@[A-Za-z0-9.-]{1,190}\.[A-Za-z]{2,}", raw["contact"]):
        raise SiteError(f"{ENV['contact']} is not an e-mail address")
    for key in ("site", "download", "repository"):
        if raw[key]:
            raw[key] = _https(ENV[key], raw[key])
    if raw["store"]:
        raw["store"] = _https(ENV["store"], raw["store"], query=True)
    if raw["host"] and (len(raw["host"]) > 300 or not raw["host"].isprintable()):
        raise SiteError(f"{ENV['host']} is not one line of text")
    if raw["phone"] not in (None, NO_PHONE) and not re.fullmatch(r"\+?[0-9][0-9 ().-]{4,29}", raw["phone"]):
        raise SiteError(f"{ENV['phone']} is not a telephone number")
    if raw["knows"] not in (None, "yes"):
        raise SiteError(f"{ENV['knows']} only takes `yes`")
    if raw["status"] and raw["status"] not in PUBLISHER_STATUSES:
        raise SiteError(f"{ENV['status']}: no legal text is drafted for this status (known: {', '.join(PUBLISHER_STATUSES)})")
    raw["status"] = raw["status"] or PUBLISHER_STATUS
    return Values(**raw)


def load_locales(site: Path = SITE) -> dict[str, dict[str, str]]:
    """`{code: {key: text}}` of `site/locale/*.json`. Raises `SiteError` when keys differ or a file is not flat text."""
    locales = {}
    for path in sorted((site / "locale").glob("*.json")):
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except ValueError:
            raise SiteError(f"{path.name}: not valid JSON") from None
        if not isinstance(data, dict) or not all(isinstance(v, str) and v for v in data.values()):
            raise SiteError(f"{path.name}: not an object of non-empty texts")
        locales[path.stem] = data
    if DEFAULT_LANGUAGE not in locales:
        raise SiteError(f"site/locale/{DEFAULT_LANGUAGE}.json is missing")
    keys = set(locales[DEFAULT_LANGUAGE])
    for code, data in locales.items():
        if set(data) != keys:
            differ = sorted(set(data) ^ keys)
            raise SiteError(f"{code}.json and {DEFAULT_LANGUAGE}.json differ on: {', '.join(differ[:8])}")
    return locales


def destinations(source: Path = ENDPOINTS) -> list[tuple[str, str, str]]:
    """`(constant, shown address, opener)` of each destination of `endpoints.rs`, in the order of `DESTINATIONS`.

    Raises `SiteError` when the file holds a text constant this script does not know, or lacks a known one."""
    text = source.read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    found = dict(re.findall(r'const ([A-Z_0-9]+): &str = "([^"]*)";', text))
    port = re.search(r"const IMAP_PORT: u16 = (\d+);", text)
    unknown = set(found) - set(DESTINATIONS) - set(NOT_DESTINATIONS)
    missing = set(DESTINATIONS) - set(found)
    if unknown or missing or port is None:
        raise SiteError(f"endpoints.rs changed: update the privacy page ({', '.join(sorted(unknown | missing)) or 'IMAP_PORT'})")
    result = []
    for name, opener in DESTINATIONS.items():
        address = f"{found[name]}:{port.group(1)}" if name == "IMAP_HOST" else found[name].split("://", 1)[1]
        result.append((name, address, opener))
    return result


def product_version(root: Path = ROOT) -> str:
    """The version of `[workspace.package]` in the root `Cargo.toml`."""
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    found = re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"(\d+\.\d+\.\d+)"', text, re.MULTILINE | re.DOTALL)
    if found is None:
        raise SiteError("no version in Cargo.toml")
    return found.group(1)


def read_sums(dist: Path) -> dict[str, str]:
    """`{file name: sha256}` of `dist/SHA256SUMS`. Raises `SiteError` when it is absent or malformed."""
    path = dist / "SHA256SUMS"
    if not path.is_file():
        raise SiteError("no SHA256SUMS in the dist folder (run `make dist`, or pass --dist)")
    sums = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        found = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if found is None:
            raise SiteError("SHA256SUMS has a line that is not `<sha256>  <name>`")
        if found.group(2) in sums:
            raise SiteError("SHA256SUMS lists a name twice")
        sums[found.group(2)] = found.group(1)
    return sums


STORE_PACKAGE = "WhosMailing_{version}_x64.msix"  # listed by `dist.py` for a real identity only (spec 10 D11)


def release_files(dist: Path, version: str) -> list[tuple[str, str, int, str]]:
    """`(name, sha256, size, description key)` of each offered file, after checking it against its listed hash (I89)."""
    sums = read_sums(dist)
    unnamed = sorted(set(sums) - {pattern.format(version=version) for pattern in [*(p for p, _ in DOWNLOADS), STORE_PACKAGE]})
    if unnamed:
        raise SiteError(f"SHA256SUMS lists a file the site does not offer: {', '.join(unnamed)}")
    files = []
    for pattern, key in DOWNLOADS:
        name = pattern.format(version=version)
        path = dist / name
        if name not in sums or not path.is_file():
            raise SiteError(f"{name} is not in the dist folder and its SHA256SUMS (version {version})")
        with open(path, "rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
        if digest != sums[name]:
            raise SiteError(f"{name} does not match SHA256SUMS")
        files.append((name, digest, path.stat().st_size, key))
    return files


def release_date(version: str, root: Path = ROOT) -> str:
    """The ISO date of the `## [version] - date` heading of `CHANGELOG.md`."""
    text = (root / "CHANGELOG.md").read_text(encoding="utf-8")
    found = re.search(rf"^## \[{re.escape(version)}\] - (\d{{4}}-\d{{2}}-\d{{2}})", text, re.MULTILINE)
    if found is None:
        raise SiteError(f"CHANGELOG.md has no dated heading for {version}")
    return found.group(1)


def screens_manifest(site: Path = SITE) -> list[dict]:
    """The screenshot slots of `site/assets/screens/MANIFEST.json` (`{"source": "demo", "screens": [...]}`)."""
    data = json.loads((site / "assets" / "screens" / "MANIFEST.json").read_text(encoding="utf-8"))
    if data.get("source") != "demo":
        raise SiteError("MANIFEST.json: screenshots must come from demo data (source: demo)")
    return data["screens"]


MARKUP = re.compile(r"\*\*(?P<bold>.+?)\*\*|`(?P<code>[^`]+)`|\[(?P<label>[^\]]+)\]\((?P<target>[^)]+)\)|\{(?P<var>[a-z]+)\}")


class Page:
    """Renders the texts of one page in one language."""

    def __init__(self, locale: dict[str, str], values: Values, variables: dict[str, str], used: set[str]):
        self.locale = locale
        self.values = values
        self.variables = variables
        self.used = used

    def missing(self, what: str) -> str:
        """The visible mark of a value that is not set; `what` is the key of its name."""
        return f'<span class="tbd" data-tbd="{what[4:]}">[{self.t("site.toBeSet")}: {self.t(what)}]</span>'

    def t(self, key: str) -> str:
        """The HTML of a locale text."""
        if key not in self.locale:
            raise SiteError(f"unknown text key: {key}")
        self.used.add(key)
        return self.inline(self.locale[key])

    def inline(self, text: str) -> str:
        """Escaped HTML of `text` with its marks."""
        out, last = [], 0
        for found in MARKUP.finditer(text):
            out.append(html.escape(text[last : found.start()], quote=False))
            last = found.end()
            if found["bold"] is not None:
                out.append(f"<strong>{self.inline(found['bold'])}</strong>")
            elif found["code"] is not None:
                out.append(f"<code>{html.escape(found['code'], quote=False)}</code>")
            elif found["var"] is not None:
                out.append(self.variable(found["var"]))
            else:
                out.append(self.link(found["target"], self.inline(found["label"])))
        out.append(html.escape(text[last:], quote=False))
        return "".join(out)

    def variable(self, name: str) -> str:
        """The HTML of `{name}`."""
        if name == "contact":
            if not self.values.contact:
                return self.missing("tbd.contact")
            address = html.escape(self.values.contact)
            return f'<a href="mailto:{address}">{address}</a>'
        if name == "hostaddress":
            return html.escape(self.values.host) if self.values.host else self.missing("tbd.host")
        if name == "hostphone":
            if self.values.phone == NO_PHONE:
                return self.t("legal.host.noPhone")
            return self.t("legal.host.phone") if self.values.phone else self.missing("tbd.phone")
        if name == "number":
            return html.escape(self.values.phone or "")
        if name in self.variables:
            return html.escape(self.variables[name])
        raise SiteError(f"unknown variable in a text: {name}")

    def link(self, target: str, label: str) -> str:
        """A link to another page, a fixed address or a publication-time address."""
        if target.startswith("page:"):
            name, _, anchor = target[5:].partition("#")
            if name not in PAGES:
                raise SiteError(f"unknown page in a link: {name}")
            return f'<a href="{name}.html{"#" + anchor if anchor else ""}">{label}</a>'
        if target in ("repository", "store"):
            url = getattr(self.values, target)
            if not url:
                return f"{label} {self.missing('tbd.' + target)}"
        elif target in LINKS:
            url = LINKS[target]
        else:
            raise SiteError(f"unknown link target: {target}")
        return f'<a href="{html.escape(url)}" rel="noopener noreferrer">{label}</a>'


def megabytes(size: int, decimal: str) -> str:
    """`12.6` (in units of 1024 x 1024 bytes) with the decimal mark of the language."""
    return f"{size / 1024 / 1024:.1f}".replace(".", decimal)


def example_picture(page: Page, source: Path = COLORS) -> str:
    """An inline SVG treemap of invented senders, in the colors of `color.rs`, with its alt text and caption."""
    text = source.read_text(encoding="utf-8")
    palette = re.findall(r"Color\(0x([0-9A-F]{6})\), // \d+", text)
    named = dict(re.findall(r"const (OTHERS_COLOR|TILE_INK): Color = Color\(0x([0-9A-F]{6})\)", text))
    if len(palette) != 11 or len(named) != 2:
        raise SiteError("color.rs changed: the example picture no longer reads its palette")
    tiles = []
    for label, x, y, width, height, index in EXAMPLE_TILES:
        fill = named["OTHERS_COLOR"] if index is None else palette[index]
        shown = page.t("example.others") if label is None else label
        tiles.append(
            f'<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="8" fill="#{fill}"/>'
            f'<text x="{x + 10}" y="{y + 24}" font-size="14" font-weight="600" fill="#{named["TILE_INK"]}">{shown}</text>'
        )
    page.used.add("example.alt")
    alt = html.escape(page.locale["example.alt"])
    return (
        f'<figure class="example"><svg viewBox="0 0 360 240" role="img" aria-label="{alt}">{"".join(tiles)}</svg>'
        f'<figcaption>{page.t("example.caption")}</figcaption></figure>'
    )


def fragments(page: Page, files: list, ends: list, screens: list, code: str, site: Path, store_package: bool) -> dict[str, str]:
    """The built fragments a template may ask for with `{{@name}}`."""
    values, t = page.values, page.t
    rows = []
    for name, digest, size, key in files:
        shown = f"<code>{name}</code>"
        link = f'<a href="{html.escape(values.download)}/{name}">{shown}</a>' if values.download else shown
        rows.append(
            f'<li><p class="file">{link} <span class="size">{megabytes(size, t("site.decimal"))} {t("site.mb")}</span></p>'
            f"<p>{t(key)}</p><p class=\"hash\">SHA-256 <code>{digest}</code></p></li>"
        )
    downloads = "" if values.download else f"<p>{page.missing('tbd.download')}</p>"
    sums = "<code>SHA256SUMS</code>"
    if values.download:
        sums = f'<a href="{html.escape(values.download)}/SHA256SUMS">{sums}</a>'
    rows.append(f'<li><p class="file">{sums}</p><p>{t("download.sums")}</p></li>')
    downloads += f'<ul class="files">{"".join(rows)}</ul>'
    package = STORE_PACKAGE.format(version=product_version())
    if store_package:
        page.variables["package"] = package
        downloads += f'<p>{t("download.storePackage")}</p>'

    label = t("store.button")
    if values.store:
        store = f'<p class="get"><a class="button" href="{html.escape(values.store)}" rel="noopener noreferrer">{label}</a></p>'
    else:
        store = f'<p class="get"><span class="button unset">{label}</span><br>{page.missing("tbd.store")}</p>'

    lists = {"app": [], "browser": []}
    for name, address, opener in ends:
        lists[opener].append(f'<li data-destination="{name}"><code>{address}</code>{t("site.colon")}{t("privacy.dest." + name)}</li>')
    shots = []
    for slot in screens:
        name = slot.get("files", {}).get(code)
        if name:
            alt = html.escape(page.locale[f"screens.{slot['id']}.alt"])
            page.used.add(f"screens.{slot['id']}.alt")
            shots.append(f'<figure><img src="../assets/screens/{html.escape(name)}" alt="{alt}"></figure>')
    screenshots = f'<section class="screens"><h2>{t("screens.title")}</h2>{"".join(shots)}</section>' if shots else ""

    return {
        "downloads": downloads,
        "store": store,
        "example": example_picture(page),
        "host_condition": "" if values.knows else f"<p>{page.missing('tbd.hostknows')}</p>",
        "destinations_app": f"<ul>{''.join(lists['app'])}</ul>",
        "destinations_browser": f"<ul>{''.join(lists['browser'])}</ul>",
        "screens": screenshots,
    }


def layout(page: Page, name: str, code: str, locales: dict, body: str) -> str:
    """The whole HTML document around `body`."""
    t, values = page.t, page.values
    page.used.update(("site.ownName", "site.languages", "site.pages", "site.more"))
    def menu(names: tuple[str, ...]) -> str:
        current = ' aria-current="page"'
        return "".join(f'<li><a href="{o}.html"{current if o == name else ""}>{t("nav." + o)}</a></li>' for o in names)

    languages = "".join(
        f'<li><a href="../{other}/{name}.html" lang="{other}" hreflang="{other}"{" aria-current=" + chr(34) + "true" + chr(34) if other == code else ""}>'
        f"{html.escape(locales[other]['site.ownName'])}</a></li>"
        for other in locales
    )
    head = []
    if values.site:
        base = html.escape(values.site)
        head.append(f'<link rel="canonical" href="{base}/{code}/{name}.html">')
        head += [f'<link rel="alternate" hreflang="{o}" href="{base}/{o}/{name}.html">' for o in locales]
    else:
        head.append('<meta name="whosmailing-tbd" content="site">')
    description = html.escape(re.sub(r"<[^>]+>", "", t(name + ".description")), quote=False).replace('"', "&quot;")
    return f"""<!doctype html>
<html lang="{code}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>{t(name + ".title")} - WhosMailing</title>
<meta name="description" content="{description}">
<link rel="icon" href="../assets/icon-32.png" type="image/png">
<link rel="stylesheet" href="../assets/style.css">
{chr(10).join(head)}
</head>
<body>
<a class="skip" href="#content">{t("site.skip")}</a>
<header>
<a class="brand" href="index.html"><img src="../assets/icon.svg" alt="" width="40" height="40">WhosMailing</a>
<nav class="languages" aria-label="{html.escape(page.locale['site.languages'])}"><ul>{languages}</ul></nav>
<nav class="pages" aria-label="{html.escape(page.locale['site.pages'])}"><ul>{menu(HEADER_PAGES)}</ul></nav>
</header>
<main id="content">
{body}
</main>
<footer>
<nav aria-label="{html.escape(page.locale['site.more'])}"><ul>{menu(FOOTER_PAGES)}</ul></nav>
<p>{t("say.affiliation")}</p>
<p>{t("site.footer")}</p>
</footer>
</body>
</html>
"""


def build(out: Path, dist: Path = DEFAULT_DIST, values: Values = Values(), site: Path = SITE) -> list[Path]:
    """Writes the site into `out` and returns the files written. Raises `SiteError`; deletes nothing."""
    out = out.resolve()
    if out.exists() and any(out.iterdir()) and not (out / MARKER).is_file():
        raise SiteError("the output folder is not empty and was not written by this script")
    for protected in (site.resolve(), dist.resolve()):
        if out == protected or protected in out.parents or out in protected.parents:
            raise SiteError("the output folder overlaps the sources or the dist folder")

    locales = load_locales(site)
    version = product_version()
    files, ends, screens = release_files(dist, version), destinations(), screens_manifest(site)
    store_package = STORE_PACKAGE.format(version=version) in read_sums(dist)
    templates = {name: (site / "templates" / f"{name}.html").read_text(encoding="utf-8") for name in PAGES}
    used: set[str] = set()
    documents: dict[str, str | bytes] = {MARKER: "written by scripts/public/build_site.py\n", ".nojekyll": ""}

    for code, locale in locales.items():
        if locale["changelog.version"] != version:
            raise SiteError(f"{code}.json describes version {locale['changelog.version']}, the tree is {version}")
        variables = {"version": version, "date": release_date(version), "count": str(sum(1 for e in ends if e[2] == "app"))}
        page = Page(locale, values, variables, used)
        used.add("changelog.version")
        built = fragments(page, files, ends, screens, code, site, store_package)
        for name in PAGES:
            def replace(found: re.Match, built=built, page=page) -> str:
                token = found.group(1)
                return built[token[1:]] if token.startswith("@") else page.t(token)

            body = re.sub(r"\{\{(@?[A-Za-z0-9_.-]+)\}\}", replace, templates[name])
            documents[f"{code}/{name}.html"] = layout(page, name, code, locales, body)

    choices = "".join(f'<li><a href="{c}/index.html" lang="{c}">{html.escape(locales[c]["site.ownName"])}</a></li>' for c in locales)
    documents["index.html"] = f"""<!doctype html>
<html lang="{DEFAULT_LANGUAGE}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>WhosMailing</title>
<link rel="icon" href="assets/icon-32.png" type="image/png">
<link rel="stylesheet" href="assets/style.css">
</head>
<body>
<main class="chooser">
<img src="assets/icon.svg" alt="" width="96" height="96">
<h1>WhosMailing</h1>
<ul>{choices}</ul>
</main>
</body>
</html>
"""
    documents["assets/style.css"] = (site / "assets" / "style.css").read_text(encoding="utf-8")
    for source, target in ICON_FILES.items():
        documents[f"assets/{target}"] = (ICONS / source).read_bytes()
    for slot in screens:
        for name in slot.get("files", {}).values():
            if not re.fullmatch(r"[A-Za-z0-9_-]+\.(png|jpg|webp)", name):
                raise SiteError("MANIFEST.json: a screenshot name is not a plain image file name")
            documents[f"assets/screens/{name}"] = (site / "assets" / "screens" / name).read_bytes()

    # Texts used only when a value is missing or a screenshot exists are not "unused".
    optional = ("download.storePackage", "tbd.", "screens.", "store.button", "site.toBeSet", "legal.host.")
    unused = sorted(k for k in set(locales[DEFAULT_LANGUAGE]) - used if not k.startswith(optional))
    if unused:
        raise SiteError(f"texts that no page shows: {', '.join(unused[:8])}")

    written = []
    for relative, content in documents.items():
        path = out / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode("utf-8"))
        written.append(path)
    return written


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build the static site (nothing is published).")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--dist", type=Path, default=DEFAULT_DIST)
    args = parser.parse_args(argv)
    try:
        written = build(args.out, args.dist, read_values(dict(os.environ)))
    except (SiteError, OSError, KeyError, ValueError) as error:
        print(f"build_site: {error}", file=sys.stderr)
        return 2
    print(f"build_site: {len(written)} files written to {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
