"""`build_site.py` and `check_site.py`: a build from a fake `dist/`, the values, and each check failing on a planted fault."""

from __future__ import annotations

import hashlib
import json
import shutil
import tempfile
import unittest
from pathlib import Path

from _paths import ROOT  # noqa: F401  (puts scripts/ on the path)

import build_site
import check_network_surface
import check_site

VERSION = build_site.product_version()
FULL = {
    "WHOSMAILING_CONTACT_EMAIL": "contact@example.org",
    "WHOSMAILING_SITE_BASE_URL": "https://site.example.org/w/",
    "WHOSMAILING_STORE_URL": "https://store.example.org/detail/abc?hl=en",
    "WHOSMAILING_DOWNLOAD_BASE_URL": "https://dl.example.org/v1",
    "WHOSMAILING_REPOSITORY_URL": "https://repo.example.org/name/whosmailing",
    "WHOSMAILING_SITE_HOST_ADDRESS": "1 Example Street, Example City",
    "WHOSMAILING_SITE_HOST_PHONE": "+1 555 010 0000",
    "WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER": "yes",
}


def fake_dist(folder: Path) -> Path:
    folder.mkdir()
    lines = []
    for pattern, _ in build_site.DOWNLOADS:
        name = pattern.format(version=VERSION)
        (folder / name).write_bytes(name.encode())
        lines.append(f"{hashlib.sha256(name.encode()).hexdigest()}  {name}\n")
    (folder / "SHA256SUMS").write_bytes("".join(lines).encode())
    return folder


class SiteTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.dist = fake_dist(self.temp / "dist")
        self.out = self.temp / "out"
        self.site = self.temp / "site"
        shutil.copytree(build_site.SITE, self.site)

    def build(self, environ=FULL, out=None):
        values = build_site.read_values(dict(environ))
        build_site.build(out or self.out, self.dist, values, self.site)
        return values

    def check(self, values, release=False):
        return check_site.check(self.out, self.dist, values, release, self.site)

    def edit(self, path: Path, old: str, new: str):
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_bytes(text.replace(old, new, 1).encode("utf-8"))

    def edit_locale(self, code: str, key: str, value: str | None):
        path = self.site / "locale" / f"{code}.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        if value is None:
            del data[key]
        else:
            data[key] = value
        path.write_bytes(json.dumps(data, ensure_ascii=False).encode("utf-8"))

    def test_full_values_pass_the_release_check(self):
        self.assertEqual(self.check(self.build(), release=True), [])
        legal = (self.out / "en" / "legal.html").read_text(encoding="utf-8")
        self.assertIn("non-professional", legal)
        self.assertIn("still to be confirmed", legal)

    def test_missing_values_are_marked_and_refused_only_for_a_release(self):
        values = self.build({})
        self.assertEqual(self.check(values), [])
        found = "\n".join(self.check(values, release=True))
        for name in ("contact", "download", "store", "repository", "host", "phone", "hostknows", "site"):
            self.assertIn(name, found)

    def test_the_home_page_and_the_menus(self):
        self.build({})
        for code in ("en", "fr"):
            page = (self.out / code / "index.html").read_text(encoding="utf-8")
            order = [page.index(mark) for mark in ("<h1>", 'class="button unset"', "install.html#direct", "<svg", 'class="note"', 'class="cards"')]
            self.assertEqual(order, sorted(order))
            header, footer = page.split("</header>")[0], page.split("<footer>")[1]
            for name in build_site.HEADER_PAGES:
                self.assertIn(f'href="{name}.html"', header)
            for name in build_site.FOOTER_PAGES:
                self.assertNotIn(f'href="{name}.html"', header)
                self.assertIn(f'href="{name}.html"', footer)

    def test_no_telephone_and_the_host_condition(self):
        values = self.build({**FULL, "WHOSMAILING_SITE_HOST_PHONE": "none"})
        self.assertEqual(self.check(values, release=True), [])
        for code, sentence in (("en", "publishes no telephone number"), ("fr", "ne publie pas de numéro")):
            self.assertIn(sentence, (self.out / code / "legal.html").read_text(encoding="utf-8"))
        environ = {k: v for k, v in FULL.items() if k != "WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER"}
        found = self.check(self.build(environ), release=True)
        self.assertEqual(sorted(f.split(":")[0] for f in found), ["en/legal.html", "fr/legal.html"])
        with self.assertRaises(build_site.SiteError):
            build_site.read_values({"WHOSMAILING_SITE_HOST_KNOWS_PUBLISHER": "no"})

    def test_the_statement_about_the_author_cannot_disappear(self):
        values = self.build()
        for path in self.out.rglob("privacy.html"):
            text = path.read_text(encoding="utf-8").replace("Microsoft Store,", "shop,")
            path.write_bytes(text.encode("utf-8"))
        self.assertIn("say.author", "\n".join(self.check(values)))

    def test_invalid_values(self):
        for name, value in (
            ("WHOSMAILING_CONTACT_EMAIL", "nobody"),
            ("WHOSMAILING_REPOSITORY_URL", "http://example.org"),
            ("WHOSMAILING_DOWNLOAD_BASE_URL", "https://user@example.org"),
            ("WHOSMAILING_STORE_URL", 'https://example.org/"x'),
            ("WHOSMAILING_PUBLISHER_STATUS", "company"),
        ):
            with self.subTest(name), self.assertRaises(build_site.SiteError):
                build_site.read_values({name: value})
        self.assertEqual(build_site.read_values({}).status, "non-professional")

    def test_a_wrong_hash_or_an_absent_file_stops_the_build(self):
        name = build_site.DOWNLOADS[0][0].format(version=VERSION)
        (self.dist / name).write_bytes(b"changed")
        with self.assertRaises(build_site.SiteError):
            self.build()
        (self.dist / name).unlink()
        with self.assertRaises(build_site.SiteError):
            self.build()

    def test_every_listed_file_is_offered_with_the_sums_file(self):
        self.build()
        page = (self.out / "en" / "install.html").read_text(encoding="utf-8")
        for name in [*build_site.read_sums(self.dist), "SHA256SUMS"]:
            self.assertIn(f'/{name}"', page)
        with open(self.dist / "SHA256SUMS", "ab") as handle:
            handle.write(f"{'0' * 64}  other.msix\n".encode())
        with self.assertRaises(build_site.SiteError):
            self.build()

    def test_the_store_package_of_a_real_identity_is_explained_and_never_offered(self):
        package = f"WhosMailing_{VERSION}_x64.msix"
        self.build()
        self.assertNotIn(package, (self.out / "en" / "install.html").read_text(encoding="utf-8"))
        (self.dist / package).write_bytes(b"package")
        with open(self.dist / "SHA256SUMS", "ab") as handle:
            handle.write(f"{'1' * 64}  {package}\n".encode())
        self.build()
        for code in ("en", "fr"):
            page = (self.out / code / "install.html").read_text(encoding="utf-8")
            self.assertEqual(page.count(package), 1)
            self.assertNotIn(f"/{package}", page)
        self.assertEqual(self.check(self.build()), [])
        with open(self.dist / "SHA256SUMS", "ab") as handle:
            handle.write(f"{'2' * 64}  WhosMailing_9.9.9_x64.msix\n".encode())
        with self.assertRaises(build_site.SiteError):
            self.build()

    def test_a_folder_that_holds_something_else_is_not_written(self):
        self.out.mkdir()
        (self.out / "mine.txt").write_bytes(b"x")
        with self.assertRaises(build_site.SiteError):
            self.build()

    def test_languages_must_have_identical_keys(self):
        self.edit_locale("fr", "say.affiliation", None)
        with self.assertRaises(build_site.SiteError):
            self.build()

    def test_text_rules(self):
        self.edit_locale("en", "support.never", "Never send your password.")
        self.edit_locale("fr", "support.effort", "Une question : merci.")
        found = "\n".join(check_site.source_findings(self.site, build_site.load_locales(self.site)))
        self.assertIn('says only "password"', found)
        self.assertIn("support.effort", found)

    def test_an_address_in_the_sources(self):
        self.edit(self.site / "templates" / "support.html", "<p>", "<p>https://example.org ")
        self.assertIn("I81", "\n".join(check_site.source_findings(self.site, build_site.load_locales(self.site))))

    def test_resources_links_and_statements(self):
        values = self.build()
        page = self.out / "en" / "support.html"
        self.edit(page, "</main>", '<script src="https://cdn.example.net/a.js"></script><a href="https://other.example.net">x</a><a href="nowhere.html">y</a></main>')
        for path in (self.out / "fr").glob("*.html"):
            path.write_bytes(path.read_text(encoding="utf-8").replace("affilié", "lié").encode("utf-8"))
        found = "\n".join(self.check(values))
        for expected in ("forbidden element", "not on the allow-list", "broken link", "say.affiliation"):
            self.assertIn(expected, found)

    def test_privacy_facts(self):
        values = self.build()
        page = self.out / "en" / "privacy.html"
        self.edit(page, ' data-destination="TOKEN_URL"', "")
        self.edit(page, "local.whosmailing.desktop", "local.unknown.desktop")
        found = "\n".join(self.check(values))
        self.assertIn("destinations", found)
        self.assertIn("path not in the user guide", found)

    def test_screenshots_must_be_listed(self):
        values = self.build()
        (self.site / "assets" / "screens" / "extra.png").write_bytes(b"x")
        self.assertIn("not listed", "\n".join(self.check(values)))

    def test_a_listed_screenshot_is_shown_with_its_alt_text(self):
        (self.site / "assets" / "screens" / "map-en.png").write_bytes(b"x")
        self.edit(self.site / "assets" / "screens" / "MANIFEST.json", '"files": {}', '"files": {"en": "map-en.png"}')
        self.assertEqual(self.check(self.build()), [])
        self.assertIn('src="../assets/screens/map-en.png" alt="', (self.out / "en" / "index.html").read_text(encoding="utf-8"))

    def test_destinations_are_those_of_the_network_check(self):
        addresses = {address for _, address, _ in build_site.destinations()}
        literals = {re_strip(u) for u in check_network_surface.ENDPOINT_LITERALS if u != "https://mail.google.com/"}
        self.assertEqual({a.split(":")[0] for a in addresses}, literals)

    def test_the_two_link_lists_agree(self):
        self.assertEqual(set(build_site.LINKS.values()), set(check_site.ALLOWED_LINKS))


def re_strip(literal: str) -> str:
    return literal.split("://", 1)[-1]


if __name__ == "__main__":
    unittest.main()
