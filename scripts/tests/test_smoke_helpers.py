"""Tests of the parsing and comparison helpers of `scripts/smoke_dist.py` (spec 08 I47, I48, I50): no program is started."""

from __future__ import annotations

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import _paths  # noqa: F401
import smoke_dist as sd

NETSTAT = """
Active Connections

  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1100
  TCP    127.0.0.1:50321        127.0.0.1:50322        ESTABLISHED     4242
  TCP    192.168.1.20:50400     203.0.113.9:443        ESTABLISHED     4242
  TCP    192.168.1.20:50401     203.0.113.10:443       TIME_WAIT       4243
  TCP    [::1]:50500            [::1]:50501            ESTABLISHED     4242
  TCP    [2001:db8::5]:50600    [2001:db8::9]:443      ESTABLISHED     4244
  UDP    0.0.0.0:5353           *:*                                    999
"""
SS = """ESTAB 0 0 192.168.1.20:50400 203.0.113.9:443 users:(("whosmailing",pid=4242,fd=5))
ESTAB 0 0 127.0.0.1:50321 127.0.0.1:50322 users:(("whosmailing-app",pid=4242,fd=7),("web",pid=4250,fd=3))
LISTEN 0 4096 0.0.0.0:22 0.0.0.0:* users:(("sshd",pid=900,fd=3))
"""


class ConnectionTests(unittest.TestCase):
    def test_netstat_lines_are_parsed(self) -> None:
        found = sd.parse_netstat(NETSTAT)
        self.assertEqual(len(found), 6)
        self.assertEqual(found[2], sd.Connection("tcp", "192.168.1.20:50400", "203.0.113.9:443", "ESTABLISHED", 4242))

    def test_ss_lines_are_parsed_with_every_owner(self) -> None:
        found = sd.parse_ss(SS)
        self.assertEqual({c.pid for c in found}, {4242, 900, 4250})
        self.assertEqual(sum(1 for c in found if c.state == "ESTAB"), 3)

    def test_endpoints(self) -> None:
        self.assertEqual(sd.split_endpoint("203.0.113.9:443"), ("203.0.113.9", "443"))
        self.assertEqual(sd.split_endpoint("[2001:db8::9]:443"), ("2001:db8::9", "443"))
        self.assertEqual(sd.split_endpoint("*:*"), ("*", "*"))

    def test_loopback_and_wildcards_stay_on_the_machine(self) -> None:
        for local in ("127.0.0.1", "127.9.9.9", "::1", "0.0.0.0", "::", "*", "::ffff:127.0.0.1"):
            self.assertTrue(sd.is_loopback(local), local)
        for remote in ("203.0.113.9", "2001:db8::9", "192.168.1.20", "::ffff:203.0.113.9", "example.com"):
            self.assertFalse(sd.is_loopback(remote), remote)

    def test_only_live_non_loopback_connections_of_the_given_pids_count(self) -> None:
        found = sd.parse_netstat(NETSTAT)
        leaving = sd.leaving(found, {4242})
        self.assertEqual([c.remote for c in leaving], ["203.0.113.9:443"])
        self.assertEqual([c.remote for c in sd.leaving(found, {4243})], ["203.0.113.10:443"], "TIME_WAIT is a connection that was made")
        self.assertEqual([c.remote for c in sd.leaving(found, {4244})], ["[2001:db8::9]:443"])
        self.assertEqual(sd.leaving(found, {1100}), [], "a listener is not a connection that leaves")
        self.assertEqual(sd.leaving(found, set()), [])

    def test_loopback_sightings_are_reported_apart(self) -> None:
        found = sd.parse_netstat(NETSTAT)
        self.assertEqual(len(sd.loopback_only(found, {4242})), 2)


class ProcessTreeTests(unittest.TestCase):
    def test_descendants(self) -> None:
        pairs = [(2, 1), (3, 2), (4, 2), (5, 3), (9, 8), (1, 0)]
        self.assertEqual(sd.descendants(pairs, 2), {2, 3, 4, 5})
        self.assertEqual(sd.descendants(pairs, 9), {9})
        self.assertEqual(sd.descendants([(1, 2), (2, 1)], 1), {1, 2}, "a cycle ends")

    def test_process_json(self) -> None:
        rows = [{"ProcessId": 5, "ParentProcessId": 4}, {"ProcessId": "x"}]
        self.assertEqual(sd.parse_process_json(json.dumps(rows)), [(5, 4)])
        self.assertEqual(sd.parse_process_json(json.dumps(rows[0])), [(5, 4)], "PowerShell prints one object for one row")
        self.assertEqual(sd.parse_process_json("not json"), [])


class ArchiveCheckTests(unittest.TestCase):
    def test_layout(self) -> None:
        names = {"whosmailing.exe", "whosmailing-app.exe", *sd.REQUIRED_FILES}
        self.assertEqual(sd.layout_problems(names, True), [])
        self.assertEqual(sd.layout_problems(names - {"SOURCE.txt"}, True), ["the archive has no SOURCE.txt"])
        self.assertEqual(len(sd.layout_problems(set(), False)), 7)

    def test_sums_roundtrip_and_each_failure(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / "a.txt").write_bytes(b"alpha")
            (folder / "b.txt").write_bytes(b"beta")
            line = lambda name: f"{sd.sha256_file(folder / name)}  {name}\n"  # noqa: E731
            (folder / "SHA256SUMS").write_text(line("a.txt") + line("b.txt"), encoding="utf-8")
            self.assertEqual(sd.sums_problems(folder), [])
            (folder / "b.txt").write_bytes(b"changed")
            self.assertEqual(sd.sums_problems(folder), ["b.txt does not match its checksum"])
            (folder / "c.txt").write_bytes(b"extra")
            self.assertIn("c.txt is not covered by SHA256SUMS", sd.sums_problems(folder))
            (folder / "SHA256SUMS").write_text(line("a.txt") + "0" * 64 + "  gone.txt\n", encoding="utf-8")
            self.assertTrue(any("gone.txt" in p for p in sd.sums_problems(folder)))
            (folder / "SHA256SUMS").unlink()
            self.assertEqual(sd.sums_problems(folder), ["SHA256SUMS is missing"])

    def test_parse_sums_accepts_both_markers_and_skips_garbage(self) -> None:
        digest = "ab" * 32
        text = f"{digest}  one\n{digest} *two\nnot a line\n{digest[:-1]}  short\n"
        self.assertEqual(sd.parse_sums(text), {"one": digest, "two": digest})

    def test_version_text(self) -> None:
        self.assertEqual(sd.version_problems("whosmailing 0.9.0\nlicense: AGPL-3.0-only\n", "0.9.0"), [])
        self.assertEqual(len(sd.version_problems("whosmailing 0.8.0\n", "0.9.0")), 2)


class SentinelTests(unittest.TestCase):
    def test_changed_and_deleted_files_are_reported(self) -> None:
        a, b, c = Path("a.db"), Path("b.txt"), Path("c.txt")
        before = {a: "1", b: "2", c: "3"}
        self.assertEqual(sd.sentinel_problems(before, dict(before)), [])
        self.assertEqual(sd.sentinel_problems(before, {a: "1", b: "x"}), ["b.txt was changed", "c.txt was deleted"])

    def test_leftovers_ignore_only_the_uninstaller(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "app"
            self.assertEqual(sd.install_leftovers(folder), [], "a folder that is gone is clean")
            folder.mkdir()
            (folder / "Uninstall.exe").write_bytes(b"")
            self.assertEqual(sd.install_leftovers(folder), [])
            (folder / "WhosMailing.exe").write_bytes(b"x")
            self.assertEqual(sd.install_leftovers(folder), ["WhosMailing.exe"])


class IsolationTests(unittest.TestCase):
    def test_every_profile_folder_is_redirected_under_the_given_home(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "h"
            with mock.patch.dict(os.environ, {"WHOSMAILING_GOOGLE_CLIENT_ID": "planted"}):  # positive control
                env = sd.isolated_env(home, home / "data" / "x.db")
            for key in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
                self.assertTrue(Path(env[key]).resolve().is_relative_to(home.resolve()), key)
            self.assertEqual(env["WHOSMAILING_DB"], str(home / "data" / "x.db"))
            self.assertNotIn("WHOSMAILING_GOOGLE_CLIENT_ID", env)

    def test_the_script_names_no_database_of_the_user(self) -> None:
        source = Path(sd.__file__).read_text(encoding="utf-8")
        for forbidden in ("ProjectDirs", "keyring", "oauth-client.json", "target/re" + "al", "re" + "al.db"):
            self.assertNotIn(forbidden, source)


class InstallFileTests(unittest.TestCase):
    def test_the_five_files_must_sit_at_the_root_and_not_be_empty(self) -> None:
        import tempfile
        from pathlib import Path

        import dist

        self.assertEqual(sd.INSTALL_TEXT_FILES, dist.INSTALL_TEXT_FILES, "the smoke check and dist.py share one list")
        with tempfile.TemporaryDirectory() as tmp:
            install = Path(tmp)
            self.assertEqual(len(sd.install_file_problems(install)), len(dist.INSTALL_TEXT_FILES))
            for name in sd.INSTALL_TEXT_FILES:
                (install / name).write_text("x", encoding="utf-8")
            self.assertEqual(sd.install_file_problems(install), [])
            (install / "SOURCE.txt").write_text("", encoding="utf-8")
            self.assertEqual(sd.install_file_problems(install), ["SOURCE.txt in the install folder is empty"])
            (install / "USER-GUIDE.md").unlink()
            (install / "docs").mkdir()
            (install / "docs" / "USER-GUIDE.md").write_text("x", encoding="utf-8")
            problems = sd.install_file_problems(install)
            self.assertIn("the install folder lacks USER-GUIDE.md", problems)
            self.assertIn("unexpected file in the install folder: docs/USER-GUIDE.md", problems)
            (install / "WhosMailing.exe").write_bytes(b"x")
            (install / "uninstall.exe").write_bytes(b"x")
            (install / "extra.dll").write_bytes(b"x")
            self.assertIn("unexpected file in the install folder: extra.dll", sd.install_file_problems(install))
            self.assertNotIn("unexpected file in the install folder: WhosMailing.exe", sd.install_file_problems(install))


CLEAN_LOG = (
    '{"constants":{"logEventTypes":{}},"events":['
    '{"type":1,"params":{"url":"http://tauri.localhost/index.html"}},'
    '{"type":2,"params":{"host":"ipc.localhost:80"}},'
    '{"type":3,"params":{"url":"http://ipc.localhost/backend_init"}},'
    '{"type":4,"params":{"host":"localhost:5173","url":"http://127.0.0.1:5173/x"}},'
    '{"type":5,"params":{"url":"about:blank"}},{"type":6,"params":{"url":"data:text/html,x"}}]}'
)


class NetLogTests(unittest.TestCase):
    def test_a_clean_log_passes(self) -> None:
        self.assertEqual(sd.netlog_problems(CLEAN_LOG), [])

    def test_a_foreign_host_is_named_whether_requested_or_looked_up(self) -> None:
        requested = CLEAN_LOG.replace("]}", ',{"params":{"url":"https://updates.example.net/componentupdater?x=1"}}]}')
        self.assertEqual(sd.netlog_problems(requested), ["the web view contacted or looked up `updates.example.net`"])
        looked_up = CLEAN_LOG.replace("]}", ',{"params":{"host":"telemetry.example.org:443"}}]}')
        self.assertEqual(sd.netlog_problems(looked_up), ["the web view contacted or looked up `telemetry.example.org`"])
        raw_ip = CLEAN_LOG.replace("]}", ',{"params":{"url":"https://192.0.2.10:8443/p"}}]}')
        self.assertEqual(sd.netlog_problems(raw_ip), ["the web view contacted or looked up `192.0.2.10`"])
        lookalike = CLEAN_LOG.replace("]}", ',{"params":{"url":"http://tauri.localhost.example.net/"}}]}')
        self.assertEqual(sd.netlog_problems(lookalike), ["the web view contacted or looked up `tauri.localhost.example.net`"])

    def test_a_truncated_log_fails_and_still_names_a_host_it_holds(self) -> None:
        cut = CLEAN_LOG[: CLEAN_LOG.index('{"type":5')]
        self.assertTrue(any("truncated" in p for p in sd.netlog_problems(cut)))
        cut_bad = cut + '{"params":{"url":"https://updates.example.net/a"'
        problems = sd.netlog_problems(cut_bad)
        self.assertIn("the web view contacted or looked up `updates.example.net`", problems)
        self.assertTrue(any("truncated" in p for p in problems))

    def test_an_absent_or_empty_log_is_a_failure_never_a_pass(self) -> None:
        for text in (None, "", "  \n"):
            self.assertNotEqual(sd.netlog_problems(text), [], repr(text))
        self.assertNotEqual(sd.netlog_problems('{"constants":{},"events":[]}'), [], "a log without any request measured nothing")

    def test_escaped_slashes_and_ipv6_hosts(self) -> None:
        self.assertEqual(sd.host_of("https://[::1]:8080/a"), "::1")
        self.assertEqual(sd.host_of("http://user@Tauri.Localhost:80/x"), "tauri.localhost")
        self.assertEqual(sd.host_of("about:blank"), "")
        log = '{"events":[{"url":"http:\\/\\/tauri.localhost\\/a"}]}'
        self.assertEqual(sd.netlog_problems(log), [])


class WebviewTests(unittest.TestCase):
    def test_the_process_table_and_the_webview_filter(self) -> None:
        text = (
            '[{"ProcessId":10,"ParentProcessId":1,"Name":"whosmailing-app.exe","CommandLine":null},'
            '{"ProcessId":11,"ParentProcessId":10,"Name":"msedgewebview2.exe","CommandLine":"x --log-net-log=a --disable-features=y"},'
            '{"ProcessId":12,"ParentProcessId":99,"Name":"msedgewebview2.exe","CommandLine":"other app"},{"ProcessId":"bad"}]'
        )
        table = sd.parse_process_table_json(text)
        self.assertEqual([p.pid for p in table], [10, 11, 12])
        self.assertEqual([p.pid for p in sd.webview_processes(table, {10, 11})], [11])
        self.assertEqual(sd.parse_process_table_json("not json"), [])

    def test_the_variable_must_add_to_the_apps_arguments_not_replace_them(self) -> None:
        both = sd.Proc(1, 0, "msedgewebview2.exe", "--log-net-log=a --disable-features=msWebOOUI")
        only_flag = sd.Proc(2, 0, "msedgewebview2.exe", "--log-net-log=a")
        neither = sd.Proc(3, 0, "msedgewebview2.exe", "--type=renderer")
        self.assertEqual(sd.browser_args_problems([neither, both]), [])
        self.assertIn("replaced the app's arguments", sd.browser_args_problems([only_flag])[0])
        self.assertIn("did not reach", sd.browser_args_problems([neither])[0])
        self.assertIn("did not reach", sd.browser_args_problems([])[0])

    def test_a_run_that_never_saw_the_webview_fails(self) -> None:
        watch = sd.Watch(True, [], [], {1}, [], CLEAN_LOG)
        self.assertTrue(any("never seen" in p for p in sd.watch_problems(watch, False, "the app")))
        good = sd.Watch(True, [], [], {1, 2}, [sd.Proc(2, 1, "msedgewebview2.exe", "--log-net-log=a --disable-features=y")], CLEAN_LOG)
        self.assertEqual(sd.watch_problems(good, True, "the app"), [])
        dead = sd.Watch(False, [], [], {1, 2}, good.webviews, CLEAN_LOG)
        self.assertEqual(sd.watch_problems(dead, True, "the app"), ["the app exited before the end of the run"])

    def test_the_isolation_pins_the_webview_profile_inside_home(self) -> None:
        import tempfile
        from pathlib import Path

        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "h"
            env = sd.isolated_env(home, home / "data" / "d.db")
            self.assertEqual(Path(env["WEBVIEW2_USER_DATA_FOLDER"]).parent, home)

    def test_the_duration_covers_the_component_updater(self) -> None:
        self.assertGreaterEqual(sd.NETLOG_SECONDS, 150)


class NetLogAddressTests(unittest.TestCase):
    EVENTS = {"UDP_CONNECT": 1, "UDP_BYTES_SENT": 2, "TCP_CONNECT_ATTEMPT": 3, "SOCKET_BYTES_SENT": 4, "SOCKET_ALIVE": 5, "SOCKET_CONNECT": 6, "SOCKET_OPEN": 7, "REQ": 9}
    SOURCES = {"URL_REQUEST": 7, "UDP_CLIENT_SOCKET": 15, "UDP_SOCKET": 49, "TRANSPORT_CONNECT_JOB": 12, "SOCKET": 4}

    def log(self, events: list[dict], constants: dict | None = None) -> str:
        base = [{"type": 9, "source": {"id": 1, "type": 7}, "params": {"url": "http://tauri.localhost/"}}]
        const = constants if constants is not None else {"logEventTypes": self.EVENTS, "logSourceType": self.SOURCES}
        return json.dumps({"constants": const, "events": base + events})

    @staticmethod
    def ev(kind: int, sid: int, stype: int, params: dict | None = None) -> dict:
        return {"type": kind, "source": {"id": sid, "type": stype}, "phase": 1, "params": params or {}}

    def probe(self, address: str = "[2001:db8:201:10::10f]:443") -> list[dict]:
        """The sequence of the real probe: one UDP socket logged under two sources, tied by `source_dependency`."""
        return [
            self.ev(5, 17, 49, {"source_dependency": {"id": 16, "type": 15}}),
            self.ev(5, 16, 15, {"source_dependency": {"id": 15, "type": 7}}),
            self.ev(7, 16, 15, {}),
            self.ev(1, 17, 49, {"address": address}),
            self.ev(1, 17, 49, {"net_error": -109}),
            self.ev(6, 16, 15, {"address": address, "net_error": -109}),
            self.ev(5, 17, 49, {}),
            self.ev(5, 16, 15, {}),
        ]

    def test_the_real_probe_sequence_is_one_note_and_no_problem(self) -> None:
        problems, notes = sd.netlog_findings(self.log(self.probe()))
        self.assertEqual(problems, [])
        self.assertEqual(notes, ["a UDP socket connected to [2001:db8:201:10::10f]:443 and sent no byte (a reachability probe; the connect failed with net error -109)"])

    def test_bytes_on_either_linked_source_make_it_a_failure(self) -> None:
        for sid, stype in ((17, 49), (16, 15), (15, 7)):
            sent = self.ev(2, sid, stype, {"byte_count": 48})
            problems, notes = sd.netlog_findings(self.log([*self.probe(), sent]))
            self.assertEqual(notes, [], (sid, stype))
            self.assertEqual(problems, ["the web view sent 48 byte(s) to [2001:db8:201:10::10f]:443"], (sid, stype))
        other_name = self.ev(4, 16, 15, {"byte_count": 1})
        self.assertNotEqual(sd.netlog_problems(self.log([*self.probe(), other_name])), [])

    def test_bytes_on_an_unlinked_source_do_not_excuse_or_accuse_the_probe(self) -> None:
        unrelated = self.ev(2, 99, 49, {"byte_count": 10})
        self.assertEqual(sd.netlog_problems(self.log([*self.probe(), unrelated])), [])

    def test_a_tcp_or_unknown_source_type_fails_even_without_bytes(self) -> None:
        tcp = self.log([self.ev(3, 8, 12, {"address": "192.0.2.7:443"})])
        self.assertEqual(sd.netlog_problems(tcp), ["the web view opened a connection to 192.0.2.7:443"])
        socket_connect = self.log([self.ev(6, 8, 4, {"address": "[2001:db8::1]:443"})])
        self.assertEqual(sd.netlog_problems(socket_connect), ["the web view opened a connection to [2001:db8::1]:443"])
        unknown = self.log([self.ev(1, 8, 777, {"address": "[2001:db8::1]:443"})])
        self.assertEqual(sd.netlog_problems(unknown), ["the web view opened a connection to [2001:db8::1]:443"])

    def test_missing_constants_fail_every_outside_address(self) -> None:
        for constants in ({}, {"logEventTypes": self.EVENTS}, {"logSourceType": self.SOURCES}):
            problems = sd.netlog_problems(self.log(self.probe(), constants))
            self.assertTrue(any("2001:db8:201:10::10f" in p for p in problems), constants)
        no_event_names = self.log(self.probe(), {"logSourceType": self.SOURCES})
        self.assertEqual(sd.netlog_findings(no_event_names)[1], [], "without event names a byte count could not be recognised: not a probe")

    def test_a_udp_probe_without_net_error_and_an_address_list_outside(self) -> None:
        quiet = [self.ev(1, 17, 49, {"address": "[2001:db8::2]:443"})]
        self.assertEqual(sd.netlog_findings(self.log(quiet)), ([], ["a UDP socket connected to [2001:db8::2]:443 and sent no byte (a reachability probe)"]))
        listed = self.log([self.ev(9, 9, 12, {"address_list": ["127.0.0.1:80", "198.51.100.4:80"]})])
        self.assertEqual(sd.netlog_problems(listed), ["the web view opened a connection to 198.51.100.4:80"])

    def test_loopback_addresses_pass(self) -> None:
        text = self.log([self.ev(3, 8, 12, {"address": "127.0.0.1:5173", "address_list": ["[::1]:80"]})])
        self.assertEqual(sd.netlog_findings(text), ([], []))

    def test_an_origin_in_the_host_field_is_read_as_its_host(self) -> None:
        self.assertEqual(sd.host_from_field("http://tauri.localhost"), "tauri.localhost")
        self.assertEqual(sd.host_from_field("https://IPC.localhost:443/x"), "ipc.localhost")
        self.assertEqual(sd.host_from_field("tauri.localhost:80"), "tauri.localhost")
        self.assertEqual(sd.host_from_field("[::1]:80"), "::1")
        text = self.log([self.ev(9, 2, 7, {"host": "http://tauri.localhost"})])
        self.assertEqual(sd.netlog_problems(text), [])
        bad = self.log([self.ev(9, 2, 7, {"host": "https://updates.example.net"})])
        self.assertEqual(sd.netlog_problems(bad), ["the web view contacted or looked up `updates.example.net`"])


class WaitForExitTests(unittest.TestCase):
    def test_only_the_processes_of_this_run_are_waited_for(self) -> None:
        import unittest.mock as mock

        tables = [
            [sd.Proc(5, 1, "msedgewebview2.exe", ""), sd.Proc(6, 1, "msedgewebview2.exe", "")],  # 6 is another app's: not watched
            [sd.Proc(6, 1, "msedgewebview2.exe", "")],
        ]
        with mock.patch.object(sd, "process_table", side_effect=tables), mock.patch.object(sd.time, "sleep"):
            self.assertEqual(sd.wait_for_exit({5: "msedgewebview2.exe"}, bound=30), 0)

    def test_survivors_are_counted_and_stopped_after_the_bound(self) -> None:
        import unittest.mock as mock

        table = [sd.Proc(5, 1, "msedgewebview2.exe", "")]
        with mock.patch.object(sd, "process_table", return_value=table), mock.patch.object(sd.subprocess, "run") as stop:
            self.assertEqual(sd.wait_for_exit({5: "msedgewebview2.exe"}, bound=0), 1)
            self.assertEqual(stop.call_count, 1)
        self.assertEqual(sd.wait_for_exit({}), 0)

    def test_a_lingering_process_is_a_problem_of_the_run(self) -> None:
        watch = sd.Watch(True, [], [], {1, 2}, [sd.Proc(2, 1, "msedgewebview2.exe", "--log-net-log=a --disable-features=y")], CLEAN_LOG, lingering=2)
        self.assertTrue(any("still running" in p for p in sd.watch_problems(watch, True, "the app")))


class MemoryRegistry:
    """HKCU and HKLM keys as a dict: (hive, path) -> {name: value}; `""` is the default value."""

    def __init__(self, keys: dict[tuple[str, str], dict[str, str]] | None = None) -> None:
        self.keys = keys or {}

    def exists(self, hive: str, path: str) -> bool:
        return (hive, path) in self.keys

    def default_value(self, path: str):
        return self.keys.get(("HKEY_CURRENT_USER", path), {}).get("")

    def value(self, path: str, name: str):
        return self.keys.get(("HKEY_CURRENT_USER", path), {}).get(name)

    def delete_key(self, path: str) -> bool:
        key = ("HKEY_CURRENT_USER", path)
        if any(h == key[0] and p.startswith(path + "\\") for h, p in self.keys):
            return False
        self.keys.pop(key, None)
        return True


NAMES = sd.InstallNames("Prod", "Maker", "example.app")
INSTALL = Path("C:/tmp/run-1/app")


class RegistryTests(unittest.TestCase):
    def test_an_existing_registration_or_uninstall_entry_means_installed(self) -> None:
        self.assertEqual(sd.installed_marks(MemoryRegistry(), NAMES), [])
        for hive in ("HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE"):
            for path in (NAMES.manu_key, NAMES.uninstall_key):
                self.assertEqual(len(sd.installed_marks(MemoryRegistry({(hive, path): {}}), NAMES)), 1)

    def test_names_come_from_the_tauri_configuration(self) -> None:
        names = sd.install_names()
        self.assertEqual((names.product, names.identifier), ("WhosMailing", "local.whosmailing.desktop"))
        self.assertEqual(names.manu_key, f"Software\\{names.manufacturer}\\{names.product}")

    def test_cleanup_removes_only_keys_that_point_at_the_temporary_folder(self) -> None:
        ours = MemoryRegistry(
            {
                ("HKEY_CURRENT_USER", NAMES.manu_parent): {},
                ("HKEY_CURRENT_USER", NAMES.manu_key): {"": str(INSTALL), "Installer Language": "1036"},
                ("HKEY_CURRENT_USER", NAMES.uninstall_key): {"InstallLocation": f'"{INSTALL}"'},
            }
        )
        self.assertEqual(sd.registry_cleanup(ours, NAMES, INSTALL, parent_existed=False), [])
        self.assertEqual(ours.keys, {})
        other = MemoryRegistry(
            {
                ("HKEY_CURRENT_USER", NAMES.manu_parent): {},
                ("HKEY_CURRENT_USER", NAMES.manu_key): {"": "C:/Program Files/Else"},
                ("HKEY_CURRENT_USER", NAMES.uninstall_key): {"InstallLocation": "C:/Program Files/Else"},
            }
        )
        sd.registry_cleanup(other, NAMES, INSTALL, parent_existed=True)
        self.assertEqual(len(other.keys), 3, "a key whose value is another folder is never touched")

    def test_a_parent_key_that_existed_before_stays(self) -> None:
        reg = MemoryRegistry({("HKEY_CURRENT_USER", NAMES.manu_parent): {}})
        sd.registry_cleanup(reg, NAMES, INSTALL, parent_existed=True)
        self.assertTrue(reg.exists("HKEY_CURRENT_USER", NAMES.manu_parent))
        sd.registry_cleanup(reg, NAMES, INSTALL, parent_existed=False)
        self.assertFalse(reg.exists("HKEY_CURRENT_USER", NAMES.manu_parent))

    def test_a_key_that_cannot_be_deleted_is_reported(self) -> None:
        class Stuck(MemoryRegistry):
            def delete_key(self, path: str) -> bool:
                return False

        reg = Stuck({("HKEY_CURRENT_USER", NAMES.manu_key): {"": str(INSTALL)}})
        self.assertEqual(sd.registry_cleanup(reg, NAMES, INSTALL, parent_existed=True), ["the registration key"])

    def test_real_profile_folders_are_only_named_never_made_by_this_function(self) -> None:
        import os
        import unittest.mock as mock

        with mock.patch.dict(os.environ, {"APPDATA": "C:/r/Roaming", "LOCALAPPDATA": "C:/r/Local"}):
            self.assertEqual(sd.real_profile_folders("example.app"), [Path("C:/r/Roaming/example.app"), Path("C:/r/Local/example.app")])


class ShortcutTests(unittest.TestCase):
    def test_the_three_places_the_generated_installer_may_write(self) -> None:
        paths = sd.shortcut_paths(NAMES, Path("D:/d"), Path("D:/p"))
        self.assertEqual(paths, [Path("D:/d/Prod.lnk"), Path("D:/p/Prod.lnk"), Path("D:/p/Prod/Prod.lnk")])
        self.assertEqual(sd.shortcut_paths(NAMES, None, None), [])

    def test_an_existing_shortcut_or_install_refuses_the_run(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            desktop, programs = Path(tmp) / "d", Path(tmp) / "p"
            desktop.mkdir()
            programs.mkdir()
            paths = sd.shortcut_paths(NAMES, desktop, programs)
            self.assertEqual(sd.refusal_reasons(MemoryRegistry(), NAMES, paths), [])
            (desktop / "Prod.lnk").write_bytes(b"x")
            reasons = sd.refusal_reasons(MemoryRegistry(), NAMES, paths)
            self.assertEqual(reasons, ["a shortcut named Prod.lnk exists in a Desktop or Start Menu folder"])
            both = sd.refusal_reasons(MemoryRegistry({("HKEY_CURRENT_USER", NAMES.manu_key): {}}), NAMES, paths)
            self.assertEqual(len(both), 2)
            self.assertTrue(all(str(tmp) not in r for r in both), "no path in the refusal")

    def test_the_known_folders_are_asked_to_windows_not_read_from_variables(self) -> None:
        source = (_paths.SCRIPTS / "smoke_dist.py").read_text(encoding="utf-8")
        self.assertIn("SHGetKnownFolderPath", source)
        self.assertNotIn('environ.get("USERPROFILE")', source)
        if sd.os.name == "nt":
            folder = sd.known_folder(sd.FOLDERID_DESKTOP)
            self.assertTrue(folder is None or folder.is_absolute())


class UninstallArgumentsTests(unittest.TestCase):
    def run_with(self, ticked: bool) -> list[str]:
        import tempfile
        import unittest.mock as mock
        from pathlib import Path as P

        with tempfile.TemporaryDirectory() as tmp:
            install = P(tmp)
            (install / "uninstall.exe").write_bytes(b"x")
            with mock.patch.object(sd.subprocess, "run") as fake:
                fake.return_value.returncode = 0
                sd.uninstall_round(install, ticked)
            return [str(a) for a in fake.call_args.args[0]][1:]

    def test_the_ticked_case_passes_the_flag_the_template_reads_and_the_path_comes_last(self) -> None:
        unticked = self.run_with(False)
        ticked = self.run_with(True)
        self.assertEqual(unticked[0], "/S")
        self.assertNotIn("/DELETEAPPDATA", unticked)
        self.assertEqual(ticked[:2], ["/S", "/DELETEAPPDATA"])
        self.assertTrue(ticked[-1].startswith("_?="))


class FakeProfile:
    """A child that keeps the two folders in memory: nothing on disk is touched."""

    def __init__(self, existing: tuple[str, ...] = (), fail: tuple[str, ...] = ()) -> None:
        self.folders: dict[str, str] = {name: "theirs" for name in existing}  # identifier -> token of its marker
        self.fail = fail  # "action" or "action:identifier"
        self.calls: list[tuple[str, str]] = []

    def __call__(self, action: str, identifier: str, token: str) -> dict[str, bool] | None:
        self.calls.append((action, identifier))
        if action in self.fail or f"{action}:{identifier}" in self.fail:
            return None
        if action == "make":
            if identifier in self.folders:
                return None
            self.folders[identifier] = token
        if action == "drop" and self.folders.get(identifier) == token:
            del self.folders[identifier]
        return {f"R/{identifier}": identifier in self.folders, f"L/{identifier}": identifier in self.folders}


class TickedRoundTests(unittest.TestCase):
    ID = "local.example.app"

    def run_round(self, child, cycle=None, views=None, own=None):
        report: list[str] = []
        ran: list[bool] = []

        def default_cycle() -> list[str]:
            ran.append(True)
            return []

        def uninstall() -> list[str]:
            ran.append(True)
            return cycle()

        problems = sd.ticked_round(
            self.ID, uninstall if cycle else default_cycle, report, child=child, views=views or (lambda _: []), own=own or (lambda _: [])
        )
        return problems, report, bool(ran)

    def assert_not_run(self, result, reason: str) -> None:
        problems, report, ran = result
        self.assertEqual((problems, ran), ([], False))
        self.assertEqual(len(report), 1)
        self.assertTrue(report[0].startswith("NOT RUN: ") and reason in report[0], report)

    def test_an_uninstall_that_deletes_the_folders_passes(self) -> None:
        child = FakeProfile()

        def cycle() -> list[str]:
            self.assertIn(self.ID, child.folders, "the markers exist while the uninstaller runs")
            del child.folders[self.ID]
            return []

        self.assertEqual(self.run_round(child, cycle), ([], [], True))
        self.assertEqual(child.folders, {}, "the probe is removed too")

    def test_a_real_leftover_fails_and_only_then_is_dropped(self) -> None:
        child = FakeProfile()
        problems, report, ran = self.run_round(child)
        self.assertEqual((problems, report, ran), (["the ticked uninstall left the web view profile folder in place"], [], True))
        self.assertEqual(child.folders, {})

    def test_no_answer_after_the_uninstall_is_a_failure_not_a_pass(self) -> None:
        child = FakeProfile()

        def cycle() -> list[str]:
            child.fail = ("state",)
            return []

        problems, _, _ = self.run_round(child, cycle)
        self.assertEqual(problems, ["the ticked uninstall: could not check that the web view profile folders are gone"])

    def test_a_child_that_is_redirected_or_mute_does_not_run_the_round(self) -> None:
        def redirected(identifier: str) -> list[Path]:
            return [Path("package") / identifier]  # whatever the child makes shows up in a package folder

        for child, views in ((FakeProfile(), redirected), (FakeProfile(fail=("make",)), None), (FakeProfile(fail=("drop",)), None)):
            self.assert_not_run(self.run_round(child, views=views), "proven")
            self.assertNotIn(("make", self.ID), child.calls, "nothing with the real name")

    def test_an_existing_folder_in_any_view_is_not_touched(self) -> None:
        def present(identifier: str) -> list[Path]:
            return [Path(__file__)] if identifier == self.ID else []

        for child, views, own in ((FakeProfile(existing=(self.ID,)), None, None), (FakeProfile(), present, None), (FakeProfile(), None, present)):
            self.assert_not_run(self.run_round(child, views=views, own=own), "already exists")
            self.assertEqual([c for c in child.calls if c[1] == self.ID], [("state", self.ID)], "looked at, never made or dropped")

    def test_a_profile_that_cannot_be_read_or_written_does_not_run_the_round(self) -> None:
        self.assert_not_run(self.run_round(FakeProfile(fail=(f"state:{self.ID}",))), "looked at")
        self.assert_not_run(self.run_round(FakeProfile(fail=(f"make:{self.ID}",))), "could not be made")

    def test_the_markers_are_dropped_when_the_uninstall_raises(self) -> None:
        child = FakeProfile()

        def cycle() -> list[str]:
            raise OSError("boom")

        with self.assertRaises(OSError):
            self.run_round(child, cycle)
        self.assertEqual(child.folders, {})

    def test_the_answer_of_the_child_is_read_strictly(self) -> None:
        good = '{"folders":[{"path":"a","exists":true},{"path":"b","exists":false}]}'
        self.assertEqual(sd.parse_profile_answer(good), {"a": True, "b": False})
        for bad in ("", "[]", "{}", '{"folders":[]}', '{"folders":[{"path":"a","exists":true}]}', good.replace("true", '"yes"')):
            self.assertIsNone(sd.parse_profile_answer(bad), bad)

    def test_package_views_look_under_every_package_cache(self) -> None:
        with tempfile.TemporaryDirectory() as tmp, mock.patch.dict(os.environ, {"LOCALAPPDATA": tmp}):
            self.assertEqual(sd.package_views(self.ID), [])
            redirected = Path(tmp) / "Packages" / "PythonSoftwareFoundation.Python.3_x" / "LocalCache" / "Roaming" / self.ID
            redirected.mkdir(parents=True)
            self.assertEqual(sd.package_views(self.ID), [redirected])


@unittest.skipUnless(os.name == "nt", "Windows PowerShell")
class ProfileScriptTests(unittest.TestCase):
    """The real script, on two temporary folders given as its bases."""

    def test_make_state_and_drop_keep_to_this_runs_marker(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bases = [Path(tmp) / "Roaming", Path(tmp) / "Local"]
            for base in bases:
                base.mkdir()
            first, second = (base / "local.example.app" for base in bases)

            def child(action: str, token: str = "t1"):
                answer = sd.profile_child(action, "local.example.app", token, bases)
                return None if answer is None else list(answer.values())

            self.assertEqual(child("state"), [False, False])
            self.assertEqual(child("make"), [True, True])
            self.assertIsNone(child("make"), "an existing folder is refused")
            self.assertEqual(child("drop", "other"), [True, True], "another run's token")
            (second / ".hidden").write_text("theirs", encoding="utf-8")
            self.assertEqual(child("drop"), [False, True], "a folder with anything else stays")
            self.assertTrue((second / sd.PROFILE_MARKER).is_file())
            self.assertFalse(first.exists())
            self.assertIsNone(child("make"), "nothing is made when one folder exists")
            self.assertFalse(first.exists())
            self.assertIsNone(sd.profile_child("state", "..", "t", bases))


if __name__ == "__main__":
    unittest.main()
