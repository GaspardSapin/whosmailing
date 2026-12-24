"""Tests of `scripts/locale_sheet.py` (spec 08 P7): the TypeScript string reader, the typography rules, error codes."""

from __future__ import annotations

import unittest
from unittest import mock

import _paths  # noqa: F401
import locale_sheet as ls
from _paths import codes as language_codes

NB = "\u00a0"
SAMPLE = '''// comment
const NBSP = "\\u00a0";
export const fr = {
  "app.name": "WhosMailing",
  "a.b":
    "Une ligne \\"citée\\" et l\\u2019apostrophe",
  "t.nbsp": `Période${NBSP}: {first}`,
  "t.template": `Plain {x} text`,
} as const;
export type LocaleKey = keyof typeof fr;
'''


class ReaderTests(unittest.TestCase):
    def test_strings_templates_and_escapes(self) -> None:
        values = {e.key: e.value for e in ls.parse_ui(SAMPLE)}
        self.assertEqual(values["app.name"], "WhosMailing")
        self.assertEqual(values["a.b"], 'Une ligne "citée" et l\u2019apostrophe')
        self.assertEqual(values["t.nbsp"], f"Période{NB}: {{first}}")
        self.assertEqual(values["t.template"], "Plain {x} text")
        self.assertEqual(len(values), 4)

    def test_a_file_without_the_object_is_refused(self) -> None:
        with self.assertRaises(ls.SheetError):
            ls.parse_ui("const x = 1;")

    def test_native_json(self) -> None:
        self.assertEqual(ls.parse_native('{"a": "b"}'), [ls.Entry("native", "a", "b")])
        for bad in ("[]", '{"a": 1}', "not json"):
            with self.assertRaises(ls.SheetError):
                ls.parse_native(bad)

    def test_error_codes(self) -> None:
        text = 'pub const ERROR_CODES: &[&str] = &[\n    "emptyGroupBy",\n    "io",\n];\nconst X: &[&str] = &["no"];'
        self.assertEqual(ls.parse_error_codes(text), ["emptyGroupBy", "io"])
        with self.assertRaises(ls.SheetError):
            ls.parse_error_codes("nothing")


class TypographyTests(unittest.TestCase):
    def problems(self, text: str, key: str = "k") -> list[str]:
        return ls.typography_findings(ls.Entry("ui", key, text))

    def test_good_french_has_no_finding(self) -> None:
        for good in (
            f"Période{NB}: {{first}} – {{last}}",
            f"Réessayez{NB}; si cela continue, contactez-nous{NB}!",
            f"Aucun résultat pour «{NB}{{query}}{NB}».",
            "L\u2019interface a rencontré une erreur\u2026",
            "12 Mo et 3 Go",
            "https://example.org/a et 12:30",
        ):
            self.assertEqual(self.problems(good), [], good)

    def test_each_rule_fires(self) -> None:
        cases = {
            "L'interface": "ASCII apostrophe",
            "Période : x": "plain space before",
            "Vraiment ?": "plain space before",
            "«Autres»": "without a no-break space",
            "Chargement...": "three dots",
            "12 MB": "MB / GB",
            "deux  espaces": "two spaces",
            " début": "leading or trailing",
            "fin ": "leading or trailing",
        }
        for text, expected in cases.items():
            self.assertTrue(any(expected in p for p in self.problems(text)), (text, self.problems(text)))

    def test_a_separator_value_may_be_a_space(self) -> None:
        self.assertEqual(self.problems("\u202f", key="format.thousands"), [])
        self.assertNotEqual(self.problems("\u202f", key="other"), [])


class EnglishTypographyTests(unittest.TestCase):
    def problems(self, text: str, language: str = "en") -> list[str]:
        return ls.typography_findings(ls.Entry("ui", "k", text, language))

    def test_good_english_has_no_finding(self) -> None:
        for good in (
            "Period: {first} – {last}",
            "Move 3 messages? This can\u2019t be undone here; see Gmail.",
            "Selection: \u201c{label}\u201d",
            "12.5% of 1,000,000 messages, 12 MB and 3 GB",
            "Go to Gmail\u2026",
            "https://example.org/a at 12:30",
        ):
            self.assertEqual(self.problems(good), [], good)

    def test_each_english_rule_fires(self) -> None:
        cases = {
            "Period : x": "a space before",
            f"Really{NB}?": "a space before",
            "12 %": "a space before",
            'the "All" folder': "ASCII quotation mark",
            f"«{NB}x{NB}»": "French quotation marks",
            "12 Mo": "ko / Mo / Go",
            "{size} Go": "ko / Mo / Go",
            "can't": "ASCII apostrophe",
            "Loading...": "three dots",
            "two  spaces": "two spaces",
        }
        for text, expected in cases.items():
            self.assertTrue(any(expected in p for p in self.problems(text)), (text, self.problems(text)))

    def test_french_keeps_its_spacing_and_english_does_not_get_it(self) -> None:
        french = f"Compte{NB}: {{account}}"
        self.assertEqual(self.problems(french, "fr"), [])
        self.assertNotEqual(self.problems(french, "en"), [])
        self.assertNotEqual(self.problems("Compte : x", "fr"), [])

    def test_a_language_without_rules_is_a_finding(self) -> None:
        found = ls.findings([ls.Entry("ui", "a", "x", "xx")], [])
        self.assertIn("no typography rules for `xx` (LANGUAGE_RULES)", found)

    def test_an_empty_rule_set_is_a_finding_too(self) -> None:
        with mock.patch.dict(ls.LANGUAGE_RULES, {"xx": ()}):
            found = ls.findings([ls.Entry("ui", "a", "x", "xx")], [])
        self.assertIn("no typography rules for `xx` (LANGUAGE_RULES)", found)

    def test_every_language_of_the_app_has_rules(self) -> None:
        for code in language_codes():
            self.assertTrue(ls.LANGUAGE_RULES.get(code), code)

    def test_a_key_that_one_language_lacks_is_a_finding_but_not_a_plural_form(self) -> None:
        entries = [
            ls.Entry("ui", "a", "x", "fr"),
            ls.Entry("ui", "n.one", "x", "fr"),
            ls.Entry("ui", "n.few", "x", "en"),
        ]
        self.assertEqual(ls.key_findings(entries), ["en ui lacks the key `a`"])

    def test_a_typed_object_is_read(self) -> None:
        text = 'import type { LocaleKey } from "./fr";\nexport const en: Record<LocaleKey, string> = {\n  "a": "b",\n};\n'
        self.assertEqual(ls.parse_ui(text, "en"), [ls.Entry("ui", "a", "b", "en")])


class ErrorCodeTests(unittest.TestCase):
    def test_a_missing_text_is_reported_for_its_code(self) -> None:
        entries = [ls.Entry("ui", "error.io", "x")]
        self.assertEqual(ls.error_findings(entries, ["io", "timeout"]), ["error code `timeout` has no `error.timeout` text"])

    def test_the_native_file_does_not_count_for_ui_codes(self) -> None:
        self.assertEqual(len(ls.error_findings([ls.Entry("native", "error.io", "x")], ["io"])), 1)


class SheetTests(unittest.TestCase):
    def test_the_sheet_shows_no_break_spaces_and_escapes_pipes(self) -> None:
        sheet = ls.render([ls.Entry("ui", "a", f"x{NB}: a|b")], [])
        self.assertIn("x\u237d: a\\|b", sheet)
        self.assertNotIn(NB, sheet)

    def test_the_real_files_parse_and_every_error_code_has_a_text(self) -> None:
        entries, codes = ls.load()
        self.assertEqual(ls.languages_of(entries), sorted(language_codes(), key=lambda c: (c != "fr", c)))
        self.assertGreater(len(entries), 400)
        self.assertGreater(len(codes), 30)
        self.assertEqual(ls.findings(entries, codes), [], "every language: typography, keys, error texts")


if __name__ == "__main__":
    unittest.main()
