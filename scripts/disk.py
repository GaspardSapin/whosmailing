#!/usr/bin/env python3
"""`make disk`: how much space the build folder uses (spec 08 D17), standard library only.

Prints the size of every top-level entry of the folder (default `target`), biggest first, the total, and the
largest files. It walks with `os.scandir` (fast and portable: no `du`), never follows a symbolic link or a junction,
never opens a file (only `stat`), and never deletes or changes anything. Sizes are the sum of the apparent file sizes.

Usage: `python scripts/disk.py [FOLDER] [--files N]` (defaults: `target`, 15 files). Exit codes: 0 done, 2 the folder
does not exist or an argument is wrong.
"""

from __future__ import annotations

import heapq
import os
import sys

DEFAULT_FOLDER = "target"
DEFAULT_FILES = 15
UNITS = ("B", "KB", "MB", "GB", "TB")
STEP = 1024.0


def human(size: int) -> str:
    """The size with a binary unit, one decimal above bytes (`85.3 GB`)."""
    value = float(size)
    unit = 0
    while value >= STEP and unit < len(UNITS) - 1:
        value /= STEP
        unit += 1
    return f"{int(value)} B" if unit == 0 else f"{value:.1f} {UNITS[unit]}"


def walk(path: str, largest: list[tuple[int, str]], keep: int) -> tuple[int, int]:
    """Total size and file count under `path`; feeds the `keep` largest files into the min-heap `largest`.

    Iterative (no recursion limit on deep trees); a folder that cannot be read counts as empty.
    """
    total = 0
    count = 0
    stack = [path]
    while stack:
        current = stack.pop()
        try:
            with os.scandir(current) as entries:
                for entry in entries:
                    try:
                        if entry.is_symlink():
                            continue
                        if entry.is_dir(follow_symlinks=False):
                            stack.append(entry.path)
                            continue
                        size = entry.stat(follow_symlinks=False).st_size
                    except OSError:
                        continue
                    total += size
                    count += 1
                    item = (size, entry.path)
                    if len(largest) < keep:
                        heapq.heappush(largest, item)
                    elif keep and size > largest[0][0]:
                        heapq.heapreplace(largest, item)
        except OSError:
            continue
    return total, count


def report(folder: str, files: int) -> int:
    """Prints the table; returns the exit code."""
    if not os.path.isdir(folder):
        print(f"disk: {folder}: no such folder", file=sys.stderr)
        return 2
    largest: list[tuple[int, str]] = []
    rows: list[tuple[int, int, str]] = []
    grand = 0
    with os.scandir(folder) as entries:
        for entry in sorted(entries, key=lambda e: e.name):
            try:
                if entry.is_symlink():
                    continue
                if entry.is_dir(follow_symlinks=False):
                    size, count = walk(entry.path, largest, files)
                    name = entry.name + "/"
                else:
                    size, count = entry.stat(follow_symlinks=False).st_size, 1
                    name = entry.name
                    item = (size, entry.path)
                    if len(largest) < files:
                        heapq.heappush(largest, item)
                    elif files and size > largest[0][0]:
                        heapq.heapreplace(largest, item)
            except OSError:
                continue
            rows.append((size, count, name))
            grand += size
    print(f"{folder}/: {human(grand)} in {sum(r[1] for r in rows)} files")
    for size, count, name in sorted(rows, key=lambda r: (-r[0], r[2])):
        if size >= STEP * STEP or name.endswith("/"):
            print(f"  {human(size):>10}  {count:>9} files  {name}")
    small = [r for r in rows if r[0] < STEP * STEP and not r[2].endswith("/")]
    if small:
        print(f"  {human(sum(r[0] for r in small)):>10}  {sum(r[1] for r in small):>9} files  (loose files under 1 MB: {len(small)})")
    if files:
        print(f"largest {min(files, len(largest))} files:")
        for size, path in sorted(largest, key=lambda t: (-t[0], t[1])):
            print(f"  {human(size):>10}  {os.path.relpath(path, folder).replace(os.sep, '/')}")
    return 0


def main(argv: list[str]) -> int:
    folder = DEFAULT_FOLDER
    files = DEFAULT_FILES
    args = list(argv)
    while args:
        arg = args.pop(0)
        if arg == "--files" and args and args[0].isdigit():
            files = int(args.pop(0))
        elif not arg.startswith("-") and folder == DEFAULT_FOLDER:
            folder = arg
        else:
            print("usage: disk.py [FOLDER] [--files N]", file=sys.stderr)
            return 2
    return report(folder, files)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
