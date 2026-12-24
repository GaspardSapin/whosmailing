"""Test helper: makes `scripts/` and `scripts/public/` importable (the tests run with `unittest discover scripts/tests`)."""

from __future__ import annotations

import sys
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent.parent
ROOT = SCRIPTS.parent
for folder in (SCRIPTS, SCRIPTS / "public"):
    if str(folder) not in sys.path:
        sys.path.insert(0, str(folder))


def codes() -> list[str]:
    """The languages of the app, read from the files of the native window."""
    return sorted(path.stem for path in (ROOT / "app" / "src-tauri" / "locale").glob("*.json"))


def expected_install_files() -> tuple[str, ...]:
    """The closed list of I48, written out from the languages, independently of `dist.py`."""
    guides = [f"{guide}{'' if code == 'en' else '.' + code}.md" for guide in ("GOOGLE-SETUP", "USER-GUIDE") for code in codes()]
    return ("LICENSE", "THIRD-PARTY-NOTICES.md", "SOURCE.txt", *sorted(guides))
