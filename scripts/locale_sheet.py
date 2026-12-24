#!/usr/bin/env python3
"""`make locale-sheet`: every visible string of the product in each language, for proofreading (spec 08 P7, spec 12),
stdlib only.

The languages are the files of `app/src-tauri/locale/` (`<code>.json`, the native confirmation window; a shell test keeps
them equal to the languages of the app). For each one it also reads `app/src/locale/<code>.ts` (the UI), then the error
codes of `crates/bridge/src/error.rs` (`ERROR_CODES`), and prints one Markdown document: a section of **findings**, a
section for **error codes** and two tables, one column per language. The reviewer is the user.

Typography rules, one set per language; a language without rules is a finding.

- Both: the typographic apostrophe `\u2019` (never ASCII `'`), `\u2026` (never three dots), no double space, no leading or
  trailing space, a space after `: ; ? !`.
- French (`fr.ts`): a no-break space (U+00A0) before `:` `;` `?` `!` and inside `\u00ab \u00bb`, `Mo` / `Go` (never `MB`).
- English (`en.ts`): no space of any kind before `: ; ? ! %`, curly quotes `\u201c \u201d` (never ASCII `"` nor French
  quotation marks), `MB` / `GB` (never `Mo` / `Go`).

Further findings: a key that one language has and another lacks (the `.one` / `.other` plural suffixes aside, which each
language holds as its own rules say), and an error code without its `error.<code>` text. In the tables a no-break space
is shown as `\u237d` so that a missing one is visible.

Usage:
    python scripts/locale_sheet.py                 the whole sheet on stdout
    python scripts/locale_sheet.py --output FILE   the same, into a file
    python scripts/locale_sheet.py --check         only the findings; exit 1 when there is one

Exit codes: 0 done (or no finding with `--check`), 1 findings with `--check`, 2 a file cannot be read or parsed.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI_LOCALE_DIR = ROOT / "app" / "src" / "locale"
NATIVE_LOCALE_DIR = ROOT / "app" / "src-tauri" / "locale"
ERROR_RS = ROOT / "crates" / "bridge" / "src" / "error.rs"

NBSP = "\u00a0"
NBSP_MARK = "\u237d"
ENTRY_RE = re.compile(
    r'"(?P<key>[A-Za-z0-9_.-]+)"\s*:\s*(?P<value>"(?:[^"\\\n]|\\.)*"|`(?:[^`\\]|\\.)*`)\s*,',
    re.DOTALL,
)
ESCAPES = {"n": "\n", "t": "\t", '"': '"', "'": "'", "\\": "\\", "`": "`", "$": "$"}


@dataclass(frozen=True)
class Entry:
    """One string of one language."""

    source: str  # "ui" or "native"
    key: str
    value: str
    language: str = "fr"


class SheetError(Exception):
    """A file that cannot be read or does not have the expected shape."""


def decode_js_string(literal: str) -> str:
    """The value of a JS string or template literal (`\\uXXXX`, `\\n`, `${NBSP}`); other `${...}` stay visible."""
    body = literal[1:-1]
    if literal.startswith("`"):
        body = body.replace("${NBSP}", NBSP)
    out = []
    i = 0
    while i < len(body):
        char = body[i]
        if char != "\\":
            out.append(char)
            i += 1
            continue
        nxt = body[i + 1] if i + 1 < len(body) else ""
        if nxt == "u":
            if body[i + 2 : i + 3] == "{":
                end = body.find("}", i)
                out.append(chr(int(body[i + 3 : end], 16)))
                i = end + 1
            else:
                out.append(chr(int(body[i + 2 : i + 6], 16)))
                i += 6
        else:
            out.append(ESCAPES.get(nxt, nxt))
            i += 2
    return "".join(out)


def parse_ui(text: str, language: str = "fr") -> list[Entry]:
    """The entries of the object `export const <language>` of `<language>.ts`."""
    declared = re.search(rf"export const {language}\b[^=\n]*= \{{", text)
    end = None if declared is None else re.compile(r"^\}( as const)?;", re.MULTILINE).search(text, declared.end())
    if declared is None or end is None:
        raise SheetError(f"{language}.ts: no `export const {language} = {{ ... }}`")
    body = text[declared.end() : end.start()]
    entries = [Entry("ui", m.group("key"), decode_js_string(m.group("value")), language) for m in ENTRY_RE.finditer(body)]
    if not entries:
        raise SheetError(f"{language}.ts: no entry found")
    return entries


def parse_native(text: str, language: str = "fr") -> list[Entry]:
    """The entries of `<language>.json`."""
    try:
        data = json.loads(text)
    except ValueError:
        raise SheetError(f"{language}.json: not valid JSON") from None
    if not isinstance(data, dict) or not all(isinstance(v, str) for v in data.values()):
        raise SheetError(f"{language}.json: not an object of strings")
    return [Entry("native", key, value, language) for key, value in data.items()]


def parse_error_codes(text: str) -> list[str]:
    """The codes of `pub const ERROR_CODES: &[&str] = &[ ... ];`."""
    match = re.search(r"pub const ERROR_CODES: &\[&str\] = &\[(.*?)\];", text, re.DOTALL)
    if match is None:
        raise SheetError("error.rs: no ERROR_CODES list")
    return re.findall(r'"([A-Za-z0-9]+)"', match.group(1))


def strip_placeholders(value: str) -> str:
    """The text with each `{name}` placeholder replaced by a letter (a value holds no typography of its own)."""
    return re.sub(r"\{[A-Za-z0-9_]+\}", "X", value)


# The rules of one language: (pattern that is a problem, what to say). A language with no rule here fails `--check`.
LANGUAGE_RULES: dict[str, tuple[tuple[str, str], ...]] = {
    "fr": (
        (r"[^\s\u00a0][ ][:;?!]", "a plain space before : ; ? ! (use a no-break space)"),
        (r"\u00ab(?!\u00a0)|(?<!\u00a0)\u00bb", "\u00ab \u00bb without a no-break space inside"),
        (r"\b(MB|GB|KB)\b", "MB / GB / KB (use Mo / Go / ko)"),
    ),
    "en": (
        (r"[ \u00a0\u202f][:;?!%]", "a space before : ; ? ! % (English has none)"),
        (r'"', "ASCII quotation mark (use \u201c \u201d)"),
        (r"[\u00ab\u00bb]", "French quotation marks (use \u201c \u201d)"),
        # `Go` and `To` are English words: only a unit right after a number or a value is one.
        (r"(\d|X)\s*(ko|Mo|Go)\b", "ko / Mo / Go (use kB / MB / GB)"),
    ),
}


def typography_findings(entry: Entry) -> list[str]:
    """The typography problems of one string, as short messages; the common rules, then those of its language."""
    value = strip_placeholders(entry.value)
    problems = []
    if "'" in value:
        problems.append("ASCII apostrophe (use \u2019)")
    if re.search(r"[^\s\u00a0][:;?!](?=[A-Za-z\u00c0-\u00ff])", value) and not re.search(r"https?://|\d:\d", value):
        problems.append("no space after : ; ? !")
    if "..." in value:
        problems.append("three dots (use \u2026)")
    if "  " in value:
        problems.append("two spaces in a row")
    if value != value.strip() and not entry.key.startswith("format."):  # `format.thousands` is a separator
        problems.append("leading or trailing space")
    rules = LANGUAGE_RULES.get(entry.language, ())
    return problems + [message for pattern, message in rules if re.search(pattern, value)]


def languages_of(entries: list[Entry]) -> list[str]:
    """The languages of the entries, French (the source of the keys) first."""
    return sorted({e.language for e in entries}, key=lambda code: (code != "fr", code))


def error_findings(entries: list[Entry], codes: list[str]) -> list[str]:
    """The codes of `ERROR_CODES` that have no `error.<code>` key in the UI strings of a language."""
    found = []
    for language in languages_of(entries) or ["fr"]:
        keys = {e.key for e in entries if e.source == "ui" and e.language == language}
        prefix = "" if language == "fr" else f"{language}: "
        found += [f"{prefix}error code `{code}` has no `error.{code}` text" for code in codes if f"error.{code}" not in keys]
    return found


def key_findings(entries: list[Entry]) -> list[str]:
    """Keys that one language lacks, plural suffixes aside."""
    found = []
    languages = languages_of(entries)
    for source in ("ui", "native"):
        per = {c: {re.sub(r"\.(zero|one|two|few|many|other)$", "", e.key) for e in entries if e.source == source and e.language == c} for c in languages}
        every = set().union(*per.values()) if per else set()
        found += [f"{c} {source} lacks the key `{key}`" for c in languages for key in sorted(every - per[c])]
    return found


def findings(entries: list[Entry], codes: list[str]) -> list[str]:
    """Every finding: languages without rules, typography, keys, then error codes."""
    found = [f"no typography rules for `{c}` (LANGUAGE_RULES)" for c in languages_of(entries) if not LANGUAGE_RULES.get(c)]
    found += [f"{e.language} {e.source} `{e.key}`: {problem}" for e in entries for problem in typography_findings(e)]
    return found + key_findings(entries) + error_findings(entries, codes)


def escape_cell(text: str) -> str:
    """A table cell: no pipe, no newline, no-break spaces made visible."""
    return text.replace("|", "\\|").replace("\n", " ").replace(NBSP, NBSP_MARK)


def table(title: str, first: str, keys: list[str], texts: dict[str, dict[str, str]]) -> list[str]:
    """A Markdown table of `keys`, one column per language."""
    lines = ["", f"## {title}", "", f"| {first} | " + " | ".join(texts) + " |", "|---|" + "---|" * len(texts)]
    for key in keys:
        cells = " | ".join(escape_cell(texts[c].get(key, "(missing)")) for c in texts)
        lines.append(f"| `{key}` | {cells} |")
    return lines


def render(entries: list[Entry], codes: list[str]) -> str:
    """The whole sheet as Markdown."""
    problems = findings(entries, codes)
    languages = languages_of(entries)
    lines = [
        "# Text sheet",
        "",
        f"{len(entries)} strings in {len(languages)} language(s). `{NBSP_MARK}` marks a no-break space; "
        "`{name}` is a value the program inserts.",
        "",
        f"## Findings ({len(problems)})",
        "",
    ]
    lines += [f"- {p}" for p in problems] or ["None."]

    def texts(source: str) -> dict[str, dict[str, str]]:
        return {c: {e.key: e.value for e in entries if e.source == source and e.language == c} for c in languages}

    ui = texts("ui")
    errors = {c: {code: ui[c].get(f"error.{code}", "(missing)") for code in codes} for c in languages}
    lines += table("Error codes", "Code", codes, errors)
    for source, title in (("ui", "Interface (`app/src/locale/`)"), ("native", "Native window (`app/src-tauri/locale/`)")):
        by_language = texts(source)
        keys = list(dict.fromkeys(key for c in languages for key in by_language[c]))
        lines += table(title, "Key", keys, by_language)
    return "\n".join(lines) + "\n"


def load() -> tuple[list[Entry], list[str]]:
    """Reads the files of every language and the error codes."""
    try:
        codes_of_languages = sorted((p.stem for p in NATIVE_LOCALE_DIR.glob("*.json")), key=lambda c: (c != "fr", c))
        if not codes_of_languages:
            raise SheetError("no native locale file")
        entries = []
        for language in codes_of_languages:
            entries += parse_ui((UI_LOCALE_DIR / f"{language}.ts").read_text(encoding="utf-8"), language)
            entries += parse_native((NATIVE_LOCALE_DIR / f"{language}.json").read_text(encoding="utf-8"), language)
        codes = parse_error_codes(ERROR_RS.read_text(encoding="utf-8"))
    except OSError as error:
        raise SheetError(f"a file cannot be read ({error.__class__.__name__})") from None
    return entries, codes


def main(argv: list[str]) -> int:
    """Entry point."""
    check = "--check" in argv
    rest = [a for a in argv if a != "--check"]
    output: Path | None = None
    if rest:
        if len(rest) == 2 and rest[0] == "--output":
            output = Path(rest[1])
        else:
            print(__doc__, file=sys.stderr)
            return 2
    try:
        entries, codes = load()
    except SheetError as error:
        print(f"locale_sheet: {error}", file=sys.stderr)
        return 2
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    if check:
        problems = findings(entries, codes)
        for problem in problems:
            print(f"locale_sheet: {problem}")
        if not problems:
            print(f"locale_sheet: {len(entries)} strings, no finding")
        return 1 if problems else 0
    sheet = render(entries, codes)
    if output is not None:
        output.write_text(sheet, encoding="utf-8", newline="\n")
        print(f"locale_sheet: wrote {output} ({len(entries)} strings)")
    else:
        sys.stdout.write(sheet)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
