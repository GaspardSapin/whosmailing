#!/usr/bin/env python3
"""Smoke test of a built archive or installer (spec 08 I47, I50, B3, B4), standard library only.

    python scripts/smoke_dist.py                          the newest archive in dist/
    python scripts/smoke_dist.py --archive FILE           a given zip or tar.gz
    python scripts/smoke_dist.py --archive FILE --installer SETUP.exe     also: silent install, run, uninstall
    python scripts/smoke_dist.py --layout DIR                             the executable of an MSIX layout (spec 10)

The layout check, Windows only: `DIR` (made by `msix.py`) holds the manifest, the app, the text files and the Store
marker and no other executable; its `whosmailing-app.exe` is run **outside any package identity** (nothing is registered
or installed) with the same connection watch and net-log rules as the archive check. With the marker the app takes the
Store names and ignores any database variable, so it shows the generated demo. Every folder it asks Windows for is moved
into the temporary folder through `USERPROFILE`; a child process first proves that this works (else the check does not
run), and the check fails when `WhosMailingStore` appears under the real `%APPDATA%` or `%LOCALAPPDATA%`.

The archive check, in a temporary folder:
1. the archive is extracted and holds the app, the CLI, `LICENSE`, `THIRD-PARTY-NOTICES.md` (with the four required
   notices), `SOURCE.txt`, `README.txt` and `SHA256SUMS`, and every sum matches its file (I48);
2. `whosmailing --version` names the version, and runs in at most 100 ms (best of five; recorded, a miss is a warning);
3. `whosmailing demo generate` writes a small database into the temporary data folder and `whosmailing query --demo` and
   `whosmailing query --db` answer; **no connection** is seen owned by the CLI while it runs;
4. the app is started on that database for `--seconds` (default 180 on Windows, 30 elsewhere) with its per-user folders
   **inside the temporary folder**: `APPDATA`, `LOCALAPPDATA`, `HOME`, `USERPROFILE` and the database variable are
   redirected, and so is the web view's profile through `WEBVIEW2_USER_DATA_FOLDER`. (`LOCALAPPDATA` alone does not do
   it: Tauri asks Windows for the known folder, which ignores the variable, so without `WEBVIEW2_USER_DATA_FOLDER` the
   run would use the user's own `local.whosmailing.desktop` profile.) The app must still be alive at the end, **no
   connection that leaves the machine** may be owned by it or by any child process (`netstat -ano` on Windows, `ss -tnp`
   elsewhere; loopback is listed, not counted), and the web view's child processes must have been seen, otherwise
   nothing was watched. I47, B3.
5. On Windows the web view itself also writes Chromium's network log (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=
   --log-net-log=<file>`); the app is closed politely (`taskkill` without `/F`, so the log is flushed) and every URL
   host and every looked-up host in the log must be `tauri.localhost`, `ipc.localhost`, `localhost` or loopback.
   A missing, empty or truncated log fails. The command lines of the web view's processes must hold both the log flag
   and the app's own `--disable-features`: if the variable had replaced the app's arguments the check would measure
   another configuration, and that fails too. Why 180 s: WebView2's component updater (`edge.microsoft.com/
   componentupdater`) was seen within 100 s of the start, so 180 s leaves a 80 % margin over that observation for
   a timer that is not documented; a shorter run could pass by luck, as the first 30 s run did.

The installer check (`--installer`, spec 08 A6, I50, UNVERIFIED until its first run), Windows only:
- it **refuses to start** when WhosMailing is already registered for this machine or user (the registration key or the
  uninstall entry, HKCU or HKLM) or when the user already has a `WhosMailing.lnk` on the Desktop or in the Start Menu (asked
  to Windows as known folders: a variable would miss a redirection to OneDrive); it changes nothing in that case, and after
  each uninstall the shortcuts this run created must be gone;
- the installed files are searched for the builder's home folder and user name (the only place where the compressed
  payload of the installer can be read);
- two rounds into a temporary folder (`/S /D=<dir>`): the installed app runs in the first, then the generated uninstaller
  runs silently (`/S _?=<dir>`) with the user-data box **unticked**; the second round installs again and uninstalls with
  the box **ticked**. A silent uninstall cannot tick a box, but Tauri's generated `installer.nsi` reads `/DELETEAPPDATA`
  on the command line into the same state as the box, so that flag is what "ticked" means here; the interactive dialog
  itself was never opened by this script;
- after each uninstall the database, a client-file stand-in and a stored-sign-in stand-in are byte-identical, the install
  folder is empty and the uninstall entry is gone. Ticked, the web view profile folders (`%APPDATA%` and `%LOCALAPPDATA%`
  of the real profile: NSIS asks Windows for them, no variable redirects it) and the registration key must be gone. Those
  two folders are created with one marker file, only if neither exists: if one exists the ticked round is **not run** and
  the output says so. They are made, looked at and removed by a `powershell -NoProfile` child, never by this Python: a
  Microsoft Store Python has the new folders it creates under `%APPDATA%` / `%LOCALAPPDATA%` redirected into its own
  package folder, where the uninstaller does not see them. The child first proves it is not redirected, with a throwaway
  folder of a random name that must not appear under any package folder; without that proof the round is **not run**.
  Existence is looked for in the real profile (the child) and in this process's view and the package folders;
- the registration key of the unticked round stays after the uninstall (the template deletes it only when ticked) and
  points at the deleted temporary folder: this script deletes that key, and the parent key when it created it, only when
  the value names this run's folder.

The script touches no mailbox, account, token or database of the user: every path it uses is created in a temporary
folder, and every network-facing command is out of its reach. Exit codes: 0 all checks passed, 1 a check failed,
2 usage or an environment problem (no archive, unsupported OS for the connection check).
"""

from __future__ import annotations

import base64
import hashlib
import ipaddress
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import uuid
import zipfile
from dataclasses import dataclass
from pathlib import Path

import dist
import gen_notices

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_SECONDS = 30  # non-Windows: the `ss` watch only
NETLOG_SECONDS = 180  # Windows: long enough for WebView2's component updater (seen within 100 s), see the module text
NETLOG_ALLOWED_HOSTS = frozenset({"tauri.localhost", "ipc.localhost", "localhost"})
LOOPBACK_HOSTS = frozenset({"127.0.0.1", "::1"})
WEBVIEW_PROCESS_NAMES = frozenset({"msedgewebview2.exe", "webkitwebprocess", "webkitnetworkprocess", "webkitgtk"})
NETLOG_FLAG = "--log-net-log"
APP_ARGUMENT_MARK = "--disable-features"  # the web view arguments Tauri always sets on Windows
CLOSE_WAIT_SECONDS = 20
WEBVIEW_EXIT_SECONDS = 30  # how long to wait for this run's web view processes after the app closed
VERSION_GATE_MS = 100
DEMO_COUNT = "20000"
POLL_SECONDS = 0.5
REQUIRED_FILES = ("LICENSE", "THIRD-PARTY-NOTICES.md", "SOURCE.txt", "README.txt", "SHA256SUMS")
LIVE_STATES = {"ESTABLISHED", "SYN_SENT", "SYN-SENT", "SYN_RECV", "SYN-RECV", "FIN_WAIT_1", "FIN-WAIT-1", "FIN_WAIT_2", "FIN-WAIT-2", "CLOSE_WAIT", "CLOSE-WAIT", "TIME_WAIT", "TIME-WAIT", "LAST_ACK", "LAST-ACK", "ESTAB"}


# --- parsing (unit-tested) -------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Connection:
    """One socket line of `netstat` or `ss`."""

    protocol: str
    local: str
    remote: str
    state: str
    pid: int


def split_endpoint(text: str) -> tuple[str, str]:
    """(address, port) of `1.2.3.4:443`, `[::1]:80` or `*:*`; the address without brackets."""
    text = text.strip()
    if text.startswith("["):
        host, _, port = text[1:].rpartition("]:")
        return host, port
    host, _, port = text.rpartition(":")
    return host, port


def is_loopback(address: str) -> bool:
    """Whether an address stays on this machine (127.0.0.0/8, ::1, an unspecified or wildcard address)."""
    address = address.split("%", 1)[0]
    if address in ("*", "", "0.0.0.0", "::"):
        return True
    try:
        ip = ipaddress.ip_address(address)
    except ValueError:
        return False
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped is not None:
        ip = ip.ipv4_mapped
    return ip.is_loopback or ip.is_unspecified


def parse_netstat(text: str) -> list[Connection]:
    """The TCP lines of `netstat -ano` (Windows): `TCP local remote STATE pid`."""
    found = []
    for line in text.splitlines():
        words = line.split()
        if len(words) == 5 and words[0].upper() == "TCP" and words[4].isdigit():
            found.append(Connection("tcp", words[1], words[2], words[3].upper(), int(words[4])))
    return found


PID_RE = re.compile(r"pid=(\d+)")


def parse_ss(text: str) -> list[Connection]:
    """The lines of `ss -tnp` (Linux): `STATE recv send local remote users:(("name",pid=1,fd=3))`."""
    found = []
    for line in text.splitlines():
        words = line.split()
        if len(words) < 5 or words[0].upper() in ("STATE", "STATE-"):
            continue
        for pid in PID_RE.findall(line):
            found.append(Connection("tcp", words[3], words[4], words[0].upper(), int(pid)))
    return found


def leaving(connections: list[Connection], pids: set[int]) -> list[Connection]:
    """The live connections owned by `pids` whose remote end is not on this machine."""
    return [
        c
        for c in connections
        if c.pid in pids and c.state in LIVE_STATES and not is_loopback(split_endpoint(c.remote)[0])
    ]


def loopback_only(connections: list[Connection], pids: set[int]) -> list[Connection]:
    """The live connections owned by `pids` that stay on this machine (reported, never counted)."""
    return [
        c
        for c in connections
        if c.pid in pids and c.state in LIVE_STATES and is_loopback(split_endpoint(c.remote)[0])
    ]


def descendants(pairs: list[tuple[int, int]], root: int) -> set[int]:
    """`root` and every process below it, from `(pid, parent pid)` pairs."""
    children: dict[int, list[int]] = {}
    for pid, parent in pairs:
        children.setdefault(parent, []).append(pid)
    found = {root}
    stack = [root]
    while stack:
        for child in children.get(stack.pop(), []):
            if child not in found:
                found.add(child)
                stack.append(child)
    return found


def parse_process_json(text: str) -> list[tuple[int, int]]:
    """`(pid, parent pid)` from the JSON of `Get-CimInstance Win32_Process | Select ProcessId, ParentProcessId`."""
    try:
        data = json.loads(text)
    except ValueError:
        return []
    if isinstance(data, dict):
        data = [data]
    pairs = []
    for row in data if isinstance(data, list) else []:
        try:
            pairs.append((int(row["ProcessId"]), int(row["ParentProcessId"])))
        except (KeyError, TypeError, ValueError):
            continue
    return pairs


@dataclass(frozen=True)
class Proc:
    """One process of the table: pid, parent pid, image name (lower case) and command line."""

    pid: int
    parent: int
    name: str
    command: str


def parse_process_table_json(text: str) -> list[Proc]:
    """`Proc`s from the JSON of `Get-CimInstance Win32_Process | Select ProcessId, ParentProcessId, Name, CommandLine`."""
    try:
        data = json.loads(text)
    except ValueError:
        return []
    if isinstance(data, dict):
        data = [data]
    found = []
    for row in data if isinstance(data, list) else []:
        try:
            found.append(Proc(int(row["ProcessId"]), int(row["ParentProcessId"]), str(row.get("Name") or "").lower(), str(row.get("CommandLine") or "")))
        except (KeyError, TypeError, ValueError, AttributeError):
            continue
    return found


def webview_processes(table: list[Proc], pids: set[int]) -> list[Proc]:
    """The web view's own processes among `pids`."""
    return [p for p in table if p.pid in pids and p.name in WEBVIEW_PROCESS_NAMES]


def browser_args_problems(webviews: list[Proc]) -> list[str]:
    """Windows: did the variable reach the web view, and did it keep the app's own arguments (it must add, not replace)?"""
    with_flag = [p for p in webviews if NETLOG_FLAG in p.command]
    if not with_flag:
        return ["the web view was not started with the net log flag: the variable did not reach it, nothing was measured"]
    if not any(APP_ARGUMENT_MARK in p.command for p in with_flag):
        return [f"the web view has the net log flag but not the app's `{APP_ARGUMENT_MARK}`: the variable replaced the app's arguments, so the check measured another configuration"]
    return []


def host_of(url: str) -> str:
    """The lower-case host of a URL, without port, user or brackets; empty when it has none (`data:`, `about:blank`)."""
    rest = url.split("://", 1)[1] if "://" in url else ""
    authority = re.split(r"[/?#\\]", rest, maxsplit=1)[0].rsplit("@", 1)[-1]
    if authority.startswith("["):
        return authority[1:].split("]", 1)[0].lower()
    return authority.rsplit(":", 1)[0].lower() if authority.count(":") == 1 else authority.lower()


def host_allowed(host: str) -> bool:
    """`tauri.localhost`, `ipc.localhost`, `localhost` or a loopback address."""
    return host in NETLOG_ALLOWED_HOSTS or host in LOOPBACK_HOSTS


def host_from_field(value: str) -> str:
    """The host named by a `host` field of the log. The field can hold `name:port`, a bare name, an IPv6 literal or a whole
    origin (`http://tauri.localhost`), which must not be read as the host `http`."""
    text = value.strip().lower()
    if "://" in text:
        return host_of(text)
    if text.startswith("["):
        return text[1:].split("]", 1)[0]
    return text.rsplit(":", 1)[0] if text.count(":") == 1 else text


def address_ip(address: str) -> str:
    """The IP part of `1.2.3.4:443` or `[::1]:443` (or a bare IP)."""
    text = address.strip().lower()
    if text.startswith("["):
        return text[1:].split("]", 1)[0]
    return text.rsplit(":", 1)[0] if text.count(":") == 1 else text


def address_allowed(address: str) -> bool:
    """A loopback address (`127.x.x.x`, `::1`, an IPv4-mapped loopback)."""
    ip = address_ip(address)
    return ip in LOOPBACK_HOSTS or is_loopback(ip)


UDP_SOURCE_TYPES = frozenset({"UDP_SOCKET", "UDP_CLIENT_SOCKET"})
# Keys that describe OUR end of a socket, not a peer: the local interface address of a UDP or TCP socket and the address
# it is bound to. They are normally a private LAN address, so reading them would be a false alarm on every run. Every other
# key that ends in `address` or `address_list` (`address`, `peer_address`, `remote_address`, `server_address`, ...) is read.
OWN_END_ADDRESS_KEYS = frozenset({"local_address", "bind_address", "source_address"})
MAX_LOG_DEPTH = 64  # nesting this deep inside an event is not a Chromium log


def plain(value: object) -> object:
    """`value` when it can be a dictionary key (an int or a string), else `None`: a hostile log may put a list or an object where an id is."""
    return value if isinstance(value, (int, str)) and not isinstance(value, bool) else None


def parse_netlog(text: str) -> object | None:
    """The log as JSON, or `None` when it is not one complete document (cut short, damaged, or nested beyond the parser's limit)."""
    try:
        return json.loads(text)
    except (ValueError, RecursionError):
        return None


def walk_values(root: object, keys: frozenset[str]) -> list[str]:
    """Every string stored under one of `keys` anywhere in `root`, without recursion (a hostile log can nest deeply)."""
    found: list[str] = []
    stack: list[tuple[object, int]] = [(root, 0)]
    while stack:
        item, depth = stack.pop()
        if depth > MAX_LOG_DEPTH:
            continue
        if isinstance(item, dict):
            for key, value in item.items():
                if key in keys and isinstance(value, str):
                    found.append(value)
                if isinstance(value, (dict, list)):
                    stack.append((value, depth + 1))
        elif isinstance(item, list):
            stack.extend((value, depth + 1) for value in item if isinstance(value, (dict, list)))
    return found


def address_values(params: dict) -> list[str]:
    """The peer addresses of an event: every key that ends in `address` or `address_list`, except `OWN_END_ADDRESS_KEYS`."""
    found: list[str] = []
    for key, value in params.items():
        if not isinstance(key, str) or key in OWN_END_ADDRESS_KEYS:
            continue
        if key.endswith("address") and isinstance(value, str):
            found.append(value)
        elif key.endswith("address_list") and isinstance(value, list):
            found += [a for a in value if isinstance(a, str)]
    return found


def address_findings(data: object) -> tuple[list[str], list[str]]:
    """`(problems, notes)` from the events of a parsed log: every peer address that is not loopback.

    Chromium logs one UDP socket under two sources (`UDP_SOCKET` and the `UDP_CLIENT_SOCKET` that wraps it), tied by the
    `source_dependency` of their `SOCKET_ALIVE` events, and tests IPv6 reachability by connecting such a socket to a public
    address: the kernel sends no packet. An address is a **note** only when its source is of one of those two types and neither
    that source nor any source linked to it through `source_dependency` sent a byte (an event whose name holds `BYTES_SENT`).
    Everything else is a problem: a TCP socket, a source type that is not named (or constants that are missing), any byte
    sent on the source or on a linked one. No address or network is excused by its value."""
    if not isinstance(data, dict):
        return [], []
    constants = data.get("constants") if isinstance(data.get("constants"), dict) else {}

    def names_of(key: str) -> dict[object, str]:
        table = constants.get(key)
        return {v: k for k, v in table.items() if isinstance(v, int)} if isinstance(table, dict) else {}

    event_names, source_names = names_of("logEventTypes"), names_of("logSourceType")
    judgeable = bool(event_names) and bool(source_names)  # without both tables a source type or a sent byte cannot be recognised
    parent: dict[object, object] = {}

    def find(item: object) -> object:
        parent.setdefault(item, item)
        while parent[item] != item:
            parent[item] = parent[parent[item]]
            item = parent[item]
        return item

    events = [e for e in data.get("events", []) if isinstance(e, dict)] if isinstance(data.get("events"), list) else []
    for event in events:
        source = event.get("source") if isinstance(event.get("source"), dict) else {}
        params = event.get("params") if isinstance(event.get("params"), dict) else {}
        sid = plain(source.get("id"))
        find(sid)
        dependency = params.get("source_dependency")
        if isinstance(dependency, dict) and plain(dependency.get("id")) is not None:
            parent[find(sid)] = find(plain(dependency.get("id")))
    seen: list[tuple[object, str, str]] = []  # (source id, source type name, address)
    sent: dict[object, int] = {}
    errors: dict[object, int] = {}
    for event in events:
        source = event.get("source") if isinstance(event.get("source"), dict) else {}
        params = event.get("params") if isinstance(event.get("params"), dict) else {}
        sid = plain(source.get("id"))
        group = find(sid)
        if "BYTES_SENT" in event_names.get(plain(event.get("type")), ""):
            count = params.get("byte_count")
            sent[group] = sent.get(group, 0) + (count if isinstance(count, int) and count > 0 else 0)
        error = params.get("net_error")
        if isinstance(error, int) and error != 0 and group not in errors:
            errors[group] = error
        for address in address_values(params):
            if not address_allowed(address):
                kind = source_names.get(plain(source.get("type")), "") if judgeable else ""
                seen.append((sid, kind, address))
    problems: list[str] = []
    notes: list[str] = []
    for sid, kind, address in seen:
        group = find(sid)
        written = sent.get(group, 0)
        if kind in UDP_SOURCE_TYPES and written == 0:
            failure = f"; the connect failed with net error {errors[group]}" if group in errors else ""
            note = f"a UDP socket connected to {address} and sent no byte (a reachability probe{failure})"
            if note not in notes:
                notes.append(note)
        elif written > 0:
            problem = f"the web view sent {written} byte(s) to {address}"
            if problem not in problems:
                problems.append(problem)
        else:
            problem = f"the web view opened a connection to {address}"
            if problem not in problems:
                problems.append(problem)
    return problems, notes


def netlog_addresses(text: str) -> tuple[list[str], list[str]]:
    """`address_findings` of a log given as text (nothing when it is not a complete JSON document)."""
    document = parse_netlog(text)
    try:
        return address_findings(document) if document is not None else ([], [])
    except (TypeError, AttributeError, RecursionError):
        return ["the net log has a shape this check cannot read"], []


def netlog_findings(text: str | None) -> tuple[list[str], list[str]]:
    """`(problems, notes)` of a Chromium net log: it must be one complete JSON document that holds requests, every URL and
    looked-up host must be local, and no non-loopback peer address may have been connected to or sent data (a UDP probe
    without a byte is only a note).

    Absent (`None`), empty, truncated and damaged logs fail: no log means nothing was measured. URLs and hosts are read from
    the parsed JSON, so escapes (`\\u002f`) are decoded; when the document does not parse, the text is read with regular
    expressions only to name the hosts it holds."""
    if text is None:
        return ["no net log was written: nothing was measured"], []
    if not text.strip():
        return ["the net log is empty: nothing was measured"], []
    problems: list[str] = []
    notes: list[str] = []
    document = parse_netlog(text)
    if document is None:
        problems.append("the net log is truncated or damaged (it is not one complete JSON document): the end of the run is not covered")
        urls = [u.replace("\\/", "/") for u in re.findall(r'"url"\s*:\s*"([^"]*)"', text)]
        fields = re.findall(r'"host"\s*:\s*"([^"]+)"', text)
    else:
        urls = walk_values(document, frozenset({"url"}))
        fields = walk_values(document, frozenset({"host"}))
        try:
            address_problems, notes = address_findings(document)
            problems += address_problems
        except (TypeError, AttributeError, RecursionError):
            problems.append("the net log has a shape this check cannot read")
    hosts = {host_of(u) for u in urls} - {""}
    lookups = {host_from_field(m) for m in fields}
    for host in sorted((hosts | lookups) - {""}):
        if not host_allowed(host):
            problems.append(f"the web view contacted or looked up `{host}`")
    if not urls:
        problems.append("the net log holds no request: nothing was measured")
    return problems, notes


def netlog_problems(text: str | None) -> list[str]:
    """The problems of `netlog_findings`."""
    return netlog_findings(text)[0]


def parse_sums(text: str) -> dict[str, str]:
    """`SHA256SUMS` text -> `{name: hex}` (`<hex>  <name>` or `<hex> *<name>`); a malformed line is skipped."""
    found = {}
    for line in text.splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64}) [ *](.+)", line.rstrip("\r"))
        if match:
            found[match.group(2)] = match.group(1).lower()
    return found


def sha256_file(path: Path) -> str:
    """Hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def layout_problems(names: set[str], windows: bool) -> list[str]:
    """What an extracted archive lacks (names are relative to its top folder)."""
    suffix = ".exe" if windows else ""
    wanted = (f"whosmailing{suffix}", f"whosmailing-app{suffix}", *REQUIRED_FILES)
    return [f"the archive has no {name}" for name in wanted if name not in names]


def sums_problems(folder: Path) -> list[str]:
    """Every line of the folder's `SHA256SUMS` must match its file, and every other file must be listed (I48)."""
    sums_path = folder / "SHA256SUMS"
    if not sums_path.is_file():
        return ["SHA256SUMS is missing"]
    listed = parse_sums(sums_path.read_text(encoding="utf-8"))
    problems = []
    for name, digest in listed.items():
        path = folder / name
        if not path.is_file():
            problems.append(f"SHA256SUMS names {name}, which is not in the archive")
        elif sha256_file(path) != digest:
            problems.append(f"{name} does not match its checksum")
    on_disk = {p.name for p in folder.iterdir() if p.is_file() and p.name != "SHA256SUMS"}
    problems += [f"{name} is not covered by SHA256SUMS" for name in sorted(on_disk - set(listed))]
    return problems


def version_problems(output: str, version: str) -> list[str]:
    """What `whosmailing --version` must say: the version and the license (the longer text waits on the CLI stream)."""
    problems = []
    if version not in output:
        problems.append(f"`--version` does not print {version}")
    if "AGPL" not in output:
        problems.append("`--version` does not name the license (AGPL-3.0)")
    return problems


def sentinel_problems(before: dict[Path, str], after: dict[Path, str]) -> list[str]:
    """Files that disappeared or changed between two `{path: sha256}` snapshots (I50)."""
    problems = []
    for path, digest in before.items():
        if path not in after:
            problems.append(f"{path.name} was deleted")
        elif after[path] != digest:
            problems.append(f"{path.name} was changed")
    return problems


INSTALL_TEXT_FILES = dist.INSTALL_TEXT_FILES  # the one list lives in dist.py
STORE_MARKER = "store-package"  # what makes the app of an MSIX layout the Store version (spec 10 section 2.3)
STORE_FOLDER = "WhosMailingStore"


def install_file_problems(install: Path) -> list[str]:
    """After an install: each file of the closed list sits at the root of the install folder and is not empty (I48), and the
    folder holds nothing else than those of the closed list, one executable and the uninstaller (spec 08 5.3)."""
    problems = []
    for path in sorted(install.rglob("*")) if install.is_dir() else []:
        if path.is_file() and path.parent != install or path.is_file() and path.name not in INSTALL_TEXT_FILES:
            if not (path.parent == install and path.suffix.lower() == ".exe"):
                problems.append(f"unexpected file in the install folder: {path.relative_to(install).as_posix()}")
    for name in INSTALL_TEXT_FILES:
        path = install / name
        if not path.is_file():
            problems.append(f"the install folder lacks {name}")
        elif path.stat().st_size == 0:
            problems.append(f"{name} in the install folder is empty")
    return problems


def install_leftovers(folder: Path) -> list[str]:
    """What an uninstalled folder still holds, other than the uninstaller NSIS cannot delete while it runs."""
    if not folder.exists():
        return []
    return [str(p.relative_to(folder)) for p in sorted(folder.rglob("*")) if p.name.lower() != "uninstall.exe"]


# --- running (not unit-tested: they start programs) ------------------------------------------------------------


def snapshot_connections() -> list[Connection]:
    """All TCP sockets of this machine with their owners."""
    if os.name == "nt":
        done = subprocess.run(["netstat", "-ano"], capture_output=True, check=False)
        return parse_netstat(done.stdout.decode("utf-8", "replace"))
    if shutil.which("ss") is None:
        raise OSError("neither netstat nor ss is available")
    done = subprocess.run(["ss", "-tnpH"], capture_output=True, check=False)
    return parse_ss(done.stdout.decode("utf-8", "replace"))


def process_pairs() -> list[tuple[int, int]]:
    """`(pid, parent pid)` of every process."""
    if os.name == "nt":
        script = "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId | ConvertTo-Json -Compress"
        done = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, check=False)
        return parse_process_json(done.stdout.decode("utf-8", "replace"))
    done = subprocess.run(["ps", "-eo", "pid=,ppid="], capture_output=True, check=False)
    pairs = []
    for line in done.stdout.decode("utf-8", "replace").splitlines():
        words = line.split()
        if len(words) == 2 and all(w.isdigit() for w in words):
            pairs.append((int(words[0]), int(words[1])))
    return pairs


def process_table() -> list[Proc]:
    """Every process with its name and command line (Windows through CIM, elsewhere through `ps`)."""
    if os.name == "nt":
        script = "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,CommandLine | ConvertTo-Json -Compress"
        done = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, check=False)
        return parse_process_table_json(done.stdout.decode("utf-8", "replace"))
    done = subprocess.run(["ps", "-eo", "pid=,ppid=,comm=,args="], capture_output=True, check=False)
    table = []
    for line in done.stdout.decode("utf-8", "replace").splitlines():
        words = line.split(None, 3)
        if len(words) >= 3 and words[0].isdigit() and words[1].isdigit():
            table.append(Proc(int(words[0]), int(words[1]), words[2].lower(), words[3] if len(words) > 3 else ""))
    return table


def close_politely(process: subprocess.Popen) -> None:
    """Asks a Windows app to close (`taskkill` without `/F`) so that the web view flushes its log; waits, then the caller kills."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(process.pid)], capture_output=True, check=False)
    else:
        process.terminate()
    try:
        process.wait(timeout=CLOSE_WAIT_SECONDS)
    except subprocess.TimeoutExpired:
        pass


def alive_of(watched: dict[int, str]) -> list[int]:
    """The pids of `watched` (pid -> image name) that still run under the same name."""
    return [p.pid for p in process_table() if watched.get(p.pid) == p.name]


def wait_for_exit(watched: dict[int, str], bound: float = float(WEBVIEW_EXIT_SECONDS)) -> int:
    """Waits until none of `watched` runs, at most `bound` seconds; the survivors are then stopped. Returns how many survived."""
    if not watched:
        return 0
    deadline = time.monotonic() + bound
    left = alive_of(watched)
    while left and time.monotonic() < deadline:
        time.sleep(POLL_SECONDS)
        left = alive_of(watched)
    for pid in left:
        subprocess.run(["taskkill", "/PID", str(pid), "/F"] if os.name == "nt" else ["kill", "-9", str(pid)], capture_output=True, check=False)
    return len(left)


def kill_tree(process: subprocess.Popen) -> None:
    """Stops a process and its children."""
    if process.poll() is not None:
        return
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"], capture_output=True, check=False)
    else:
        process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()


def isolated_env(home: Path, database: Path) -> dict[str, str]:
    """An environment in which every per-user folder, the web view profile included, lives under `home` and the database is `database`."""
    env = dict(os.environ)
    for key in ("WHOSMAILING_GOOGLE_CLIENT_ID", "WHOSMAILING_GOOGLE_CLIENT_SECRET", "WHOSMAILING_DB", "WHOSMAILING_REPOSITORY_URL"):
        env.pop(key, None)
    roaming, local = home / "Roaming", home / "Local"
    for folder in (roaming, local, home / "config", home / "data"):
        folder.mkdir(parents=True, exist_ok=True)
    env.update(
        {
            "APPDATA": str(roaming),
            "LOCALAPPDATA": str(local),
            "USERPROFILE": str(home),
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / "config"),
            "XDG_DATA_HOME": str(home / "data"),
            "WHOSMAILING_DB": str(database),
            # Tauri uses the known-folder API, which ignores a redirected LOCALAPPDATA: pin the web view profile itself.
            "WEBVIEW2_USER_DATA_FOLDER": str(home / "webview2"),
        }
    )
    return env


def run_cli(exe: Path, args: list[str], env: dict[str, str]) -> tuple[int, str, list[Connection]]:
    """Runs the CLI to its end; polls the sockets while it runs. Returns (exit code, output, connections seen leaving)."""
    process = subprocess.Popen([str(exe), *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env)
    seen: list[Connection] = []
    while process.poll() is None:
        seen += leaving(snapshot_connections(), {process.pid})
        time.sleep(0.2)
    output = (process.stdout.read() if process.stdout else b"").decode("utf-8", "replace")
    return process.returncode, output, seen


@dataclass
class Watch:
    """What `watch_app` saw."""

    alive: bool
    leaving: list[Connection]
    local: list[Connection]
    pids: set[int]
    webviews: list[Proc]
    netlog: str | None
    lingering: int = 0  # web view processes of this run still alive WEBVIEW_EXIT_SECONDS after the app closed


def watch_app(exe: Path, env: dict[str, str], seconds: float, netlog: Path | None = None) -> Watch:
    """Starts the app and watches its sockets for `seconds`; with `netlog` (Windows), the web view also writes its net log
    there and the app is closed politely at the end so that the log is flushed."""
    env = dict(env)
    if netlog is not None:
        existing = env.get("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "")
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f'{existing} {NETLOG_FLAG}="{netlog}"'.strip()
    process = subprocess.Popen([str(exe)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    leaving_seen: list[Connection] = []
    local_seen: list[Connection] = []
    pids_seen: set[int] = {process.pid}
    webviews: dict[int, Proc] = {}
    deadline = time.monotonic() + seconds
    log: str | None = None
    try:
        while time.monotonic() < deadline and process.poll() is None:
            time.sleep(POLL_SECONDS)
            table = process_table()
            pids = descendants([(p.pid, p.parent) for p in table], process.pid)
            pids_seen |= pids
            for proc in webview_processes(table, pids):
                webviews[proc.pid] = proc
            sockets = snapshot_connections()
            leaving_seen += leaving(sockets, pids)
            local_seen += loopback_only(sockets, pids)
        alive = process.poll() is None
        if netlog is not None:
            close_politely(process)
    finally:
        kill_tree(process)
    lingering = 0
    if netlog is not None:
        # The browser process writes the end of the log after the app has gone: wait for the processes this run started.
        lingering = wait_for_exit({p.pid: p.name for p in webviews.values()})
        if netlog.is_file():
            log = netlog.read_text(encoding="utf-8", errors="replace")
    return Watch(alive, leaving_seen, local_seen, pids_seen, list(webviews.values()), log, lingering)


def watch_problems(watch: Watch, use_netlog: bool, label: str) -> list[str]:
    """The failures of one `watch_app` run (`label` is `the app` or `the installed app`)."""
    problems = []
    if not watch.alive:
        problems.append(f"{label} exited before the end of the run")
    problems += [f"{label} (or a child) held a connection to {c.remote} in state {c.state} (pid {c.pid})" for c in watch.leaving]
    if not watch.webviews:
        problems.append("the web view's processes were never seen among the app's children: nothing was watched")
    if use_netlog:
        problems += browser_args_problems(watch.webviews)
        if watch.lingering:
            problems.append(f"{watch.lingering} web view process(es) of this run were still running {WEBVIEW_EXIT_SECONDS} s after the app closed: the end of the log may be missing")
        problems += netlog_problems(watch.netlog)
    return problems


def newest_archive() -> Path | None:
    """The newest `WhosMailing-*.zip` or `.tar.gz` of `dist/`."""
    found = sorted((ROOT / "dist").glob("WhosMailing-*.zip")) + sorted((ROOT / "dist").glob("WhosMailing-*.tar.gz"))
    return found[-1] if found else None


def extract(archive: Path, target: Path) -> Path:
    """Extracts the archive and returns its single top folder."""
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as handle:
            handle.extractall(target)
    else:
        with tarfile.open(archive) as handle:
            if hasattr(tarfile, "data_filter"):
                handle.extractall(target, filter="data")
            else:  # Python before 3.12 has no extraction filter: refuse any member that leaves the folder
                for member in handle.getmembers():
                    if member.name.startswith(("/", "..")) or ".." in Path(member.name).parts:
                        raise OSError("the archive holds a path outside its folder")
                handle.extractall(target)
    tops = [p for p in target.iterdir() if p.is_dir()]
    return tops[0] if len(tops) == 1 else target


def check_archive(archive: Path, seconds: float, report: list[str], tmp: Path) -> tuple[list[str], Path | None]:
    """The archive checks, all inside `tmp`. Returns (problems, the folder holding the extracted files)."""
    problems: list[str] = []
    windows = os.name == "nt"
    suffix = ".exe" if windows else ""
    folder = extract(archive, tmp / "extract")
    names = {p.name for p in folder.iterdir() if p.is_file()}
    problems += layout_problems(names, windows)
    problems += sums_problems(folder)
    notices = folder / "THIRD-PARTY-NOTICES.md"
    if notices.is_file():
        text = notices.read_text(encoding="utf-8", errors="replace")
        problems += [f"THIRD-PARTY-NOTICES.md lacks the {spdx} notice" for spdx in gen_notices.missing_required(text)]
    if problems:
        return problems, folder
    home = tmp / "home"
    database = home / "data" / "smoke.db"
    env = isolated_env(home, database)
    cli = folder / f"whosmailing{suffix}"
    started = time.perf_counter()
    done = subprocess.run([str(cli), "--version"], capture_output=True, env=env, check=False)
    first_ms = (time.perf_counter() - started) * 1000
    best = first_ms
    for _ in range(4):
        started = time.perf_counter()
        subprocess.run([str(cli), "--version"], capture_output=True, env=env, check=False)
        best = min(best, (time.perf_counter() - started) * 1000)
    version_out = done.stdout.decode("utf-8", "replace")
    report.append(f"--version: {best:.0f} ms (target {VERSION_GATE_MS} ms)")
    if done.returncode != 0:
        problems.append("`whosmailing --version` failed")
    expected = re.search(r"WhosMailing-(\d+\.\d+\.\d+)", archive.name)
    if expected:
        problems += version_problems(version_out, expected.group(1))
    if best > VERSION_GATE_MS:
        report.append(f"warning: --version took {best:.0f} ms, over the {VERSION_GATE_MS} ms target")
    for args in (["demo", "generate", "--db", str(database), "--count", DEMO_COUNT], ["query", "--demo", DEMO_COUNT, "--limit", "2"], ["query", "--db", str(database), "--limit", "2"]):
        code, output, seen = run_cli(cli, args, env)
        if code != 0:
            problems.append(f"`whosmailing {args[0]}` exited with {code}")
        problems += [f"the CLI held a connection to {c.remote} ({args[0]})" for c in seen]
    if problems:
        return problems, folder
    before = {database: sha256_file(database)}
    use_netlog = windows
    watch = watch_app(folder / f"whosmailing-app{suffix}", env, seconds, home / "net.json" if use_netlog else None)
    report += [f"net log note: {note}" for note in netlog_findings(watch.netlog)[1]] if use_netlog else []
    report.append(f"app: {seconds:.0f} s, {len(watch.pids)} process(es), {len(watch.webviews)} web view process(es), {len(watch.local)} loopback socket sighting(s)")
    problems += watch_problems(watch, use_netlog, "the app")
    problems += sentinel_problems(before, {database: sha256_file(database)})
    return problems, folder


# --- the MSIX layout (spec 10 section 2.5) ------------------------------------------------------------------------


def msix_layout_problems(layout: Path) -> list[str]:
    """What a layout lacks, and every executable it holds besides the app's (I83)."""
    wanted = ("AppxManifest.xml", f"{dist.APP_NAME}.exe", STORE_MARKER, *INSTALL_TEXT_FILES)
    problems = [f"the layout has no {name}" for name in wanted if not (layout / name).is_file()]
    for path in sorted(layout.rglob("*.exe")):
        if path.relative_to(layout).as_posix() != f"{dist.APP_NAME}.exe":
            problems.append(f"the layout holds another executable: {path.relative_to(layout).as_posix()}")
    return problems


def layout_env(home: Path) -> dict[str, str]:
    """`isolated_env` for the Store variant: the profile has the `AppData` folders Windows insists on, and no database."""
    env = isolated_env(home, home / "data" / "unused.db")
    del env["WHOSMAILING_DB"]
    roaming, local = home / "AppData" / "Roaming", home / "AppData" / "Local"
    for folder in (roaming, local):
        folder.mkdir(parents=True, exist_ok=True)
    env.update({"APPDATA": str(roaming), "LOCALAPPDATA": str(local), "WHOSMAILING_DEMO_COUNT": DEMO_COUNT})
    return env


KNOWN_FOLDERS_CHILD = """import ctypes, uuid
for folder in ("{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}", "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}"):
    out = ctypes.c_wchar_p()
    raw = ctypes.create_string_buffer(uuid.UUID(folder).bytes_le, 16)
    ok = ctypes.windll.shell32.SHGetKnownFolderPath(raw, 0, None, ctypes.byref(out)) == 0
    print(out.value if ok else "")
"""


def known_folders_under(home: Path, env: dict[str, str]) -> bool:
    """Whether a process with `env` gets both AppData folders from Windows inside `home`."""
    done = subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", KNOWN_FOLDERS_CHILD], capture_output=True, env=env, check=False)
    found = done.stdout.decode("utf-8", "replace").split("\n")
    inside = os.path.normcase(str(home)) + os.sep
    return done.returncode == 0 and len(found) >= 2 and all(os.path.normcase(line.strip()).startswith(inside) for line in found[:2])


def real_store_folders() -> list[Path]:
    """Where the Store names would be in the user's own profile (only ever looked at)."""
    return [Path(os.environ[name], STORE_FOLDER) for name in ("APPDATA", "LOCALAPPDATA") if os.environ.get(name)]


def check_layout(layout: Path, seconds: float, report: list[str], tmp: Path) -> list[str] | None:
    """Runs the layout's app with its folders inside `tmp` and applies the connection and net-log rules (I58).

    `None` when the folders cannot be moved: the app is then not started."""
    problems = msix_layout_problems(layout)
    if problems:
        return problems
    home = tmp / "home"
    env = layout_env(home)
    if not known_folders_under(home, env):
        return None
    # The Store version refuses this variable. It is not needed: its web view folder is under the redirected profile.
    env.pop("WEBVIEW2_USER_DATA_FOLDER", None)
    existing = [folder for folder in real_store_folders() if folder.exists()]
    watch = watch_app(layout / f"{dist.APP_NAME}.exe", env, seconds, home / "net.json")
    report += [f"net log note: {note}" for note in netlog_findings(watch.netlog)[1]]
    report.append(f"layout app: {seconds:.0f} s, {len(watch.pids)} process(es), {len(watch.webviews)} web view process(es), {len(watch.local)} loopback socket sighting(s)")
    if seconds < NETLOG_SECONDS:
        report.append(f"warning: under {NETLOG_SECONDS} s, this run is not the network proof")
    problems += watch_problems(watch, True, "the app of the layout")
    problems += [f"the run created a {STORE_FOLDER} folder in the real profile" for folder in real_store_folders() if folder.exists() and folder not in existing]
    if not (home / "AppData" / "Local" / STORE_FOLDER).is_dir():
        problems.append("the app did not make its Store folder: it did not run as the Store version")
    if (home / "AppData" / "Local" / "local.whosmailing.desktop").exists():
        problems.append("the app used the direct version's web view folder")
    return problems


def layout_main(layout: Path, seconds: float) -> int:
    """`--layout`: exit 0 passed, 1 failed, 2 the check cannot run here."""
    if os.name != "nt" or not layout.is_dir():
        print("smoke_dist: --layout needs Windows and a layout folder", file=sys.stderr)
        return 2
    report: list[str] = []
    scratch = Path(tempfile.mkdtemp(prefix="whosmailing-smoke-")).resolve()
    try:
        problems = check_layout(layout.resolve(), seconds, report, scratch)
    except OSError as error:
        print(f"smoke_dist: the environment cannot run the check ({error.__class__.__name__})", file=sys.stderr)
        return 2
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    if problems is None:
        print("smoke_dist: NOT RUN: Windows did not move the AppData folders into the temporary profile", file=sys.stderr)
        return 2
    for line in report:
        print(f"smoke_dist: {line}")
    for problem in problems:
        print(f"smoke_dist: FAILED: {problem}")
    if not problems:
        print("smoke_dist: the layout passed")
    return 1 if problems else 0


# --- the installer's registry footprint (spec 08 I50, S8-6) -------------------------------------------------------
#
# Written by Tauri's generated NSIS script (`installer.nsi`, currentUser mode), read from the file the bundler generated:
#   HKCU\Software\<manufacturer>\<product>            default value = the install folder; `Installer Language`
#   HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<product>   DisplayName, DisplayVersion, Publisher,
#       InstallLocation, UninstallString, MainBinaryName, NoModify, NoRepair, EstimatedSize, DisplayIcon
#   HKCU\Software\Microsoft\Windows\CurrentVersion\Run\<product>   only when the app is set to start with Windows (never here)
# The uninstaller always deletes the Uninstall key and the Run value. It deletes the first key only when the user-data box
# is ticked (`/DELETEAPPDATA` on the command line of a silent uninstall); unticked, that key stays and keeps pointing at the
# deleted folder, which the next real install would propose as its location. This check therefore removes that one key
# itself, and only when its value is the temporary folder of this run.

UNINSTALL_ROOT = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
TAURI_CONF = ROOT / "app" / "src-tauri" / "tauri.conf.json"


@dataclass(frozen=True)
class InstallNames:
    """Names the generated installer uses: read from `tauri.conf.json`, not written down here."""

    product: str
    manufacturer: str
    identifier: str

    @property
    def manu_key(self) -> str:
        return f"Software\\{self.manufacturer}\\{self.product}"

    @property
    def manu_parent(self) -> str:
        return f"Software\\{self.manufacturer}"

    @property
    def uninstall_key(self) -> str:
        return f"{UNINSTALL_ROOT}\\{self.product}"


def install_names() -> InstallNames:
    """Product, publisher and identifier from the versioned Tauri configuration."""
    config = json.loads(TAURI_CONF.read_text(encoding="utf-8"))
    product = str(config.get("productName") or "")
    publisher = str(config.get("bundle", {}).get("publisher") or product)
    return InstallNames(product, publisher, str(config.get("identifier") or ""))


class WinRegistry:
    """The few registry reads and deletes the installer check needs (Windows, HKCU and a read of HKLM)."""

    def __init__(self) -> None:
        import winreg

        self._w = winreg

    def exists(self, hive: str, path: str) -> bool:
        try:
            with self._w.OpenKey(getattr(self._w, hive), path):
                return True
        except OSError:
            return False

    def default_value(self, path: str) -> str | None:
        try:
            with self._w.OpenKey(self._w.HKEY_CURRENT_USER, path) as key:
                return str(self._w.QueryValueEx(key, "")[0])
        except OSError:
            return None

    def value(self, path: str, name: str) -> str | None:
        try:
            with self._w.OpenKey(self._w.HKEY_CURRENT_USER, path) as key:
                return str(self._w.QueryValueEx(key, name)[0])
        except OSError:
            return None

    def delete_key(self, path: str) -> bool:
        """Deletes an HKCU key that has no subkey; returns whether it is gone."""
        try:
            self._w.DeleteKey(self._w.HKEY_CURRENT_USER, path)
            return True
        except FileNotFoundError:
            return True
        except OSError:
            return False


def installed_marks(registry, names: InstallNames) -> list[str]:
    """What says that this product is already installed for this machine or user (names of the keys, no value)."""
    marks = []
    for hive in ("HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE"):
        for label, path in (("registration", names.manu_key), ("uninstall entry", names.uninstall_key)):
            if registry.exists(hive, path):
                marks.append(f"{hive} {label}")
    return marks


def same_folder(a: str | None, b: Path) -> bool:
    """Whether a registry value names the folder `b` (quotes, slashes and case ignored)."""
    if not a:
        return False
    return os.path.normcase(os.path.normpath(a.strip().strip('"'))) == os.path.normcase(os.path.normpath(str(b)))


def registry_cleanup(registry, names: InstallNames, install: Path, parent_existed: bool) -> list[str]:
    """Deletes the keys that this run created and that still point at its temporary folder; returns what it could not delete.

    A key is touched only when its value names `install`. The parent `Software\\<manufacturer>` goes only when it did not
    exist before the run and is empty now."""
    left = []
    if same_folder(registry.default_value(names.manu_key), install) and not registry.delete_key(names.manu_key):
        left.append("the registration key")
    if same_folder(registry.value(names.uninstall_key, "InstallLocation"), install) and not registry.delete_key(names.uninstall_key):
        left.append("the uninstall entry")
    if not parent_existed and registry.exists("HKEY_CURRENT_USER", names.manu_parent):
        registry.delete_key(names.manu_parent)  # refused by Windows while it has subkeys: then it was not ours alone
    return left


FOLDERID_DESKTOP = "{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}"
FOLDERID_PROGRAMS = "{A77F5D77-2E2B-44C3-A6A2-ABA601054A51}"  # the per-user Start Menu\\Programs folder


def known_folder(folder_id: str) -> Path | None:
    """A Windows known folder (`SHGetKnownFolderPath`), which follows a redirection to OneDrive that an environment
    variable does not show; `None` when Windows does not answer."""
    if os.name != "nt":
        return None
    import ctypes
    import uuid
    from ctypes import wintypes

    class Guid(ctypes.Structure):
        _fields_ = [("a", wintypes.DWORD), ("b", wintypes.WORD), ("c", wintypes.WORD), ("d", ctypes.c_ubyte * 8)]

    raw = uuid.UUID(folder_id)
    guid = Guid(raw.time_low, raw.time_mid, raw.time_hi_version, (ctypes.c_ubyte * 8)(*raw.bytes[8:]))
    out = ctypes.c_wchar_p()
    if ctypes.windll.shell32.SHGetKnownFolderPath(ctypes.byref(guid), 0, None, ctypes.byref(out)) != 0:  # type: ignore[attr-defined]
        return None
    try:
        return Path(out.value) if out.value else None
    finally:
        ctypes.windll.ole32.CoTaskMemFree(out)  # type: ignore[attr-defined]


def shortcut_paths(names: InstallNames, desktop: Path | None, programs: Path | None) -> list[Path]:
    """Where the generated installer puts its shortcut: the Desktop, the Start Menu, or a folder of the Start Menu."""
    link = f"{names.product}.lnk"
    found = []
    if desktop is not None:
        found.append(desktop / link)
    if programs is not None:
        found += [programs / link, programs / names.product / link]
    return found


def refusal_reasons(registry, names: InstallNames, shortcuts: list[Path]) -> list[str]:
    """Why the installer check must not start: a registered install, or a shortcut of the user's that the install would overwrite
    and the uninstall would delete. Names of the marks only, no path."""
    reasons = installed_marks(registry, names)
    reasons += [f"a shortcut named {path.name} exists in a Desktop or Start Menu folder" for path in shortcuts if path.exists()]
    return reasons


def real_profile_folders(identifier: str) -> list[Path]:
    """The folders the ticked box of the uninstaller deletes, in the user's real profile (NSIS asks Windows for the known
    folders, which an environment variable cannot redirect). Only their existence is looked at."""
    found = []
    for variable in ("APPDATA", "LOCALAPPDATA"):
        base = os.environ.get(variable)
        if base and identifier:
            found.append(Path(base) / identifier)
    return found


# --- the ticked box: folders of the real profile, handled by a child that Windows does not redirect ---------------

PROFILE_MARKER = "smoke-marker.txt"
# Reads SMOKE_ACTION (state, make, drop), SMOKE_ID, SMOKE_TOKEN and, in the tests only, SMOKE_BASES (folders separated by
# `|`, instead of the two known folders). `make` creates nothing when one folder exists; `drop` removes only a folder that
# holds nothing but the marker with this run's token. Every action answers with the state of both folders.
PROFILE_SCRIPT = r"""
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
$marker = 'smoke-marker.txt'
if ($env:SMOKE_BASES) { $bases = $env:SMOKE_BASES.Split('|') }
else { $bases = @([Environment]::GetFolderPath('ApplicationData'), [Environment]::GetFolderPath('LocalApplicationData')) }
if ($env:SMOKE_ID -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$') { exit 2 }
$paths = @($bases | ForEach-Object { if (-not $_) { exit 2 }; Join-Path $_ $env:SMOKE_ID })
function Names($p) { @(Get-ChildItem -LiteralPath $p -Recurse -Force -Name) }
if ($env:SMOKE_ACTION -eq 'make') {
  foreach ($p in $paths) { if (Test-Path -LiteralPath $p) { exit 3 } }
  foreach ($p in $paths) {
    New-Item -ItemType Directory -Path $p | Out-Null
    [IO.File]::WriteAllText((Join-Path $p $marker), $env:SMOKE_TOKEN)
  }
}
if ($env:SMOKE_ACTION -eq 'drop') {
  foreach ($p in $paths) {
    if (-not (Test-Path -LiteralPath $p -PathType Container)) { continue }
    $names = @(Names $p)
    $file = Join-Path $p $marker
    if ($names.Count -eq 1 -and $names[0] -eq $marker -and (Test-Path -LiteralPath $file -PathType Leaf) -and [IO.File]::ReadAllText($file) -ceq $env:SMOKE_TOKEN) {
      Remove-Item -LiteralPath $file -Force
      Remove-Item -LiteralPath $p -Force
    }
  }
}
$folders = @($paths | ForEach-Object { @{ path = $_; exists = [bool](Test-Path -LiteralPath $_) } })
ConvertTo-Json -Compress -Depth 4 @{ folders = $folders }
"""


def parse_profile_answer(text: str) -> dict[str, bool] | None:
    """`{folder: exists}` from the answer of `PROFILE_SCRIPT`; `None` for anything else, fewer than two folders included."""
    try:
        folders = json.loads(text)["folders"]
        found = {entry["path"]: entry["exists"] for entry in folders}
    except (ValueError, KeyError, TypeError):
        return None
    if len(found) != 2 or not all(isinstance(path, str) and isinstance(exists, bool) for path, exists in found.items()):
        return None
    return found


def profile_child(action: str, identifier: str, token: str, bases: list[Path] | None = None) -> dict[str, bool] | None:
    """Runs `PROFILE_SCRIPT` in Windows PowerShell; `None` when it did not do the action. `bases` is for the tests."""
    powershell = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "WindowsPowerShell" / "v1.0" / "powershell.exe"
    env = {k: v for k, v in os.environ.items() if k.upper() not in ("PSMODULEPATH", "SMOKE_BASES")}
    env.update({"SMOKE_ACTION": action, "SMOKE_ID": identifier, "SMOKE_TOKEN": token})
    if bases is not None:
        env["SMOKE_BASES"] = "|".join(str(base) for base in bases)
    encoded = base64.b64encode(PROFILE_SCRIPT.encode("utf-16-le")).decode("ascii")
    try:
        done = subprocess.run([str(powershell), "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded], capture_output=True, env=env, check=False, timeout=120)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return parse_profile_answer(done.stdout.decode("utf-8", errors="replace")) if done.returncode == 0 else None


def package_views(identifier: str) -> list[Path]:
    """Where a packaged (Store) program's redirected `identifier` folders would be: every package's `LocalCache`."""
    local = os.environ.get("LOCALAPPDATA")
    if not local or not identifier:
        return []
    return [found for kind in ("Roaming", "Local") for found in (Path(local) / "Packages").glob(f"*/LocalCache/{kind}/{identifier}")]


def child_is_not_redirected(child, views) -> bool:
    """Proof that what `child` creates is the real profile: a folder of a random name, made by it, that it sees and that no
    package folder holds. The probe is removed, and seen removed, before the answer."""
    probe, token = f"whosmailing-smoke-probe-{uuid.uuid4().hex}", uuid.uuid4().hex
    made = child("make", probe, token)
    proven = made is not None and all(made.values()) and not views(probe)
    dropped = child("drop", probe, token)
    return proven and dropped is not None and not any(dropped.values())


def ticked_round(identifier: str, cycle, report: list[str], child=profile_child, views=package_views, own=None) -> list[str]:
    """The uninstall with the user-data box ticked: marker folders in the real profile, `cycle()` (install and uninstall),
    then the folders must be gone. Returns the problems; when the check cannot be trusted, adds `NOT RUN: ...` to
    `report` and runs nothing."""
    own = real_profile_folders if own is None else own
    skipped = "NOT RUN: the ticked-box uninstall: "
    if not child_is_not_redirected(child, views):
        report.append(skipped + "no PowerShell child could be proven to see the real profile (a Microsoft Store Python redirects what it creates)")
        return []
    real = child("state", identifier, "")
    if real is None:
        report.append(skipped + "the real profile of this user could not be looked at")
        return []
    if any(real.values()) or any(path.exists() for path in own(identifier)) or views(identifier):
        report.append(skipped + "the profile folder it would delete already exists for this user (real profile or redirected view) and is not touched")
        return []
    token = uuid.uuid4().hex
    try:
        made = child("make", identifier, token)
        if made is None or not all(made.values()) or views(identifier):
            report.append(skipped + "the marker folders could not be made in the real profile")
            return []
        problems = cycle()
        after = child("state", identifier, "")
        if after is None:
            problems.append("the ticked uninstall: could not check that the web view profile folders are gone")
        elif any(after.values()):
            problems.append("the ticked uninstall left the web view profile folder in place")
        return problems
    finally:
        child("drop", identifier, token)  # only a folder that still holds nothing but this run's marker


def install_round(setup: Path, install: Path) -> int:
    """Silent per-user install into `install`; returns the exit code of the setup."""
    return subprocess.run([str(setup), "/S", f"/D={install}"], check=False, timeout=300).returncode


def uninstall_round(install: Path, ticked: bool) -> tuple[int, str]:
    """Runs the generated uninstaller silently. The box of the interactive uninstaller cannot be ticked from here, but the
    script reads `/DELETEAPPDATA` on the command line of a silent run into the same state, so that is what a ticked run is."""
    uninstaller = next((p for p in install.glob("*") if p.name.lower().startswith("uninstall") and p.suffix.lower() == ".exe"), None)
    if uninstaller is None:
        return -1, "the install folder holds no uninstaller"
    arguments = ["/S", *(["/DELETEAPPDATA"] if ticked else []), f"_?={install}"]
    done = subprocess.run([str(uninstaller), *arguments], check=False, timeout=300)
    uninstaller.unlink(missing_ok=True)
    return done.returncode, ""


def check_installer(setup: Path, folder: Path, report: list[str], tmp: Path, seconds: float = float(NETLOG_SECONDS)) -> list[str]:
    """Install, run, uninstall with the user-data box unticked, then install and uninstall again with it ticked (I50).

    UNVERIFIED until it has run once. Refuses to start when WhosMailing is already registered for this machine or user.
    `folder` is an extracted archive (its CLI makes the data). What was and was not exercised goes into `report`."""
    if os.name != "nt":
        return ["the installer check runs on Windows only"]
    names = install_names()
    registry = WinRegistry()
    shortcuts = shortcut_paths(names, known_folder(FOLDERID_DESKTOP), known_folder(FOLDERID_PROGRAMS))
    reasons = refusal_reasons(registry, names, shortcuts)
    if reasons:
        return ["WhosMailing is already installed or has a shortcut of the user's (" + ", ".join(reasons) + "): the installer check was not run and nothing was changed; uninstall it and remove the shortcut first"]
    parent_existed = registry.exists("HKEY_CURRENT_USER", names.manu_parent)
    problems: list[str] = []
    install = tmp / "app"
    home = tmp / "home"
    database = home / "data" / "installed.db"
    env = isolated_env(home, database)
    cli = folder / ("whosmailing.exe" if os.name == "nt" else "whosmailing")
    done = subprocess.run([str(cli), "demo", "generate", "--db", str(database), "--count", DEMO_COUNT], capture_output=True, env=env, check=False)
    if done.returncode != 0:
        return ["the data for the installer check could not be made"]
    # Stand-ins for what the uninstaller must never touch: the database, a client file and a stored-sign-in marker.
    stand_ins = {
        home / "data" / "sentinel.txt": b"WhosMailing installer smoke: this file must survive the uninstall\n",
        home / "config" / "client-stand-in.json": b"stand-in for the OAuth client file\n",
        home / "data" / "credential-stand-in.txt": b"stand-in for the stored sign-in\n",
    }
    for path, data in stand_ins.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    before = {database: sha256_file(database), **{p: sha256_file(p) for p in stand_ins}}
    needles = dist.builder_needles()
    try:
        problems += install_cycle(setup, install, env, home, before, report, seconds, ticked=False, run_app=True, registry=registry, names=names, needles=needles, shortcuts=shortcuts)
        ticked = lambda: install_cycle(setup, install, env, home, before, report, seconds, ticked=True, run_app=False, registry=registry, names=names, needles=needles, shortcuts=shortcuts)
        problems += ticked_round(names.identifier, ticked, report)
    finally:
        for link in shortcuts:  # none existed when the run started, so one that is here was made by this run
            if link.is_file():
                link.unlink(missing_ok=True)
        left = registry_cleanup(registry, names, install, parent_existed)
        if left:
            problems.append("could not remove " + " and ".join(left) + " that this run created: delete them by hand")
    return problems


def install_cycle(setup: Path, install: Path, env: dict[str, str], home: Path, before: dict[Path, str], report: list[str], seconds: float, ticked: bool, run_app: bool, registry, names: InstallNames, needles: list[bytes], shortcuts: list[Path]) -> list[str]:
    """One install, optional run of the installed app, one uninstall, then the checks that follow every uninstall."""
    label = "ticked" if ticked else "unticked"
    problems: list[str] = []
    started = time.perf_counter()
    code = install_round(setup, install)
    report.append(f"install ({label} case): {time.perf_counter() - started:.1f} s")
    if code != 0:
        return ["the silent install failed"]
    problems += install_file_problems(install)
    # The installed files are the one place where the compressed payload of the installer can be read.
    problems += [f"installed files: {finding}" for finding in dist.leak_problems(install, needles)]
    if not registry.exists("HKEY_CURRENT_USER", names.uninstall_key):
        problems.append("the installer wrote no uninstall entry")
    if run_app:
        installed = [p for p in install.rglob("*.exe") if "uninstall" not in p.name.lower()]
        if not installed:
            problems.append("the install folder holds no executable")
        else:
            use_netlog = os.name == "nt"
            watch = watch_app(installed[0], env, seconds, home / "net.json" if use_netlog else None)
            report.append(f"installed app: {seconds:.0f} s, {len(watch.pids)} process(es), {len(watch.webviews)} web view process(es)")
            report += [f"net log note: {note}" for note in netlog_findings(watch.netlog)[1]] if use_netlog else []
            problems += watch_problems(watch, use_netlog, "the installed app")
    started = time.perf_counter()
    code, why = uninstall_round(install, ticked)
    if why:
        problems.append(why)
    report.append(f"uninstall ({label} case): {time.perf_counter() - started:.1f} s")
    after = {p: sha256_file(p) for p in before if p.exists()}
    problems += sentinel_problems(before, after)
    problems += [f"left in the install folder: {leftover}" for leftover in install_leftovers(install)]
    if registry.exists("HKEY_CURRENT_USER", names.uninstall_key):
        problems.append(f"the uninstaller left the uninstall entry ({label} case)")
    problems += [f"the uninstaller left a shortcut that this run created ({label} case)" for link in shortcuts if link.exists()]
    kept = registry.exists("HKEY_CURRENT_USER", names.manu_key)
    if ticked and kept:
        problems.append("the ticked uninstall left the registration key")
    if not ticked and not kept:
        report.append("note: the unticked uninstall removed the registration key too (the template changed)")
    return problems


def main(argv: list[str]) -> int:
    """Entry point."""
    archive: Path | None = None
    installer: Path | None = None
    seconds: float | None = None
    layout: Path | None = None
    i = 0
    while i < len(argv):
        flag = argv[i]
        if flag in ("--archive", "--installer", "--seconds", "--layout") and i + 1 < len(argv):
            value = argv[i + 1]
            if flag == "--archive":
                archive = Path(value)
            elif flag == "--installer":
                installer = Path(value)
            elif flag == "--layout":
                layout = Path(value)
            else:
                try:
                    seconds = float(value)
                except ValueError:
                    print(__doc__, file=sys.stderr)
                    return 2
            i += 2
        else:
            print(__doc__, file=sys.stderr)
            return 2
    if layout is not None:
        if archive is not None or installer is not None:
            print(__doc__, file=sys.stderr)
            return 2
        return layout_main(layout, float(NETLOG_SECONDS) if seconds is None else seconds)
    archive = archive or newest_archive()
    if archive is None or not archive.is_file():
        print("smoke_dist: no archive to test (run `make dist` first, or pass --archive FILE)", file=sys.stderr)
        return 2
    if seconds is None:
        seconds = float(NETLOG_SECONDS if os.name == "nt" else DEFAULT_SECONDS)
    report: list[str] = []
    scratch = Path(tempfile.mkdtemp(prefix="whosmailing-smoke-"))
    try:
        problems, folder = check_archive(archive, seconds, report, scratch / "archive")
        if installer is not None and (folder is None or problems):
            report.append("the installer check was NOT run: the archive check failed, and the installer check needs its extracted CLI")
        elif installer is not None and folder is not None:
            problems += check_installer(installer, folder, report, scratch / "installer", seconds)
    except OSError as error:
        print(f"smoke_dist: the environment cannot run the check ({error.__class__.__name__})", file=sys.stderr)
        return 2
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    for line in report:
        print(f"smoke_dist: {line}")
    for problem in problems:
        print(f"smoke_dist: FAILED: {problem}")
    not_run = [line for line in report if line.startswith("NOT RUN") or "NOT run" in line]
    if not problems:
        print(f"smoke_dist: {archive.name} passed" + (" with the installer" if installer else "") + (f", but {len(not_run)} part(s) were NOT run (see above)" if not_run else ""))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
