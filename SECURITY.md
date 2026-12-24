# Security

**Reporting a problem.** For a security problem, use GitHub's private vulnerability reporting: *Security* tab of the public
repository, *Report a vulnerability*. For anything else, open an issue, which everyone can read. If the private form is not
there, open an issue that only says that you found a security problem. Never include mail, an address, a token or an app
password.

Scope: step-1 code (`crates/model`, `crates/headers`, `crates/store`, `crates/cli`) and its tooling
(`Makefile`, `.cargo/deny.toml`); since pass 12, the step-2 UI code (`crates/bridge`, `crates/wasm`,
`app/src-tauri`, `app/src`, `app/vite.config.ts`, `app/package.json` and lockfile, `app/scripts`,
`scripts/check_wasm_bindgen.py`); since pass 15, the step-3 code (`crates/net`, `crates/auth`, `crates/imap`,
`crates/engine`, `crates/fake-imap`, the `auth` / `imap` commands of `crates/cli`, `crates/bridge/src/account.rs`,
the account commands of `app/src-tauri`, `app/src/backend/accounts`, `app/src/components/Accounts`,
`scripts/check_network_surface.py`, `crates/imap/clippy.toml`, `.cargo/deny.toml`); since pass 17, the step-4 code
(`crates/imap/src/fetch/`, the `UID FETCH` grammar and scan mode of `crates/imap`, `crates/engine/src/scan/`,
`crates/store/src/lock.rs` and the scan-state reads, `crates/bridge/src/{scan,live}.rs`, the `scan` command of
`crates/cli`, the three `scan_*` commands and `init(account)` of `app/src-tauri`, `app/src/backend/scan`,
`app/src/components/Scan`, checks 4–6 of `scripts/check_network_surface.py`); since pass 18, the step-5 code (the
`CHANGEDSINCE` and `UID SEARCH` shapes of `crates/imap/src/command.rs`, `crates/imap/src/fetch/{changes,search}.rs`
and the header-mode rule of `fetch/reader.rs`, `crates/engine/src/sync/`, `crates/engine/src/live_model.rs`, the
sync parts of `crates/engine/src/scan/{start,writer}.rs`, the `sync` command of `crates/cli`, the sync DTOs of
`crates/bridge/src/scan.rs`, the sync UI, the step-5 tokens of check 4); since pass 19, the step-6 code (the
`UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)` shape of `crates/imap/src/command.rs`, `crates/imap/src/fetch/{structure,
mime_words}.rs`, `crates/engine/src/attachments/`, the attachments parts of `crates/engine/src/scan/{worker,queue,
quota,start,writer}.rs` and `live_model.rs`, `crates/store/src/attach_state.rs`, the `attachments` command of
`crates/cli`, `ScanRunRequest` and `AttachmentsStatus` of `crates/bridge/src/scan.rs`, `options_of` in
`app/src-tauri/src/scan.rs`, the attachments UI, the step-6 token and caller rules of check 4); since pass 23, the
step-7 code (the trash move: `crates/imap/src/trash/`, the `Policy::TrashMove` branch of `crates/imap/src/wire.rs`,
the `UidFetchIds` shape of `crates/imap/src/command.rs`, `crates/imap/src/fetch/{ids,uidset}.rs`, the policy argument
of `crates/imap/src/connect.rs`, `crates/imap/clippy.toml`, `crates/engine/src/trash/`,
`crates/store/src/{trash,trash_move_digest}.rs`, `crates/bridge/src/trash.rs`, the `trash` command of
`crates/cli`, `app/src-tauri/src/trash.rs` and the three `trash_*` permissions, the write mode and oracle of
`crates/fake-imap`, checks 6 and 7 of `scripts/check_network_surface.py`); since pass 24, the step-7 amendment (the
confirmation seam `crates/engine/src/trash/confirm.rs` and the one-list run of `run.rs`, digest v2, the draft
protection, `app/src-tauri/src/confirm.rs` and `app/src-tauri/locale/fr.json`, check 8, the `rfd` crate); since pass
25, the account and sent-mail lines, the minimum display time and the cool-down of the window, and the moved bytes
(`8fe45d6`); since pass 26, the process-wide cool-down (`15b6594`); since pass 27, step 8 (the browser
arguments of `app/src-tauri/src/lockdown.rs`, the platform gate of the trash move, `plan` under `<db>.lock`,
`auth client --import`, `scripts/{dist,smoke_dist,disk,set_version,gen_notices}.py`, the `clean` targets of the
`Makefile`, `crates/cli/build.rs`, `.github/workflows/ci.yml`, check 9, the bundle configuration); since pass 28, the
fixes of `f418e1f`, `fc35b2f`, `f4d596a` and `68878f2`; since pass 29, `b3c01dc`, `a502a07` and `befc08b`; since pass 30,
the observation fix of the trash move (`a0009bc`, `cb1b33f`, `6dbb789` on `fix/purgatory-observation`); since pass 31,
the report of what is still to move or to check and the update of a batch already moved (`3b0f711`, `3beb081`,
`dc3e7d4`, `8ec9c76`, `f32bb6e`); since pass 32, step 9, the sign-in with a Google app password (`main..d9fa46c` on
`step-9-app-password`); since pass 33, the fixes of S9-1 to S9-5 (`d2a880d`, `550ab3a`, `fff40d3`, `249a5e7`,
`7617b2e`, `9efdab1`); since pass 34, the fixes of S9-6 to S9-8 (`a207717`, `1fe262b`, `d6895e2`) and `be3084d`;
since pass 35, the rename of the Purgatory to Trash (`9385a81`); since pass 36, the rename of the product (`bd4177d`,
`d956c22`: spec 11, check 12, the 0.10.0 fixture); since pass 37, the two interface languages (`ae35704`, `31f1b8b`: spec 12,
`crates/bridge/src/language.rs`, `app/src-tauri/locale/en.json`, `app/src/locale/`, the language button and its preference).
**Names.** Until 0.10.0 the trash move was called Purgatory. Since pass 35 this file uses the new names everywhere, also in
the reports of older passes, whose commands ran under the old names. Four things keep the old word: the SQL tables
`purgatory_batches` and `purgatory_items`, the digest tag `mailscan-purgatory-v2`, two branch names, and this note.
"Trash" alone is Gmail's mailbox (`\Trash`); "trash move" is what WhosMailing does.
The product was called MailScan (crates `mailscan-*`, variables `MAILSCAN_*`) until 0.10.0: statements about what the code
does now use WhosMailing, and dated records (verdicts, "Verified" notes, resolved items, the reach of each audit) keep the
old name, because that is what was run.
Since passes 39 to 41, the public release (spec 10: the Store variant, the packaging, site and source scripts, check 11,
`.gitattributes`, the README pages).
Last audit: 2026-12-23 (pass 41). Forty-one passes ran:

1. 2026-12-02, first audit (gaps G1–G11, F1–F6);
2. 2026-12-02, re-audit of `fcd18c4` / `79a2283` / `d2e78ce` (opened G12–G18);
3. 2026-12-02, re-audit of `44a9603` / `4578f36` / `6bb2e76` / `7370022` (closed G12–G17, opened G19–G22);
4. 2026-12-02, round 3: `b27aa95` / `f00614f` / `a15c212` (closed G3 library part, G6, G8, G10, G11,
   G18–G22; opened N1–N4 and the "fixable now" list);
5. 2026-12-03, round 4: `9e09abb` (cli), `bdb38af` (headers), `7fdf214` (store). It closed every
   "fixable now" row (N1, N2, N3, N4, F4, F6, G19-opt, G11-ci, DOC) and opened one item, R4-1.
6. 2026-12-03, round 5: `ef5996a` (headers), `1c52fcb` (store), `2dbe58e` (cli), with the QA suites of
   `5e0d30a`. It closed R4-1, QA4 BUG-1 (Linux `--force` race) and QA4 BUG-2 (`i04`, bare IPv6 literal in a
   list), and opened one item, R5-1.
7. 2026-12-03, round 6: `0e8e2ab` (headers: linear bracketing, escaped-quote local parts),
   `216008a` (headers: angle routes after IPv6 literals, ccTLD exemption), `6b432c0` (cli: lock file never
   followed), with the QA round-5 suites of `662d95b`. It closed R5-1 for every input shape QA and the
   round-5 audit named, QA5 `b10`, `b11`, `b14`, `k03b`, `k04`, `l05`, `l06` and `k11` (FIFO), and opened one
   item, R6-1.
8. 2026-12-03, round 7: `28cf733` (headers: bare IPv6 literals parsed through IPv4
   placeholders), with the QA round-6 suite of `7839ce8`. It closed R6-1, QA6 `a02`, and the two IPv6
   display-name limitations accepted in round 6 (phrase before a route, name `1]`). It opened nothing in
   "Fixable now". One new Info item was accepted (R7-1); QA round 7 (`36aad2a`) then pinned R7-1..R7-3.
9. 2026-12-03, round 8: `ad8bff0` (headers: the placeholder pair checked against decoded text in two
   parses; a restore byte budget). It closed R7-1..R7-3 for the forms QA round 7 named and opened R8-1
   (decoding that depends on the placeholder length still forged a placeholder) and R8-2 (forged
   placeholders multiplied the restore work: 50–65 ms per 64 KiB header).
10. 2026-12-03, round 9: `f61dd99` (headers: every bare IPv6 literal becomes one fixed
   IPv4 sentinel before parsing, and the address gets the fixed host `[ipv6]`; nothing is restored from
   text), with the QA round-8 suite of `de718e2`. By user decision after R8-1 / R8-2. It closes R8-1 and
   R8-2 by removing the mechanism they attack, and opens nothing in "Fixable now".
11. 2026-12-03, round 10: `701ee2a` (headers: decoded `[IPv6:…]` hosts mapped to `[ipv6]`,
   the 320-byte cap counted on the address as returned, a name equal to `local@[ipv6]` cleared, and in a
   rewritten value a local part holding sentinel text dropped), with the QA round-9 suite of `477cea1`. It
   resolves security R9-1 and QA9 R9-2..R9-4, and opens nothing in "Fixable now".
12. 2026-12-04, step-2 audit: `5678342..9c9b5e5` on `step-2-ui` (bridge, wasm, Tauri shell, React UI, build
   and supply chain). It added the step-2 protection sections below and opened S2-1..S2-4 in "Fixable now"
   plus one hardening item (S2-H1).
13. 2026-12-04, step-2 re-audit: `cc5305a` (bridge), `d11d92d` (UI), `6b0eb2a` (shell), with
   the QA commits `966c91a` / `f2cfcc0`. It closes S2-1..S2-4 and S2-H1 and records decision S2-Q1 (SQLite's
   `-wal` / `-shm` next to a database opened by the shell). It opens two low items left over from S2-2:
   S2-5 and S2-6.
14. 2026-12-04, step-2 final check (this document): `f57b89d` (bridge: fail closed on stored hosts
   that cannot be converted; canonical subdomain sublabel), with the QA suite of `c054494`. It closes S2-5
   and S2-6, and "Fixable now" is empty for step 2.
15. 2026-12-05, step-3 audit: `8d6f20c..c399535` on `step-3-oauth-imap` (`d27d62c`..`ee5d95a`: OAuth PKCE
   loopback, keyring, TLS, read-only IMAP, account engine, CLI `auth` / `imap`, six Tauri account commands,
   UI accounts; `c399535` adds only a store re-export and a Makefile line). It added the step-3 protection
   sections below, records F2 and F3 as implemented, and opens three low items in "Fixable now"
   (S3-1..S3-3).
16. 2026-12-05, step-3 fix re-audit: `b1148c4..bd18782` (`cdae410` loopback, `abf2f5f` shell cancel,
   `e50fb5e` check-net, `bd18782` imap: per-response cap, quoted LIST names, `highestModSeq`; plus the QA
   suites of `3eb328c`). It closes S3-1, S3-2 and S3-3 and opens one low leftover of S3-2 (S3-4).
17. 2026-12-06, step-4 audit: `31ca1c0..8e68b69` on `step-4-scan` (`37af416`..`8e68b69`: the `UID FETCH`
   grammar and streaming reader, the scan engine, the store lock and scan-state reads, the CLI `scan`, the three
   shell commands, the scan UI, `check-net` checks 4–6). It adds the step-4 protection sections below, records
   F2 (step 4), F4-IMAP, G6-EXISTS and UI-lock as implemented, closes S3-4 (fixed by `d4ccd2a`, verified), and
   opens three low items (S4-1..S4-3).
   Addendum (2026-12-07, `8e68b69..5713663`): `4d6e47e` (S4-1..S4-3), `6f495c1` (CLI start message), `65f272f`
   (the scan honours `ScanTimeouts::idle` and `fetch_total`), `5713663` (writer slot reserved before the FETCH,
   R5-1 header benches), QA commits `fab3b7a`, `2f4f7f8`, `b56699c`. It closes S4-1, S4-2 and S4-3 (S4-3 with an
   accepted remainder) and opens nothing.
   Second addendum (2026-12-08, `5713663..a2278b4`): `4ddc6ef` (1,000-message chunks, 400 B/message budget
   estimate), `1c0b0d2` (bench), `a2278b4` (`serde_json` 1.0.157 for RUSTSEC-2026-0649 / 0650, the stack overflow
   reproduced on 1.0.154 with the shell's `raw_value` feature and refused on 1.0.157). Figures updated in the
   engine-caps, budget, hostile-JSON and dependency sections; no documented hostile bound changed; opens nothing.
18. 2026-12-13, step-5 audit: `583d641..e127458` on `step-5-sync` (`198f6df`..`e127458`: spec 05, the two new read
   shapes and their readers, the fake's mutation overlay, the sync engine and live-model cache, the CLI `sync`,
   the sync DTOs and UI). It adds the step-5 protection sections below, records F2 (step 5) as implemented, and
   opens one medium and one low item (S5-1, S5-2).
19. 2026-12-14, step-6 audit: `4c1642b..b12a67f` on `step-6-attachments` (`fadf502`..`b12a67f`: spec 06, the
   structure line and its streaming parser, the fake's structures and faults, the attachments pass with the
   bisection of oversized windows, the store hints, the CLI `attachments`, `ScanRunRequest` and the pass UI). It adds
   the step-6 protection sections below, records F2 (step 6) as implemented, and opens three low items
   (S6-1..S6-3). S5-1 and S5-2 were not re-audited in this pass (out of the brief).
20. 2026-12-15, step-6 fix re-audit: `b12a67f..e373bab` (`b065827` S6-2, `2b12697` S6-1 and S6-3; the later commits
   change tests, benches, docs and the Makefile only, no product source). It closes S6-1, S6-2 and S6-3, each
   checked with a probe that fails again when that one fix is removed (S6-2: re-measured), and opens three low items
   (S6-4..S6-6). S5-1 and S5-2 were again not re-audited.
21. 2026-12-15, step-6 fix re-audit: `d2cb8ef` (S6-4, S6-5, S6-6 and the corrected S6-1 bisect test; `2e41a40` after it
   changes only the test store of `crates/auth/src/testing.rs`). It closes S6-4, S6-5 and S6-6, each checked with
   probes and with a scratch copy that lacks only that fix, corrects the I28 test-coverage text of round 20, and
   opens one low item (S6-7). S5-1 and S5-2 were again not re-audited.
22. 2026-12-16, last audit before the merge of step 6: `88e5464` (S6-7) and the step-5 fixes of `7bd659d` (S5-1, S5-2)
   as they stand there after the step-6 changes. It closes S6-7, S5-1 and S5-2, each checked with probes and with
   scratch copies that lack only that fix, and opens one low item (S5-3: the byte cap of S5-2 undercounts).
23. 2026-12-18 to 2026-12-20, step-7 audit: `9ed8d5f..3855480` on `step-7-purgatory` (spec 07, the fake's write
   mode and oracle, the trash move guard policy, `UID MOVE` grammar, ids read and `UidSet`, the bridge contract and UI,
   the decisions, frozen plan and store journal, `TrashMoveSession`, the engine run, the CLI and the three Tauri
   commands). It adds the step-7 protection sections below, records F1 and F2 (step 7) as implemented with the
   deviations of spec 07 section 20, and opens one medium (S7-8) and seven low items
   (S7-1..S7-7). Fake Gmail on loopback only; no real account, no real database, no `--real-account`.
24. 2026-12-20 to 2026-12-21, step-7 fix re-audit: `faebb74..40a1b57` (spec 07 amendment `cd7dad4`, serde 1.0.230
   `c3dfaa1`, S7-5 and S7-6 `d20123c`, the fake's drafts and stars `281dd1a`, the ids read of `\Draft` `4053e04`,
   contract v2 `f265b50`, the engine, store and CLI amendment `e527ac1`, the native window `40a1b57`, with the QA
   suites present in those commits). It closes S7-1, S7-2, S7-3, S7-4, S7-5, S7-6, S7-7, the draft half of S7-8 and the
   step-7 QA-2 finding (each reproduction rerun on HEAD and on a scratch export of `faebb74`), records the other half
   of S7-8 as accepted by the user, adds the protection sections of the native window, the confirmer seam and `rfd`,
   and opens two low items (S7-9, S7-10). Fake Gmail on loopback only; no window was opened by the auditor.
25. 2026-12-21, last check before the merge of step 7: `8fe45d6` (S7-9, S7-10, QA-3), `8a8d6ba` (a benchmark test and
   docs only, checked) and the spec commit `c31858c`. It closes S7-9, S7-10 and QA-3 and opens one low item (S7-11: the
   cool-down can be skipped by alternating accounts or by a cancel).
26. 2026-12-21, final check before the merge of step 7: `15b6594` (S7-11), with `203adfc` (docs, a store test folder
   and one `qa-step7` Makefile line; no production code). It closes S7-11 and opens nothing.
27. 2026-12-21, step-8 audit: `9561b33..74910ca` on `step-8-polish` (spec 08, packaging, CI, check 9, the WebView2
   arguments, the platform gate, `auth client --import`, S5-3, the welcome card, About and OAuth help). It records that
   the Windows desktop app contacted Microsoft from step 2 until `46d43fb`, closes S5-3, adds the step-8 protection
   sections, and opens two medium (S8-1, S8-2) and nine low items (S8-3..S8-11). No real account or database; no app,
   installer or `make dist` was run by the auditor.
28. 2026-12-22, step-8 fix re-check: `f418e1f` (S8-3, S8-8, S8-9, S8-2 documented), `fc35b2f` (`nativeConfirm` on the
   batch list), `f4d596a` (S8-1, S8-4, S8-5, S8-6, S8-10), `68878f2` (S8-11), with the spec amendment `0d9399d`. It
   closes S8-4, S8-5, S8-6, S8-8, S8-9, S8-10 and S8-11, and S8-1 for the CLI. S8-2 becomes an accepted residual risk.
   S8-3 stays open and S8-7 is half done. It opens three low items (S8-12..S8-14). No network probe, no build, no
   installer, no app run.
29. 2026-12-22, last step-8 check: `b3c01dc` (S8-3: the switch name, `examples/webrtc_probe.rs`, `lockdown::probe_window`),
   `a502a07` (S8-12, S8-13, one build, QA's 14 gaps of the release scripts), `befc08b` (S8-7, S8-14: the user guide).
   It closes S8-1, S8-3, S8-7, S8-12, S8-13 and S8-14, and opens nothing. No network probe, no build, no installer, no
   app run by the auditor; the run results are the coordinator's.
30. 2026-12-22, the trash move's outcome observation after the first real move: `a0009bc` (UI wording), `cb1b33f` (spec 07
   amendment), `6dbb789` (`NOOP` and new connections before an item is `Failed`, a `Failed` item found absent later is
   `Moved`, S2 on a new connection, the fake's per-session view). It corrects the step-7 sentences that the real use
   proved wrong and opens one low item (S7-12). Fake Gmail on loopback only.
31. 2026-12-22, `3b0f711` (the result card counts the rest of the batch), `3beb081` (the CLI's rest line, `WAITING`
   column and the dry run's `unchecked` line), `dc3e7d4` and `8ec9c76` (the "Mettre à jour" button of a resumed
   batch). No engine, store, shell or wire change in the range. It closes S7-12 and opens one low item (S7-14), closed
   the same day by `f32bb6e` (the rest is "still to move or to check"). Fake Gmail on loopback only.
32. 2026-12-22, step 9 (`04b9736..d9fa46c`): the app password (`AppPassword`, a second keyring entry kind, a method mark
   in `meta`), `AUTHENTICATE PLAIN` with a guard bound to the connection's mechanism, one credential seam with a
   refusal gate, two Tauri commands (seventeen permissions), the CLI's `--app-password-stdin` and
   `--app-password-prompt` (`rpassword` 7.5.5), check 10. Opens five low items (S9-1 to S9-5). Fake Gmail on loopback
   only; no real account and no real password.
33. 2026-12-22, the step-9 fixes (`902ec3b..9efdab1`): `parse` counts before it copies and ignores every Unicode white
   space and 17 invisible characters (cap 256 bytes), `LoginStatus.replaced` and its notes, logout of both keyring
   entries, the new texts, the CLI guard that skips the values of known options, `EngineConfig.resolve_client`, general
   autofill off. It closes S9-1 to S9-5 and opens three low items (S9-6 to S9-8). Fake Gmail on loopback only.
34. 2026-12-22, before the merge of 0.10.0 (`2778f16..0be9aaa`): the CLI guard walks the arguments by scope and joins
   neighbouring positionals (`a207717`), `removedHere` is `false` only on a failed deletion (`1fe262b`), the clipboard
   hint and the note naming the old vault entry (`d6895e2`), the stdin cap on content only (`be3084d`). It closes S9-6
   to S9-8 and opens one low item (S9-9). Reading and probes of an existing binary only; no build.
35. 2026-12-23, the rename of the only write path (`072f5f1..9385a81`): `purgatory` becomes `trash` / `TrashMove` in the
   crates, the shell, the UI, the scripts and the French texts; two tests pin the stored digest and record. Both sides
   were compared token by token, and every guard was tried with a violation under its new name. Opens nothing.
36. 2026-12-23, the rename of the product (`ee85eed..d956c22`, spec 11): MailScan becomes WhosMailing in every name, with
   new storage names and no migration; check 12; a database written by 0.10.0 as a fixture. Opens nothing.
37. 2026-12-23, the French and English interface (`ae35704` and `31f1b8b`, spec 12): the native window in the language of
   the request, the language list in the bridge, the page's registry and preference, a bilingual installer, seven text
   files. Audited on an export of `31f1b8b`, with probes and planted violations. Opens three low items (S12-1 to S12-3).
38. 2026-12-23, the follow-up (`5129da1`, `ba192fe`): the fixes of S12-1 to S12-3, one block per language in `confirm.rs`,
   guides derived from the language codes, the sidebar's sync button, two moved folders. Audited on an export of `ba192fe`.
   It closes S12-1 to S12-3 and opens one low item (S12-4).
39. 2026-12-23, the public release (`main..8fd2178` on `feature/public-release`, spec 10): the Store version's own names,
   the MSIX and its probe, the site, the public source folder, check 11, the publishing guide. It closes S12-4 and opens two
   medium (S10-1, S10-2) and four low items (S10-3 to S10-6).
40. 2026-12-23, the follow-up (`8fd2178..af675cb`): the fixes of S10-1 to S10-6, a stricter Store variable, manifest and
   package check, three scripts moved to `scripts/public/`, the guide in twelve steps. It closes S10-2 to S10-6, and S10-1
   but for one path (S10-7), and opens two medium items in the publishing steps (S10-7, S10-8).
41. 2026-12-23, before the first publication on GitHub (`main..663101a` on `feature/github-release`, then the fixes of `ef2b593`): the working notes left
   out of the source archive, the address that the leak scan lets through, the README pages, and the public tree read as a
   stranger would. It closes S10-7 and S10-8. It opened one medium (S10-9) and four low items (S10-10 to
   S10-13), closed by `ef2b593` but for a few sentences, and opens two low items (S10-14, S10-15).

**GitHub release verdict (round 41): NON-BLOCKING for the merge.** No critical, high or medium finding is
open. **Step 5 of the procedure must be run again right after the owner's yes, just before the push** (S10-14).
- No step of the procedure, followed as written, sends this repository, its history, one of its tags or another e-mail
  address. The whole of it was rehearsed with invented names, the push going to a local folder.
- The exported tree (1,092 files at `663101a`) holds none of the working notes, no name, account, e-mail or machine name of the author, no
  home path and no secret. The pictures carry no text metadata, and the map shows demonstration data.
- It also told figures of the owner's own trials and computer. These figures were removed on 2026-12-24 at the owner's request.
- The script tests pass in that tree, no embedded file is missing and no relative link is dead.
- The three README sentences that said too much are corrected (S10-11); the same promise remains elsewhere (S10-15).

**Public release follow-up verdict (round 40): NON-BLOCKING for the merge.** No critical or high finding. **S10-7 and S10-8
must be fixed before the publishing guide is followed.**
- The Store version refuses any `WEBVIEW2_USER_DATA_FOLDER`, so no spelling of a path matters any more.
- A second application, another executable, an unknown attribute and a document type are refused in the manifest.
- The privacy page, the Store texts and the About panel now say what Microsoft gives the publisher. No false sentence was found.
- The moved scripts are all judged by check 11, and a missing one is a finding.
- A correction made after the tag exists is not in the source archive (S10-7). A pasted block whose first line fails goes on
  inside the private project (S10-8; it was already so in round 39, which missed it).

**Public release verdict (round 39): NON-BLOCKING for the merge.** No critical or high finding. **S10-1 and S10-2 must be
fixed before anything is published**: what is published cannot be taken back.
- The Store version takes its database, client file, web view folder and keyring service from one module. The command line,
  `WHOSMAILING_DB` and the plain name of a direct folder in `WEBVIEW2_USER_DATA_FOLDER` cannot lead it to the direct version.
- A marker that is not exact ends the process with nothing created (tried on a built executable, in a redirected profile).
- The packages found in `target/` hold the closed list of files, no builder path and no DLL foreign to Windows.
- Two medium items are about words and order, not code: removing a private file from the public folder does not remove it
  from the source archive that the next step uploads (S10-1), and the privacy page says that the author receives no
  statistics and no crash report, which Microsoft's own pages contradict for a Store app (S10-2).

**Languages follow-up verdict (round 38): NON-BLOCKING.** No critical, high or medium finding. S12-1 to S12-3 are fixed.
The window keeps its guarantees after the regrouping, and its new text is true: Gmail deletes for good after 30 days. The
installer list is still made of fixed names and never of a folder listing. The sync button cannot act on an account that is
not the only one shown, nor on demo data. The moved folders keep their guards. One low item: the refusal of a badly named
language file in `dist.py` ends in a `NameError` instead of its message (S12-4, fails closed).

**Languages verdict (round 37): NON-BLOCKING.** No critical, high or medium finding.
- The yes is read with the button label of the window that was shown. Every other label, the other language's included, is
  a refusal. The 1 s rule, the 3 s cool-down and the single window are shared by the languages: with the production delays,
  a French request made right after a refused English window shows nothing for 3 s, and the other way round.
- The page sends one closed code more, and no text. A missing, unknown or badly cased code refuses the whole request.
- The two texts of the window hold the same lines, figures and warnings.
- Permissions (seventeen), CSP, `lockdown.rs`, `check_network_surface.py`, manifests and lockfiles are unchanged.
- The app-password field is empty after a language change, and no store, preference or DOM text holds the value.
Three low items: the app-password source scan no longer looks at the code files of `app/src/locale/` (S12-1), the typed
count of a large move refuses the number as English shows it (S12-2, fails closed), and the English guide names the
uninstaller's box in French (S12-3).

**Product rename verdict (round 36): NON-BLOCKING.** No critical, high or medium finding.
- Both sides were mapped to common names and compared token by token (1,025 files before, 1,028 after). In production code
  the rest is import order, line wrapping, one comment, the name of a development-only type, the fake Gmail's test
  password (still 16 letters), the `.gitignore` line of the fixture and check 12. Both lockfiles are equal once the names
  are mapped. The JSON goldens, the capability file and `lockdown.rs` are byte-identical.
- Seventeen permissions, the CSP, the WebView2 arguments and the six destinations are the same. What changes outside the
  machine is one word: the user agent sent to Google's token and revocation URLs is now `whosmailing`.
- Each guard that names a crate, a path or a variable was tried on a copy with a violation under the new names: ten
  planted, ten caught. Of 19 more plants against check 12, nine spellings of the old name were caught and ten evasions
  or exclusions were not (they are listed with the check).
- No code can reach the old data by itself; the uninstaller's data box follows the new identifier (see the two new
  sections, "Step 10").

**Trash naming verdict (round 35): NON-BLOCKING.** No finding. The commit changes names, text and line wrapping only:
- after mapping the names back, the production sources differ by import order, line wrapping, comments, message wording,
  one new line of text in the panel, two exported constants holding the table names, and two new tests;
- the migrations are byte-identical, every SQL statement still names `purgatory_batches` and `purgatory_items`, and the
  digest tag, the fields of the digest and those of `rule_json` are the same, so a `Draft` made before the rename keeps
  its confirm code;
- the guards are as strict as before: each allow-list has the same number of files and folders, and each forbidden token
  with its new name still fails;
- the native window's text is unchanged to the letter (only its keys were renamed). It still says that Gmail keeps the
  messages 30 days and that MailScan never deletes for good.

**0.10.0 verdict (round 34): NON-BLOCKING.** No critical, high or medium finding. S9-6, S9-7 and S9-8 are fixed:
- the code in four unquoted groups, before or after `auth login`, is refused without echo;
- a switch from an account whose old credential was already missing no longer reports one left behind;
- the hint says how to clear Windows' clipboard history.
The new note naming the old vault entry is true for keyring 3.6.3 on Windows: the target is `<user>.<service>`, so
`google:<address>.MailScan` or `apppassword:<address>.MailScan`. The one low item it opened (S9-9: a code typed after
`auth` without `login` was echoed by clap) was fixed after the round by `16e447d`, checked by reading only. Accepted
limit: a code whose groups are root subcommand names, split around the real command, is not refused.

**Step-9 fixes verdict (round 33): NON-BLOCKING.** No critical, high or medium finding. S9-1 to S9-5 are fixed.
- The wider set of ignored characters lets nothing through to the wire: every ignored character is dropped, and what
  is sent is still exactly 16 letters `a` to `z`. It makes no meaningful number of extra real Google passwords pass:
  only one whose non-letters are all Unicode white space or the 17 invisible characters.
- The switch notes are true offline and without an OAuth client. In both cases no revocation is confirmed, so the note
  is shown.
- Logout of both entries touches only the two entries of that address, under `MailScan`. It revokes a leftover OAuth
  grant, and revoking was the intent.
- `resolve_client` is `false` only in `EngineConfig::fake`, which exists only under `fake-endpoints`, so a release
  build cannot get it. It could only make the OAuth path refuse anyway.
- General autofill is off in every web view.

Three low items remain:
- the CLI guard misses the code typed as Google shows it, in four groups without quotes. Clap then echoes the first
  group, and the user is not told to replace the code (S9-6);
- the CLI note after a switch says the old credential "could not be removed from this computer" even when there was
  none (S9-7);
- the clipboard hint says copying another text erases the code, although Windows clipboard history keeps it (S9-8).

**Step-9 verdict (round 32): NON-BLOCKING.** No critical, high or medium finding. An app password reaches the wire only
as the one SASL line after `AUTHENTICATE PLAIN`. That happens only over the validated TLS connection to the fixed
`imap.gmail.com:993`, after the pre-authentication `CAPABILITY` announced `AUTH=PLAIN`, and on a connection whose guard
was built for PLAIN. `LOGIN` stays refused by the guard, banned by clippy, and absent from every source (check 10). A text
that is not 16 letters `a` to `z` once spaces are removed is refused before any network, keyring or database access.
That holds at all three entry points (shell, CLI, engine type). A refused password is stored nowhere. Each connection
makes one attempt. The gate serializes connections until one succeeds and stops all of them once Gmail refuses. The
OAuth path and the trash move grammar are unchanged apart from the mechanism-bound `AUTHENTICATE` line.

What remains is memory residue, the wording shown to the user, and two silent failures of the method switch:
- the refused input of `AppPassword::parse`, which is likely a real Google password, stays in freed memory (S9-1);
- a failed revocation of the old OAuth grant, or a failed deletion of the old app password, is not told to the user, and
  the switch back to Google never says that the app password still works at Google (S9-2, S9-3);
- the app says the code "ne sert qu'à MailScan", although anyone who holds it has full access to the mailbox (S9-4);
- the CLI says "nothing was read" to a user who has just put the password in their shell history (S9-5).
Lock-out is bounded per process, not across processes: every CLI command, and every start of the app, can make one more
failed attempt with a revoked password.

**Trash move reports and update verdict (round 31): NON-BLOCKING.** No critical, high or medium finding. The range
changes only the CLI's text, the page's text and one button; the engine, the store, the shell and the wire are untouched.
"Mettre à jour" cannot move anything without the native window. It calls the same `trash_apply` with the code of the
dry run, so the shell's platform gate refuses it where the window is not verified (the button is disabled there and the
store sends nothing either). A double click sends one run: the store leaves the `confirm` step before its first `await`,
and the scan slot refuses a second run. The page cannot add anything to that call (account, batch id, code). The engine
decides on Gmail's state at the time of the click, not at the dry run: an item still in All Mail goes back to
`Queued` and needs S1, the window and S2 before it moves. So "sans rien déplacer" holds on every path that does not open
the window. If something reappeared since the dry run, the window opens: Cancel is its default and a yes within 1 s is
refused. S7-12 is closed. The CLI's extra read uses the hardened open path. It can turn a dry run that succeeded into
exit 3 with no report printed, and it writes nothing. One low item, the CLI calling `Sending` items "not attempted
yet" (S7-14), is fixed by `f32bb6e`.

**Trash move observation verdict (round 30): NON-BLOCKING.** No critical, high or medium finding. Nothing new can be moved
on Gmail: a `UID MOVE` is still sent only for UIDs verified twice after a confirmation, never twice in one run, and a
rerun sends one again only after a new S1, a confirmation and a new S2. What the fix can get wrong is local only:
- a UID that one round's answer omits or answers unreadably is recorded `Moved` and its local row deleted. This
  holds for every round, and for `Failed` items on a rerun as well as `Sending` ones;
- a message that left All Mail for another reason (the user deleted, spammed or trashed it in Gmail meanwhile) is
  reported as moved. Archiving keeps it in All Mail, so it is still `Failed` there.
Both are bounded to the UIDs of a move that was confirmed and sent. One low item: after a slice still shown, the rest of
the batch is not attempted and no report says so (S7-12).

**Step-8 verdict (round 29, final): NON-BLOCKING, and "Fixable now" is empty for step 8.** Every S8 item is fixed except
S8-2, which is an accepted residual risk. Two residuals are recorded with the WebView2 section: WebView2's IPv6
reachability probe, and the fact that the smoke test's UDP rule depends on Chromium logging every UDP send.

**Step-8 verdict (round 28): NON-BLOCKING.** No critical, high or medium item is open; S8-2 (medium) is now an accepted
residual risk. **S8-3 is not fixed:** the WebRTC switch that `f418e1f` added, `--force-webrtc-ip-handling-policy`,
appears nowhere in the binaries of the local WebView2 159.0.4402.72. The runtime holds `webrtc-ip-handling-policy`,
in its table that maps switches to prefs. An unknown switch is ignored without a word, so the page can probably still
send UDP; this was read from the binaries, not run. S8-1 is verified on the remapped CLI only (0 hits, 878 in the old
build); the app and the installer of the build in progress were not scanned.

**Step-8 verdict (round 27): NON-BLOCKING for the merge.** No critical or high finding. **S8-1 must be fixed before any
binary is given to anyone:** the release executables hold the builder's home path, and so the OS user name, hundreds of
times. S8-2 (crash reports of the web view) rests on what the auditor knows of WebView2's documented default (not
looked up again) and on the code; it was not reproduced. The nine low items are in "Fixable now (step 8, round 27)".

**Correction to every earlier version of this document.** It said that MailScan has "no telemetry" and that the
webview cannot "reach the network". For the Windows desktop app that was **false from step 2 until `46d43fb`
(2026-12-21)**. MailScan's own code sent nothing, but WebView2, the browser engine that draws its window, contacted
Microsoft by itself: `config.edge.skype.com` (configuration), `edge.microsoft.com` (component updates),
`ecs.nel.measure.office.net` (reporting) and a proxy lookup. The developer saw it in Chromium's network log of the
packaged app on demo data. Every desktop run in that period is affected, those on the user's real database included. No
mailbox data was reported in those requests, but this audit did not see the log and cannot prove it; such requests at
least show the machine's IP address and the engine's version. Twenty-six passes missed it, because they checked
MailScan's code and the page, never the engine's own traffic. The CLI and the browser mode do not embed WebView2.

**Step-7 verdict (round 26, final before the merge): NON-BLOCKING, and "Fixable now" is empty for step 7.** No
critical, high, medium or low item is open.
- **S7-11 fixed.** One cool-down for the whole process (`Gate`), started by `OpenGuard::drop` in the dialog thread when
  the window really closes, unless the answer was a real yes. The two round-25 probes rerun on `15b6594` (scripted
  presenter, cool-down 3 s): A refused, B refused, A again: both later requests refused, **one** window in all (was
  three); a request aborted while its window was open, the leftover window then closed: the next request, for another
  account, refused without a window and the gate cooling (was a window at once).
- **The race the developer describes holds.** When the user clicks yes, the dialog thread may drop the guard before
  `ask` reads the answer (cool-down started) or after (`confirmed` already set, none started); `ask` then clears it.
  Between the two, no window can open (the cool-down blocks it), and `ask` has no await between reading a yes and
  clearing it, so an abort cannot land there. Probe: 300 yes rounds with click delays of 0 to 6 µs: never a cool-down
  left after a yes, the next request always got its window. A confirmed run then holds the scan slot until it ends, so
  no second window can open meanwhile.
- **A window that could not be shown** now starts the cool-down too (probe: refused, then the next request refused
  with no window); this only refuses more.
- **Fail-closed behaviour unchanged.** After the 1 s minimum, `Cancel`, `Ok`, `Yes`, `No`, an empty `Custom` and an
  unshown window are refusals; a yes at 900 ms is refused, at 1.1 s it confirms; one window at a time. The whole
  `mailscan-app` package passes (194 tests, the auditor's probe included); `make check-net` passes.
- **Still open for step 7, outside "Fixable now":** the accepted S7-8 remainder (accepted by the user), the Linux
  window that never confirms (fails closed, planned for step 8), the window never shown by the auditor on any OS, no
  macOS build, and the other accepted limitations of the step-7 sections.

Round 25 verdict, kept for the record: **NON-BLOCKING.** No critical, high or medium finding; one new low item.
- **S7-9 fixed.** The window has a line `Compte Gmail : <address>` (the address the run signs in with, which
  `AccountEmail` keeps to printable ASCII, so no look-alike host) and, right under the summary, a warning line when
  the batch holds sent mail. Probe h4 rerun: Box=`Received` shows `a@gmail.com`, 54 messages, no warning; Box=`Sent`
  shows `a@gmail.com` and "dont 9 messages que vous avez envoyés" for 9 of 9.
- **The sent count outside the record and the digest is acceptable.** It is counted for S1 from the `SENT` bit of the
  model the run loaded (a row the model lacks counts as sent). The page cannot touch that bit, so the S7-9 threat (a
  compromised page) is closed. A writer of the database can clear it and so remove the warning, but the same writer
  can already put sent mail in a plan under a forged sender (P5) and recompute the digest; a count in the record would
  not stop it. That is the S7-8 risk the user accepted on 2026-12-20, and no new kind of attacker gains anything.
- **S7-10 fixed, with a leftover (S7-11).** A yes less than 1 s after the window was presented is a refusal (probe: a
  click at 900 ms is refused, at 1.15 s it confirms). Every window that was shown and did not end in a real yes
  (refusal, timeout, closed channel, a too-fast yes) starts a 3 s cool-down for that account, during which a request
  is refused without a window and does not extend the delay; a different batch of the same account is held back too.
  The race between two requests cannot happen through the shell: the scan slot admits one run, and a run ends only
  after its refusal was recorded. But the cool-down remembers **only the last refusal**: with two connected accounts a
  page can alternate them and get a window each time (probe: A refused, B refused, A's window shown at once). And a
  request that the engine aborts (a `scan_cancel`, or the engine's own 10-minute bound firing first) records nothing,
  so the next window comes as soon as the user closes the orphaned one (probe: aborted, closed, next window at once).
- **QA-3 fixed.** Item sizes changed to 1 while the window was open: the summary reported 23,701,454 moved bytes, the
  sum of the run's own list, for 21 messages.
- **Fail-closed behaviour unchanged.** Every answer but `Custom(go label)` after the minimum time is a refusal
  (`Cancel`, `Ok`, `Yes`, an empty `Custom`, a window that could not be shown, all checked again); the timeout still
  refuses; one window at a time.
- **`8a8d6ba`** adds `crates/cli/tests/bench_trash/`, a benchmark JSON and README lines: no production code; the
  benchmark drives the fake Gmail through the hidden `--fake-gmail` flag and never passes `--real-account`.
- **A13 and A14** are now recorded in spec 07 (`c31858c`): A13 (`rfd`) as following from the user's choice of the
  native window on 2026-12-20, A14's first half (old Drafts refused) as an orchestrator decision, its second half (the
  S7-8 remainder) as accepted by the user. Only the native window and the S7-8 remainder are decisions the user made
  themselves.

Round 24 verdict, kept for the record: **NON-BLOCKING.** No critical, high or medium finding; two new low items.
Every round-23 reproduction was rerun on `40a1b57` and on a scratch export of `faebb74` (before the fixes): rows planted after the
digest check (S7-1) moved 20 of 20 before and none after (`planChanged`); the dry run of a CLI `--include-starred`
batch handed out a code that moved a starred message before, and is refused with `unprotectedPlan` after (S7-2); a
16 Mi-character search was accepted before and is `badRequest` after (S7-3); malformed `SELECT`, `ENABLE` and `STATUS`
lines on a writing connection passed the fake's oracle before and are caught after (S7-5); `protectStarred` flipped in
`rule_json` moved a starred message before and is `planChanged` after (S7-7); five relabelled drafts moved before and
are protected after (S7-8 draft half, read from Gmail's `\Draft`); `Done` could be set back to any state before and is
refused after (QA-2). The other half of S7-8 is **accepted by the user** (2026-12-20): five relabelled sent messages
still move under the forged sender.

On the desktop a real move now needs a click on a native window the page can neither draw, script nor click (S7-4,
**decided by the user** on 2026-12-20). The engine asks once per real run, after a read-only verification (S1) and
before any write-capable connection exists; it then verifies again (S2) over S1 only and moves S1 intersected with S2
(probe: a star, a draft and a deletion made while the window was open; 23 shown, the other 20 moved, exactly
S1 and S2). The window's figures and text are built by Rust from the run's own list and the digest-bound record; the
request contributes a batch id and a code. Only `Custom(<go label>)` from the second button is a yes; the first
button is the cancel label; every other outcome, a closed channel, a timeout, a cancel, a panic or a second request
while a window is open is a refusal. The shell holds exactly one confirmer, `NativeConfirmer`; check 8 confines
`MoveConfirmer` implementations, `CliConfirm` and `rfd`. What a page can still do: plan and apply any batch of any
connected account and make the window appear when it wants, as often as it wants; the window does not name the
account and does not say when the batch holds sent mail (S7-9), and it has no cool-down and no activation delay
(S7-10). What a writer of the database can still do is the accepted S7-8 remainder: relabel rows and recompute the
digest, so the window shows its label, sample and sizes (probes h2, h3); the count and the UIDs are still checked
against Gmail. Nothing reaches a write line without the click, and everything a click moves goes to Gmail's Trash.

Not accepted by the user, as far as this audit was told: spec 07 still marks **A13 (the `rfd` crate)** and the first
half of **A14 (old `v` 1 Drafts answer `planExpired`)** as "needs your answer"; both are built. The coordinator reported
user decisions on S7-4 and S7-8 only.

Round 23 verdict, kept for the record: **NON-BLOCKING.** No critical or high finding; one medium, seven low. No path was
found from a scan, a sync, an attachments pass, a plan, a dry run, `status`, `discard`, the read-only verification and observation
connection, a reconnect or an error path to a write line: every session but `TrashMoveSession` runs under
`Policy::ReadOnly`, whose grammar is unchanged and still refuses `SELECT` and `UID MOVE`, and `TrashMoveSession` is
built only by `engine/src/trash/mover.rs` after a confirm code matched the digest recomputed from the stored list
and the read-only verification passed. Under `Policy::TrashMove` the guard releases exactly the shared read lines,
one `SELECT` of the armed `\All` name and `UID MOVE <canonical set of at most 500> "<armed \Trash name>"` after it;
`STORE`, `COPY`, `EXPUNGE`, `UID EXPUNGE`, `CLOSE`, `UNSELECT`, `ENABLE`, every read and every other name are refused
and poison the stream. The armed names come from SPECIAL-USE attributes of the write connection's own `LIST`
(exactly one selectable `\All`, exactly one selectable `\Trash`, distinct, printable ASCII). A move set is a slice of
the verified UIDs, and a range merges only UIDs that are all in it (`5:9` cannot appear unless 6, 7 and 8 were
verified). No hostile answer can widen what moves: a lie in the verification can only skip items, a lie in the
observation can only make the local cache wrong for UIDs that were in a confirmed move.

What can still move mail the user did not knowingly confirm needs write access to the **database file** or script in the
**webview**; all of it goes to Gmail's Trash, recoverable for 30 days:
- edited `messages` rows put sent mail or drafts in a plan under another sender's name, and the confirmation shows the
  forged sender (S7-8, medium, reproduced);
- editing `protectStarred` in `rule_json` moves mail starred since the last sync, the code unchanged (S7-7, reproduced);
- rows added after the digest check, in the short window while the run connects, are moved (S7-1, reproduced);
- the dry run hands the webview the code of a CLI batch planned with `--include-starred` (S7-2, reproduced), and a
  compromised page has no cumulative cap, which spec 07 understates (S7-4).

The rest: `trash_plan` skips the bridge's 256-character search cap (S7-3); the fake's oracle lets a malformed
`SELECT` through (S7-5, reproduced); check 7 can be evaded by spellings (S7-6, reproduced). No token or peer text was
found in an output (CLI leak suite).

**Step-5 and step-6 verdict (round 22): NON-BLOCKING.** S5-1, S5-2 and S6-1 to S6-7 are fixed and verified (see
"Resolved items"). Open for steps 5 and 6: S5-3 (low, availability only, a server with a valid `imap.gmail.com`
certificate). The one changed condition in the loader only drops `attachments` rows it used to apply; every check,
cap and budget runs before it.

Round 21 verdict, kept for the record: **NON-BLOCKING.** S6-1 to S6-6 are fixed and verified (see "Resolved
items"). No critical, high or medium finding. One low item is open: a pass that the new end-of-run check rejects is
still reported as "up to date", exit 0, when it planned no window (S6-7, reproduced with an edited database).
Nothing reaches Gmail, loses mail or leaks anything.

Round 20 verdict, kept for the record: **NON-BLOCKING.** S6-1, S6-2 and S6-3 are fixed and verified (see
"Resolved items"). No critical, high or medium finding. Three low items are open: splits that end in no oversized
row are not counted by the 256-row cap and reconnect without backoff (S6-4, reproduced); a forged non-text
`attachments.rev` makes every `--rescan` fail (S6-5, reproduced); the new `done_at` gate is skipped when the run wrote
a window, so a stale cached model can still record completion over unscanned rows (S6-6, reproduced with a database
edit). None reaches Gmail, loses mail or leaks anything.

Round 19 verdict, kept for the record: **NON-BLOCKING.** No critical, high or medium finding. No path was found to a write
command, a `SELECT`, a body read (`BODY[`, `BODY.PEEK[`, `RFC822`, `RFC822.TEXT`, `BINARY`), a second fetch item, a
modifier or a sequence set other than one `lo:hi`: the new line `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)` is produced
by one encoder, compared byte for byte by the write guard, and sent only by the attachments worker (I24, I25, I31).
No framer cap was raised (D21 bisects instead). The structure parser stayed linear on every structural bomb probed
(depth, 1,023 leaves, nested `related`, nested envelopes, RFC 2231 segments: 145 to 800 MiB/s through the real
reader) and never grew its scratch. A pass writes only the two attachment flag bits, `attachments` rows,
`imap_usage` and the two `meta` hints (I27), and no file name or media type reached the database, its side files or
the status in a run-time check (I28). The webview can only pick `auto` or `attachments` (still twelve
permissions). The three open items are low: the bisection can record an innocent neighbour as oversized when the
range of its last one-row window still holds an oversized UID that is already scanned (S6-1, reproduced); RFC 2047
decoding of a file name is quadratic within its 1 KiB cap (S6-2, measured 27.5 MiB/s worst case, 14x slower than a
benign name of the same size); a `--rescan` reset that ends before any window is written does not move
`attachments.rev`, so another process's cached model stays stale (S6-3, from reading).

Round 18 verdict (step 5), kept for the record: **NON-BLOCKING.** No critical or high finding. No path was found to a write command,
a `SELECT`, a non-`PEEK` body, `VANISHED`, `QRESYNC` or a `SEARCH` criterion other than `UID <lo>:<hi>`: the two
new lines are produced by one encoder each and compared byte for byte by the write guard, and no sync path
sends anything to the server that could change it (I17, I20). An empty, truncated, unsorted, duplicated,
out-of-window or malformed `SEARCH` answer deletes nothing; deletions and recoveries are applied only after
every window was read and the listed total agrees with `EXISTS` (D10). The sync base moves only in the final
statement of a run whose every stage ended well (I19). No token or server text reaches a sync status, a report
or an error (I23). The shell has no new command or permission (still twelve). The two open items: a tail chunk
that fails in a sync is recovered by the deletion stage and fetched again by the next run, so the **live model
holds duplicate rows** and the stored `exists_count` is inflated (S5-1, medium, reproduced); the flag-and-label
batches of the changes stage are capped in responses, not bytes, and a hostile server with a valid
`imap.gmail.com` certificate can make the process hold about 0.7 GB per queued window (S5-2, low, estimated).

**Step-4 verdict (round 17 addendum): NON-BLOCKING, and "Fixable now" is empty for step 4.** S4-1..S4-3 are
fixed and re-verified with the round-17 probes; the reordered worker of `5713663` releases every writer slot and
every budget reservation on every path and cannot deadlock while the writer thread lives (details in the
budget and engine-caps sections). Round 17 verdict, kept for the record: **NON-BLOCKING.** No critical, high or medium finding. No path was found to a write
command, a `SELECT`, a non-`PEEK` body fetch or an `RFC822` fetch on the IMAP wire: the only new command shape is
`UID FETCH <lo>:<hi> (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS
(FROM TO DATE)])`, built by one encoder and compared byte for byte by the write guard. The FETCH reader stays
linear and bounded on hostile responses (179 MiB/s worst case measured, every bound checked before the bytes
arrive). No token, URL, path or server string reaches a scan DTO, the webview or an error text. The three low
items: a crafted `scan_chunks` row makes a worker panic in debug builds and stops every release run with a false
`dailyBudget` (S4-1); a CLI Ctrl-C during the start sequence releases `<db>.lock` while the abandoned start still
writes (S4-2); the byte counter misses the control connection and `LOGOUT` (S4-3).

**Step-3 verdict (round 16, after the fixes): NON-BLOCKING.** S3-1, S3-2 and S3-3 are fixed and verified
(the S3-1 probe now stops at `TooLarge("response")` with a 10 MiB peak instead of 521 MiB). The fixes open no
path to the wire: the new LIST-name unescaping yields printable ASCII that `async-imap` re-escapes and the
write guard re-parses as one quoted string. One low leftover remains (S3-4: two call forms of `expose` that
`make check-net` still misses).

Round 15 verdict, kept for the record: **NON-BLOCKING.** No critical, high or medium finding. No path was found to a
write command on the IMAP wire: the four layers of the read-only design hold, and every command line the
session can produce is re-parsed by the write guard against a closed grammar (`CAPABILITY`, `NOOP`, `LOGOUT`,
`AUTHENTICATE XOAUTH2` (since step 9 also `AUTHENTICATE PLAIN`, bound to the connection's mechanism),
`ENABLE CONDSTORE`, `LIST "" "*"`, `EXAMINE "<quoted>" [(CONDSTORE)]`, `STATUS "<quoted>" (<read items>)`), with
literals, CR/LF splitting, NUL, unknown verbs and `UID` refused. No
token, code, verifier or client secret reaches an error text, a `Debug` output, stdout or stderr (other
than the authorization URL the CLI prints by design), the database, a DTO or the webview. The fake endpoints,
the test CA and the plaintext credential store are not in the release graph of the CLI or the shell. TLS
validation has no bypass. The three open items are low: a hostile IMAP server can make one connection hold
about 512 MiB (S3-1), the `.expose()` rule of `make check-net` can be bypassed (S3-2), and any local process
or web page that finds the loopback port can end a pending login (S3-3).

**Step-2 verdict (final, round 14): NON-BLOCKING, and "Fixable now" is empty.** No path was found from a
mailbox string, a database file or the webview to HTML or script injection, a navigation, a new window,
the filesystem, a shell, the network, or a write to the database file. The `dispatch` entry point
returned a clean `badRequest` (or a valid answer) for every hostile payload probed, with no panic.
Every step-2 item is fixed:
- S2-1: RTL reordering of addresses;
- S2-2: Unicode stored hosts;
- S2-3: search cost;
- S2-4: cost of long names;
- S2-5: subdomain sublabel;
- S2-6: stored hosts that cannot be converted are flagged;
- S2-H1: `cfg!(dev)`.

S2-Q1 is accepted by decision. What remains is listed as accepted limitations in the step-2 sections and
the accepted-limitations table.

**Step-1 verdict: NON-BLOCKING, and "Fixable now" is empty.** No open item allows code execution, file
corruption, data loss, terminal spoofing, a panic, or unbounded time or memory on a crafted file or header.
The IPv6 pass writes nothing back from decoded text: an address gets the host `[ipv6]` only when its *own*
host, as `mail-parser` returns it, is the fixed sentinel `[198.51.100.77]`, a valid `[IPv6:…]` literal
(round 10: also one that only appears after decoding) or `[ipv6]` itself. No input was found that gives an
address a host its sender did not write for it, or a name another mailbox's text. The pass is one forward
scan plus one `mail-parser` run (0.14–0.56 ms per 64 KiB value, growth 6–21× for 16× input). The accepted
costs are lost precision (one host for every IPv6 sender, sentinel text in names) and the round-10 drop
rule (QA9 R9-4): in a value that held a literal anywhere, a mailbox whose local part holds sentinel text is
dropped, so one mailbox can be dropped because of a literal elsewhere in the same header. The sender wrote
both, so this only lets a sender hide their own mailbox.

## Threat model

WhosMailing is a local-only desktop tool. It has no server, and its own code has no telemetry. The web view engine it
embeds is third-party code with its own traffic: on Windows it contacted Microsoft until `46d43fb` (step 8), see "Step 8:
WebView2 kept off the network". In later steps it will hold Gmail
OAuth tokens (OS keyring) and an IMAP session with full mailbox access. In step 1 the attack surface is:

1. **Header bytes from arbitrary internet senders** (`From`/`To`/`Date`). They are hostile. They reach
   `whosmailing-headers` today through `headers parse --value`, and through the IMAP scan from step 4.
2. **SQLite files on disk** that may be foreign, corrupt or crafted (`--db PATH`, a copied or synced DB).
3. **CLI arguments**: paths, counts, labels. The local user types them, so mistakes matter more than
   malice.
4. **`unsafe` FFI** used to measure RSS in `crates/cli/src/rss.rs`.
5. **Third-party crates** (`Cargo.lock`), checked by `cargo deny`.

Step 2 adds:

6. **The webview** (Tauri 2 / WebView2 on Windows, a browser tab in web mode). It renders strings from the
   two sources above, so it is a spoofing and injection target. Its own code is trusted, but it must not be
   able to reach the filesystem, a shell, the network or another origin.
7. **The `--db` / `WHOSMAILING_DB` database** that the desktop shell opens. The user chooses it, and it is as
   hostile as item 2.
8. **npm packages** (`app/package-lock.json`): build tools and the runtime bundle (React, zustand,
   d3-hierarchy, `@tauri-apps/api`, fonts).

Step 3 adds:

9. **The IMAP server** (`imap.gmail.com:993`, implicit TLS). Its answers (greeting, capabilities, `LIST`
   names and attributes, `EXAMINE` counters, literals) are hostile input. A server that answers is either
   Google or someone holding a certificate for `imap.gmail.com` that `webpki-roots` accepts.
10. **The OAuth endpoints** (`accounts.google.com`, `oauth2.googleapis.com`): the token and revocation
    responses are hostile input, and they return the secrets the app must protect.
11. **The loopback redirect listener** (`127.0.0.1:<random port>` during a login). Any local process, any
    other local user and any web page open in the user's browser can send it requests.
12. **The OS keyring** (Windows Credential Manager, macOS Keychain, Linux Secret Service): a value read back
    may have been written by another program of the same user.
13. **The client configuration** (`WHOSMAILING_GOOGLE_CLIENT_*`, `oauth-client.json`): a planted file must not be
    able to redirect a code or a token.
14. **The system browser** opened from Rust (`open` crate) with the authorization URL.

Step 4 adds:

15. **`UID FETCH` responses** (`imap.gmail.com:993`): every item of every response (UID, size, dates, flags,
    labels, the header literal) is hostile, and the header bytes come from arbitrary internet senders (item 1).
16. **The scan state in the database** (`mailboxes`, `scan_chunks`, `imap_usage`): read back at every start and
    as hostile as item 2.
17. **Concurrent runs** on one database (the CLI `scan`, the shell's scan, `demo generate --force`).

Step 5 adds:

18. **`CHANGEDSINCE` and `UID SEARCH` answers** (`imap.gmail.com:993`): flags, labels, mod-sequences, unsolicited
    `FETCH` / `EXPUNGE` / `EXISTS` lines and the UID lists that decide **local deletions** are hostile input.
19. **The sync base and the live-model cache**: `mailboxes.highest_modseq`, `exists_count`, `last_sync_at` read back
    from a hostile database, and a model kept in memory between two runs of one process.

Step 8 adds:

20. **The web view engine itself** (WebView2 on Windows, WebKit elsewhere): its background requests and crash reports
    are not made by the page, so the CSP and the capability do not see them.
21. **What is distributed** (archive, installer, source archive): what it says about its builder, and what installing
    and removing it does to the user's files and registry.
22. **The build and CI scripts**, which run on the developer's machine next to real data, or on GitHub's runners.

Step 9 adds:

23. **A password typed or pasted by the user**: an app password, or by mistake their real Google password. It crosses the
    page, the IPC, the CLI's stdin or console, and memory that WhosMailing does not control.
24. **The app-password keyring entry** (`apppassword:<email>`) and the **method mark** (`meta` key
    `account.<id>.auth`). Both are read back, so as hostile as items 2 and 12.
25. **Google's app-passwords page**, opened in the user's browser by Rust (never requested by WhosMailing).

Assets: the user's files (no unintended deletion), the integrity of the local DB, the availability of the
app (no crash or hang on bad input), the integrity of the user's terminal and UI (no spoofing), and from
step 3 the OAuth tokens (refresh token, access token, authorization code, PKCE verifier) and, from step 9, the app
password (and the user's real Google password typed by mistake, which must never be kept), and the read-only
guarantee on the server side (no write command can reach the user's mailbox), and from step 4 the user's
Gmail IMAP availability (the daily download limit and the connection limit), and from step 5 the integrity of
the local copy against wrong deletions, updates or invented rows driven by server output.

## Protections in place

### Parameterized SQL only
**Location** `crates/store/src/write.rs`, `crates/store/src/db.rs:L220-L231`, `crates/store/src/schema.rs:L104-L118`
**Language** Rust 1.99
**Description** All SQL that carries data uses bound parameters (`?1…`) through `prepare_cached`. The
only SQL built with `format!` is the `PRAGMA user_version / application_id` statement. It interpolates
two compile-time constants (`SCHEMA_VERSION`, `APPLICATION_ID`), because PRAGMA arguments cannot be bound.
**Rationale** No SQL injection is possible from addresses, names, labels, mailbox names or rule JSON.
**Limitations** (accepted) No lint enforces the rule mechanically. Review covers it.

### Database identity and version checks at open
**Location** `crates/store/src/schema.rs:L69-L102` (`identify`), `crates/store/src/harden.rs:L736-L840`
(`check_header_read_only` L758)
**Language** Rust 1.99
**Description** `identify` (read-only) rejects these files:
- a file whose non-zero `application_id` is not `MSCN` (`Corrupt`);
- a negative or oversized `user_version` (`Corrupt`);
- a schema newer than the binary (`SchemaTooNew`);
- a version-0 file that holds any `sqlite_schema` object (a foreign DB). The test uses `SELECT EXISTS`.

`migrate` reads the identity again under its `IMMEDIATE` transaction and runs every pending migration in
that one transaction. For a read-only open, the 100-byte header (magic, `user_version`, `application_id`)
is judged **before** SQLite sees the file (G18).
**Rationale** The app never adopts a foreign SQLite DB as its own and never migrates unknown data. A
refused file is left untouched.
**Limitations** (accepted) When a non-empty `-wal` exists, the header is not authoritative, so only the
magic is checked and SQLite decides (it then creates a `-shm`).

### Exact schema verification
**Location** `crates/store/src/schema.rs:L136-L231` (`normalize` L144, `read_objects` L149,
`verify_schema` L199), called from `crates/store/src/db.rs:L103-L171`
**Language** Rust 1.99
**Description** For every file with a WhosMailing version, every `sqlite_schema` row (type, name, tbl_name,
SQL text) must equal what a replay of `MIGRATIONS` creates in a private in-memory DB. An extra object
(view, trigger, table, index), a missing object or an altered definition gives `Corrupt`. The SQL text must
be pure ASCII. Only SQLite's own separators (space, `\t`, `\n`, `\f`, `\r`) are collapsed before comparing.
Recursive-CTE views, string-bomb views and extra triggers are rejected in under 0.1 s.
**Rationale** Views and triggers would let a file run arbitrary SQL inside WhosMailing's queries.
**Limitations** (accepted)
- `rootpage` is not compared. The loader's type, id, key-order and payload checks judge the rows.
- `ANALYZE` / `PRAGMA optimize` would create `sqlite_stat1`. Add such tables to the expected set before
  using them.

### Hardened SQLite connection
**Location** `crates/store/src/harden.rs:L451-L466` (`harden`), `crates/store/src/harden.rs:L26-L66` (limits),
`crates/store/src/db.rs:L95-L171`
**Language** Rust 1.99
**Description** Before the first read, every connection (file, read-only, in-memory) gets:
- `SQLITE_DBCONFIG_DEFENSIVE` on, `TRUSTED_SCHEMA` off, `ENABLE_VIEW` and `ENABLE_TRIGGER` off;
- `SQLITE_LIMIT_LENGTH` = 1 MiB;
- the time-budget progress handler and the watchdog thread.

After validation, it also sets `mmap_size = 0`, `temp_store = MEMORY`, a 16 MiB cache, `busy_timeout` 5 s
and `SQLITE_OPEN_NO_MUTEX`. `load_extension` is not compiled in.

**Round 4 (BUG-5):** the write-side value limits now match what SQLite really accepts:
- `MAX_TEXT_BYTES` = 1 MiB − 6. The limit applies to the whole record, not to the text alone.
- `MAX_LABEL_SET_MEMBERS` = 262,142.
- `MAX_FREE_TEXT_BYTES` = 1 MiB − 8 KiB. It applies to the account email, mailbox name, `meta` key/value
  and trash move rule JSON.
- `MAX_SPECIAL_USE_BYTES` = 4096.

A longer value is `InvalidInput` before any write, never a raw `SQLITE_TOOBIG`. The unit test
`value_limits_match_sqlite` checks each constant against SQLite itself, one byte over and at the limit.
**Rationale** This is a second line behind the schema check. No value can exceed 1 MiB, and nothing can be
memory-mapped from an untrusted file or loaded as native code from SQL.
**Limitations** The length limit bounds each value, not the total. The loader's payload cap bounds the
total.

### Validate before touching; read-only open for read commands
**Location** `crates/store/src/db.rs` (`open_file` L40, `open_file_existing` L46, `open_file_read_only`
L115, `init` / `init_inner` after them), `crates/store/src/harden.rs` (`check_file_size`, `quick_check`),
`crates/cli/src/db.rs:L100` (`load`), `crates/cli/src/db.rs:L156` (`ensure_exists`)
**Language** Rust 1.99
**Description** Before anything is written, `init` checks the identity, the size against the page count
and the exact schema, and runs `quick_check`. Only then does it set WAL mode or migrate, so a refused file
keeps its bytes. `Store::open_read_only` (`SQLITE_OPEN_READ_ONLY` + `query_only`) never creates,
migrates or changes the journal mode. `query`, `detail`, `info` and `__bench-load` use it.
`Store::open_existing` (round 5) runs the same validation read-write but never creates a file or a
directory; `--force` uses it on the old DB. A foreign
WAL-mode file, a foreign rollback file, a wrong `application_id` and a 0-byte file next to a stray `-wal`
all exit 3, create no side file, and keep the same MD5.
**Rationale** Read commands cannot change a file the user points them at.
**Limitations** (accepted) A foreign file that already has a non-empty `-wal` is handed to SQLite, which
creates a 32 KiB `-shm` before refusing it.

### File-level checks: size and `quick_check`
**Location** `crates/store/src/harden.rs:L504-L551` (`check_file_size` L504, `quick_check` L534)
**Language** Rust 1.99
**Description** A file whose length is not a whole number of pages, or that is shorter than
`page_count × page_size` with no WAL frames, is `Corrupt`. `quick_check(1)` runs on every DB up to
256 MiB. Both run under the size-scaled time budget. Shared-page b-trees, DAGs and shared overflow chains
below 256 MiB are rejected quickly (the 17.8 MiB shared-chain file is rejected with "2nd reference to page").
**Rationale** Truncation, shared pages and loops are only visible to an integrity check.
**Limitations** (accepted) `quick_check` is skipped above 256 MiB, which zero padding can reach. Above that
size, key order, the row caps and the payload cap must hold, and each of them bounds time or memory.
The second size test is skipped whenever the `-wal` is non-empty.

### Time budget on every read (progress handler + watchdog)
**Location** `crates/store/src/harden.rs:L217-L449` (`ARMED` L219, `Budget` L247, `Armed` L259, `arm`,
`Armed::drop` L320, watchdog L335-L441, `time_budget` L443), `crates/store/src/lib.rs:L98-L108`
(`StoreError::Timeout`), `crates/store/src/lib.rs:L145-L154` (`read_guard`)
**Language** Rust 1.99
**Description** While a `Budget` is armed, two mechanisms enforce a wall-clock deadline of 10 s + 1 s per
4 MiB:
- SQLite's progress handler checks it every 1000 VM instructions;
- a per-`Store` watchdog thread calls `sqlite3_interrupt` when the deadline passes, and again every 50 ms
  while it stays expired. This catches single-instruction work such as `OP_Count` on a damaged b-tree.

Guards nest: an inner guard restores the outer deadline and the outer operation name when it drops.
Expiry is `StoreError::Timeout { secs, operation }`, for example "reading the pending scan chunks from
the database took longer than 75 s". It is never reported as `Corrupt`.

**Round 4 (F6):** every public read is armed through `Store::read_guard`, and its errors go through
`map_hostile`. The armed reads are:
- open: identity, validation, watermarks;
- `load_model`, `message_count`, `meta`;
- `mailbox_state`, `pending_chunks`;
- `trash_move_batch_state`, `trash_move_items`;
- `imap_bytes`, `quota`.

The unit test `every_public_read_runs_under_the_budget` counts the guards armed for each of them. The
integration suite `crates/store/tests/guarded_reads.rs` covers the read paths end to end.
**Rationale** A crafted file cannot keep SQLite busy forever, whichever public read it is fed to.
**Limitations**
- (accepted) Writes (`save_model`, `migrate`, `persist_*`, `ensure_*`, `set_*`, the checkpoint on close) are
  never armed, so a legitimate long write is never cut off halfway.
- (future, UI) One OS thread (64 KiB stack) per open `Store`. A UI that pools stores should share one
  watchdog.
- The budget bounds time, not memory. The row and payload caps bound memory.

### Validating loader and bounded reads: no trust in values, ids, b-tree shape or payload size
**Location** `crates/store/src/load.rs:L11-L117` (`Payload`, `int`, `text`), `crates/store/src/load.rs:L119-L226`
(dictionaries; label-set member cap L193), `crates/store/src/load.rs:L237-L287` (`load_rows`),
`crates/store/src/load.rs:L289-L340` (attachments), `crates/store/src/load.rs:L346-L370` (`load_snapshot`),
`crates/store/src/harden.rs:L146-L196` (`out_of_memory`, `push_bounded`, `max_rows`),
`crates/store/src/harden.rs:L475-L502` (`db_bytes`, `wal_bytes`, `payload_cap`),
`crates/store/src/scan_state.rs:L265-L292` (`pending_chunks`), `crates/store/src/trash.rs:L219-L262`
(`trash_move_items`)
**Language** Rust 1.99
**Description**
- Every integer goes through a typed read plus a `TryFrom` range check (`gm_msgid` alone is bit-cast, on
  purpose). Texts are capped: 4096 bytes for addresses, hosts and domains, `MAX_TEXT_BYTES` for names and
  labels. A label set may hold at most `MAX_LABEL_SET_MEMBERS` members (round 4).
- Dictionary rows must intern to exactly their persisted id. References are checked against the pools
  loaded so far. Label-set blobs must be sorted, deduplicated multiples of 4 bytes. Dangling `party_id` and
  `label_set` values are rejected.
- **Replay guards.** These keys must strictly increase: `(mailbox_id, uid)` for messages and attachments,
  unlinked host ids, and, since round 4, `uid_lo` in `pending_chunks` and `(mailbox_id, uid)` in
  `trash_move_items`. The last one also covers the replay half of F1.
- **Row caps.** At most `db_bytes / 10` rows for messages, scan chunks and trash move items (`max_rows`).
- **Payload cap (G19).** The bytes of every text and blob read in one load are summed and capped at the DB
  size plus the `-wal` size.
- **Fallible allocation.** Dictionaries use `try_intern` / `try_push_*`. Rows grow in 65,536-row chunks of
  `try_reserve` (`push_bounded` for the scan-state and trash move reads). A refused allocation is
  `Io(OutOfMemory)`, never a panic or an abort.
- **Round 4 (G19-opt).** The row-capacity hint is reserved only after the dictionaries are loaded, so a
  file that the dictionaries or the payload cap refuse never pays for it.

Verified (round 4, release build, Windows 11). The G19 file is 260 MiB: 20,000 `names` rows of
1,040,000 bytes share one overflow chain (19.4 GiB of logical text), and the file is zero-padded. `info`
exits 3 with "names: the values read exceed the 272629760 bytes of the database file" in 387–408 ms.
Peak commit was 766 MiB and peak working set 518 MiB. The round-3 binary on the same file used 1,092 MiB /
518 MiB, so G19-opt saves 326 MiB of commit. The
earlier crafted DBs (negative `size`, TEXT in `day`, dangling `party_id`, 5-byte blob, id 2^32) still give
a clean `corrupt database: …` with exit 3.
**Rationale** Query code indexes pools with ids taken from columns, so validating once at load makes those
lookups safe. A damaged b-tree cannot replay rows or values until memory runs out.
**Limitations** (accepted)
- The memory of a rejected load still grows linearly with the bytes on disk, which is the same order as an
  honest file of that size. The cap counts `-wal` bytes, so the bound is "bytes on disk".
- No cross-column semantic checks (for example, that an address's `domain_id` matches its host's domain).
  Whoever writes the file controls its meaning. The loader guarantees memory, time and index safety only.

### Write-side length caps and consistency guard
**Location** `crates/store/src/write.rs:L56-L147` (consistency guard), `crates/store/src/write.rs:L150-L300`
(`write_pool` L158, label sets L280-L295), `crates/store/src/harden.rs:L198-L214` (`check_free_text`,
`check_max_len`)
**Language** Rust 1.99
**Description** `save_model` refuses (`InvalidInput`), before writing, these values:
- a name or label over `MAX_TEXT_BYTES`;
- an address, host or domain over 4096 bytes;
- a label set over `MAX_LABEL_SET_MEMBERS`.

Free texts are checked against `MAX_FREE_TEXT_BYTES` (round 4). Before each write, the last persisted entry
of every pool must equal the model's entry with the same id. Watermarks advance only after `COMMIT`.
**Rationale** The DB never holds a value the loader would refuse, and a model from another DB cannot
silently cross-link ids.
**Limitations** (accepted) Only the last entry of each pool is compared. This is cheap and catches the
realistic mix-ups.

### Checked and fallible pool accessors
**Location** `crates/model/src/intern.rs:L65-L160` (`intern` L65, `try_intern` L80, `get` L145, `try_get`
L157), `crates/model/src/dict.rs:L97` (`try_intern_sorted`), `crates/model/src/dict.rs:L529` (`try_push_*`),
`crates/model/src/model.rs:L169-L195` (`try_with_capacity`, `try_reserve_exact`, `try_reserve`)
**Language** Rust 1.99
**Description** `try_get` returns `None` out of range. `try_intern`, `try_push_*` and `try_reserve*` return
`Full` / `OutOfMemory` and leave the pool unchanged. `intern` and `get` still panic and are documented as
being for trusted internal data only.
**Rationale** Defense in depth against foreign ids, and no panic on reload.
**Limitations** (accepted) Callers must use the `try_*` forms for untrusted data. The store does.

### Bounded, sanitizing header parsing
**Location** `crates/headers/src/lib.rs:L42-L70` (`MAX_HEADER_BYTES` L49, `cap_header` L55),
`crates/headers/src/address.rs:L11-L445` (`MAX_ADDRESSES` L17, `for_each_address` L82, `IPV6_SENTINEL` L122,
`IPV6_INVALID_SENTINEL` L127, `rewrite_ipv6_literals` L193, `next_ipv6_literal` L222, `build` L262,
`MAP_SLACK` L284, `map_ipv6_host` L292, `split_address` L323, `equals_address` L430),
`crates/headers/src/domain.rs` (`IPV6_LITERAL_HOST` L34, `canonical_host` L152),
`crates/headers/src/salvage.rs:L17` (`salvage`, with the `rewritten` flag),
`crates/headers/src/block.rs:L32-L112`, `crates/headers/src/sanitize.rs:L1-L175` (`is_invisible_or_control`
L150, `has_unsafe_char` L169), `crates/headers/src/cf_table.rs` (generated by
`crates/headers/tools/gen_cf_table.py`), `crates/headers/tests/no_panic.rs`, `crates/headers/tests/sanitize_cases.rs`,
`crates/headers/tests/linear_cases.rs`, `crates/headers/tests/ipv6_oracle.rs`, `crates/headers/tests/qa/qa_round5.rs`
(`b10`–`b14`), `crates/headers/tests/qa/qa_round6.rs`, `crates/headers/tests/qa/qa_round7.rs`, `crates/headers/tests/qa/qa_round8.rs`, `crates/headers/tests/qa/qa_round9.rs`
**Language** Rust 1.99
**Description**
- **Round 4 (F4):** a header value is cut to `MAX_HEADER_BYTES` (64 KiB) at a UTF-8 boundary before
  `mail-parser` sees it, and in every value `split_header_block` returns. `parse_address_list` and
  `first_address` stop after `MAX_ADDRESSES` (1,024) addresses.
- Addresses longer than 320 bytes are rejected, before and after normalization. Round 10: the cap counts the
  address *as returned*. A cheap pre-check rejects any input over 384 bytes (320 + `MAP_SLACK` 64, the
  longest bracketed IPv6 literal plus stripped dots). Then a host mapped to `[ipv6]` is counted as
  `local@[ipv6]` (the written literal's length never decides), every other host is counted as written (the
  old 320 rule, unchanged), and the normalized `local@domain` must also fit in 320 bytes.
- One shared public class, `is_invisible_or_control`, covers:
  - every C0, DEL and C1 control;
  - every General_Category=Cf code point, from a generated table (170 code points);
  - the other Default_Ignorable code points except variation selectors;
  - U+2028 and U+2029.

  A local part or host containing one of them, a variation selector or a non-ASCII space is invalid.
  Display names lose invisible characters, get Unicode spaces turned into ASCII spaces, and are truncated
  to 256 chars.
- Invalid UTF-8 is decoded lossily. Block splitting never indexes directly.
- **Bare IPv6 literals (QA4 BUG-2 `i04`; rounds 5–6: bracketing pre-pass; rounds 7–8: placeholders put back
  after parsing; round 9, `f61dd99`: fixed sentinels, nothing put back):** `mail-parser` reads the `:` of a
  bare `local@[IPv6:...]` as the end of a group name and drops the mailbox, while it parses the IPv4
  spelling `local@[10.0.0.1]` as an ordinary addr-spec. Rounds 5–6 used a second lexer, which disagreed
  with `mail-parser` (R5-1, R6-1). Rounds 7–8 swapped each literal for a unique IPv4 placeholder and wrote
  the literal back into the decoded address and name; decoded text could always spell a placeholder
  (R7-1, R7-3, R8-1) and multiply the write-back (R7-2, R8-2). Round 9 writes nothing back:
  - `next_ipv6_literal` finds every literal (`[`, `IPv6:` in any ASCII case, bytes of `[0-9A-Fa-f:.]`, `]`)
    in one forward scan. A failed candidate resumes at the byte that stopped it, so each byte is read a
    bounded number of times. Text with any other byte before the `]` (a zone id `%eth0`, a space) is not a
    literal and reaches `mail-parser` unchanged; `canonical_host` rejects it as a host.
  - `rewrite_ipv6_literals` replaces a literal whose body is a valid `std::net::Ipv6Addr` with the constant
    `[198.51.100.77]` (RFC 5737 TEST-NET-2), and any other literal with `[198.51.100.256]`, which
    `canonical_host` rejects, so that address is dropped as before. A value without a literal is not
    copied. The value grows by at most 2.3× (`[IPv6:]`, 7 bytes, becomes 16), so 64 KiB stays under
    150 KiB.
  - `mail-parser` runs once on the result. `split_address` normalizes the host as for any other host, then
    `map_ipv6_host` sets it to `IPV6_LITERAL_HOST` = `[ipv6]` when it is exactly `[198.51.100.77]` or a
    `[IPv6:…]` literal that `canonical_host` has already validated (round 10, R9-1: a literal that only
    appears after decoding, `=?utf-8?Q?a=40=5BIPv6:::1=5D?= (c)` or `<a@[IPv6\:::1]>`). That host is the
    mailbox's *own* host, so the replacement is a constant on a field the sender wrote: no text moves
    between mailboxes. Names, comments and group names are never rewritten.
  - Round 10, in `build`: when the value was rewritten (`rewrite_ipv6_literals` returned an owned copy), a
    mailbox whose local part holds either sentinel text is dropped (QA9 R9-4). That is a literal inside a
    quoted local part (`"a[IPv6:::1]"@x.com`), a route, which `mail-parser` keeps in the local part
    (`<@[IPv6:::1]:u@x.com>`), or `a@[IPv6:::1]x@y.com`; keeping it would merge senders that wrote different
    literals. The literal's bytes are contiguous and hold no whitespace, backslash or quote, so
    `mail-parser` returns the sentinel intact and the substring test finds it. A display name equal to
    `local@[ipv6]` or to `local@[198.51.100.77]` is cleared (QA9 R9-3).
  - `salvage` reads the rewritten bytes like any other value and goes through the same `build`, with the
    same `rewritten` flag.
  - `canonical_host` accepts `[ipv6]` exactly (no case or inner-space variant), so an address with that
    host parses back to itself. It is its own registrable domain (`registrable_domain` returns any `[…]`
    host as is), `is_suspicious_host` is `false` for it (any `[…]` host), `display_host` keeps it, and it
    is pure ASCII, so `output::sanitize` prints it unchanged.

  The IPv6 spelling therefore behaves like the IPv4 spelling of the sentinel, whatever surrounds the
  literal (quotes, escapes, comments, routes, groups, folding). `ipv6_oracle.rs` checks it against the
  IPv4 spelling, and the QA round-7 and round-8 forgeries (`qa/qa_round7.rs` `r11`–`r13`, `qa/qa_round8.rs`
  `d01`–`d04`) are active and pass. `d@[IPv6:::1] <real@bank.com>` gives `real@bank.com`, as with IPv4.

  Verified (round 9, `f61dd99`, throwaway probe crate under `target/`, release build, since deleted):
  - Hosts: `x <a@[IPv6:::1]>`, `<<a@[IPv6:::1]`, a literal inside a group and `[IPv6:::ffff:1.2.3.4]` give
    `[ipv6]`; `[IPv6:zz]` and a 9-group body are dropped; `[IPv6:::1%eth0]` is dropped. The sender's own
    `a@[198.51.100.77]` and an encoded `a=40=5B198.51.100.77=5D` relabel only that address as `[ipv6]`.
    `c@[ipv6]` and `e@[ipv6].` give `[ipv6]`; `[IPV6]`, `[ ipv6 ]` and `[198.51.100.256]` are dropped.
    Round 10: decoded `[IPv6:::1]`, `[IPV6:::1]` and a decoded `[IPv6:::1]....` give `[ipv6]`, a decoded
    invalid body is dropped.
  - Cross-mailbox: `d@[IPv6:::1] <real@bank.com>` gives `real@bank.com` (name `d@[198.51.100.77]`);
    `<@[IPv6:::1]:r@bank.com>` and `a@[IPv6:::1]@x.com` were kept with their own host and the sentinel
    text in the local part in round 9; round 10 drops them (QA9 R9-4). The R8-1 UTF-16 payload only
    garbles its own name.
  - Round 10 (`701ee2a`, probe crate, since deleted): the 64-byte slack opens no bypass. `a`×315`@x.com`,
    `a`×330`@x.com` and `a`×310`@[1.2.3.4]...` are rejected as before; `a`×313`@[IPv6:::1]` is kept and
    `a`×314 is not; 156 × `İ` (312 bytes, 468 after lowercasing) before `[IPv6:::1]` is rejected by the
    normalized check. A host is mapped from its own value only, and a name is cleared only against its own
    address. The one cross-mailbox effect is the R9-4 drop: `"a[198.51.100.77]"@x.com, k@y.com` keeps both,
    but adding `(see [IPv6:::1])` anywhere drops the first. No panic path (`map_ipv6_host` uses a checked
    `get(1..6)`, the length sums cannot overflow). 64 KiB of 380-byte addresses (inside the slack zone,
    mapped or not) cost 0.08 ms with 15.6–15.9× growth, and 64 KiB of sentinel local parts next to a
    literal 0.44 ms with 17.5×.
  - No panic path: the scan and the rewrite use checked `get` only; the body slice `start + 6 .. end - 1`
    is in range because `end` is past a `]` that follows the 6-byte `[IPv6:`.
  - Store and CLI: the store keeps hosts as opaque strings (it does not call `canonical_host`), so `[ipv6]`
    round-trips like any host; `headers parse` prints `[ipv6]` as host and registrable domain.

Verified (round 9, `f61dd99`, probe crate, release build without LTO, mean of 20; linear growth is about
16× from 4 KiB to 64 KiB):

| Input (64 KiB) | Rounds 7–8 | Round 9 | Growth 4→64 KiB |
|---|---|---|---|
| `[IPv6:]` × n (most literals a value can hold) | 0.49 ms | 0.14 ms | 6.4× |
| `u@[IPv6:::1], ` × n (stops at 1,024 addresses) | 0.46–1.3 ms | 0.48 ms | 6.2× |
| one literal with a 64 KiB body | 0.1 ms | 0.08 ms | 15.6× |
| `[IPv6:` × n, no `]` | 0.53–0.57 ms | 0.53 ms | 20.5× |
| `"[IPv6:::1] [IPv6:::2]" <u@x.com>, ` × n (literals in names) | – | 0.56 ms | 13.3× |
| R8-2 shape (forging words × 30 KB literal) | 50–65 ms | no write-back: the cost of one parse | – |
| plain addresses (reference) | 0.3 ms | 0.31 ms | 7.8× |

`linear_cases.rs` (R6-1 shape `@[IPv6:"](" ` × n and its variants included) and the QA timing tests pass.

Verified (round 4, probe crate, release build):

| Input | Result |
|---|---|
| 3.6 MB `To:` header | 1,024 addresses in 0.4 ms |
| 5 MB invalid UTF-8 tail | 0.4 ms |
| 4.5 MB `To:` inside a header block | value capped at 65,536 bytes; the `Date` after it still found |
| 5 MB salvage input | 0.14 ms |
| Earlier injection, G16 and G21 samples (`a@x\u{0600}.com`) | no address, or a clean name |

**Rationale** Senders control these bytes. A crash, a superlinear slowdown, terminal escapes or reordering
marks would let one email break a scan or spoof the UI.
**Limitations**
- (accepted, Info, by design) **One host for every IPv6 sender.** Every bare IPv6 literal host becomes
  `[ipv6]`, so all such senders group under one key and the exact literal is lost. IPv6-literal senders are
  rare (no mainstream provider sends from an IP-literal address), and grouping them together hides nothing a user
  needs to act on.
- (accepted, Info) **Sentinel text in other fields.** A literal in a display name, comment, quoted string,
  route or malformed local part is shown as `[198.51.100.77]` (or `[198.51.100.256]` for an invalid body):
  `"x@[IPv6:::1]" <a@b.com>` has the name `x@[198.51.100.77]`. That text is the replacement of a literal the
  sender wrote in that same field; it never comes from another mailbox, and an IPv4 literal is no more
  meaningful to a reader than the IPv6 one. `name_impersonates_address` does not flag it (it does not flag a
  bracketed IPv4 host in a name either).
- (accepted, Info) **Sentinel spelled by the sender.** `a@[198.51.100.77]`, written directly or decoded,
  becomes `a@[ipv6]`. It relabels only that address, and `198.51.100.0/24` is a documentation range that
  real mail never uses.
- (resolved in round 10, R9-1) A decoded IPv6 literal kept its verbatim `[IPv6:…]` host in round 9.
  `map_ipv6_host` now gives it `[ipv6]` too, so no address returned by `parse_address_list` has an
  `[IPv6:…]` host. `canonical_host` called directly still keeps one verbatim (it is a host check, not the
  address parser).
- (accepted, Info, QA9 R9-4) **A local part with sentinel text is dropped in a rewritten value.** The flag is
  per value, not per mailbox: `"a[198.51.100.77]"@x.com, k@y.com` keeps both addresses, but the same value
  with an IPv6 literal anywhere (another mailbox's host, a name, a comment) drops `"a[198.51.100.77]"@x.com`.
  One header has one author, so a sender can only hide their own mailbox this way, and
  `198.51.100.0/24` is a documentation range. This also drops routes and malformed local parts that held a
  literal (`<@[IPv6:::1]:u@x.com>`), which the IPv4 spelling keeps; `first_address` then returns the next
  mailbox, also written by the same sender.
- (accepted, Info) The cap counts trailing dots of a written host but not of one mapped to `[ipv6]`:
  `a`×310`@[1.2.3.4]...` is rejected while `a`×313`@[ipv6]` + 60 dots is kept. Both results are under 320
  bytes as returned; the input is bounded by the 384-byte pre-check.- (accepted, Info) Every valid literal has the same sentinel, so a display name equal to the address is
  dropped even when the literals differ: `"d@[IPv6:::1]" <d@[IPv6:::2]>` loses its name, where the IPv4
  spelling with two different IPv4 literals keeps it. Since round 10 a name equal to `local@[ipv6]` (any
  case) is cleared too. Name text only.
- (accepted) U+2800 BRAILLE PATTERN BLANK is not default-ignorable. It stays in names, where it renders as a
  visible gap, and `is_suspicious_host` flags it in hosts.

### Canonical hosts and spoofing flags (G3, N2, N3)
**Location** `crates/headers/src/domain.rs:L1-L225` (`HOST_DENY_LIST` L15, `normalize_host` L74,
`canonical_host` L130-L164, `is_ldh_host` L177, `is_ip_literal` L189, `display_host` L217),
`crates/headers/src/spoof.rs:L19-L270` (`is_suspicious_host` L58, `NATIVE_LETTERS` L84, `native_letters` L91,
`label_is_suspicious` L100, `EXTRA_LOOKALIKES` L115, `has_single_letter_lookalike` L128,
`has_non_latin_script_char` L149, `name_impersonates_address` L206, `fold_name` L235),
`crates/headers/tests/idna_cases.rs`, `crates/headers/tests/qa/qa_round5.rs` (`l01`–`l06`)
**Language** Rust 1.99 (`idna` 1.1.0 UTS 46; `unicode-security` 0.1.3 UTS 39; `unicode-normalization` 0.1.26)
**Description**
- `Address::domain` is the UTS 46 canonical ASCII host: `bücher.de`, `BÜCHER.DE`, `XN--BCHER-KVA.de` and
  `xn--Bcher-kva.de` all give `xn--bcher-kva.de`. Invalid IDNA gives no address. The decoded form must
  pass `has_unsafe_char`.
- **Round 4 (N3):** the canonical host is LDH only: every byte is in `[a-z0-9._-]` and no label is empty.
  UTS 46 runs with STD3 rules plus `_`, so the deny list also applies to what mapping *produces*:
  - `⑴` (mapping to `(1)`), `＠` and `¨` are rejected;
  - the decoded form of an ACE label must hold no non-LDH ASCII (`xn--a b-dma.com` is rejected);
  - a bracketed host must be a real `std::net` IPv4 address, `IPv6:` + IPv6 address, or exactly `[ipv6]`
    (round 9, `IPV6_LITERAL_HOST`).

  Rejected (verified): `a b.com`, `a/b.com`, `a%2e.com`, `⑴.com`, `a＠b.com`, `xn--a b-dma.com`,
  `[not an ip]`, `[01.2.3.4]`, `[1.2.3.4]x`, `.a.com`, `a..b.com`, `。a.com`. Kept: `[1.2.3.4]`,
  `[IPv6:::1]`, `[ipv6]`, `a_b.com`, `_dmarc.x.com`, `a.com.` (gives `a.com`). Rejected too (round 9): `[IPV6]`,
  `[ ipv6 ]`, `[198.51.100.256]`.
- `is_suspicious_host` flags:
  - a label that is not Highly Restrictive (mixed scripts, emoji, symbols, characters outside the General
    Security Profile such as `ɑ`, `ɡ` or `ᴀ`);
  - a label that holds a non-Latin-script character and whose UTS 39 skeleton is all ASCII;
  - **round 5 (R4-1):** a label that holds a Latin or Common non-ASCII character whose skeleton is exactly
    one ASCII character (`ı`, `ɩ`, `ƒ`, `þ`, `ɣ`, `ʋ`, `ʻ`, `ʼ`, `‐`, `’`...), or `ʒ` / `ɍ` from the
    `EXTRA_LOOKALIKES` list;
  - a host that does not decode (fail closed).

  Round 4 restricted the skeleton rule to labels with a non-Latin character (BUG-4), so `cœur.fr`,
  `æble.dk` and `straße.de` are no longer false positives. Round 5 added the single-character rule back for
  Latin and Common characters only, so BUG-4 stays fixed.
- **Round 6 (QA5 `l05`, `l06`; design note IDN-TLD):** the single-character rule skips letters of the
  national alphabet of the host's ccTLD, judged by the last label (`NATIVE_LETTERS`): `ı` under `.tr` and
  `.az`, `þ` / `Þ` / `ð` / `Ð` under `.is`. Generic TLDs have no entry. Only this one rule is affected:
  mixed-script, whole-script and every other single-character look-alike stay flagged under every TLD.
  `kırmızı.com.tr`, `ışık.tr`, `sıcak.az` and `þingvellir.is` are clean again, in Unicode and Punycode form.

  Verified (round 6, probe `r7`): `gıthub.com`, `gıthub.is`, `gıthub.com.tr.evil.com`, `þingvellir.tr`,
  `ıа.com.tr` (Cyrillic), `gıthᴜb.com.tr`, `gıthuƀ.com.tr` and `gıthub‐x.com.tr` (U+2010) are flagged. A
  trailing dot (`gıthub.tr.`) or upper case (`gıthub.TR`) gives the same answer as the plain form, because
  the host is canonicalized first. A bogus TLD (`gıthub.xn--tr-`) fails closed. `ð` and `Ð` have
  two-character skeletons (`∂̵`, `D̵`), so the rule never flagged them and their entries change nothing.

  Verified (round 5, exhaustive probe over U+0080–U+2FFFF, release build):
  - Every one of the 533 code points that IDNA keeps in a host and whose skeleton is one ASCII letter or digit
    is flagged. None is missed (round 4 missed 10).
  - Every one of the 173 code points that IDNA keeps and whose skeleton is one ASCII punctuation character is
    flagged.
  - Known attacks are flagged: `аpple.com`, `аррӏе.com`, `gıthub.com`, `paypaɩ.com`, `facebооk.com`,
    `ɡoogle.com`, `amazᴏn.com`, `wiĸi.com`, `ϲ.com`, `ꜱ.com`.
  - These legitimate hosts are clean: `müller.de`, `straße.de`, `café.fr`, `élysée.fr`, `cœur.fr`, `españa.es`,
    `açúcar.pt`, `blåbær.no`, `københavn.dk`, `łódź.pl`, `česko.cz`, `rīga.lv`, `türkiye.com.tr`,
    `şişecam.com.tr`, `việtnam.vn`, `əli.az`, `пример.рф`, `例え.jp`, `한국.kr`, `مصر.eg`, `ελλάδα.gr`,
    `ישראל.il`, `ไทย.th` and `नमस्ते.in`.
- **Round 4 (N2):** `name_impersonates_address` folds the display name with NFKC, plus U+3002 / U+FF61 as
  `.`, before looking for an address. `support＠apple.com`, `support﹫apple.com`, `support@apple．com`,
  `support@apple。com`, `support@apple｡com`, `support@apple․com`, `support@apple﹒com` and `ｓupport@apple.com`
  are flagged (verified). The name itself is never changed.
- Nothing is rewritten or merged: a look-alike keeps its own key.

**Rationale** One domain has one key, so counts and rules cannot be split across spellings. A canonical
host can never display spaces or punctuation. Look-alikes and in-name addresses can carry a warning.
**Limitations**
- (accepted) The ccTLD exemption also lets through `ı`-for-`i` spoofs *inside* `.tr` and `.az`, and
  `þ`-for-`p` spoofs inside `.is`. `gıthub.com.tr` is the known trade-off. The more realistic case is a
  national brand whose real domain is under the same ccTLD, such as `ısbank.com.tr` for `isbank.com.tr`,
  or `garantı.com.tr`, `zıraat.com.tr`, `þaypal.is` (all unflagged, verified). That needs the registry to
  accept the IDN label. The dotless `ı` is still visible, the address keeps its own Punycode key, and no
  name-based rule merges it with the real brand. Flagging these would flag ordinary Turkish words again
  (`l05`). `ı` + U+0307 (`gı̇thub.com.tr`, which renders as `i`) is also unflagged under `.tr`. That is no
  worse than `gi̇thub.com` (`i` + U+0307), which is unflagged under every TLD (the letter + combining mark
  class below).
- (accepted) The single-character rule still flags the Hawaiian ʻokina (`hawaiʻi.gov`), and `ı` / `þ` under
  any TLD other than their own (`yapıkredi.com`, `þingvellir.com`). The flag is only a warning, and the UI
  then shows the Punycode form.
- (accepted) ASCII look-alikes (`paypa1.com`, `rn`/`m`) are not detected. Neither are look-alikes whose
  skeleton is an ASCII letter plus a combining mark: `faceböök.com`, `appłe.com`, `gøøgle.com`, `đell.com`,
  `ḍell.com`, `àpple.com`, `nİke.com` (İ maps to i + U+0307). That is the scope of UTS 39 skeletons.
  Flagging that class would flag almost every European IDN (168 such code points, `é`, `ü`, `ł`, `ø`
  included).
- (accepted) A few dot-like characters outside NFKC are not folded in names (U+00B7, U+2E33, U+06D4,
  U+0701). They render as raised or foreign marks, not as a full stop.
- (accepted, Info) IPv4 literals are kept verbatim. Every IPv6 literal host of a parsed address becomes
  `[ipv6]` (round 9; decoded ones since round 10), but `canonical_host` called directly still keeps an
  `[IPv6:…]` host verbatim, so `[IPv6:2001:DB8::1]` and `[ipv6:2001:db8::1]` are two keys there. This only affects grouping of the rare IP-literal senders and opens no spoofing path.
- (accepted) Leading or trailing hyphens are allowed (`-a.com`), as in browsers' non-strict lookups.
- (step 2, done with gaps) The bridge calls `is_suspicious_host` and the UI shows the ASCII `label` with a
  badge when it returns `true`. It isolates bidi text. See "Wire-level sanitizing and display enrichment"
  and "Untrusted text in the React UI". Addresses and hosts are shown in a `dir="ltr"` isolate (S2-1,
  fixed). A Unicode host stored in a database is shown in its ASCII form, or flagged when it has none
  (S2-2, S2-5, S2-6, fixed).
- (future, step 4) Hosts written by builds before `f00614f` are Unicode. Re-canonicalize them on reload, or
  migrate them, before real scans are stored.

### Date validation and clamping
**Location** `crates/headers/src/date.rs:L18-L66`, `crates/model/src/dates.rs:L23-L31`
**Language** Rust 1.99
**Description** Out-of-range components (year outside 1900–3000, `31 Feb`, hour 25) and non-existent
month names are rejected. Day numbers are clamped to `[0, 65535]`.
**Rationale** No overflow in the `u32` day column, and no absurd buckets.
**Limitations** (accepted) A forged `Date` header (used only when `INTERNALDATE` is missing) can still place
a message anywhere between 1970 and 2149.

### Confined and documented `unsafe`
**Location** `Cargo.toml:L38`, `crates/cli/src/rss.rs:L31-L91`
**Language** Rust 1.99
**Description** The workspace sets `unsafe_code = "deny"`. Only the two `peak_impl` functions allow it
locally:
- Windows: `GetProcessMemoryInfo`, with `cb` from `u32::try_from(size_of)`;
- macOS: `getrusage` into a zeroed `MaybeUninit`, with `assume_init` only after `rc == 0`.

Each block has a `SAFETY` comment, and both are sound.
**Rationale** Memory-unsafe code stays minimal and easy to review.
**Limitations** (accepted) Dependencies have their own `unsafe` (SQLite, `memory-stats`, `hashbrown`,
ICU4X `zerovec`). `cargo deny` covers known advisories.

### Dependency policy (`cargo deny`)
**Location** `.cargo/deny.toml`, `Makefile:L77-L82` (`make security`), `Makefile:L88` (`make ci`)
**Language** TOML, cargo-deny 0.20
**Description** `make security` runs `cargo deny check -W unmaintained`:
- advisories: any RustSec advisory fails, `yanked = deny`, unmaintained crates warn;
- licenses: an allow-list (MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-3-Clause, Zlib, MPL-2.0,
  Unicode-3.0);
- bans: `wildcards = deny`, duplicates warn;
- sources: crates.io only.

**Round 4 (G11-ci):** `make ci` now runs `security`. Round 4 added one direct dependency,
`unicode-normalization` 0.1.26, which was already in the tree through `unicode-security`.

Verified 2026-12-03: `advisories ok, bans ok, licenses ok, sources ok`. The only warnings are duplicates:
`windows-sys` ×3 and `windows-link` ×2.

Verified 2026-12-04 (step 2, cargo-deny 0.20.2 run directly, exit 0, advisory DB fetched that day):
- result: `advisories ok, bans ok, licenses ok, sources ok`, over 458 crates including the Tauri tree;
- no advisory and no unmaintained warning was reported, only duplicate-version warnings (`windows-sys` ×4,
  the `windows_*` target crates, `thiserror`, `syn`, `getrandom`, `base64`, `miniz_oxide`, `system-deps`,
  `r-efi`);
- MPL-2.0 crates: `option-ext` plus four crates from Tauri's HTML and CSS parsing (`cssparser` 0.38.0,
  `cssparser-macros` 0.7.1, `dtoa-short` 0.3.5, `selectors` 0.41.0), all recorded in `DEPENDANCE.md`. The
  comment next to MPL-2.0 in `.cargo/deny.toml` still names only `option-ext` and `psl`;
- no `unsafe` in `crates/bridge`, `crates/wasm` or `app/src-tauri`.

Step 3 (`.cargo/deny.toml`): `ISC` (rustls, rustls-webpki, aws-lc-rs / aws-lc-sys, untrusted, hyper-rustls) and
`CDLA-Permissive-2.0` (webpki-roots, webpki-root-certs: Mozilla root data, notice duty in `DEPENDANCE.md`) join
the allow-list, and the five new workspace crates get the same `AGPL-3.0-only` exception as the others.
Verified 2026-12-05 (cargo-deny 0.20.2, exit 0): `advisories ok, bans ok, licenses ok, sources ok`. Warnings
only: the two unmaintained advisories pulled by `async-imap` / `oauth2` (`chrono` RUSTSEC-2026-0543,
`pin-utils` RUSTSEC-2026-0441; no vulnerability) and duplicate versions (`windows-sys` ×5, `sha2`, `digest`,
`rand_core`, `base64`, `thiserror`, `getrandom`, `async-channel`, `event-listener`...). No `unsafe` in
`crates/net`, `crates/auth`, `crates/imap`, `crates/engine`, `crates/fake-imap`, the new CLI commands or the
shell's account module (grep).

Step 4 (`a2278b4`): `serde_json` 1.0.154 → 1.0.157 for RUSTSEC-2026-0649 (a `RawValue` deserialized from a
`Map` skips validation) and RUSTSEC-2026-0650 (a `"$serde_json::private::RawValue"` key nests past the depth limit
of 128 and overflows the stack while parsing a `Value`). Only `serde_json` moved in `Cargo.lock`. No workspace
crate names `RawValue` or the `raw_value` feature, but `tauri` 2.13.0 and `serialize-to-javascript` 0.1.2 turn it
on (`cargo tree -e features -i serde_json`), so feature unification puts it in the shell's build only (not the CLI,
the wasm engine or a plain `-p mailscan-bridge` build). Probe (throwaway crate, release, offline, deleted): with
`raw_value`, the advisory's 400-layer payload (1.7 MB) **overflowed the stack** on 1.0.154, an abort that
`catch_unwind` cannot catch; on 1.0.157 it is refused (`unsupported nesting of RawValue`) in 0.7 ms, and a 2,000-layer
40 MB payload in 25 ms. Without `raw_value`, 1.0.154 parses it as an ordinary key (linear). In the shell the input
would come from the webview IPC, so exploiting it needed script in the webview first (strict CSP, own bundle
only). Verified 2026-12-08 (`cargo deny check -W unmaintained advisories`): `advisories ok`, warnings only for
`chrono` and `pin-utils` (above).
Step 7 amendment (round 24, `c3dfaa1`, `40a1b57`): `Cargo.lock` changes only by `serde`, `serde_core` and
`serde_derive` 1.0.229 to 1.0.230 (1.0.229 is marked yanked in the cached crates.io index), two new crates, `rfd`
0.18.0 (MIT, pinned `=0.18.0`, `default-features = false`, features `common-controls-v6` and `gtk3`) and
`objc2-uniform-type-identifiers` 0.3.2 (`Zlib OR Apache-2.0 OR MIT`, macOS only), and the shell's two new edges
(`rfd`, `mailscan-headers`). The five lockfile checksums equal the SHA-256 of the cached `.crate` files and the
cached index entries (source crates.io). In `rfd` the compiled backends are `win_cid` (Windows), `gtk3` (Linux, the
`zenity` and XDG-portal code is compiled only without `gtk3`, so no process is spawned) and `macos`; the only
`std::process::Command` is in the uncompiled `zenity.rs`; the build script only reads `CARGO_CFG_*`, emits cfgs, links
AppKit on macOS and panics unless exactly one Linux backend is enabled. Its `unsafe` is FFI (`TaskDialogIndirect`,
GTK, AppKit, an `unsafe impl Send` for the Windows dialog that carries an `HWND`). `cargo tree` shows no `rfd` in the
release graph of `mailscan-cli` (check 8 also checks it). Advisory database of 2026-12-19: nothing for `rfd`,
`objc2-uniform-type-identifiers` or `serde`. `cargo deny --offline check -W unmaintained` on the shared checkout:
`advisories ok, bans ok, licenses ok, sources ok`, warnings only for `chrono` and `pin-utils`. Not done: a Linux or
macOS build, a review of `objc2-uniform-type-identifiers` beyond its license and checksum (3,118 lines of generated
bindings, `build = false`, no process or network code found by search).
**Rationale** Any new crate, license or source is reviewed before it lands.
**Limitations** (accepted)
- `make security` prints `SKIPPED` when cargo-deny is not installed, so an offline `make ci` without
  the tool passes without a dependency check. The future CI must install cargo-deny (see design notes).
- The Unicode data versions differ between `idna`, `unicode-security` and the Cf table. That only shifts
  which new code points are recognized.

### Panic containment and stable exit codes
**Location** `crates/cli/src/main.rs:L26-L54`, `crates/cli/src/db.rs:L43-L77` (`store_error`, `on_store`),
`crates/cli/src/error.rs`
**Language** Rust 1.99
**Description** `cmd::run` runs inside `catch_unwind`, and a panic maps to exit 1. Store and query errors
map to exits 3 and 4 with a one-line message, or a JSON object with `--json`. **Round 4 (N4):** the store
codes are `sqlite`, `io`, `outOfMemory`, `timeout`, `schemaTooNew`, `corrupt`, `invalidInput`, `notFound`
and `store`. Round 5 adds `busy` (the replace lock is held). The message of a timeout or an out-of-memory
failure starts with the database path, and `Timeout` names the operation. There is no blanket
`From<StoreError>`, so every call site names its file.

**Round 5:** SQLite's own `SQLITE_NOMEM` is now `StoreError::Io` of kind `OutOfMemory` on every path: the
manual `From<rusqlite::Error>` used by each `?` (`crates/store/src/lib.rs:L121`), `map_hostile` and `hostile`
(`crates/store/src/harden.rs:L116`). The CLI therefore reports it as `outOfMemory`, not `sqlite`. The unit
test `sqlite_nomem_maps_to_io_out_of_memory_everywhere` and `tests/oom.rs` (a real `NOMEM` forced with
`PRAGMA hard_heap_limit`) cover it. The only direct `StoreError::Sqlite(...)` construction left is the
synthetic `SQLITE_NOTADB` of the header pre-check.
**Rationale** Scripts and the future UI get a predictable failure.
**Limitations** (accepted) Allocation failures outside the `try_*` paths (CLI generation, queries) abort. No
crafted DB is known to reach a panic.

### CLI argument bounds and no silent DB creation
**Location** `crates/cli/src/args.rs:L77`, `L100`, `L219`, `L295`, `L308`, `crates/cli/src/cmd/mod.rs:L50`
(`ensure_rows_fit`), `crates/cli/src/db.rs:L154-L180` (`ensure_exists`)
**Language** Rust 1.99
**Description**
- `--count` and `--demo` accept 1..=50,000,000. `--limit` accepts 1..=500 and `--iterations` 1..=10,000.
- `ensure_rows_fit` reserves the column memory fallibly.
- `query`, `detail` and `info` refuse a path that is not an existing file (`notFound`).
- Windows device names fail with exit 3.
**Rationale** A typo cannot exhaust memory or create a file by accident.
**Limitations** (accepted) `ensure_rows_fit` probes only the columns. The user typed the count.

### `--force` limited to WhosMailing databases, serialized by a replace lock, with an atomically reserved, never-deleted `.bak`
**Location** `crates/cli/src/db.rs:L192` (`is_link`), `crates/cli/src/db.rs:L245-L304` (`check_new_inner`
L249), `crates/cli/src/db.rs:L306-L460` (`ReplaceLock` L315, `reject_stream_path` L324, `lock_link_refused`
L360, `open_lock_file` L382, `lock_target` L439), `crates/cli/src/db.rs:L488-L690` (`name_taken` L488,
`reserve` L497, `release_bak` L518, `choose_bak` L544, `checkpoint_old` L593, `prepare_new` L638),
`crates/cli/src/cmd/demo.rs:L48`, `crates/store/src/db.rs:L40-L113` (`open_file_existing` L46,
`open_read_write` L57, `require_existing` L94), `crates/cli/tests/hardening.rs:L774`,
`crates/cli/tests/rounds/qa_round4.rs:L252` (`c01`), `crates/cli/tests/rounds/qa_round5.rs` (`k01`–`k11`)
**Language** Rust 1.99
**Description** `demo generate` and `bench --db` refuse to replace a non-empty file without `--force`, and
always refuse a directory. With `--force`:
- side-file names, symlinks and reparse points are refused;
- the file must carry the SQLite magic and `application_id` `MSCN`;
- the backup goes to the first free name among `<name>.bak`, `.bak.1` … `.bak.100`. A name is taken when it,
  its `-wal` or its `-shm` exists. An existing backup is never replaced or deleted.
- **Round 4 (N1):** the chosen name is **reserved atomically** as an empty placeholder with `create_new`
  (`O_EXCL`), and the old DB is renamed over that placeholder, which is the process's own file. On any
  failure the placeholder is removed, and only when it is still an empty regular file. `checkpoint_old`
  refuses a DB that vanished or changed type since the check, instead of letting `Store::open` create an
  empty one.
- **Round 5 (QA4 BUG-1):** `demo generate` first takes an exclusive OS advisory lock on the sidecar file
  `<db>.lock` (`File::try_lock`), with or without `--force`. It holds the lock from validation to the final
  save. A second run does not wait: it exits 3 with code `busy` and touches neither the DB nor any backup.
  The OS releases the lock when the process ends, crashes included. The sidecar is created empty (0600 on
  Unix) and is never deleted. On Windows, a `:` in a path component is refused before the sidecar is
  created.
- **Round 6 (QA5 `k03b`, `k04`, `k11`):** `open_lock_file` never follows a link at `<db>.lock` and never
  blocks:
  - Unix: `O_NOFOLLOW | O_NONBLOCK`, mode 0600, no truncation. A symlink, dangling or not, fails with
    `ELOOP` and creates nothing. A FIFO opens without blocking and is then refused.
  - Windows: a symlink or any reparse point found by `symlink_metadata` is refused before the open. The
    open itself uses `FILE_FLAG_OPEN_REPARSE_POINT`, so a link swapped in between is opened as itself, not
    followed, and the check after the open refuses it. This closes the round-5 check-then-open gap for the
    sidecar.
  - Every platform: the opened handle must be a regular file. A FIFO, socket, device or directory is `io`.
  The lock content is never read or written. Only `try_lock` is called on the handle.
- The old DB is opened and closed with **`Store::open_existing`** (round 5), which validates it and
  checkpoints its WAL. It never creates a file, a directory or `SQLITE_OPEN_CREATE`. A DB that vanished
  between `check_new` and the open is `notFound` (also when it vanishes between the existence check and
  SQLite's open: `CANTOPEN` with no file is mapped to `NotFound`). A run never adopts or creates a file of
  its own by mistake.

Verified (round 5):
- QA `c01` (four concurrent `--force` runs, 12 trials) and `concurrent_force_runs_never_lose_the_original_database`
  pass on Windows and on Linux (WSL2, ext4). In round 4 they failed on Linux.
- Windows probe (`r6/lock.ps1`):
  - a second run while the first holds the lock gives `busy`;
  - after a `Stop-Process -Force` of the holder, the next `--force` run succeeds, so a stale sidecar does
    not block;
  - a directory or a read-only file at `<db>.lock` gives `io` "cannot open the lock file", and the DB keeps
    its MD5;
  - `d.db:s` gives `invalidInput`, and no file is created.
- WSL2 probe (`r6/wsl_lock.sh`, `r6/wsl_kill*.sh`):
  - the sidecar is created 0600;
  - four simultaneous `--force` runs × 20 trials: the original was in exactly one non-empty `.bak` every
    time, no empty placeholder was left, and the losers reported `busy`;
  - `kill -9` of the holder at 15 points between 0.8 s and 12 s never left the next `--force` run blocked;
  - a directory at `<db>.lock` gives `io` "Is a directory". Nothing is written.

Verified (round 6, `6b432c0`):
- WSL2 (kernel 6.18, ext4, `r7wsl.sh` on a `git archive` of HEAD): QA5 `k01`–`k11` (13 tests, `k03b`, `k04`
  and `k11` included) and `hardening.rs` (29) pass. Probe:
  - a symlink to a user file, a dangling symlink and a symlink to `/etc/passwd` all give `io` "refusing the
    lock file … symbolic link". The target keeps its MD5, nothing is created, and no DB is written;
  - a FIFO gives `io` "not a regular file" in about 50 ms, with and without `--force`;
  - a Unix socket gives `io` "No such device or address";
  - a hard link to a user file (mode 0644) is accepted, and the target keeps its MD5 and its mode;
  - a fresh sidecar is 0600;
  - four simultaneous `--force` runs × 10 trials: the original was in exactly one non-empty `.bak` every time,
    and no empty placeholder was left.
- Windows 11 (`r7lock.ps1`, release; no symlink right on this host, so a junction stands in for a link):
  - a junction at `<db>.lock` gives `io` "refusing the lock file … reparse point". Nothing is created in its
    target and no DB is written;
  - a hard link to a user file is accepted and the file keeps its MD5;
  - `--force` reuses a regular sidecar, and a hidden + system sidecar works;
  - `NUL`, `CON`, `CONIN$`, `COM1` and `AUX` exit 3 (`io` or `sqlite`). Each leaves an empty `<name>.lock`,
    the accepted limitation below. `nul.db` is an ordinary file on Windows 11.

**Rationale** A mistyped `--db` cannot destroy an unrelated document, the WAL of a live DB, or any backup,
even when several runs collide.
**Limitations** (accepted)
- Colliding runs fail fast with `busy`. Retrying once the first run ends is safe.
- The lock is keyed on the path as spelled. Two names for one file (a hard link, a Windows 8.3 short name,
  another mount of the same share) get two sidecars and do not exclude each other. The round-4 atomic `.bak`
  reservation still keeps the original exactly once in that case. `bench --db` does not take the lock, but it
  never replaces a non-empty file.
- The sidecar and any missing parent directories are created *before* validation. A refused run (a device
  name such as `NUL` or `COM1`, `--force` on a foreign file) therefore leaves an empty `<name>.lock` behind.
  `.lock` is not a refused side-file suffix: `--db x.db.lock` turns the empty sidecar of `x.db` into a
  database. `x.db` runs still lock it correctly (verified), and no data is lost.
- A hard link planted at `<db>.lock` is a regular file, so it is accepted. It is opened read-write without
  truncation and only locked, never written, and an existing file keeps its mode (0600 applies only on
  creation). Planting it needs write access to the DB directory, and on Linux `protected_hardlinks` stops
  links to files of other users.
- Every reparse point at `<db>.lock` is refused, not only links. This is the same rule as for the DB path
  itself (`reject_reparse_point`, round 3), so a folder whose files are reparse points refuses the DB first.
- A fresh DB whose first run was killed inside its very first transaction (its `MSCN` identity only in the
  `-wal`) is refused by a later `--force` as `forceRefused` ("not a WhosMailing one"). This happened in 1 of 15
  kill timings on Linux. The CLI check reads only the main-file header. It fails closed: delete the stray
  file by hand.
- If the process is killed between the reservation and the rename, an empty `<name>.bak[.N]` is left. It is
  harmless: the next run treats it as taken and moves on.
- Opening the old DB with `Store::open_existing` migrates an older schema, and switches a rollback DB to
  WAL, before the file becomes the backup. The data is kept, but an older binary then refuses the backup
  (`SchemaTooNew`).
- On Windows, the reparse-point check on the **database** path (not the sidecar) runs before SQLite opens
  it, so a swap in between is followed. Planting needs write access to the directory (accepted for every
  open, see path handling).

### Path handling: no URI, no NTFS streams, no links, private permissions
**Location** `crates/store/src/harden.rs:L553-L734` (`absolute` L553, `reject_stream_path` L565,
`create_private_dirs` L608, `create_private_file` L626, `tighten_existing` L652, `tighten_default_dir` L681,
`reject_reparse_point` L712), `crates/store/src/db.rs:L40-L113`
**Language** Rust 1.99
**Description**
- Every path is made absolute before SQLite sees it, so `file:` is never parsed as a URI.
- On Windows, a `:` after the drive prefix is refused (NTFS streams). A final component that is a symlink,
  junction or other reparse point is refused, because the Windows VFS ignores `SQLITE_OPEN_NOFOLLOW`.
- On Unix, `SQLITE_OPEN_NOFOLLOW` applies. New directories get mode 0700 and new DBs `O_CREAT|O_EXCL` with
  mode 0600. An existing DB or side file wider than 0600 is tightened. The default data directory is
  tightened to 0700, and directories the user chose are never touched.
**Rationale** No URI parameters or streams can come in through a path, a planted link cannot redirect the
DB, and mailbox metadata is private on multi-user Unix.
**Limitations** (accepted)
- Parent directories may be links. That is the user's own path.
- `-wal`/`-shm` are not checked for reparse points. Planting one needs write access to the directory.
- `tighten_existing` checks first and then calls `chmod` by path. A swap in between can only narrow the mode
  of a file the user owns.
- The Unix tests are `cfg(unix)` and have not run on a Unix host yet (see the CI note).

### Private bench temporary directory
**Location** `crates/cli/src/cmd/bench.rs:L161-L180`
**Language** Rust 1.99
**Description** Without `--db`, `bench` uses `tempfile::Builder` with a random name, exclusive creation and
mode 0700 on Unix. The directory is removed on drop unless `--keep` is given.
**Rationale** No other local user can pre-create or swap `bench.db`.
**Limitations** None known.

### Escaped human and machine output
**Location** `crates/cli/src/output.rs:L36-L100` (`is_local_extra` L49, `is_unsafe_char` L58, `sanitize` L72,
`sanitize_keep_newlines` L90), `crates/cli/src/main.rs:L26-L54`
**Language** Rust 1.99
**Description**
- `--json` goes through `serde_json`, which escapes control characters.
- Human output escapes, as `\u{..}`, everything in `whosmailing_headers::is_invisible_or_control`, plus the
  ideographic variation selectors U+E0100–U+E01EF (round 4, DOC).
- An exhaustive test proves the CLI class is a superset of the headers class, and
  `local_extra_is_only_the_ideographic_variation_selectors` pins the one deliberate extra.
- clap usage errors and `--help` go through `sanitize_keep_newlines`.
**Rationale** DB strings, header values, paths and arguments cannot drive the terminal or reorder what the
user sees.
**Limitations**
- (step 2) CLI JSON keeps bidi and invisible characters. The UI does not read CLI JSON. Its own wire is
  sanitized by the bridge ("Wire-level sanitizing and display enrichment").
- (accepted) The store accepts control characters in DB strings and relies on the output layer.

### Step 2: desktop shell lock-down (CSP, capability, navigation, new windows)
**Location** `app/src-tauri/tauri.conf.json` (`app.security`, `windows`), `app/src-tauri/capabilities/default.json`,
`app/src-tauri/build.rs` (`AppManifest::commands`), `app/src-tauri/Cargo.toml` (no plugin),
`Cargo.toml:L45` (`tauri` with `default-features = false`), `app/src-tauri/src/lockdown.rs:L16`
(`is_allowed_navigation`), `L31` (`create_main_window`), `L40` (dev URL), `L46-L47` (handlers),
`app/src-tauri/tests/commands.rs:L430` (`capability_lists_only_the_nine_commands`, renamed in step 3), `L466`
(`tauri_conf_matches_section_5_3`), `L527` (`cargo_manifest_has_no_plugin`), `app/src-tauri/tests/capabilities.rs`
(step 3)
**Language** Rust 1.99, JSON (Tauri 2.13)
**Description**
- **Release CSP:** `default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self';
  img-src 'self'; connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none';
  form-action 'none'`. There is no `unsafe-inline` and no `unsafe-eval` (a test checks it).
- **Webview settings:** `freezePrototype` on, the asset protocol disabled, `withGlobalTauri` false.
- **Commands:** `build.rs` declares the commands in the app manifest, so the ACL is enforced. The
  only capability (window `main`) grants exactly `allow-backend-init`, `allow-backend-query-level` and
  `allow-backend-node-detail`, plus (step 3) the six account permissions of "Step 3: desktop account
  commands": nine in total. There is no `core:*` permission and no plugin (shell, fs, http, dialog,
  opener, log). The `tauri` crate has no `devtools` or `protocol-asset` feature. The CSP, `tauri.conf.json`
  and `lockdown.rs` are unchanged by step 3 (verified with `git diff 8d6f20c..c399535`).
- **Window creation:** the `main` window is built in code (`"create": false`) so that the two handlers are
  attached before the first load.
- **Navigation:** `on_navigation` allows only `tauri://localhost` and `http(s)://tauri.localhost` with no
  port, plus the dev URL origin when `debug_assertions` is on. Everything else is refused: other hosts,
  ports, `file:`, `data:`, `blob:`, `javascript:`, `about:blank`, `ipc:`, and look-alikes such as
  `tauri.localhost.evil.com` (unit tests).
- **New windows:** `on_new_window` denies every `window.open` and `target=_blank`.

**Rationale** The webview can only call the three read-only commands and only stay on the bundled UI. It
cannot load remote code, open the filesystem or run a program. (Corrected in round 27: this text also said that it
cannot "reach the network". The CSP limits the page, not the engine, which contacted Microsoft until step 8; and the
CSP does not cover WebRTC, see S8-3.)
**Limitations**
- The handlers fail closed: an unknown origin or scheme is refused.
- The dev CSP and the dev URL follow Tauri's `dev` cfg (no `custom-protocol` feature), not the build
  profile (`tauri-codegen` context: `devCsp` and `devUrl` apply when `dev`).
  - `make app-build` (`tauri build`) enables `custom-protocol` and gets the release CSP and embedded
    assets.
  - Any shell built by plain `cargo build` / `cargo test` (debug or release) is a "dev" app: it loads its UI
    from `http://127.0.0.1:5173` with the dev CSP, which allows that origin for scripts and `connect-src`,
    and gives that page IPC rights. A local process that binds port 5173 first serves the UI of such a
    binary, can call the three commands and can send their answers to itself. This is the normal
    `tauri dev` trust model, and it only concerns development binaries.
  - Round 13 (S2-H1, `6b0eb2a`): the navigation allowance for the dev URL now follows the same switch.
    `navigable_dev_url(cfg!(dev), …)` in `lockdown.rs` keeps `devUrl` only in a dev build (`cfg(dev)` is
    emitted by `tauri-build`, with `rustc-check-cfg`). So a `tauri build --debug` binary (debug assertions,
    embedded assets, release CSP) refuses `http://127.0.0.1:5173`. The unit test
    `only_a_dev_build_keeps_the_dev_url` covers both values. Residual: the choice of `cfg!(dev)` itself is
    only exercised by the build, not by a test that runs a binary.
- Not verified at run time in this audit (no GUI session was driven):
  - that WebView2 routes a file dropped on the window (`dragDropEnabled: false`) through `on_navigation`
    or `on_new_window`;
  - that Tauri's injected nonces leave `style-src 'self'` working;
  - which items the default WebView2 context menu shows (print, save as).
- (accepted) Error `message` strings that reach the webview hold the database path. The UI never displays
  them ("Store error mapping").

### Step 2: no path from the webview, read-only database load in the shell
**Location** `app/src-tauri/src/core.rs:L52` (`ShellConfig::from_args_env`), `L161` (`resolve_source`),
`L195-L221` (`load_database`), `L224` (`guarded`), `L237` (`init`), `app/src-tauri/src/commands.rs:L19`
(`blocking`), `crates/bridge/src/source.rs` (`InitConfig` with `deny_unknown_fields`, `validate` L139),
`app/src-tauri/tests/commands.rs:L284` (`the_request_cannot_name_a_path`) and the read-only, not-found and
hostile-file tests after it
**Language** Rust 1.99
**Description**
- **Where the path comes from:** only `--db <path>` / `--db=<path>`, else `WHOSMAILING_DB`. An empty `--db`
  is `invalidInput`.
- **What `init` can ask for:** only `auto`, `demo` or `contract`, a demo count in `1..=5,000,000` and a
  seed. `InitConfig` refuses unknown fields, so a `path` field is a `badRequest`.
- **How the file is opened:** `Store::open_read_only` then `load_model`, so G12, G18, G19 and G22 apply
  unchanged. `Store::open` is never used. The shell creates no file or directory other than SQLite's own
  `<db>-wal` and `<db>-shm` next to the database, and never modifies the database file (a test compares
  bytes). This is decision S2-Q1 (spec 02 §5.3 amended in `6b0eb2a`; `qa_shell.rs`
  `init_on_a_database_creates_only_sqlite_wal_and_shm_side_files` lists the directory and compares bytes).
- **What the UI learns:** `SourceInfo::Database.file` is the file name only, sanitized and clipped to
  256 chars.
- **Isolation of the work:**
  - commands run on `spawn_blocking`;
  - a panic becomes `internal`;
  - a failed `init` keeps the previous session;
  - `init` calls are serialized, and queries keep using the old session during a reload.

**Rationale** A compromised or buggy page cannot choose which file is read, and a hostile file meets the
step-1 loader defenses.
**Limitations**
- Fails closed: any open or load error is a `BackendError`, and the old session stays.
- (accepted) A reload keeps the old model alive until the new one is ready, so peak memory is two models
  (at most 5M demo rows, or a database bounded by its bytes on disk).
- (accepted) The step-1 limitation still holds: a foreign file that already has a non-empty `-wal` gets a
  `-shm` created by SQLite before it is refused.
- (accepted, S2-Q1) A read-only open of a WAL-mode database leaves SQLite's `-wal` and `-shm` beside it.
  - They are SQLite's own side files, created by the library, not by our code. The database file keeps
    its bytes.
  - Not verified in this audit: whether a WAL-mode database in a read-only folder opens.
  - On Unix, SQLite creates them with the mode of the database file (`findCreateFileMode`).
  - Cleanup rules must list them, as they already do for the CLI.
- The page can still reload the demo at 5M rows as often as it likes (CPU and memory, never disk).
- (step 3, by spec 03 §7) "The shell never modifies the database file" now holds only for the data
  commands. A successful `account_login_start` writes the account row and its provider mark into the
  shell's database (`--db` / `WHOSMAILING_DB`, else `Store::default_path()`) with `Store::open`, which creates
  the file and its parent directories when they are missing, migrates an older schema and sets WAL mode.
  The webview still cannot choose the path, and a foreign file is refused by the open-time validation
  before anything is written. See "Step 3: desktop account commands".

### Step 2: store error mapping in the shell (`Timeout` is never `corrupt`)
**Location** `app/src-tauri/src/error.rs:L16` (`from_store_error`), `L36` (`join_failure`), `L42`
(`log_if_internal`), `crates/bridge/src/error.rs:L74` (`BackendError::new`), `L121` (`from_panic`),
`app/src/locale/index.ts` (`errorKey`, `errorText`), `app/src/components/Feedback/BootGate.tsx:L22`
**Language** Rust 1.99, TypeScript
**Description**
- **Codes:** each `StoreError` variant maps to the CLI code names. `Io(OutOfMemory)` is `outOfMemory`, and
  `Timeout { secs }` is `timeout` with `details.secs`, never `corrupt` (G22, unit test). A wildcard arm
  gives `store`.
- **Messages:** every message is sanitized (`is_invisible_or_control` becomes U+FFFD) and clipped to
  512 chars.
- **What the UI shows:** the locale text of `error.<code>`, never `message`. An unknown code shows
  `error.unknown`, and only `error.corrupt` mentions damage (vitest).

**Rationale** A slow disk is never presented as a damaged file, and an error string cannot drive the UI.
**Limitations**
- (accepted) `message` holds the store text, database path included, and is kept in the webview's
  memory and in the `BackendFailure` exception. It is not displayed. Release builds have no devtools, and
  nothing leaves the machine.
- `internal` errors are written to stderr, which a release Windows build (GUI subsystem) discards.

### Step 2: `dispatch` and `init` on hostile JSON
**Location** `crates/bridge/src/api.rs:L54` (`parse`), `L58` (`run`, op allow-list), `L81` (`dispatch`,
`catch_unwind`), `L94` (`init_with`), `crates/bridge/src/dto.rs:L127`, `L142` (`deny_unknown_fields` on
`PathStep` and `Query`), `crates/bridge/src/source.rs:L139` (`validate`), `crates/wasm/src/lib.rs:L24`,
`L38`, `crates/bridge/tests/props.rs`
**Language** Rust 1.99 (`serde_json`)
**Description**
- **Operations:** only `queryLevel` and `nodeDetail` are accepted. Any other op is `badRequest` and is
  never used as a path or a key.
- **Typing:** payloads are typed:
  - unknown fields, duplicate fields and trailing characters are refused;
  - integers are range-checked (`u16` sources, `u32` keys and limit, `u64` generation);
  - floats and negative numbers where an integer is expected are refused.
- **Recursion:** `serde_json`'s depth limit (128) stops deeply nested input.
- **Panics:** on native targets a panic becomes `internal`. The model clamps `limit` to `MAX_LIMIT` (500).

Verified (throwaway probe crate under `target/`, release, 20,000-message demo, since deleted):

| Payload | Result |
|---|---|
| 200,000 `[`, or 100,000 nested objects | `badRequest`, 0.06 ms |
| unknown, duplicate or trailing field | `badRequest` |
| `limit` 2^32−1 | clamped answer |
| `limit` −1 or `1e400` | `badRequest` |
| `generation` 2^64−1 on a domain level | normal answer (the model did not reject it) |
| `generation` 2^64 | `badRequest` |
| 1,000,000 `sources` | answer, 15.5 ms |
| `sources` [65536] | `badRequest` |
| 200,000 path steps | `pathTooDeep`, 13 ms |
| 200,000 `groupBy` axes | `duplicateAxis`, 4.4 ms |
| key 2^32−1 | `unknownKey` |
| key 2^32 | `badRequest` |
| lone surrogate, invalid escape, empty text | `badRequest` |
| op `../../etc` | `badRequest` |
| `init` with a `path` field | `badRequest` |
| `init` with `demoCount` 5,000,001 | `badRequest` |

No panic occurred.
**Rationale** The wire is the boundary between JavaScript and the model. A wrong shape is refused, never
coerced.
**Limitations**
- Fails closed: anything unreadable is `badRequest`.
- Round 13 (S2-3 fixed, `cc5305a`, `d11d92d`): `Session::query_level` and `node_detail` refuse a
  `search` longer than `MAX_SEARCH_CHARS` = 256 Unicode scalar values with `badRequest`, before any model
  work (`check_query`, cost O(256)). Both transports go through it, and two golden cases pin it. The UI
  sets `maxLength=256` on the input, and `buildQuery` clips to 256 code points. Probe: the 32 MiB needle
  that took 60.8 s in round 12 is now refused in 30.8 ms, all of it JSON parsing. Residual (accepted):
  - the needle cost is still 256 × the number of non-ASCII names in the worst case;
  - the payload text itself has no size cap, and serde reads all of it (linear);
  - `maxLength` counts UTF-16 units, the bridge counts scalar values. The UI can send fewer
    characters than the bridge allows, never more.
- On wasm32 a panic aborts (no `catch_unwind`). The engine then throws, and the UI shows
  `backendUnavailable`. No input was found that panics.
- `sources` and `path` have no length cap. Their cost is linear (above).
- The depth limit is `serde_json`'s own. Before 1.0.157 (`a2278b4`) a `"$serde_json::private::RawValue"` key
  bypassed it in builds with the `raw_value` feature, which `tauri` turns on in the shell (RUSTSEC-2026-0650: a
  stack overflow, an abort that `catch_unwind` cannot catch; reproduced, see Dependency policy). The wasm engine
  and the CLI never had the feature. The fix is the dependency, not a WhosMailing check: a regression in
  `serde_json` would reopen it.

### Step 2: wire-level sanitizing and display enrichment
**Location** `crates/bridge/src/text.rs:L19` (`sanitize_text`), `L33` (`clip`), `L51` (`sanitize_clip`),
`L14` / `L16` (`MAX_LABEL_CHARS` 256, `MAX_MESSAGE_CHARS` 512), `crates/bridge/src/enrich.rs:L30`
(`split_host`), `L53` (`MAX_NAME_CHARS`), `L58` (`MAX_HOST_BYTES`), `L88` (`canonical_host` of a stored
non-ASCII host, round 13), `crates/bridge/src/session.rs:L18` (`MAX_SEARCH_CHARS`), `L21` (`check_query`),
`crates/bridge/src/convert.rs` (`node`, `detail`), `crates/bridge/tests/golden/` (contract cases)
**Language** Rust 1.99
**Description**
- **Sanitizing:** every label, display label, sublabel and error message leaves the bridge with each
  `is_invisible_or_control` character replaced by U+FFFD, then clipped on a `char` boundary (256 chars
  for labels, ellipsis included). A replacement, not a deletion: `Pay<ZWSP>Pal` stays distinct and
  visible. There is no second definition of "invisible".
- **Hosts:** the host is taken from the label (the part after the last `@` on the sender and message
  axes).
  - `[ipv6]` gives `hostKind` `ipv6`, and any other `[…]` gives `ipv4`.
  - A DNS host is checked with `is_suspicious_host`. When it is clean and has an `xn--` label,
    `displayLabel` holds the Unicode form. When it is suspicious, `displayLabel` equals `label`.
- **Impersonation:** on the sender axis, `impersonates` is `name_impersonates_address(name, local, host)`.
- **No merging:** nothing is merged or rewritten.

**Rationale** One place, shared by the wasm and Tauri builds, decides what is safe to show. The UI does not
re-implement the G3 rules.
**Limitations**
- Round 13 (S2-2 fixed, `cc5305a`): a non-ASCII stored host goes through `canonical_host` first.
  - **Output:** the ASCII form becomes `label` (as `local@ascii` on the sender and message axes), and
    `is_suspicious_host` judges the ASCII form.
  - **Probe:** Cyrillic `аpple.com` gives `xn--pple-43d.com` with `suspicious: true` on the domain,
    subdomain and sender axes. A stored `bücher.de` gives the label `xn--bcher-kva.de`, the display
    `bücher.de`, and the Punycode line in the detail panel.
  - **Long hosts:** a host over `MAX_HOST_BYTES` (1,024) is flagged without IDNA work.
- Round 14 (S2-6 fixed, `f57b89d`): a non-ASCII stored host that `canonical_host` refuses is flagged
  (`suspicious = true`, fail closed). Its label is the sanitized stored text, and `displayLabel` equals
  `label`. Probe (crafted database, every axis):
  - `a<ZWSP>b.com` gives `a�b.com`, flagged;
  - `bücher.de/x` is flagged;
  - `a<ZWSP>é.com` is flagged.

  Residual (accepted): such a host still shows non-ASCII text, because there is no ASCII form to show. It
  carries the badge and the warning, and its invisible characters are U+FFFD.
- Round 14 (S2-5 fixed, `f57b89d`): on the subdomain axis the sublabel (the registrable domain) is also a
  host. A non-ASCII one is shown in its `canonical_host` ASCII form, and one that cannot be converted (or
  is over 1,024 bytes) flags the node. Probe:
  - host `mail.аpple.com` with domain `аpple.com` gives the sublabel `xn--pple-43d.com`, flagged;
  - an unconvertible sublabel under `mail.example.com` flags the node, and the text is shown sanitized.

  A clean IDN sublabel is shown in Punycode (no Unicode display form for sublabels).
  Residual (accepted): the "cannot be converted" flag is applied only when the node's own label is a DNS
  host. A crafted row whose host is an IP literal (`[192.0.2.1]`) and whose domain cannot be converted
  shows that domain sanitized and unflagged. A convertible one is shown in ASCII (probe:
  `xn--pple-43d.com`). An honest IP-literal host is its own registrable domain, so only a crafted file
  produces this pair.
- (accepted, QA) Stored hosts are not case-folded when they are ASCII. A crafted database that stores
  `APPLE.com` next to `apple.com` gets two groups, both shown as visible ASCII and unflagged. This is not a
  spoof: the text is exactly what the file holds, and hosts from `whosmailing-headers` are lowercase.
- (accepted) A database can label anything: a crafted `[paypal.com]` host is reported as `ipv4` and not
  suspicious, and a crafted domain column can say `apple.com` for any sender. Whoever writes the file
  controls its meaning (step-1 "no cross-column checks"). Hosts from `whosmailing-headers` cannot take these
  forms.
- Round 13 (S2-4 fixed, `cc5305a`): the name is cut to `MAX_NAME_CHARS` (1,024) before
  `name_impersonates_address` and before sanitizing.
  - `sanitize_clip` now clips first, then sanitizes. The output is the same, as a unit test checks.
  - The impersonation check is skipped when the local part or the host is over 1,024 bytes.
  - **Probe:** 200 senders with 1 MiB names now cost 72–105 ms per sender-level query (round 12:
    0.47–5.1 s). The rest is the model copying each name into its `Node`, which is linear and bounded by
    the bytes on disk.
  - **Residual (accepted):** an address written after the first 1,024 chars of a name is not seen. Names
    parsed from headers are at most 256 chars.
- RTL letters are kept (they are not invisible). Since round 13 an address or host is shown in a
  `dir="ltr"` isolate, so the host stays after the `@` ("Untrusted text in the React UI").

### Step 2: untrusted text in the React UI (DOM, canvas, tooltips)
**Location** `app/src/components/Text.tsx:L15-L17` (`<bdi dir>` with `unicode-bidi: isolate`, round 13),
`app/src/format/text.ts:L17` (`textDir`), `L22` (`subTextDir`), `app/src/components/rtl.test.tsx`,
`app/src/components/Detail/Templated.tsx` (sentence split around a private-use mark),
`app/src/components/Detail/headline.ts`, `app/src/list/title.ts` (`label` when `suspicious`),
`app/src/components/Feedback/Tooltip.tsx`, `app/src/components/Detail/sections/TopSenders.tsx`,
`app/src/treemap/draw.ts:L171-L238` (`paint`: `direction = "ltr"`, one `fillText` per run),
`app/src/treemap/fit.ts` (`ellipsize`, grapheme clusters by `Intl.Segmenter`), `app/src/treemap/draw.ts:L75`
(`safeColor`), `app/src/locale/index.ts` (`interpolate`, single pass), `app/eslint.config.js`, the vitest
suites `Text.test.tsx`, `ListView.test.tsx`, `DetailPanel.test.tsx`, `Tooltip.test.tsx`,
`TopSenders.test.tsx`, `Header.test.tsx`, `TreemapView.test.tsx`
**Language** TypeScript 6, React 19
**Description**
- **No HTML sink:** every untrusted string (label, name, address, host, file name, account email,
  tooltip text) is a React text child of `<Text>`. There is no `dangerouslySetInnerHTML`, `innerHTML`,
  `eval`, `new Function`, `href` or `window.open` in `app/src` (grep; the built bundles contain `innerHTML`
  only inside react-dom). No untrusted string is put in a `title` attribute. A sentence that holds one
  value is built with a placeholder mark and the value rendered as its own `<Text>`.
- **Tests:** they feed RLO, ZWSP, `<img src=x onerror=…>` and a 1 MiB label through `<Text>`, the list,
  the detail panel, the tooltip and the treemap, and assert that no element is created.
- **Suspicious hosts:** in the list, the detail title, the tooltip and the top senders they show `label`
  with a badge and the warning text. Impersonation shows a notice with the name isolated.
- **Canvas:** text is drawn with `direction = "ltr"` and truncated on grapheme clusters. Tile colors pass
  `safeColor` (`#rrggbb` only).
- **Locale interpolation:** one pass, so a label holding `{share}` is not expanded.

**Rationale** Senders control these strings. They must not become markup, and they must not reorder or
hide the text around them.
**Limitations**
- Round 13 (S2-1 fixed, `d11d92d`): `<Text>` takes a `dir` prop and writes it on the `<bdi>`.
  - **Where `ltr` applies (`textDir`):** list titles, detail title, tooltip title, breadcrumb crumbs on
    the domain, subdomain, sender and message axes, top senders and their hover text, the account email,
    and the Punycode line.
  - **Where `auto` stays:** display names (sender sublabels, the impersonation notice), years, Gmail
    labels, the file name, the search echo and the screen-reader sentence.
  - **Tests:** `components/rtl.test.tsx` renders `אpaypal.comב@evil.net` at each address call site and
    asserts `dir="ltr"`. It also scans every `.tsx` file and fails on a `<Text>` without an explicit
    `dir`.
  - **Rendering:** round 12's headless Edge probe showed that `dir="ltr"` keeps the logical order
    (`אpaypal.comב@evil.net`). The canvas keeps `direction = "ltr"`.
  - **Residual (accepted):** inside an `ltr` isolate, RTL letters and the digits and punctuation between
    them still form RTL runs. An address whose local part and host are both RTL (a clean Hebrew or Arabic
    IDN) shows its RTL runs in RTL order, which is how such addresses are normally read. A Latin run
    always keeps its logical position, so no Latin host can appear after the `@` unless it is the real
    one. Subdomain sublabels (registrable domains) are also `ltr`. The static check matches `<Text …>` by
    regex, so a `<Text>` built through a spread or a wrapper would escape it; `Templated` makes `dir` a
    required prop.
- (accepted, QA) The screen-reader mirror of the treemap (`sr-only` options) uses `dir="auto"` and puts
  the label inside a localized sentence rendered by one `<Text>`. RTL text in a label can reorder that sentence for assistive technology. Nothing visible
  changes.
- (accepted) Colors in the list and the detail swatch come from the backend's `to_hex` and are set
  through React style objects (CSSOM), which cannot inject a declaration.

### Step 2: browser build CSP and the network-free worker
**Location** `app/vite.config.ts:L19` (`WEB_CSP`), `L32` (`cspMeta`), `L54` (no meta in the `tauri`
mode), `app/src/backend/worker/worker.ts:L18` (`NETWORK_NAMES`), `L20` (`removeNetwork`), `L52`,
`app/src/backend/demo.ts` (`compileWasm`; the module is posted, never a URL), `app/eslint.config.js`
(network globals banned in `src/backend/worker/**` and `engine.ts`)
**Language** TypeScript, HTML
**Description**
- **CSP:** every `vite build` except the `tauri` mode prepends a `<meta>` CSP: `default-src 'none';
  script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'; style-src 'self';
  font-src 'self'; img-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'`.
  `assetsInlineLimit: 0` keeps `data:` URIs out.
- **Wasm loading:** the main thread compiles the wasm.
- **Worker:** it receives a `WebAssembly.Module`. After instantiation it redefines `fetch`,
  `XMLHttpRequest`, `WebSocket`, `EventSource` and `importScripts` as non-writable `undefined`
  (`navigator.sendBeacon` too when present). ESLint forbids those names in the worker and the engine.

Verified (`vite build --mode web|tauri|mock` into a scratch directory):
- the web `index.html` carries the CSP meta;
- the tauri `index.html` has none (the shell sets it);
- the mock build carries it too.

**Rationale** The browser demo cannot send data anywhere but its own origin, and the engine code has no
network API in reach.
**Limitations**
- The worker shim only shadows names, after `init`. Dynamic `import()`, a nested `Worker`, `WebTransport`,
  `caches` and `indexedDB` stay available. No untrusted code runs in the worker (our TypeScript and the
  wasm-bindgen glue only), so this guards against our own mistakes, not against an attacker.
- A `<meta>` CSP does not apply to a same-origin dedicated worker: CSP 3 gives such a worker the policy of
  its own HTTP response. Behind a server that sends no CSP header, the worker has no CSP. The "second
  layer" comment in `worker.ts` holds only when the host sends a CSP header.
- A `<meta>` CSP cannot set `frame-ancestors`, so a hosted demo can be framed. The demo has no sensitive
  action.
- The Vite dev server applies no CSP (fragile point 15). It listens on `127.0.0.1` only.

### Step 2: build-mode separation (debug hook, overlay, mock backend, contract data)
**Location** `app/src/main.tsx:L40` (`installDebugHook` only when `import.meta.env.DEV`),
`app/src/App.tsx:L17` (`DebugPanel` only when `DEV`), `app/src/debug/hook.ts`, `app/src/backend/index.ts`
(`__BACKEND__` switch with dynamic imports), `app/src/backend/demo.ts:L20` (`resolveInitConfig`:
`?source=contract` only in dev; `?count` / `?seed` digits only), `app/src/backend/mock.ts:L688` (`?mock=`)
**Language** TypeScript, Vite 8
**Description**
- **Debug hook and overlay:** the `window.__whosmailing` hook and the `Ctrl+Shift+D` overlay exist only
  when Vite's `DEV` flag is true (dev server).
- **Backend selection:** the backend module is chosen by a build constant, and the other two are not
  bundled.

Verified on the three builds above:

| Bundle | Files |
|---|---|
| web | `index`, `demo`, `worker`, the `.wasm` |
| tauri | `index`, `tauri`, `core` |
| mock | `index`, `mock` |

In none of them does `__mailscan` or the `Ctrl+Shift+D` key handler appear. The `?source=contract` test is
compiled with `dev` false. `?mock=` exists only in the mock chunk.
**Rationale** Development switches and the fixture backend cannot be reached in a shipped build.
**Limitations**
- The gate is Vite's `DEV` flag: a build run with `NODE_ENV=development` or by the dev server includes
  the hook. Even then, the hook is read-only: it exposes view state, labels, layout rectangles and
  timings, and calls no backend command.
- `init({source: "contract"})` stays callable from page code in every build. It loads the built-in fixture,
  never a file.

### Step 2: npm supply chain
**Location** `app/package.json` (exact versions, `engines`), `app/package-lock.json` (v3), `app/.npmrc`
(`save-exact`, `engine-strict`, `ignore-scripts=true`), `Makefile` (`ui-install` = `npm ci`),
`app/scripts/check_npm_licenses.py` (allow-list, `DEV_ONLY_EXCEPTIONS` = `caniuse-lite`: CC-BY-4.0 while
`dev: true`), `scripts/check_wasm_bindgen.py`, `DEPENDANCE.md`
**Language** JSON, Python 3 (stdlib)
**Description**
- **Install:** packages install only from the lockfile, with no install script run.
- **Licenses:** every package's license is evaluated as an SPDX expression against the allow-list.
  OFL-1.1 is allowed only for `@fontsource*`, and CC-BY-4.0 only for `caniuse-lite` as a dev package.
- **wasm-bindgen:** the CLI must equal the `=`-pinned crate.

Verified 2026-12-04:
- `npm licenses: 12 production and 257 development packages checked … ok`;
- every lockfile entry resolves to `https://registry.npmjs.org/` with a `sha512` integrity, and none is a
  link;
- the only package flagged `hasInstallScript` is the optional macOS `fsevents`, which `ignore-scripts`
  blocks;
- `npm audit`: 0 vulnerabilities.

**Rationale** A compromised package cannot run code at install time, a version cannot drift, and a license
change fails the gate.
**Limitations**
- `npm audit` is not part of `make ci`. It was run by hand in this audit and needs the network.
- `ignore-scripts=true` also skips npm's `pre`/`post` hooks of `npm run`, so `predev` (`ensure-wasm.mjs`)
  does not run on `npm run dev`. This is a usability gap, not a security one.
- The checker trusts the lockfile's `license` field.
- The font exception is a name-prefix match (`@fontsource…`).
- Build-time packages (Vite, rolldown, eslint, the Tauri CLI) run with the developer's rights during a
  build. The lockfile pins them. They are not sandboxed.

### Step 3: network destination allow-list and the one TLS configuration (I1, I7)
**Location** `crates/net/src/endpoints.rs` (constants L15-L19, `production` L80, `tls` L116, `fake` L133 under
feature `fake-endpoints`), `crates/net/src/tls.rs:L18` (`build`), `crates/net/src/error.rs:L100`
(`NetError::from_error`), `L43` (`TlsKind::from_rustls`), `crates/auth/src/http.rs:L74` (`build_client`), `crates/imap/src/connect.rs:L100`
(`open_transport`), `crates/net/tests/tls_validation.rs`, `crates/net/tests/network_surface.rs`,
`crates/auth/tests/tokens.rs` (`a_server_with_an_untrusted_ca_is_a_tls_failure_and_no_token_is_sent`)
**Language** Rust 1.99 (rustls 0.23.48 with aws-lc-rs, webpki-roots 1.0.12, reqwest 0.13.5, tokio-rustls 0.26.6)
**Description**
- `Endpoints` has private fields. Outside the test-only feature, `Endpoints::production()` is its only
  constructor: `imap.gmail.com:993` and Google's authorization, token and revocation URLs, all constants of
  `endpoints.rs`. Since step 9 a sixth literal, Google's app-passwords page, is opened only in the user's browser
  and never requested by WhosMailing (I71). Endpoints are never read from the environment or from the client file.
- One rustls `ClientConfig`, reachable only through `Endpoints::tls()`: provider passed explicitly, roots from
  `webpki-roots` only (no OS store), TLS 1.2/1.3, chain, name and expiry always checked. There is no
  "accept invalid certificates" code path. The IMAP side checks the certificate against the endpoint host
  (`server_name`); implicit TLS on 993 only, no STARTTLS, no plaintext.
- The reqwest client for the OAuth endpoints is built with `tls_backend_preconfigured(Endpoints::tls())`,
  `https_only(true)`, `redirect(Policy::none())`, `no_proxy()`, 10 s connect / 30 s total timeouts and the
  user agent `whosmailing`.
- Connect and handshake failures are classified into fixed `NetError` / `TlsKind` values; no peer text is
  kept. Round 16 (`bd18782`): rustls `BadSignature` is classified `UnknownIssuer` (an untrusted CA reusing a
  trusted subject name), `Revoked` and other certificate errors stay `Other`. This only changes the class; the
  connection is refused either way and the wire code stays `tlsFailed`.
- `Endpoints::fake` adds the fake server's CA as an extra trust anchor (validation unchanged); an unparsable
  CA adds nothing.

Verified (round 15): the net tests refuse an unknown CA, a wrong name, an expired, a not-yet-valid and a
self-signed certificate, and a plaintext server; the token client refuses a server signed by another CA and
sends it nothing. `make check-net` reports the release graph of `mailscan-cli` and `mailscan-app` clean.
**Rationale** The app can only talk to Google, and a token can only leave over a validated TLS connection.
**Limitations**
- Fails closed: any TLS or name problem is `tlsFailed` and nothing is sent.
- (accepted) A CA in `webpki-roots` that mis-issues a certificate for `imap.gmail.com` or the OAuth hosts is
  trusted (no pinning).
- (accepted) reqwest still compiles `rustls-platform-verifier` (feature `rustls`); it is not used because the
  client is preconfigured. No test can prove that a CA present only in the OS store is refused (it would need
  a test root in the OS store).
- (accepted) DNS is the system resolver; TLS covers spoofing. `open` and `Command` resolve `powershell.exe`
  through the Windows search order, which includes the application's directory (planting needs write access
  there).

### Step 3: `Secret` and token-free errors, logs and DTOs (F3, I3)
**Location** `crates/net/src/secret.rs:L31` (`Secret`), `L49` (`ct_eq`), `L68` (`Debug`), `crates/auth/src/error.rs`
(`AuthError`, static texts), `crates/auth/src/http.rs:L147` (`ERROR_WORDS`), `L193` (`token_error`),
`crates/imap/src/error.rs:L72` (`from_async`), `crates/engine/src/error.rs:L47` (`to_backend_error`),
`crates/bridge/src/account.rs` (DTOs), `crates/auth/src/loopback.rs` (`CallbackQuery` `Debug`),
`crates/engine/src/login.rs` (`LoginShared` `Debug`), `crates/cli/tests/auth_leaks.rs`,
`scripts/check_network_surface.py:L246` (`expose(` allow-list)
**Language** Rust 1.99 (zeroize 1.9.2)
**Description**
- `Secret` wraps a `Zeroizing<String>`: `Debug` prints `Secret(<redacted>)`; there is no `Display`,
  `Serialize`, `Deserialize`, `PartialEq` or `Hash` (compile-fail doc tests). `.expose()` is the only way out;
  its call sites are in `auth/src/{client,flow,tokens,keyring_store,store,testing}.rs`, `imap/src/xoauth2.rs`,
  since step 9 `auth/src/app_password.rs` and `imap/src/plain.rs`, and tests. `ct_eq` compares in constant time
  for equal lengths.
- Refresh token, access token, authorization code, `state`, client secret and, since step 9, the app password
  (`AppPassword`, the shell's `PasswordArg`, `ImapCredentials::AppPassword`) are `Secret`s. `PendingLogin`,
  `OAuthClient` (8-character id suffix only), `TokenProvider`, `MemoryStore`, `LoginShared` and the loopback
  query have hand-written `Debug`s that print no secret and no URL.
- `AuthError`, `ImapError`, `NetError` and `EngineError` carry only enums and static English text. `oauth2`
  errors are never formatted: a server error keeps only a whitelisted OAuth word (13 words, anything else is
  `other`); `Parse` / `Other` (which hold the raw body) become `Malformed`. `async-imap` errors are mapped to
  fixed texts, never formatted.
- No logger is installed. The DTOs (`ConnectedAccount`, `LoginStatus`, `FolderList`, `ExamineView`,
  `LogoutResult`, `TokenStatusView`) have no field for a token, a URL, a client secret or a path.
- The access token is never persisted (memory only, decision §0.4).

Verified (round 15): `auth_leaks.rs` (7 tests, fake Gmail issuing sentinel tokens and client secret: stdout,
stderr, database, `-wal`/`-shm`, `Debug` and `Display` of the public types) passes; the CLI suites pass
(`auth_imap` 13 + 1 ignored, `auth_cli` 4). A grep of the history `8d6f20c..c399535` finds no `GOCSPX-`, no
real-looking client id, no `ya29.` / `1//0` token and no private key.
**Rationale** A token must never reach a place that outlives the process or that another party can read.
**Limitations**
- (accepted, by design) The CLI prints the authorization URL (with `state`, `code_challenge`, `login_hint`) on
  stderr so the user can open it. The URL holds no secret that grants access: the code needs the PKCE
  verifier, which never leaves the process.
- (accepted) Zeroization is partial. Copies of a secret live in memory that is not zeroized: the strings
  handed to `oauth2` (`ClientSecret`, `AuthorizationCode`, `RefreshToken`), the HTTP request and response
  buffers of reqwest/hyper/rustls, the base64 XOAUTH2 line built by `async-imap`, and the line buffers of the
  write guard (cleared, not wiped). Reading them needs access to the process memory (same user or admin).
- (accepted) `BackendError.message` may hold the database path (step-2 rule) and reaches the webview through
  the account commands too; the UI shows only locale texts.
- S3-2 (fixed in round 16, `e50fb5e`): the `make check-net` rule now sees every `expose(` call outside the
  allow-list. Leftover S3-4 ("Fixable now"): `expose::<>()` and `expose` used as a function value
  (`map(Secret::expose)`) still pass it. The rule is a review aid; the compiler does not enforce it.

### Step 3: OAuth installed-app flow, PKCE and scope (I2)
**Location** `crates/auth/src/flow.rs:L128` (`begin`), `L204` (`complete`), `L267` (`grant_from`), `L292`
(`access_token_from`), `crates/auth/src/email.rs:L55` (`AccountEmail::parse`), `crates/auth/tests/flow.rs`
**Language** Rust 1.99 (oauth2 5.0.0, `default-features = false`)
**Description**
- PKCE S256 only (`new_random_sha256_len(64)`, an 86-character verifier; `pkce-plain` is not compiled), a
  32-byte random `state`, redirect `http://127.0.0.1:<random port>/callback`, scope exactly
  `https://mail.google.com/`, `access_type=offline`, `prompt=consent`, `login_hint=<email>`; token calls send
  the client credentials in the body.
- The typed address is canonical ASCII (≤ 254 bytes, one `@`, `atext` local part, LDH domain), so it cannot
  break the URL, the XOAUTH2 string or the keyring name.
- The token response must hold a refresh token and a scope list containing `https://mail.google.com/`;
  otherwise `MissingRefreshToken` / `MissingScope`. `expires_in` missing or 0 is 300 s; above 86,400 s it is
  clamped.
- Nothing is retried. The OAuth path never asks for or handles a password (no `LOGIN` on the wire, see the read-only
  section). Since step 9 a second path asks for one app password and sends it only through `AUTHENTICATE PLAIN`: see
  "Step 9: the app password and its local filter".
**Rationale** An intercepted code is useless without the verifier, a forged redirect needs the `state`, and a
grant without the IMAP scope or a refresh token is refused at once.
**Limitations**
- Fails closed: any deviation ends the login with a typed error.
- (accepted) The scope is Google's broadest Gmail scope ("read, compose, send and permanently delete"); IMAP
  requires it. Read-only is enforced on our side (I4), not by the grant.
- (accepted, spec §15.5) A typed address that is not the Google account picked on the consent page is only
  detected by the XOAUTH2 rejection after the exchange; the grant is then revoked (rollback section).

### Step 3: loopback redirect listener
**Location** `crates/auth/src/loopback.rs` (`SECURITY_HEADERS` L58, `run` L207 with the bad-request arm L216,
`read_head` L297, `parse_request` L388, `parse_query` L443, `judge` L483, `code_text_is_usable` L505, test
`any_number_of_bad_requests_never_ends_the_flow` L909), `crates/auth/tests/loopback.rs`
**Language** Rust 1.99 (tokio)
**Description**
- Binds `127.0.0.1:0` only (never `localhost`, `0.0.0.0` or `::1`).
- At most 4 connections at once, 5 s per request, an 8 KiB head cap (silent, slow or oversize clients are
  closed and not counted).
- A request must be ASCII, `GET`, HTTP/1.0 or 1.1, with exactly one `Host: 127.0.0.1:<port>` (DNS-rebinding
  defence), path `/callback` or `/done`, no fragment. A repeated `state`, `code` or `error` is refused.
- The `state` is checked first, in constant time; a wrong or missing one is `400` and does not end the flow. With the right `state`: `error=access_denied` is `Denied`, any other `error` is `Provider`, a code
  of 1..=2,048 visible ASCII characters is accepted, anything else ends the flow as `Malformed`.
- A valid code gets `303 See Other` to `/done` (the code leaves the address bar); `/done` is served after the
  exchange for at most 5 s with a page that holds only the app name and a glyph. Every response carries
  `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `Content-Security-Policy: default-src 'none';
  style-src 'unsafe-inline'`, `X-Content-Type-Options: nosniff`; no response echoes the code or the state.
- Round 16 (S3-3 fixed, `cdae410`): bad requests (wrong `Host`, path, method or `state`) are answered and
  forgotten, whatever their number; only the right `state` (with a code, an `error`, or nothing usable) or the
  login timeout ends the wait. `Redirect(Flooded)` is no longer produced (the variant is kept for
  compatibility).
**Rationale** A local process or a web page cannot inject a code, read one back, or make the listener echo
anything.
**Limitations**
- Fails closed on the code (no `state`, no code). Since round 16 a flood cannot end a login; the test sends
  100 bad requests (wrong `state` and unknown paths alternately) and the valid callback still succeeds.
- (accepted) Four silent or flooding connections hold every slot for up to 5 s at a time, delaying the
  browser's callback until the login timeout at worst (local denial of service only; the cost per request
  stays bounded by the 4-connection cap, the 5 s deadline and the 8 KiB head).
- (accepted) The socket does not set `SO_EXCLUSIVEADDRUSE` on Windows. Another user cannot bind the same port
  (Windows refuses a second bind from another account when the first socket has no `SO_REUSEADDR`); a process
  of the same user can, and that user's processes are outside the threat model.
- (accepted) A cancellation during the code exchange (`flow.rs:L233-L237`) drops the request after it may have
  reached Google; the grant then exists at Google but its refresh token was never received by anyone, so it
  cannot be revoked by the app. It is visible and removable at myaccount.google.com/permissions.

### Step 3: client configuration and browser opening
**Location** `crates/auth/src/client.rs:L96` (`resolve`), `L161` (`valid_value`), `L167` (`read_client_file`),
`crates/auth/src/browser.rs:L17` (`open_in_browser`), `L23` (`check_authorization_url`),
`crates/auth/tests/client_config.rs`
**Language** Rust 1.99 (open 5.4.5, directories)
**Description**
- The client comes from `WHOSMAILING_GOOGLE_CLIENT_ID` + `WHOSMAILING_GOOGLE_CLIENT_SECRET` (both or neither), else
  `oauth-client.json` in the user's config directory. The file must be a regular file (a link or reparse
  point is refused, never followed), at most 64 KiB (re-checked after reading); `installed` and flat shapes
  are accepted, `web` is refused; `auth_uri` / `token_uri` are ignored; id and secret are 1..=256 visible
  ASCII characters.
- The browser is opened from Rust only, after checking that the URL is `https`, has no user info, and has
  the host, port and path of `Endpoints::auth_url()`. On Windows, `open` 5.4.5 passes the URL to PowerShell
  in the environment variable `OPEN_RS_TARGET` (`Start-Process`, verified in the crate source), then falls
  back to `explorer.exe` with an option-safe argument; no shell string is built.
**Rationale** A planted file cannot redirect a code or a token, and no text can become a command line.
**Limitations**
- Fails closed: an unreadable or malformed source is `authNotConfigured`, a refused URL is
  `browserUnavailable`.
- (accepted) `resolve` checks the file with `symlink_metadata` and then opens it by path; a swap in between
  needs write access to the user's config directory. The client secret of a Desktop client is not
  confidential (Google's documentation); it is still kept out of the repository and redacted.
- (not verified) The macOS and Linux launchers of `open`.

### Step 3: refresh token in the OS keyring only (F3)
**Location** `crates/auth/src/keyring_store.rs:L19` (`KEYRING_SERVICE`), `L67` (`map_error`), `L86` (`get`),
`crates/auth/src/store.rs:L36` (`is_valid_token_text`), `crates/auth/src/tokens.rs:L127` (`access_token`),
`L155` (`revoke`), `L194` (`refresh`), `crates/engine/src/logout.rs:L20`, `crates/auth/tests/keyring_real.rs`
(ignored, opt-in)
**Language** Rust 1.99 (keyring 3.6.3: `windows-native`, `apple-native`, `sync-secret-service` + `crypto-rust`)
**Description**
- One entry per account and method: service `WhosMailing`, user `google:<lowercase email>` (Windows target
  `google:<email>.WhosMailing`), the raw refresh token as the value. Since step 9 an app-password account has the entry
  `apppassword:<lowercase email>` instead (see "Step 9: the app-password keyring entry and the method mark"). No file
  fallback when no keyring exists.
- A value is written and read back only if it is 1..=2,048 bytes of visible ASCII; anything else is
  `keyringUnavailable` (`BadValue`) and the account shows `credentials: "missing"`. Platform error texts are
  dropped.
- The access token lives only in the `TokenProvider` cache (one async mutex per account: one refresh for
  concurrent callers), renewed under 120 s of validity, dropped on an IMAP rejection; a rotated refresh token
  is stored. `invalid_grant` is `authRevoked` and keeps the entry.
- Logout revokes at Google (10 s budget) and deletes the entry whatever the outcome; HTTP 400
  `invalid_token` counts as revoked. Keyring calls run in `spawn_blocking`.
- No automated test touches the real keyring: tests use `MemoryStore` or the plaintext store of the
  test-only feature; `make test-keyring` uses a throwaway service `WhosMailing.test.<pid>` (its targets end with
  `.test.<pid>`, so they cannot collide with a real `<user>.WhosMailing` entry).
**Rationale** The only persistent secrets (a refresh token, or since step 9 an app password) sit in the OS's protected
store, and a foreign value cannot inject anything.
**Limitations**
- Fails closed: no keyring means no login (`keyringUnavailable`), never a token on disk.
- (accepted) Any process of the same user can read the entry (that is the keyring's model). On macOS and
  Linux the value is read in full before it is validated (Windows caps a blob at 2,560 bytes).
- (accepted) Revoking a Google refresh token revokes the client's whole grant for that Google account, so a
  failed re-login rollback (or a mismatch where the user picked another connected account) also invalidates
  the token already stored for that account; it then shows `authRevoked` and needs a new login.
- (not verified) macOS and Linux keyrings; WSL and headless Linux get `keyringUnavailable` (spec §15.9).

### Step 3: read-only IMAP by construction (F2, I4, I5)
**Location** `crates/imap/src/command.rs` (`REFUSED_VERBS` L88, `parse` L162, `parse_quoted` L261,
`ends_with_literal` L286), `crates/imap/src/wire.rs` (`WriteGuard` L88, `push_byte` L152, `check_line` L178,
`GuardedStream` `AsyncWrite` L598), `crates/imap/src/session.rs:L31` (`ReadOnlySession`, the only user of
`async_imap::Session`), `crates/imap/src/raw.rs:L18` (the one allowed raw call, constant `ENABLE CONDSTORE`),
`crates/imap/clippy.toml` (`disallowed-methods`), `crates/imap/tests/readonly_source_scan.rs`,
`crates/fake-imap/src/log.rs` (`assert_read_only`, `assert_no_password_login`), `crates/engine/src/config.rs:L28`
(`EngineConfig::production`), `app/src-tauri/src/accounts.rs:L234` (`production_state`),
`crates/imap/src/mailbox/mod.rs:L231` (`unescape_quoted`), `crates/imap/src/session.rs:L119`
**Language** Rust 1.99 (async-imap 0.12.0)
**Description** Four layers:
1. **Types.** `ReadOnlySession` has no method that takes command text; `ReadOnlyCommand` has no variant for
   `SELECT`, `LOGIN`, `CLOSE` or any write. `examine` takes a `&MailboxInfo` that only a `LIST` answer can
   build, so an arbitrary string cannot be examined; the `LIST` pattern is the constant `"" "*"`.
2. **Lint.** `clippy.toml` forbids every write, `select`, `close`, `idle`, `login` and raw-command method of
   `async_imap::{Session, Client, Connection}`; `make lint` runs with `-D warnings`. `raw.rs` is the only file
   with an allowance.
3. **Wire.** `GuardedStream` sits between `async-imap` and TLS. Every outgoing byte is buffered until CRLF and
   the line is parsed against the closed grammar before anything is sent: tag 1..=16 alphanumerics; only
   `CAPABILITY`, `NOOP`, `LOGOUT`, `AUTHENTICATE XOAUTH2`, `ENABLE CONDSTORE`, `LIST "" "*"`,
   `EXAMINE "<quoted>" [(CONDSTORE)]`, `STATUS "<quoted>" (<MESSAGES|RECENT|UIDNEXT|UIDVALIDITY|UNSEEN|HIGHESTMODSEQ>…)`;
   printable ASCII only, `\"` and `\\` the only escapes; literals, NUL, bare CR, bare LF, over-long lines,
   `LOGIN`, `SELECT`, `UID`, `FETCH`, `STORE`, `EXPUNGE`, `CLOSE`, `COPY`, `MOVE`, `IDLE`, `COMPRESS`,
   `STARTTLS` and unknown verbs are refused. Since step 9 the `AUTHENTICATE` line is `AUTHENTICATE XOAUTH2` or
   `AUTHENTICATE PLAIN`, only the one of the connection's mechanism, once. After it at most 3 SASL lines (base64
   alphabet only, ≤ 4,096 bytes, or `*`) pass; none can hold a space, so none can be a command. A refusal
   poisons the stream: the line is never sent, every later write fails, and the error is `internal`.
4. **Server evidence.** The fake Gmail logs every command at parse time; engine and CLI tests end with
   `assert_read_only()` and `assert_no_password_login()`.

`async-imap` quotes mailbox names (`\` and `"` escaped) and the guard re-parses the result, so a hostile name
can at worst make a line fail closed or `EXAMINE` another listed name, never form another verb. The fake
endpoints are not in the release graph, and `EngineConfig::production` is the only production constructor.

Round 16 (`bd18782`): a `LIST` name (and its delimiter) is unescaped once (`\\` and `\"` become `\` and `"`,
any other backslash stays) before it becomes a `MailboxName`, so a quoted name round-trips to `EXAMINE`.
Reviewed for smuggling: the unescaped text must still pass `MailboxName::from_wire` (printable ASCII
0x20-0x7E only, strict modified UTF-7, ≤ 4,096 bytes), so it holds no CR, LF or NUL; `async-imap`'s `quote!`
then escapes every `"` and `\`, so the name cannot close the quoted string early, and the guard's
`parse_quoted` (the same two escapes) reads back exactly one quoted string followed by nothing or
` (CONDSTORE)`. Names such as `x" (CONDSTORE)`, `a\" LOGOUT`, `end\` and `\\\"` therefore become one
quoted mailbox argument of `EXAMINE` or `STATUS`, never a second argument or command.
Verified (round 16): a Python model of `quote!` followed by the guard's `parse_quoted` returns the exact name
and an empty rest for those names and for 200,000 random printable strings rich in `"` and `\` (0 mismatches).

Verified (round 15): reading `wire.rs`, `command.rs`, `session.rs`, `connect.rs` and the `async-imap` 0.12.0
source (`validate_str` and `quote!`, `examine`, `status`, `logout`, `capabilities`): no byte reaches the TLS
stream except through the guard, including the pre-auth `CAPABILITY` and `LIST`, which are written by
our code into the guarded stream. Pipelining, case variants, CRLF splitting, `UID` prefixes and literal
announcements are all refused by the grammar. 398 tests of `net`, `auth`, `imap` and `engine` passed in the
working tree of round 15 (3 ignored: the real-keyring test, the 30 s login timeout test, and the QA test
`qa_names_with_a_quote_or_a_backslash_round_trip`). That QA test is active since round 16 (`bd18782` fixed the
round trip of quoted names). Round 16 did not rerun the Rust suites itself: a full `make ci-all` was running
in the shared checkout.
**Rationale** The user's real mailbox cannot receive a write command from step 3, even through a bug in our
code or in `async-imap`.
**Limitations**
- Fails closed: a refused line is an `internal` error and the connection is dropped.
- (accepted) The lint list does not name read methods that the guard refuses anyway (`fetch`, `uid_fetch`,
  `search`, `id`, `get_quota`...). The guard is the authority.
- (accepted) `[READ-ONLY]` in the `EXAMINE` answer is only reported (`readOnly`), not required; `EXAMINE` is
  read-only by RFC 3501 and no write is ever sent.
- (future, step 7) The `TrashMove` policy (`SELECT`, `UID MOVE` to the listed `\Trash`) does not exist yet;
  `Policy` has one variant.
- (accepted, round 16) A name the server sends as a literal is not escaped on the wire but is unescaped like a
  quoted one, so a literal name holding `\\` or `\"` is read with one character less and its `EXAMINE`
  answers `No` (`mailboxNotFound`). Gmail quotes its names; the effect is read-only.

### Step 3: hostile IMAP server bounds (G6-EXISTS, part of F4-IMAP, I8)
**Location** `crates/imap/src/wire.rs:L239` (`ResponseFramer`), `L306` (`feed_with`), `L370` (`step`), `L509`
(`GuardedStream::with_response_cap`), test `a_chain_of_literals_is_bounded_per_response` L1040,
`crates/imap/src/options.rs` (limits and timeouts, `DEFAULT_MAX_RESPONSE` L16),
`crates/imap/src/mailbox/mod.rs:L101` (`MailboxName::from_wire`), `L189` (`ListBuilder::push`),
`crates/imap/src/mailbox/modutf7.rs:L39` (`decode`), `crates/imap/src/status.rs:L38` (`from_mailbox`),
`crates/imap/src/capability.rs:L22` (`from_items`), `crates/imap/src/connect.rs:L149`
(`handshake`), `crates/imap/src/session.rs:L220` (`finish_command`), `crates/engine/src/view.rs:L31`
(`folder_view`), `crates/fake-imap/tests/hostile_clients.rs`, `crates/imap/tests/fake_session.rs`
**Language** Rust 1.99
**Description**
- The read side counts bytes and fails with `TooLarge` when a line passes 256 KiB or a literal announces more
  than 1 MiB, before the literal is read (O(1) state, chunking-independent).
- Round 16 (S3-1 fixed, `bd18782`): it also fails with `TooLarge("response")` when one response (its lines and
  literals together) passes `Limits::max_response`, 256 KiB + 1 MiB by default. The counter resets only at a
  line end that announces no literal, so a chain of literals is cut at the cap whatever the chunking (the
  fast path stops at the same byte as the byte-by-byte machine). This bounds what `async-imap` buffers for
  one response.
- Budgets: 15 s connect, 15 s TLS, 15 s greeting, 60 s per command (whole command, not silence). Greeting
  `PREAUTH` / `BYE` are refused; `IMAP4rev1` and the mechanism the connection uses (`AUTH=XOAUTH2`, or since step 9
  `AUTH=PLAIN`) are required before credentials are sent.
- `LIST`: at most 10,000 entries (kept or dropped); a name is dropped (and counted) when it is empty, over
  4,096 bytes, not strict modified UTF-7, over 1,024 characters once decoded, holds an
  `is_invisible_or_control` character, or repeats; the role comes only from the attribute.
- `EXAMINE`: `EXISTS` / `RECENT` ≤ 50,000,000, `UIDVALIDITY` / `UIDNEXT` ≥ 1, `HIGHESTMODSEQ` ≤ 2^53−1, else
  `imapProtocol`. Capabilities: ≤ 128 items of ≤ 64 visible ASCII bytes. Unsolicited responses are dropped
  when the 100-slot channel of `async-imap` is full (`try_send`) and drained after each command.
- No server text reaches an error; every server string that reaches a DTO is sanitized and clipped to 256
  characters (`sanitize_clip`), and the CLI escapes it again (`output::sanitize`).

Verified (throw-away probe crate in the scratchpad, release build, Windows 11, one connection to a scripted TLS
server trusted through `Endpoints::fake`; the same probe before and after `bd18782`):

| Server answer to `LIST` | Round 15 | Round 16 |
|---|---|---|
| `* LIST () "/" {1048576}` + 1 MiB name, repeated (each entry complete) | `Timeout { op: "command" }` after 60 s, 2,163 MiB streamed, peak 9 MiB | the same (2,016 MiB, peak 9 MiB) |
| one `* 1 FETCH (UID 1 BODY[i] {1048576}` + 1 MiB, … never closed | `imapProtocol` after 12.9 s and 511 literals, peak 521 MiB | `imapProtocol` (`TooLarge("response")`) at once, 2 literals sent, peak 10 MiB |
**Rationale** A hostile or broken server ends in a typed error within a bounded time, and cannot make the
client show control characters or allocate per its counters.
**Limitations**
- Fails closed: every bound is an error that drops the connection.
- (fixed in round 16) S3-1: a chain of literals in one response is now cut at `max_response`.
- (future, step 4) A response legitimately larger than 1.25 MiB (a `UID FETCH` returning many headers in one
  response is not one, but a large `BODYSTRUCTURE` could be) needs `max_response` raised per command, never
  removed; with 15 parallel connections the worst case is 15 × `max_response`.
- (accepted) A server that keeps sending valid complete responses holds the connection until the 60 s command
  budget.

### Step 3: XOAUTH2 initial response
**Location** `crates/imap/src/xoauth2.rs:L23` (`initial_response`), `XoauthAuthenticator`
**Language** Rust 1.99
**Description** `user=<email>\x01auth=Bearer <token>\x01\x01` is built in a `Zeroizing<Vec<u8>>` only when the
user and the token are non-empty visible ASCII (no `\x01`, space or CR/LF can inject a field). It is sent once;
any further challenge (Gmail's error JSON) gets an empty line and is not parsed. A tagged `NO` is
`imapAuthFailed`.
**Rationale** Neither a hostile token endpoint nor a database row can add a SASL field.
**Limitations** Fails closed (`internal` before anything is sent). The base64 line built by `async-imap` is not
zeroized (see the `Secret` section).

### Step 3: login state machine and rollback
**Location** `crates/engine/src/login.rs:L265` (`start`), `L341` (`run`), `L412` (`rollback`),
`crates/engine/src/accounts.rs:L150` (`record_account`), `crates/engine/tests/rollback.rs`,
`crates/engine/tests/login_e2e.rs`
**Language** Rust 1.99
**Description** One login at a time (`authBusy`), timeout clamped to 30..=900 s. After the exchange the grant is
checked by one read-only IMAP connection with the typed address (`LIST`, `LOGOUT`). Every later failure
revokes the grant (best effort): a failed mailbox check (including a typed address that is not the chosen
account), a failed keyring write, and a failed store write, which also deletes the keyring entry just
written. Only a successful login creates the database. A panicking task ends the login as `failed`, never
leaves it busy.
**Rationale** No orphan grant and no credential without its account row, so what the UI shows matches what
exists.
**Limitations**
- Fails closed: a failure leaves no account row and no keyring entry (except a rollback whose revocation
  cannot reach Google, which is reported by the original error).
- (accepted) Cancel during the code exchange: see the loopback section.
- (accepted, spec §7 UI-lock) The single-row account write uses SQLite's `busy_timeout`, not `<db>.lock`.

### Step 3: account data in the store and sanitized account DTOs
**Location** `crates/store/src/scan_state.rs:L9` (`MAX_ACCOUNTS`), `L62` (`ensure_account`), `L97`
(`list_accounts`), `account_by_email`, `account_email`, `crates/engine/src/accounts.rs` (`resolve_account`,
`list_accounts`), `crates/engine/src/view.rs`, `crates/store/tests/accounts.rs`
**Language** Rust 1.99
**Description** The new reads run under `read_guard` with `harden::hostile` / `map_hostile`, strictly
increasing ids and `push_bounded` (≤ 64 accounts; more is `Corrupt`); `ensure_account` refuses a 65th in an
`IMMEDIATE` transaction. Reads open the database with `Store::open_read_only` (a missing file is an empty
list). An account counts only with the `meta` mark `account.<id>.provider = google`; an address from the
database must parse as `AccountEmail` before it is used as a keyring name or an XOAUTH2 user, else
`Corrupt` (or `missing` credentials in the list). Emails and folder names reach the DTOs through
`sanitize_clip` (256 characters).
**Rationale** A crafted database cannot make the engine read an arbitrary keyring entry name, inject into
XOAUTH2, or flood the UI.
**Limitations**
- Fails closed.
- (accepted) Whoever writes the database decides which addresses are listed; a listed address only selects
  the keyring entry of that address, which holds a token only if the user logged into it.

### Step 3: desktop account commands
**Location** `app/src-tauri/src/accounts.rs` (`MAX_EMAIL_INPUT_BYTES` L41, `StartGuard` L144, `production_state`
L234, `login_start` L300, `login_cancel` L340),
`app/src-tauri/src/commands.rs` (six wrappers), `app/src-tauri/build.rs`, `app/src-tauri/capabilities/default.json`,
`app/src-tauri/permissions/autogenerated/account_*.toml`, `app/src-tauri/tests/capabilities.rs`,
`app/src-tauri/tests/accounts.rs`, `app/src-tauri/tests/commands.rs:L430`, `app/src/backend/accounts/`,
`app/src/components/Accounts/`
**Language** Rust 1.99 (Tauri 2.13), TypeScript 6 / React 19
**Description**
- Six commands (`account_list`, `account_login_start`, `account_login_status`, `account_login_cancel`,
  `account_folders`, `account_logout`), declared in `build.rs` and granted by six permissions: nine in total,
  still no `core:*`, no plugin, no `opener`. Polling, not events.
- JavaScript can send only `{ request: { email } }` (`deny_unknown_fields`, at most 1,024 bytes before
  parsing) or `{ accountId }`. The browser is opened from Rust (`BrowserMode::Require`); the authorization
  URL, tokens, client secret and paths never cross to the webview (no DTO field for them, and the shell never
  calls `LoginHandle::auth_url`).
- The shell has no `fake-endpoints` feature: its engine always uses `EngineConfig::production` (Google and
  the OS keyring).
- Round 16 (`abf2f5f`): a cancel that arrives while `account_login_start` is still running (before the
  shell holds the handle) is recorded and applied to the login as soon as it exists; `account_login_cancel`
  waits for it within its 2 s bound. No mutex is held across an `await`. The cancelled login has already
  opened the browser tab, and a callback that arrives later finds no listener.
- The UI renders every account and folder string through `<Text>` (email with `dir="ltr"`), has no `<a>`,
  `href` or `window.open`, shows only `error.<code>` locale texts, and asks for confirmation before logout.
**Rationale** The webview keeps step 2's model: it can trigger fixed actions, never choose a destination, a
path or a URL.
**Limitations**
- (accepted) Page code can start a login (one browser tab per start, `authBusy` while one runs) or log out an
  account; the webview runs only our bundled code.
- (by spec §7) The account write goes into the shell's database; see the step-2 "no path" section.

### Step 3: test-only fake endpoints gate and `make check-net`
**Location** `crates/net/Cargo.toml` (feature `fake-endpoints`), `crates/{auth,engine,cli}/Cargo.toml` (feature
forwarding, never default), `crates/cli/src/cmd/accounts.rs:L22` (`FAKE_GMAIL_AVAILABLE`), `L33`
(`check_fake_allowed`), `crates/engine/src/config.rs:L104` (`FakeConnection::from_file`: loopback hosts and
`https` only, 1 MiB), `crates/auth/src/testing.rs` (plaintext store, feature-gated), `scripts/check_network_surface.py`
(`EXPOSE_CALL` L47, `CFG_TEST_MOD` L62, `check_release_graph` L106, `blank_rust` L157, `test_module_lines` L223,
`check_expose` L246, `check_secret_patterns` L263, `SelfTest` L283), `Makefile` (`check-net` in `ci`, self-test first)
**Language** Rust 1.99, Python 3 (stdlib)
**Description**
- `Endpoints::fake`, `EngineConfig::fake`, `FakeConnection` and the plaintext credential store exist only with
  the feature. The CLI honours the hidden `--fake-gmail` only when its own feature is on **and**
  `whosmailing-net` was compiled with it, so the unification of dev-dependency features in a workspace test
  build does not arm a normal CLI binary.
- `make check-net` (in `make ci`): (1) `cargo tree --target all -e normal,build` of `whosmailing-cli` and
  `whosmailing-app` must not show `fake-endpoints`, `rcgen` or `whosmailing-fake-imap`; (2) `expose(` only in the
  allow-listed files, in `tests/` or `benches/`, or inside the brace-matched body of a `#[cfg(test)] mod`
  (round 16: comments, strings, raw strings and char literals are blanked first, and the call is matched with
  or without a receiver, `\bexpose\s*\(`); (3) no `GOCSPX-`, real-looking client id, `ya29.` or `1//0` in tracked and
  untracked-not-ignored files (token prefixes allowed in `crates/fake-imap/` and `auth_leaks.rs`).

Verified (round 16): `check-net: self-test ok (13 tests)` and `check-net: ok (568 files scanned, release graph
of mailscan-cli, mailscan-app clean)`; the two round-15 bypasses (an early `#[cfg(test)]` item, the call
`Secret::expose(&s)`) are now reported.
**Rationale** The fake server, its CA and the plaintext store can never ship, and a token pasted into the tree
is caught before a commit.
**Limitations**
- Check 1 fails closed (exit 2 when the output is not understood). Check 2 is a source scan and fails open on
  what it cannot see: S3-4 (`expose::<>()`, `Secret::expose` as a function value), macros that build the
  name, and an unbalanced test module (exempt to the end of the file; such a file does not compile).
- (accepted) `make test` now runs `cargo test -p whosmailing-cli --features fake-endpoints`, which leaves a
  fake-capable `target/debug/whosmailing` behind. It talks only to a loopback server named in a file the user
  passes and stores only fake tokens; `make release` and `make app-build` never build it.
- (accepted) Check 3 skips ignored files (`oauth-client.json` is git-ignored by design) and binary files, and
  does not scan git history (round 15 scanned `8d6f20c..c399535` by hand: clean).

### Step 4: one `UID FETCH` shape in the read-only grammar (F2, I10)
**Location** `crates/imap/src/command.rs` (`FETCH_ITEMS` L14, `encode` L152, `parse_uid` L282, `parse_uid_fetch`
L303, `parse_uid_number` L319), `crates/imap/src/fetch/mod.rs` (`MAX_UID_RANGE_WIDTH` L23, `UidRange::new` L35),
`crates/imap/src/session.rs` (`uid_fetch_headers` L246, `run_fetch` L271, `send` L316, `framed` L341),
`crates/imap/src/wire.rs` (`WriteGuard`, unchanged, now fed by `send` as well), `crates/imap/clippy.toml` L33–L36,
`crates/imap/tests/readonly_source_scan.rs`, `crates/fake-imap/src/log.rs` (`assert_read_only` fails on any FETCH
whose item list is not the scan list and on any `\Seen` change)
**Language** Rust 1.99
**Description**
- `ReadOnlyCommand::UidFetchHeaders { range }` is the only new variant. Its text is `UID FETCH <lo>:<hi>` plus the
  constant `FETCH_ITEMS`; `parse` accepts `UID` only as `UID FETCH` in capitals, decimal numbers without sign,
  leading zero or space, `1 <= lo <= hi`, at most 100,000 UIDs wide, then the item list **byte for byte**. Every
  other `UID` sub-command keeps its own refusal (`UID STORE`, `UID COPY`, `UID MOVE`, `UID EXPUNGE`, `UID SEARCH`);
  bare `FETCH` and `SEARCH` stay refused; literals, control and non-ASCII bytes are refused as before.
- In scan mode the session writes the command line itself (`send`) instead of `async-imap`, but only the
  encoding of a `ReadOnlyCommand`, through the same `GuardedStream`, so the guard still re-parses every byte.
  `list_mailboxes` and `examine` are refused once the session is in scan mode (`framed`).
- `clippy.toml` now also forbids `async_imap::Session::{fetch, uid_fetch, search, uid_search}`.
- The source scan (and `make check-net` check 4) keeps `UID FETCH` and `BODY.PEEK` in `command.rs` only, and
  `BODY[`, `RFC822.TEXT`, `RFC822.HEADER` and a bare `RFC822` in `fetch/parse.rs` only (the server's echo).

Verified (round 17): reading `command.rs`, `session.rs`, `wire.rs` and `fetch/`; the unit table and proptests of
`command.rs` (single-byte mutations of the line, random text after `UID`) and `wire.rs`; `cargo test -p
mailscan-imap -p mailscan-engine -p mailscan-store` passed with 0 failures in the working tree (every scan suite
ends with `assert_read_only`).
**Rationale** The scan cannot mark a message read (`BODY[` without `.PEEK`, `RFC822`), open a mailbox read-write
or send any write, even through a bug in the engine or in `async-imap`.
**Limitations**
- Fails closed: a refused line poisons the stream (`internal`), nothing is sent.
- (accepted) The source-scan checks look at spellings in `crates/imap/src`; a token assembled from pieces
  (`concat!`) would escape them. The wire guard is the authority and would still refuse it.
- (future, steps 5–7) `UID SEARCH`, `BODYSTRUCTURE` and the trash move `UID MOVE` need their own variants and
  constants; none exists. (Round 18: step 5 added `UID SEARCH UID <lo>:<hi>` and the `CHANGEDSINCE` read, see
  "Step 5: two more read shapes"; `BODYSTRUCTURE` and `UID MOVE` still do not exist. Round 19: step 6 added
  `BODYSTRUCTURE` as one exact line, see "Step 6: one structure read"; `UID MOVE` still does not exist.)

### Step 4: streaming FETCH reader bounds on a hostile server (F4-IMAP, I11)
**Location** `crates/imap/src/fetch/reader.rs` (`MAX_COMMAND_BYTES` L36, `COMMAND_TOTAL_TIMEOUT` L38, `fetch`
L193, `frame` L301, `literal_announcement` L359, `fill` L387, `make_room` L412), `crates/imap/src/fetch/parse.rs`
(`classify` L64, `classify_tagged` L90, `parse_items` L179, `read_header_value` L319), `crates/imap/src/fetch/cursor.rs`
(`MAX_SKIP_DEPTH` L12, `skip_value` L156), `crates/imap/src/fetch/labels.rs` (`parse_list` L28, `decode` L69),
`crates/imap/src/fetch/datetime.rs`, `crates/imap/tests/{fetch_hostile,fetch_parse,fetch_session}.rs`
**Language** Rust 1.99
**Description**
- The reader frames each response incrementally (one resumable scan position) and checks every bound before
  the bytes it limits are read: a line (256 KiB), a literal at its announcement (1 MiB, at most 18 digits), a
  whole response (`max_response`, 1.25 MiB), the bytes of one command (128 MiB), 60 s of silence and 300 s per
  command. The buffer grows to at most `max_response + 64 KiB` and shrinks back. The `GuardedStream` framer
  under it enforces the same line, literal and response caps a second time.
- A response is accepted only when its items parse, its UID is inside the requested range and strictly above
  the previous accepted UID; anything else is counted as skipped, never an error. Each recognized item at most
  once; numbers at most 20 digits (`u128`, no overflow); `RFC822.SIZE` saturates; `INTERNALDATE` is validated by
  position (year 1970–2149, zone within ±14:00); flags: 64 of at most 64 bytes, keywords ignored; labels: 64 of
  at most 256 raw bytes, strict modified UTF-7, none holding an `is_invisible_or_control` character; unknown items
  are skipped within depth 8 and 4 KiB outside literals.
- A tagged status code is compared with a four-word whitelist (`THROTTLED`, `UNAVAILABLE`, `OVERQUOTA`,
  `AUTHENTICATIONFAILED`) and never copied: no peer text reaches an `ImapError`.
- The first FETCH of a connection sends `NOOP` and discards everything up to its tagged answer, so bytes
  `async-imap` had half read after `EXAMINE` cannot shift the framing.

Verified (round 17, release probe through `mailscan_imap::fetch_harness`, Windows 11): 300 responses with a
250,000-digit UID 0.041 s, 300 with a 250 KB quoted `INTERNALDATE` 0.056 s, 250 responses of 125,000 one-letter
labels 0.33 s (179 MiB/s, the slowest case), 125,000 flags per response 744 MiB/s, 200,000 depth-8 unknown items
0.014 s, 5,000,000 unsolicited lines 0.10 s, a `BODY[` without `]` and a 250 KB foreign tagged line 1.8–3 GiB/s;
lines over 256 KiB fail `TooLarge("response line")` at once. Every case is linear.
**Rationale** A hostile or broken server ends a command with a typed error or counted skips in bounded time and
memory, and one odd response never kills the connection.
**Limitations**
- Fails closed: a bound is an error that drops the connection and fails the chunk attempt (retried, then state
  `2` after four attempts).
- (accepted) Up to 128 MiB per command and 300 s may be spent on a server that streams valid-looking but useless
  responses; the chunk then fails.
- (accepted) An internet sender who floods one UID window with very large `To` / `From` headers can push that
  window's FETCH over 128 MiB: the window fails four times and is reported as failed chunks (`scan.gaps`), so up
  to 10,000 UIDs of the mailbox are missing from the treemap until the messages are deleted. The UI says so.
- (accepted) A message whose framing Gmail itself corrupts could desynchronize the reader; Gmail is trusted for
  framing, and nothing a sender writes inside a literal is read as protocol.

### Step 4: scan caps and hostile counters in the engine (G6-EXISTS, I11)
**Location** `crates/engine/src/scan/start.rs` (`MAX_EXISTS` L28, `observe` L218, `prepare` L248),
`crates/engine/src/scan/plan.rs` (`window_for`, `windows`, `MAX_CHUNKS`), `crates/engine/src/scan/writer.rs`
(`MAX_LABELS`, `MAX_HEAP_BYTES`, `ROW_SLACK` L26–L30, `chunk` L188, `allowed_labels` L281),
`crates/engine/src/scan/worker.rs` (`process` L290: `UidRange` first, then the writer slot `ctx.tx.reserve()` L310;
`fetch` L387; `complete` L535, `slot.send` L563), `crates/engine/src/scan/start.rs` (`mpsc::channel(2 ×
connections)` L229), `crates/engine/src/scan/row.rs` (`build_row` L141), `crates/engine/tests/scan_hostile.rs`
**Language** Rust 1.99
**Description**
- `EXISTS` above 10,000,000 and plans above 200,000 chunks are refused (`scanRefused`, `mailboxTooLarge`);
  windows are 50..=10,000 UIDs and the plan is allocated with `try_reserve_exact` after the count check.
  Since `4ddc6ef` the default target is 1,000 messages per chunk (was 5,000): a window is
  `clamp(ceil(target × span / EXISTS), target, 1,000 × target)`, then at most 10,000 UIDs. While the window stays
  under 10,000 the plan has about `EXISTS / 1,000` chunks (an honest 10,000,000-message mailbox: about 10,000);
  only a sparse UID range reaches 10,000-UID windows and `span / 10,000` chunks, refused above 200,000 as
  before. The smaller default does not raise the chunk ceiling.
- The model is pre-reserved once with `try_reserve_exact(min(EXISTS + 1,000 - rows done, 10,000,000))`; a
  failure is `outOfMemory`, never an abort.
- The writer refuses (`LimitExceeded`, `imapProtocol`) more rows than `EXISTS + 1,000` in one run, a row outside
  its chunk, a model heap above 1.5 GiB and a model that would pass `u32::MAX` rows; new label names beyond
  10,000 distinct are dropped and counted.
- Round 17 addendum (`5713663`): a worker takes its writer slot (`Sender::reserve`) **before** it reserves budget
  and fetches, and hands its batch over through that permit. A fetched batch therefore always has room, and the
  rows held between the network and the writer are at most the channel's `2 × connections` slots (fetches in
  progress included, each holding one) plus the one batch the writer is processing (was `3 × connections + 1`).
- A worker stops a chunk whose callback would exceed the window size; headers are parsed only through
  `whosmailing-headers` (`split_header_block`: 64 KiB per field; names 256 characters; addresses 320 bytes), so a row
  holds bounded strings.
- The demo database is refused (`meta demo_seed`), the `\All` mailbox must be listed and selectable, and `\Sent`
  must be listed (`allMailHidden`, `sentHidden`).
**Rationale** No counter from the server decides an unbounded allocation, and a lying server cannot put more rows
in the model than it announced.
**Limitations**
- Fails closed (refusal or `failed` scan with progress saved), except the label cap, which drops and counts.
- (accepted, G6-EXISTS) A server that announces `EXISTS` = 10,000,000 makes the process commit about 400 MB of
  untouched column capacity at start (fallible).
- (accepted) Rows waiting for the writer are capped in batches, not in bytes: at most `2 × connections + 1`
  batches (fetches in progress included). Each batch is bounded by its window (10,000 rows) and by the 128 MiB
  command cap, but a hostile server that sends 64 one-letter labels per message makes each row about 3.5 KB of
  `String`s (about 20× the wire bytes), so the theoretical peak is about 0.45 GB with 6 connections and 0.75 GB
  with 10 (round 17: 0.7 / 1.1 GB before `5713663`). Not measured by the auditor; `5713663` reports a 116–120 MB peak for the honest 1M fake bench.
  Since `4ddc6ef` an honest dense mailbox gets windows of about 1,000 UIDs, so its batches are about 1,000 rows
  (5× fewer than before; `1c0b0d2` records an 89 MB peak RSS for the 1M fake bench,
  `docs/bench/2026-12-08-scan-windows-x86_64.json`). The hostile bound above is **unchanged**: a server that
  reports a sparse UID range (`UIDNEXT` far above `EXISTS`) still gets 10,000-UID windows and can fill every UID
  of each, so a batch can still hold 10,000 rows.
- (accepted, round 17 addendum) If the writer thread dies (a bug: it only panics on one), a batch already
  handed over through its permit is dropped with the channel: its chunk stays pending in the file (fetched
  again by the next run), its bytes were credited to the in-memory budget but not to `imap_usage`, and the scan
  fails when the writer is joined. Before `5713663` the batches queued in the channel were lost the same way.
- (not implemented, R5-1-scan) No per-message parse-time budget. Since `5713663` the Criterion group
  `headers_hostile` (`crates/headers/benches/parse.rs`) runs `[IPv6:]` × n, `@[IPv6:"](` × n, the 13,107-start
  `[A.B.` run and `a@[IPv6:::1], ` × n at 1, 4, 16 and 64 KiB through `first_address` and `parse_address_list`, so
  a super-linear regression shows; the auditor did not rerun the benches. One message costs at most about 1 ms.
- (fixed, S4-1) Forged pending windows are `corrupt` on read (see the scan-state section); the worker builds
  `UidRange` before any arithmetic and rejects an invalid window without reserving budget.

### Step 4: daily download budget, throttling and connection limits (I15)
**Location** `crates/engine/src/scan/quota.rs` (`ceiling_bytes` L64, `reserve` L98), `crates/engine/src/scan/throttle.rs`
(`Backoff::on_throttle` L73, `Throttle::on_throttled` L198, `on_too_many_connections` L217),
`crates/engine/src/scan/worker.rs` (`process` L290, `fetch` L387 with the `fetch_total` cut at L408, `send_usage`,
`after_failure`), `crates/engine/src/scan/start.rs` (`observe` L293, control bytes credited at L170 and L397),
`crates/engine/src/folders.rs` (`scan_imap_options` L28), `crates/engine/src/scan/writer.rs` (`usage`),
`crates/engine/src/scan/mod.rs` (`MAX_CONNECTIONS`, `clamped`),
`crates/cli/src/args.rs` (`--connections` 1..=10, `--daily-limit-mb` 1..=1,000,000),
`crates/engine/tests/{scan_quota,scan_throttle}.rs`
**Language** Rust 1.99
**Description**
- A worker reserves an estimate before each chunk (`DEFAULT_BYTES_PER_MESSAGE` = 400 B per expected message
  until 200 messages were seen, then the running mean; 700 B before `4ddc6ef`; one real
  mailbox stayed under the estimate) and starts it only when `bytes today + in flight + estimate <= 90 %` of the limit; otherwise it waits for chunks in flight,
  and when none is left the scan stops cleanly (`dailyBudget`, exit 9). The bytes of every attempt (success,
  failure, abandon, connection set-up) are credited in memory and written to `imap_usage` by the writer; the UTC
  day change re-reads the counter.
- Round 17 addendum (`4d6e47e`, S4-3): the control connection of the start sequence (greeting, `CAPABILITY`,
  `LIST`, `EXAMINE`) is credited too, to `imap_usage` in the planning transaction and to the starting budget, and
  also when the start is refused after it connected (`allMailHidden`, `sentHidden`, `mailboxTooLarge`).
- Round 17 addendum (`5713663`): the budget is reserved only after the worker holds a writer slot, and both are
  given back on every path that does not hand a batch over (budget wait or exhaustion, halt, failed connect, no
  session, throttle, rejected token, cut-short or failed FETCH); a completed chunk releases its estimate and
  credits its real bytes. Verified by reading every return of `process`, `fetch` and `complete`.
- Round 17 addendum (`65f272f`): each scan connection uses `min(ScanTimeouts::idle, engine command budget)` as
  its silence limit, and each `uid_fetch_headers` is cut at `ScanTimeouts::fetch_total`; the cut drops the
  connection, counts its bytes and fails the attempt (retried, then state `2`).
- No deadlock while the writer thread lives: a worker holds at most one permit; the only `send().await` made
  while holding it is the set-up `Usage` of `connect`, which needs one of the other `connections` free slots,
  and the writer drains the channel until `Finish`, which the driver sends only after every worker ended. If the
  writer thread dies, `reserve` and `send` fail at once (closed channel) and the scan fails; nothing waits.
- `THROTTLED`, `UNAVAILABLE`, `OVERQUOTA`: equal-jitter backoff 5 s .. 300 s shared by all workers, the
  connection target halved; 8 rounds with no chunk completed stop the scan (`throttled`). `* BYE` lowers the
  target by one for the run. At most 10 connections (Gmail allows 15); a worker retires after 5 consecutive
  failures with 1..16 s jittered waits.
**Rationale** The scan does not get the user's Gmail IMAP locked for hours by Gmail's own limits.
**Limitations**
- Fails safe for the account: a budget or throttle stop is a clean, resumable stop.
- (accepted, spec §17.6) The counter knows only WhosMailing's own bytes in this database: other mail clients, a
  second database for the same account, and Pacific-time resets are covered only by the 10 % margin. The estimate
  is checked before a chunk, not during it, so up to `connections` chunks can overshoot. Since `4ddc6ef` the
  default chunk target is 1,000 messages (`DEFAULT_CHUNK_MESSAGES`, bounds 50..=10,000), so an honest chunk
  reserves about 0.4 MB and the honest overshoot is a few MB; a hostile server is still bounded only per command
  (128 MiB, whatever the estimate), so its overshoot stays up to `connections × 128 MiB`.
- (accepted) `--daily-limit-mb` may be set up to 1,000,000 MB by the local user, which disables the protection.
- (accepted, remainder of S4-3) The answers to `LOGOUT` (the control connection's and each worker's, at most
  about 128 B per connection) are not counted, nor the control bytes of a start that fails after the observation
  inside planning (a store error, a plan over 200,000 chunks). A few hundred bytes per run.
- (accepted) A worker holds its writer slot while it (re)connects, up to the connect and `EXAMINE` budgets; this
  only slows the other workers when the writer is the bottleneck.

### Step 4: `<db>.lock` in the store, held by the scan (UI-lock, I13)
**Location** `crates/store/src/lock.rs` (`reject_stream_path` L71, `open_lock_file` L101, `DbLock::acquire` L148),
`crates/engine/src/scan/start.rs` (`Abandoned` L97, `Held` L112, `sequence` L132: lock then
`Store::open_existing`, the lock moved with the store into every blocking closure; `Driver::run` drops the lock
after the writer thread joined), `crates/cli/src/cmd/scan.rs` (start interrupted message), `crates/cli/src/db.rs`
(`demo generate` uses `DbLock`),
`crates/store/tests/lock.rs`
**Language** Rust 1.99 (`libc` constants under `cfg(unix)`)
**Description** The step-1 replace lock moved from the CLI into the store with the same code: sidecar
`<db>.lock`, created without truncation, never followed when it is a link (Unix `O_NOFOLLOW | O_NONBLOCK`, mode
0600, `ELOOP` refused; Windows: `symlink_metadata` reparse-point refusal, then `FILE_FLAG_OPEN_REPARSE_POINT`), the
opened handle must be a regular file, a `:` in a Windows path component is refused before anything is created,
`File::try_lock` never waits (`busy`, exit 3). `demo generate`, the CLI `scan` and the shell's scan share it; a scan
uses `Store::open_existing` (never creates a database) and refuses a demo database.
Verified (round 17): a line-by-line comparison with `crates/cli/src/db.rs` at `31ca1c0` (same flags, same checks,
same order); `crates/store/tests/lock.rs` (11) passes on Windows.
**Rationale** One writer per database file across processes (the CLI, the shell, `demo generate`).
**Limitations**
- Fails closed (`busy`, or `invalidInput` / `io` for a link or a special file).
- (accepted, unchanged) The sidecar and missing parent directories are created before the database is found
  (a scan on a missing file leaves an empty `<db>.lock`); the lock is keyed on the path spelling; a hard link at
  the sidecar is accepted.
- (accepted, spec 03 §7) The single-row account write of `auth login` / `account_login_start` still uses SQLite's
  `busy_timeout`, not the lock, and can run beside a scan.
- (fixed, S4-2, `4d6e47e`) The lock and the store travel together (`Held`) into every blocking closure of the
  start sequence, so a caller that drops the `start_scan` future leaves the detached closure holding the lock
  until its last write; an abandoned start marks the slot failed (`Abandoned`) instead of running for ever. The
  CLI now says "the start was interrupted; the database is consistent" (`6f495c1`): a cancelled `--restart` may
  already have discarded the stored scan, by the user's own request.
- (not verified) The Unix tests of the moved code (`O_NOFOLLOW`, FIFO) were not run in this pass.

### Step 4: scan state read back from a hostile database
**Location** `crates/store/src/scan_state.rs` (`list_mailboxes` L491, `chunk_summary` L531, `mark_chunk_failed`
L597, `requeue_failed_chunks` L632, `pending_chunks_inner` L382), `crates/store/src/write.rs` (`checkpoint` L530),
`crates/store/tests/scan_resume.rs`
**Language** Rust 1.99
**Description** The new reads run under `read_guard` (time budget, `Timeout` never `Corrupt`), map errors with
`harden::hostile`, require strictly increasing keys (`mailboxes.id`, `scan_chunks.uid_lo`), cap rows by the file
size (and 65,536 mailboxes), refuse negative counters and unknown chunk states, and sum with `checked_add`.
`mark_chunk_failed` never downgrades a done chunk. Rows and their done-mark commit in one transaction
(`persist_chunk`), so a crash loses no committed row and duplicates none.
**Rationale** A copied or crafted database cannot make the start sequence loop, overflow or allocate per a
stored value.
**Limitations**
- Fails closed (`corrupt`, `timeout`).
- (accepted) Whoever writes the file controls its meaning: a chunk marked done is never fetched again, and a
  stored `uidvalidity` equal to the server's resumes over whatever rows the file holds.
- (fixed, S4-1, `4d6e47e`) `pending_chunks` and `chunk_summary` refuse a stored window that is not
  `1 <= uid_lo <= uid_hi` and at most `MAX_CHUNK_UIDS` (100,000) wide (`check_chunk`, `scan_state.rs` L486).
- (accepted, fails closed) Because the account list reads `chunk_summary`, such a forged row makes the account
  list `corrupt` too (`auth status`, `scan status`, `account_list` in the shell), and `whosmailing scan --restart`
  cannot repair it: the CLI lists the accounts before it starts (probe, round 17 addendum: `accounts()` gives
  `corrupt`, while `Engine::start_scan` with `restart` resets first and ends `Done`). The file is then unusable
  for accounts, like any other file the store calls corrupt; another database (a new `auth login`) is the way
  out. Only a forged or damaged file reaches this.

### Step 4: scan commands in the shell and the live session (I9, I12, I16)
**Location** `app/src-tauri/src/scan.rs` (`start` L130, `status` L147, `cancel` L153, `account_session` L207),
`app/src-tauri/src/core.rs` (`init_account` L276), `app/src-tauri/src/commands.rs` (`scan_start` L157,
`scan_status` L167, `scan_cancel` L174), `app/src-tauri/build.rs`, `app/src-tauri/capabilities/default.json`,
`app/src-tauri/permissions/autogenerated/scan_*.toml`, `crates/bridge/src/scan.rs` (`ScanRequest` L59, `deny_unknown_fields`),
`crates/bridge/src/live.rs` (`impl Queryable for LiveSession` L111), `crates/bridge/src/api.rs` (wasm refuses
`account`), `crates/engine/src/logout.rs` L23, `scripts/check_network_surface.py` (`capability_findings` L376),
`app/src/components/Scan/`, `app/src-tauri/tests/{scan,capabilities}.rs`, `crates/engine/tests/scan_leaks.rs`
**Language** Rust 1.99 (Tauri 2), TypeScript 6 / React 19
**Description**
- Three commands, three permissions: the capability of `main` holds exactly twelve, still no `core:*`, no plugin,
  no `opener`; CSP, navigation and new-window handlers unchanged. `make check-net` check 6 fails on any other set.
- JavaScript sends only `{ request: { accountId } }` (unknown fields refused) and receives `ScanStatus`: numbers,
  enums and an optional `BackendError` with a static text. No path, URL, token, mailbox name or server string.
- `backend_init({source: "account"})` carries no path and no id: the shell serves the live model of its own scan,
  else its own database (`--db`, `WHOSMAILING_DB`, else `Store::default_path()`) opened read-only. The wasm engine
  answers `unsupported` before dropping its session.
- The live session takes the model's read lock per query and goes through the same `check_query` and `convert`
  (sanitizing) path as `Session`; a poisoned lock is `internal`. The commands run as tasks, the scan in engine
  tasks and one writer thread, never on the main thread. Logout of an account whose scan runs is `scanBusy`.
- The UI shows the address through `<Text dir="ltr">`, every message from `error.<code>` locale keys, and no
  `<a>`, `href` or `window.open`; the CLI prints the address and path through `output::sanitize`.

Verified (round 17): `cargo test -p mailscan-app --test scan --test capabilities --test commands` (12, 7 and 13
passed); `make check-net` ok (643 files, 24 self-tests); `crates/engine/tests/scan_leaks.rs` (token sentinels
across a scan) passes.
**Rationale** The webview can start, watch and stop a scan of an account the user connected, never choose a
file, a destination or a mailbox.
**Limitations**
- (accepted) Page code can start a scan of any connected account (one at a time, `scanBusy`) and cancel it; the
  webview runs only our bundled code.
- (accepted, I13) The shell now writes its own database during a scan (WAL side files, rows); the step-2
  read-only rule still holds for `init`, which never writes.
- (accepted) A long query holds the read lock and delays the writer (fragile point 17.8); availability only.
- (accepted, step 2) `BackendError.message` of a store failure can name the database file.

### Step 5: two more read shapes in the read-only grammar (F2, I17)
**Location** `crates/imap/src/command.rs` (`CHANGES_ITEMS` L25, `CHANGES_MODIFIER_PREFIX` L28, variants
`UidFetchChanges` L114 and `UidSearchRange` L121, `SEARCH_REFUSAL` L128, `parse` L215, `parse_uid` L318,
`parse_uid_fetch` L346, `parse_uid_search` L368, `parse_range` L380, `parse_since` L388),
`crates/imap/src/fetch/mod.rs` (`CHANGES_WINDOW_UIDS` L29, `SEARCH_WINDOW_UIDS` L33),
`crates/imap/src/session.rs` (`uid_fetch_changes` L278, `uid_search_range` L310, `ensure_raw` L326, `settle_scan`
L346), `crates/imap/src/wire.rs` (guard unchanged; tests L756, L786), `crates/imap/clippy.toml` (reasons only),
`crates/imap/tests/readonly_source_scan.rs` L270, `scripts/check_network_surface.py` (`FETCH_TOKENS`, check 4),
`crates/fake-imap/src/log.rs` (`assert_read_only` L384), `crates/fake-imap/src/imap/fetch.rs` (`items_exact` L58),
`crates/fake-imap/src/imap/search.rs` (`criteria_exact` L123), `crates/fake-imap/src/server.rs`
(`assert_mailbox_digest_unchanged` L469)
**Language** Rust 1.99, Python 3 (check-net)
**Description**
- Two new variants, each with one encoder: `UID FETCH <lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <n>)` and
  `UID SEARCH UID <lo>:<hi>`. `parse` accepts them only in capitals with single spaces; the item list and the
  modifier prefix are compared byte for byte; `n` is decimal without sign or leading zero, `1..=2^53 - 1`; the
  range is one `lo:hi` (`1 <= lo <= hi`, at most 100,000 UIDs, at most 20,000 for `SEARCH`). Bare `FETCH` and
  `SEARCH`, every other `SEARCH` criterion (`ALL`, `NOT`, `SEEN`, `CHARSET`, `RETURN`, `MODSEQ`, `X-GM-RAW`),
  `VANISHED`, `ENABLE QRESYNC`, a second set, `*`, a trailing byte, a literal, a control or non-ASCII byte stay
  refused. Neither item list can set `\Seen` (`FLAGS`, `UID`, `X-GM-LABELS` and `MODSEQ` are not body reads),
  and the session is still `EXAMINE`d.
- The session checks `since` and the search width before anything is sent (`bad modseq`, `SEARCH window`); the
  guard re-parses the encoded line anyway. `clippy.toml` keeps `async_imap` `fetch`, `uid_fetch`, `search` and
  `uid_search` banned. The source scan and check 4 keep `UID SEARCH` and `CHANGEDSINCE` in `command.rs` only, and
  the response words `MODSEQ` and `SEARCH` in the three response parsers (plus the refused-verb table).
- The fake's oracle fails a test on any FETCH whose items are not exactly the scan list or the changes list
  with one `(CHANGEDSINCE n)`, on any `SEARCH` that is not `UID SEARCH UID lo:hi`, and (new) on any flag change
  of the mailbox (`assert_mailbox_digest_unchanged`).

Verified (round 18): reading `command.rs`, `session.rs`, `wire.rs`; the unit tables and proptests of
`command.rs` (single-byte mutations of both lines, random text after `UID`) and `wire.rs`; `cargo test -p
mailscan-imap` 0 failures; `cargo test -p mailscan-engine --test sync` 53 passed and `cargo test -p mailscan-cli
--features fake-endpoints --test sync_cli` 32 passed (every sync suite ends with `assert_read_only`).
**Rationale** A sync can read flags, labels and UID lists, and nothing else: a bug in the engine, in `async-imap`
or a forged database value cannot turn it into a write, a `SELECT` or a read that marks mail read.
**Limitations**
- Fails closed: a refused line poisons the guarded stream (`internal`), nothing is sent.
- (accepted, as in step 4) The source scans look at spellings; the wire guard is the authority.
- (accepted) The guard does not prove that `CHANGEDSINCE` filters: a server that ignores the modifier answers with
  every message of the window (bounded by the response caps of the next section).

### Step 5: changes and search readers on a hostile server (I18, I22, D13)
**Location** `crates/imap/src/fetch/search.rs` (`MAX_SEARCH_LINES` L32, `parse_line` L58, `parse_modseq_suffix` L86,
`push_number` L107, `search` L137), `crates/imap/src/fetch/changes.rs` (`RESPONSES_PER_UID` L27, `EXTRA_RESPONSES`
L29, `response_cap` L33, `changes` L49), `crates/imap/src/fetch/parse.rs` (`classify_untagged` L77, `Frame::Search`
L91, `MODSEQ` L319, presence bits), `crates/imap/src/fetch/reader.rs` (header-mode rule L223),
`crates/imap/tests/{search_hostile,search_parse,fetch_changes,fetch_sync_session}.rs`
**Language** Rust 1.99
**Description**
- `SEARCH` answers are **exact or an error**: numbers decimal, no sign, no leading zero, at most 10 digits,
  `1..=u32::MAX`, inside the window, strictly ascending across lines (no duplicate), at most the window width
  in total, at most 4 `* SEARCH` lines; one trailing space and a final ` (MODSEQ n)` (`n <= 2^53 - 1`) are
  tolerated. Any other shape (`* ESEARCH`, a tab, a literal, `* SEARCHED`, a fifth line) is
  `Protocol("SEARCH response")`, never a shorter list. The caller's vector is reserved once to the width
  (`try_reserve`, `TooLarge` on failure). Unsolicited `FETCH`, `EXPUNGE`, `EXISTS` lines are skipped; a tagged
  `NO` / `BAD` is `SEARCH refused` (session usable), `NO [THROTTLED]` is `Throttled`.
- Changes answers: a response is accepted when its items parse, its UID is inside the window and it carries a
  `FLAGS` or `X-GM-LABELS` list; order is not required and repeats are allowed (the engine folds them, the later
  value wins). `MODSEQ` is now a recognized item: `(n)` with `n <= 2^53 - 1`, once, else the response is
  malformed. At most `2 x width + 1,000` responses per command are parsed, the rest are counted as skipped. The
  step-4 bounds (line, literal, response, 128 MiB and 300 s per command, labels 64 x 256 bytes, strict modified
  UTF-7, no invisible character) apply unchanged.
- **Header mode (step-4 FETCH and recovery) changed:** a response is a message only when it carries
  `RFC822.SIZE` and the header section (`NIL` counts), so an unsolicited `* n FETCH (UID u FLAGS (..) MODSEQ (m))`
  inside a window can no longer become a size-0 row with no sender (spec 05 section 20, item 3).
- Errors carry static text only; no peer text reaches an `ImapError`.

Verified (round 18): reading the files; the unit and hostile suites above pass (empty, truncated, unsorted,
duplicate, out of window, leading zero, 11 digits, more than the width, 5 lines, literal, endless line, `BYE`,
`THROTTLED`, interleaved `FETCH` / `EXPUNGE`, every chunking down to one byte). Every pass over a response is one
forward cursor walk (linear); the search line is capped by the 256 KiB framer, a full 20,000-UID window of
10-digit UIDs is 220,000 bytes.
**Rationale** A deletion decision needs a complete list, so a damaged list must stop the stage instead of
deleting live messages; a flags-only line must never invent a row.
**Limitations**
- Fails closed for `SEARCH` (the window is retried, then given up and nothing of the deletion stage is applied).
  Fails safe for changes (skipped responses make the run incomplete, the base does not advance).
- (accepted) An unsolicited update without `UID` (or for a UID outside the window) during a changes command is
  skipped, which marks the run incomplete (exit 9, base kept) although nothing is wrong; another mail client
  marking mail read during a sync can cause it. Unverified on real Gmail (spec 05 fragile point 5).
- (accepted) The real shape of Gmail's `* SEARCH` answer on a window is unverified (spec 05 fragile point 7); a
  different shape fails the sync with `imapProtocol`, never corrupts.

### Step 5: the deletion guard: count gate, exact windows, totals check (A5, D10, I18, I20)
**Location** `crates/engine/src/sync/deletions.rs` (`MAX_RECOVERED` L17, `run` L22, gate L38, recovery cap L86,
given-up window L94, totals check L103, removals L109), `crates/engine/src/sync/diff.rs`
(`TOTALS_MIN_SLACK` L12, `TOTALS_SLACK_DIVISOR` L14, `live_uids` L33, `diff_window` L67, `tombstone_uids` L100,
`totals_agree` L129), `crates/engine/src/sync/windows.rs` (`search_windows` L36, `recovery_ranges` L70),
`crates/engine/src/sync/recover.rs`, `crates/engine/src/scan/writer.rs` (`removals` L486, `recovered` L505,
`append_rows` L337 with `without_live` L311),
`crates/store/src/write.rs` (`delete_messages` L472: `messages` and `attachments` only),
`crates/engine/tests/sync/{sync_deletions,sync_hostile}.rs`
**Language** Rust 1.99
**Description**
- The search runs only when the live rows of the mailbox differ from `EXISTS` of the control `EXAMINE`, or with
  `--verify`. Windows of 20,000 UIDs cover `1..UIDNEXT-1` of that `EXAMINE`; the local list is the model's live
  UIDs, sorted and deduplicated (`try_reserve_exact`, `outOfMemory` on failure); each window is diffed by a sorted
  merge.
- **Nothing is deleted or recovered** unless every window was read (one given-up window ends the stage with
  `complete: false`) and the number of UIDs listed is within `max(100, EXISTS / 50)` of `EXISTS`; otherwise the
  run fails `SyncInconsistent` (`imapProtocol`, exit 8) with nothing of the stage applied. Updates and new rows
  committed earlier in the run stay (they are consistent on their own).
- Removals tombstone the live row (`find_row` prefers a live row) and then delete `(mailbox, uid)` keys in
  transactions of 10,000; only `messages` and `attachments` are touched (`purgatory_items`, `scan_chunks`,
  dictionaries untouched). Recovery fetches at most 10,000 listed-but-missing UIDs per run with the step-4 header
  command, coalesced over UIDs consecutive in the server list, and appends only UIDs that have no live row.
- Every append of a run that can overlap stored rows (the mailbox had live rows at its start, or rows were recovered)
  skips a UID that already has a live row, a requeued tail chunk included, so the live model never holds a message
  twice (S5-1). The skipped copy loses nothing: the changes stage covers the UIDs of failed chunks too.
- No IMAP handle reaches the writer; the deletion path sends nothing to the server (I20).

Verified (round 18): reading the files; `sync_hostile.rs` (empty and halved `SEARCH` answers are
`SyncInconsistent` and delete nothing; unsorted, duplicate, out-of-window, garbage and five-line answers give the
window up and delete nothing; an `EXISTS` lie of +40 % is `SyncInconsistent`); `sync_deletions.rs`.
Round 22: the S5-1 probe, also with the chunk failing in two syncs and with flags, labels and deletions changed before
the last one: model, `exists_count` and `EXISTS` agree and the database equals the fake.
**Rationale** The local database is a cache of a mailbox Gmail still holds; a truncated or damaged answer must not
wipe it, and no local decision may ever reach the server.
**Limitations**
- Fails closed on a damaged or inconsistent answer (nothing applied); **fails open within the slack**: a server
  that omits up to `max(100, EXISTS / 50)` UIDs (20,000 at 1M) while reporting a matching `EXISTS` gets those rows
  deleted locally. They come back through recovery on the next syncs (at most 10,000 per run), Gmail is unchanged.
- (accepted, D10) The server is the authority on what exists: a server whose `EXISTS` and `SEARCH` agree on an
  empty or reduced All Mail empties or reduces the local database (a Gmail bug, a certificate-holding attacker,
  or the user's own "limit IMAP folders to N messages" setting in Gmail, which is unverified here). Nothing
  changes on Gmail; `scan --restart` rebuilds.
- (accepted, spec 05 fragile point 2) Net-zero changes (as many messages vanished as were missing locally) do not
  fire the gate without `--verify`.
- (accepted) A tail chunk given up in a sync is recovered by this stage and downloaded again by the next run: bytes
  only, since its rows are skipped (S5-1).
- (accepted) A message that fails to parse is skipped again at every sync and keeps the gate firing (spec 05
  fragile point 3).

### Step 5: the sync base is committed last (I19, D4, D20)
**Location** `crates/engine/src/scan/writer.rs` (`SyncCommit` L263, `finish_inner` L539, `good` L546, commit L567),
`crates/engine/src/scan/start.rs` (stages only after a drained queue with no failure or stop L752, commit
condition L754, `SyncCommit` sent only for `Done` L779, scan base only for a new generation L648),
`crates/engine/src/sync/decide.rs` (`since_of` L102, `decide` L118, `MissingCapability` L161, `UpToDate` L170),
`crates/engine/src/sync/changes.rs` (skipped responses or a given-up window make the run incomplete L53–L73),
`crates/engine/tests/sync/{sync_resume,sync_fallbacks}.rs`, `crates/store/tests/sync_state.rs`
**Language** Rust 1.99
**Description**
- `highest_modseq`, `uidnext`, `exists_count` and `last_sync_at` of a sync are written by one `UPDATE`, after
  every row write of the run, only when the run ended `Done` with no pending or failed chunk, every stage
  complete (no given-up window, no skipped change response, recovery under its cap) and the driver sent
  `SyncCommit` with the `HIGHESTMODSEQ` of the run's own control `EXAMINE`. A stop, a failure, a kill or an
  incomplete stage leaves the previous base; the next run repeats idempotent work.
- A scan writes the base only when a generation starts (no chunk after the reset), never when it resumes. A
  stored base that is missing, zero or above the server's is a reset (`CHANGEDSINCE 1`, `modseqReset`); a server
  without `HIGHESTMODSEQ` fails the sync (`MissingCapability`, exit 8) before anything is written. `SyncOnly`
  (`whosmailing sync`) never starts a full download (`noCompleteScan`, `fullScanNeeded`).

Verified (round 18): reading the files; `sync_resume.rs` (cancel, `DropAfter` and task abort in every stage, base
unchanged after every killed run, final database equal to an uninterrupted run), `sync_fallbacks.rs` pass.
**Rationale** A base that advanced past changes that were never applied would hide them for ever.
**Limitations**
- Fails safe: anything unexpected keeps the old base, at the price of reading the same changes again.
- (accepted) Whoever writes the database controls its meaning: a forged base equal to the server's skips the
  changes stage; a forged `last_full_scan_at` turns an incomplete scan into syncs (recovery then fetches at most
  10,000 missing messages per run). Values are read through the step-4 bounded reads; a negative stored base
  reads as a huge number, which is a reset.
- (accepted, D6) A `\Sent` disagreement is counted, not applied, and labels beyond the 10,000-name cap are dropped
  and counted; the base still advances, so those differences stay until a rescan.

### Step 5: sync resource bounds and budget (I22, D15)
**Location** `crates/engine/src/sync/changes.rs` (`RESPONSE_SLACK` L13, `RESPONSES_PER_ROW` L15, writer
flushed after each window L66), `crates/engine/src/sync/conn.rs` (`MAX_UPDATE_BYTES` L27, `connect` L165 with the
`UIDVALIDITY` check L169, `after_failure` L184, `begin` L213, `is_refusal` L355, response and byte caps L377, recovery
row cap L411), `crates/engine/src/sync/update.rs` (`heap_bytes` L99), `crates/engine/src/sync/windows.rs`
(`changes_windows` L25, `changes_reserve` L42, `search_reserve` L48, `recovery_reserve` L57),
`crates/engine/src/sync/mod.rs` (`WINDOW_ATTEMPTS` L38, `flush` L115, `run_stages` L127), `crates/engine/src/scan/writer.rs`
(`UPDATE_SLICE` L40, `REMOVAL_BATCH` L42, `updates` L441, `plan_updates` L676), `crates/engine/src/scan/start.rs`
(`row_cap` L396), `crates/engine/tests/sync/sync_budget.rs`
**Language** Rust 1.99
**Description**
- Windows: changes 100,000 UIDs, search 20,000, recovery ranges at most 10,000 UIDs; window lists go through the
  step-4 `windows()` (200,000 windows at most, `Done(false)` above). One connection for stages 2 and 3; three
  attempts per window, throttling not counted.
- Change responses: at most `2 x width + 1,000` per command (reader) and `4 x local rows + 10,000` per run
  (engine, more fails the attempt). The updates of one window are capped at 64 MiB as counted by `heap_bytes` (more fails
  the attempt, three attempts, then the window is given up), and the stage waits for the writer after each window, so
  one window of updates is in memory at a time (S5-2). Recovery: 10,000 rows per run; tail and recovery together at most
  `EXISTS + 1,000` appended rows (`row_cap`). Local UID list about 4 MB at 1M rows. The writer applies updates in
  slices of 10,000 under short write locks, finds rows through the UID index and never inserts from an update.
- Budget: each window reserves before it is sent (changes `max(1 MiB, mean)`, search 8 B per UID, recovery
  400 B per message); the real bytes are credited after the command, success or not, with the connection set-up;
  the step-4 throttle (8 rounds), daily budget (90 %), 45-minute recycle and 1..16 s reconnect apply.

Verified (round 18): reading the files; `sync_budget.rs` (a small `--daily-limit-mb` stops with `dailyBudget`,
base unchanged; throttled windows back off and recover; eight rounds stop `throttled`). Round 22, instrumented scratch
copies: 12 windows of about 200 updates each, at most 197 updates alive at once (288 without the flush); bytes of one
window measured with a counting allocator (figures below; 16 bytes of overhead per allocation assumed).
**Rationale** A hostile counter or answer cannot make a sync allocate per a server value, loop for ever or use
up the user's Gmail download allowance.
**Limitations**
- Fails closed (failed attempt, given-up window, clean stop), except the label cap, which drops and counts.
- (fixed in step 8, S5-3, `4224750`) The 64 MiB cap now counts capacities, and the room reserved for dropped system labels
  is given back (`shrink_to_fit`). Only the allocator's own overhead stays uncounted. Before, one window could hold up
  to 377 MiB (measured in round 22).
- (test gap) The `sync` test binary of the engine still passes when the byte cap or the flush after each window is
  removed (both tried in round 22); only `heap_bytes` itself has a unit test.
- (accepted) The cap is fixed: a mailbox where one window of 100,000 UIDs holds more than 64 MiB of changed labels (over
  about 670 bytes per message) never finishes the changes stage; each sync ends incomplete (exit 9) with the old base.
- (accepted) Orphaned label sets are never collected: each update to a new combination adds a dictionary entry
  (at most one per row per run), and `MAX_HEAP_BYTES` is checked on appends only, not on updates.
- (accepted, as in step 4) A hostile server is bounded per command (128 MiB, 300 s), not by the reservation; a
  `UIDNEXT` near `u32::MAX` makes up to 200,000 search round trips (above that the stage gives up).

### Step 5: live-model cache between runs (D14)
**Location** `crates/engine/src/live_model.rs` (`Fingerprint::read` L59, `store` L87, `reuse` L94, `clear` L106),
`crates/engine/src/scan/start.rs` (`prepare` L523, reuse L563, clear on reset L599, `reusable` L806, clear on
failure L821, lock released after the fingerprint L823), `crates/engine/src/logout.rs` L27,
`crates/engine/tests/sync/sync_reuse.rs`
**Language** Rust 1.99
**Description** The engine keeps the model of the last run that did not fail, with a fingerprint of the database
read under `<db>.lock` after the final write (account count, every mailbox state including `highest_modseq`,
`exists_count`, `last_sync_at`, and every chunk summary). The next run reuses it only when the fingerprint read
under its own lock is equal; any other writer that moves a state or a chunk forces a reload. A failed run, a
reset (`--restart`, `UIDVALIDITY`) and a logout drop it. The engine is bound to one database path for its life.
**Rationale** No second 1M-row copy while the shell's live session holds the model, and no reload per sync.
**Limitations**
- Fails safe on a mismatch (reload); trusts the cache on a match.
- (accepted, spec 05 fragile point 11) The fingerprint covers states and chunk summaries, not row content: a
  foreign process that changes rows without moving either, or a foreign sync killed after its updates and
  removals but before its final write, leaves a stale cached model; the next sync converges (updates repeat,
  the gate re-detects deletions, missing rows are recovered).
- (accepted) A database file replaced at the same path by one with an identical fingerprint would be served the
  old model; this needs a byte-level copy of the same scan state.

### Step 5: sync surface in the CLI, the shell and the DTOs (I23, A4)
**Location** `crates/cli/src/cmd/sync.rs`, `crates/cli/src/cmd/scan.rs` (shared run loop, human lines),
`crates/cli/src/error.rs`, `crates/bridge/src/scan.rs` (`ScanKind`, `SyncStage`, `SyncStatus`, `revision`,
`lastSyncAt`), `app/src/components/Scan/ScanProgress.tsx`, `crates/cli/tests/sync/leaks.rs`
**Language** Rust 1.99, TypeScript 6 / React 19
**Description** `whosmailing sync` is `scan` with mode `SyncOnly`; the shell keeps calling `scan_start` (mode `Auto`)
and has no new command, permission, capability entry, CSP or lock-down change (still twelve permissions). The
sync DTOs hold numbers, booleans and enums only; the CLI human lines print counts and static words. The sentinel
test runs syncs of every kind (read marks, a sentinel label, a deletion, new mail, refusals, a hostile `SEARCH`,
no `CONDSTORE`) through the real binary and scans stdout, stderr, the database family and every file next to it.
No new `Secret::expose`, no `unsafe`, no new dependency (`Cargo.lock` unchanged).
Verified (round 18): `git diff 583d641..e127458` touches no file under `app/src-tauri/src`, `capabilities`,
`tauri.conf.json`, `Cargo.lock` or `.cargo/deny.toml`; `make security` (cargo-deny 0.20.2): advisories, bans,
licenses, sources ok, the two known unmaintained warnings; `sync_cli` (leaks included) passes.
**Rationale** The webview can still only start, watch and stop a run; no token or server text reaches an output.
**Limitations**
- (accepted) Page code can trigger a sync of a connected account as often as it likes (one at a time); a sync
  with nothing to do costs a few KB of the daily budget.
- (note) `make check-net` currently reports two token-prefix findings in the untracked QA file
  `crates/cli/tests/sync/qa_step5.rs` (not part of the audited commits): the prefixes are assertion needles, not
  secrets; the file must be added to the sentinel allow-list or build them with `concat!` before it is committed.

### Step 6: one structure read in the read-only grammar (F2, I24, I25, I31)
**Location** `crates/imap/src/command.rs` (`STRUCTURE_ITEMS` L33, variant `UidFetchStructure` L135, encoder L220,
`parse_uid_fetch` accepts the constant byte for byte), `crates/imap/src/session.rs` (`uid_fetch_structure` L372,
`run_structure` L432: `ensure_raw`, then `send` of the variant through the guarded stream),
`crates/imap/src/wire.rs` (guard unchanged; tests "structure line passes" and "every deviating structure line is
refused"), `crates/imap/clippy.toml` (reasons only; `async_imap` `fetch` and `uid_fetch` still banned),
`crates/imap/tests/readonly_source_scan.rs` (L449, L474, L495), `scripts/check_network_surface.py` (check 4: token
`BODYSTRUCTURE` L340 allowed only in `command.rs` and `fetch/structure.rs`; caller rule `STRUCTURE_CALL` L386 and
`check_structure_callers` L409), `crates/engine/src/attachments/worker.rs` (the one caller),
`crates/fake-imap/src/log.rs` (`FetchKind::Structure` L174, `assert_no_body_bytes` L392),
`crates/fake-imap/src/imap/{fetch,structure}.rs` (`structure_exact`)
**Language** Rust 1.99, Python 3 (check-net)
**Description**
- One new variant with one encoder: `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)`. `parse` accepts it only in capitals
  with single spaces, one `lo:hi` (`1 <= lo <= hi`, at most 100,000 UIDs; the engine asks for at most 20,000), then
  the item list compared byte for byte. `(BODYSTRUCTURE)`, `(UID BODY)`, `(UID BODY[])`, `(UID BODY.PEEK[...])`,
  `(UID RFC822)`, a second item, a modifier (`CHANGEDSINCE`, `VANISHED`), a partial `<0.100>`, `*`, a list, a
  trailing byte, a literal, a control or non-ASCII byte are refused (unit table, proptest of single-byte mutations,
  random text after `UID`). Neither `UID` nor `BODYSTRUCTURE` sets `\Seen` (RFC 3501 6.4.5), and the mailbox is
  `EXAMINE`d.
- The pass is the only sender: `RunMode::Attachments` sets `WorkerCtx.attach`, and only then does a worker call
  `fetch_structure`; `uid_fetch_structure` is named in non-test code only by its definition and the attachments
  worker (check 4 caller rule, comments and strings blanked, `#[cfg(test)] mod` bodies exempt).
- The fake logs the line as `FetchKind::Structure` only when it is exact; any other list is `items_exact: false`,
  which fails `assert_read_only`; `assert_no_body_bytes` fails on any logged `BODY[`, `BODY.PEEK[`, `BINARY` or
  `RFC822` other than the scan's own header line; `assert_mailbox_digest_unchanged` ends every pass test.

Verified (round 19): reading `command.rs`, `session.rs`, `wire.rs`, `worker.rs`; `cargo test -p mailscan-imap` (the
`command.rs` and `wire.rs` tables and proptests, `readonly_source_scan.rs`, the `structure` suites) and
`cargo test -p mailscan-engine --test attachments` pass with 0 failures; `make check-net`: ok (766 files, 32
self-tests). A run-time probe (pass over 2,000 fake messages with 20 % hostile structures, and the bisection probe of
S6-1) ended with `assert_no_body_bytes` and `assert_read_only` green.
**Rationale** The attachments pass can read the MIME structure the server computed and nothing else: a bug in the
engine, in `async-imap` or a forged database value cannot turn it into a body read, a write or a read that marks
mail as read.
**Limitations**
- Fails closed: a refused line poisons the guarded stream (`internal`), nothing is sent.
- (accepted, as in steps 4 and 5) The source scans look at spellings; the wire guard is the authority.
- (accepted) The guard cannot prove that the server answers only metadata: a server that sends a body inside its
  structure answer is bounded by the reader caps of the next section, and nothing of it is kept.

### Step 6: structure reader bounds on a hostile server (I26, D17, D19)
**Location** `crates/imap/src/fetch/structure.rs` (`MAX_PARAMS` L51, `MAX_EXTENSION_ITEMS` L53, `MAX_ITEMS` L57,
`Scratch` L64, `check_size` L117, `skip_envelope` L181, `walk` L474, `parse_response` L545, `structure` L628),
`crates/imap/src/fetch/mime_words.rs` (`NAME_BUFFER_BYTES` L20, `MAX_ENCODED_WORD_BYTES`
L29, `NameAsm`, `decode_words` L266, `decode_word` L300),
`crates/imap/src/fetch/mod.rs` (`MAX_STRUCTURE_BYTES`, `MAX_STRUCTURE_DEPTH`, `MAX_STRUCTURE_PARTS`, `InlineStr`,
`LeafPart`), `crates/imap/src/fetch/cursor.rs` (`with_skip_budget`), `crates/imap/tests/structure/{structure_parse,
structure_hostile,fetch_modes_matrix,fetch_structure_session}.rs`
**Language** Rust 1.99
**Description**
- The reader keeps the step-4 framer and caps unchanged (256 KiB line, 1 MiB literal, 1.25 MiB response, 128 MiB
  and 300 s per command, 60 s idle); **no cap was raised**. A response over them fails the command with `TooLarge`
  (handled by the bisection of the next section).
- The walk is one forward pass with at most 16 nesting levels (two stack frames each), 1,024 nodes, 128 KiB of
  structure outside literals, 32 parameter pairs per list, 32 extension items, 8 response items, a 16 KiB envelope
  skip, numbers of at most 20 digits (octets saturate at `u32::MAX`), media type and subtype at most 32 and 63
  printable ASCII bytes. Literals are slices of the framed response, never copied. Leaves go into a scratch
  reserved once at 1,024 entries (no allocation per part; a test checks that its capacity never grows).
- A violation after the `UID` is known is `Structure::Unreadable(reason)` for that row only; before the `UID`, or a
  broken item list, the response is skipped (a `UID` is never guessed from attacker text). A response is accepted
  only with its `UID` inside the window and strictly above the previous one; `MODSEQ` and a tolerated `FLAGS` are
  skipped; an unsolicited flags update has no structure and is skipped.
- File names are decoded only to get an extension: RFC 2231 (8 segments, 1 KiB assembled) and RFC 2047 B and Q
  into a 1 KiB buffer; the result kept is at most 8 lower-case ASCII alphanumerics. A value over 1 KiB is "present,
  no extension". An encoded word is searched within 75 bytes, its charset within 65 (RFC 2047 section 2, S6-2), so
  each `=?` start costs a constant; a longer word is copied literally. No `ImapError` holds peer text.

Verified (round 19, release probe through `mailscan_imap::fetch_harness::run_structure_count`, Windows 11, 64 KiB
reads): 2,000 responses of 1,023 leaves 274 MiB/s; 15 levels of nested `multipart/related` (the `in_related` loop)
145 MiB/s; 7 nested `message/rfc822` with 15 KB envelopes 799 MiB/s; 32 RFC 2231 segment parameters of 1 KiB per list
540 MiB/s; benign 1 KiB names 444 MiB/s (quoted) and 1,634 MiB/s (literals); a 2.2 MB response fails
`TooLarge("response")` at once; the scratch capacity stayed 1,024 in every run. The slowest case was S6-2 (RFC 2047
near-misses, 27.5 to 94 MiB/s). Round 20, same probe and machine after the fix: the 27.5 MiB/s case runs at
138 MiB/s; the slowest of ten name shapes (64-byte charsets, empty words, broken base64, dense starts, an
unterminated word before many starts) is 116 MiB/s against 450 to 494 MiB/s for benign names. The unit, proptest (arbitrary bytes and chunking) and hostile suites pass.
**Rationale** A hostile or broken structure costs one row, never the connection, the window or unbounded time and
memory; nothing the sender wrote in a file name survives the parse except an extension.
**Limitations**
- Fails closed per row (`Unreadable`, recorded as scanned and empty, counted, not retried until `--rescan`) and per
  command (`TooLarge`, `Timeout`, `Protocol`).
- (accepted, D17) An unbalanced structure whose `UID` came first is recorded as unreadable for good (until
  `--rescan`), even if the cause was transient; Gmail is trusted for framing.
- (accepted, S6-2 fix) Many mailers write encoded words longer than 75 bytes; such a name stays literal, usually with
  no extension, so a generic `application/octet-stream` part is then counted as "other". The count is unaffected.
- (accepted, I30) A part that lies about its octets is not detected; its row's total is clamped to `RFC822.SIZE`.

### Step 6: bisection of an oversized window and its cost bounds (D21, I32)
**Location** `crates/engine/src/attachments/worker.rs` (`fetch_structure` L31, `too_large` L134, caps L139,
narrowing L150, one-row record L158, split L185), `crates/engine/src/attachments/mod.rs` (`MAX_OVERSIZED_ROWS` L32,
`MAX_WINDOW_SPLITS` L40, `ATTACH_BYTES_PER_MESSAGE` L44, `RETRY_RESERVE_BYTES` L48, `AttachWork::expected`, `reserve_for`), `crates/engine/src/scan/worker.rs` (the `TooLarge`
branch L495: bytes credited, reservation released, connection dropped), `crates/engine/src/scan/queue.rs` (`split`
L120, `narrow` L132), `crates/engine/src/scan/quota.rs` (`with_default_bytes_per_message`), `crates/engine/src/attachments/plan.rs`
(`GAP_SPLIT_UIDS` L14, `plan_windows` L114), `crates/engine/tests/attachments/{bisect,budget,resume}.rs`
**Language** Rust 1.99
**Description**
- A window whose command fails `TooLarge` is not retried as it is: its expected rows are split at the median
  expected UID into two strictly smaller halves pushed to the front of the queue (each holds at least one expected
  row, so the recursion ends), each cut to its own first and last expected UID. A row is recorded as scanned, empty
  and oversized only when the request that failed was exactly `uid:uid`; a wider one-row range is first narrowed to it
  (S6-1). No loop: every step shrinks the expected set or the range, and a `uid:uid` failure is final. The plan
  already starts and ends each window on an expected UID, so the narrowing step is a safety net that today's plan
  never takes.
- Cost of one oversized row in a window of W rows: at most `1 + 2 ceil(log2 W)` requests (`2 + 2 ceil(log2 W)` with a
  narrowing step).
- Bounds: at most 256 oversized rows (`MAX_OVERSIZED_ROWS`) and 3,584 bisection steps (`MAX_WINDOW_SPLITS`, splits and
  narrowings, S6-4) per run; after either, a `TooLarge` is an ordinary failure
  (4 attempts with the step-4 waits, then the window is given up and counted, nothing persisted, so the next run
  plans it again). A split window reserves at least 1.25 MiB against the daily budget before each retry; the real
  bytes of every attempt (failed ones included) are credited to the budget and to `imap_usage`; the 90 % stop, the
  throttle (8 rounds), the 45-minute recycle and at most 10 connections apply unchanged.
- Each worker reserves its row vector once to the window's expected count and pushes only UIDs of that expected
  set, so a server cannot make a batch larger than the window; a batch is `(u32, RowResult)` pairs, fixed size per
  row.

Verified (round 19): reading the files; `bisect.rs` (one oversized line or response at the middle of a 50-row window,
three spread rows, every row oversized), `budget.rs`, `resume.rs` pass; the S6-1 probe shows the halving ranges in
the fake's log. Round 20: one oversized row at positions 0, 1, 499, 500, 998 and 999 of a 1,000-row window costs 19 or
21 requests; 600 rows all oversized end after 544 requests with 256 rows recorded and the run ended
in the `TooLarge` error (`imapProtocol`); with one connection and 2, 4 or 8 MiB of budget left, a bisection stops with
`dailyBudget` 0.6 to 1.3 MB **below** the ceiling, and with 1 MiB left only the first, unsplit request overshoots
(0.46 MB), then no retry is sent. Round 21: 8,400 rows, every second one already scanned and failing at the
announcement of a 2 MiB literal: the run ends in `TooLarge` after 7,256 requests and 3,605 connections (25 s on
loopback) with 3,652 rows kept, and the next run reads the other 548; without the cap the same run makes 8,316
requests and 4,121 connections. With 1 MiB responses instead and a 300 MB limit, the budget stops it first (268 MB
of the 270 MB that 90 % allows).
**Rationale** One message whose structure is over the framer caps must not block its 999 neighbours for ever, and a
server that answers everything oversized must not loop or download without limit.
**Limitations**
- Fails safe: the oversized row is recorded empty (under-counted) and reported in `oversized`; the run is complete.
- (accepted, A10) A bisection reconnects at once (no backoff, not counted against the five-failure retirement): an
  internet sender who gets 256 messages with very large structures into the mailbox can cost one pass up to about
  `256 x (1 + 2 ceil(log2 W))` requests and reconnects (W = 1,000: about 5,400) and, with the response cap reached
  each time, a few GB, of which the daily budget stops the pass at 90 % (that day's scan and syncs then stop too).
  A recorded row is fetched again only when a later window spans it, so the cost is normally paid once.
- (accepted) The split cap is per run and counted in memory: about 7,200 requests and 3,600 immediate reconnects per
  run remain possible, and a rerun starts from 0 (nothing reruns by itself). The check and the increment are not one
  atomic step, so each other connection can add one step (at most 9).
- (accepted) After the cap the run can end in the `TooLarge` error (exit 8) instead of exit 9, when every worker
  retires after five failures in a row. Committed windows stay; each rerun goes further.
- The cap is above what a mailbox with up to 256 oversized rows needs: 2,816 steps with the 1,000-row windows of the
  product. Only the 5,000-row maximum (hidden CLI option `--window`) with 256 such rows, each in its own window,
  reaches it exactly; the last row is then read by the next run.
- (accepted, as in step 4) The reservation is an estimate: a failing command can download up to 128 MiB before the
  error, so the overshoot past the budget is still up to `connections x 128 MiB`.
- (accepted) Windows span gaps of up to 256 UIDs, so rows already scanned inside a range are downloaded again (a
  resumed pass). When such a row is oversized the window is bisected around it again: requests and bytes, no wrong
  row since the S6-1 fix.

### Step 6: what a pass may write (I27, I29, I30)
**Location** `crates/engine/src/attachments/apply.rs` (`apply` L56), `crates/engine/src/scan/writer.rs`
(`attachments` L411: a row outside the window's range is `LimitExceeded`, absent rows summed L422;
`finish_attachments` L584: never `set_mailbox_state`; completion check L599), `crates/engine/src/scan/start.rs` (`rescan` only for `RunMode::Attachments` L291;
`AttachCommit` only when the run did not fail, `complete` only with no failed window L785; a stale model is not
cached L806),
`crates/engine/src/attachments/{prepare,decide,plan,policy}.rs` (`reset_attachments` before planning L119,
`clamp_to_size` L132, owner chain `MAX_OWNER_STEPS` L26), `crates/store/src/attach_state.rs` (`reset_attachments` L50,
`bump_attachments_rev` L109, `attachment_row_counts` L142, `unscanned_live_rows` L180 and `hint` L201 under
`read_guard`),
`crates/store/src/write.rs` (`persist_updates`, unchanged), `crates/engine/src/live_model.rs` (fingerprint with
`attachments.rev`), `crates/engine/tests/attachments/{e2e,rescan,sync_interplay,hostile}.rs`
**Language** Rust 1.99
**Description**
- The writer finds each answered row through the UID index; a UID with no live row (or a tombstoned one) is counted
  as unknown, never inserted. Only `HAS_ATTACHMENT` and `ATTACH_SCANNED` change (`Model::try_set_attachments`,
  fallible), the summary is clamped to the row's `RFC822.SIZE` there, and the rows and their `attachments` entries
  are persisted in one transaction per window (`persist_updates`, upsert of whole rows from the model). The end of
  a pass writes `attachments.rev.<mailbox>` (+1, saturating) and, only for a complete `Done` run,
  `attachments.done_at.<mailbox>`, then checkpoints. `done_at` and `complete` also need the
  database's own count of unscanned live rows to equal the rows Gmail did not answer in this run (`absent`, summed
  once per window that ended well; S6-6). On a mismatch neither is recorded and the live model is dropped from the
  cache, so the next pass reloads the database, and the run is not reported as up to date: exit 9, its own CLI and
  UI text (S6-7); `mailboxes`, `scan_chunks` and `purgatory_*` are untouched (a
  given-up window is counted, not written as chunk state 2).
- `--rescan` exists only on `whosmailing attachments` and only with `RunMode::Attachments`; the decision runs before it,
  so a refused rescan clears nothing; the reset is one transaction (`UPDATE` of the two bits, `DELETE` of the
  mailbox's `attachments` rows, `attachments.rev` + 1, so another process's cached model is dropped even when no window
  follows, S6-3); with a second account in the database the model is reloaded instead of reset.
- No schema change and no DDL. The two `meta` keys are hints: a hostile value (not text, not a decimal) reads as `0` or
  `None`, not as an error, also inside the reset (S6-5); reads run under the time budget; `done_at` is clamped when shown.
- The pass refuses a demo database, a mailbox without a complete scan, a different `UIDVALIDITY` or a `UIDNEXT` at
  or below the stored highest UID, before writing anything but the control bytes.

Verified (round 19): reading the files; `cargo test -p mailscan-store -p mailscan-engine --test attachments` pass
(`e2e` compares `mailboxes` and `scan_chunks` before and after; `writer.rs` test "an attachments end writes the two
hints and never the mailbox state"). Round 20: a second process ran `--rescan` and was killed after the reset committed
and before its first window (`rev` 1 to 2, 0 rows scanned); the first engine, holding a cached model, reloaded and
scanned all 300 rows. With only the `rev` bump removed, the same probe ends `upToDate` with 0 rows scanned; `done_at`
then stays unwritten, so the two protections work independently. Round 21: 600 rows, 15 of them deleted on the
server, one oversized, two dropped connections, a cancel and a resume: `absent` 15 equals the 15 rows the database
still holds unscanned, the pass completes, and completes again; after a sync removed them, `upToDate` and complete.
A forged `rev` (BLOB, `'abc'`, `7.5`) reads as 0 in a rescan. With `rev` at 2^64 - 1, another store's reset is missed
by one pass (`upToDate`, not complete, no `done_at`) and the next pass scans every row; without the cache drop every
later pass stays `upToDate`.
**Rationale** The pass is an annotation of rows the scan already holds: it must not move the sync base, the scan
state or the set of rows, and a hostile server cannot make a small message look like gigabytes of attachments.
**Limitations**
- Fails closed (a store error fails the run; committed windows stay, the next run repeats the idempotent rest).
- (accepted) `persist_updates` rewrites whole rows from the live model, not only the flag column; it relies on the
  model being the database's (the step-5 fingerprint rule).
- (accepted) The completion check compares two numbers, not two sets: as many rows unscanned by a foreign edit as rows
  absent in the run pass it (reproduced: 10 and 10). It needs an edit that moves no fingerprint and removes the absent
  rows; the model stays wrong until the process ends, `attachments status` shows the true count.
- (accepted) A forged `rev` of 2^64 - 1 cannot grow (saturating), so it no longer moves the fingerprint and the
  S6-3 invalidation does not work there; the completion check repairs it one pass later.
- (accepted) A row with `HAS_ATTACHMENT` but without `ATTACH_SCANNED` (only a forged or damaged file: no product code
  writes one bit without the other) is loaded as stored, unscanned and without its `attachments` entry
  (`load_attachments` in `crates/store/src/load.rs` L290, condition L328), and the next plain pass reads it again (S6-7).
  Until then the detail query counts it as a message with attachments of no size.
- (accepted) Whoever writes the database controls its meaning: forged flags or `attachments` rows are shown as they
  are (counts and sizes saturate); a forged `rev` or `done_at` only steers the cache and the card text.

### Step 6: no peer text kept; the pass surface in the CLI, the shell and the DTOs (I28, I9, A4)
**Location** `crates/imap/src/fetch/mod.rs` (`LeafPart`: an ASCII media type of at most 96 bytes and an extension of
at most 8 alphanumerics, no name), `crates/bridge/src/scan.rs` (`ScanRunRequest` L84, closed, `ScanRequest.run` L203
under `deny_unknown_fields`; `AttachmentsStatus` L153: integers and booleans), `app/src-tauri/src/scan.rs`
(`options_of` L92: only the mode comes from the webview), `crates/cli/src/cmd/attachments.rs` (`attachments
status`: `Store::open_read_only`, no network, no lock; the address through `output::sanitize`),
`crates/cli/src/cmd/scan.rs` (the pass reuses `build_config`, so the release binary still refuses `--fake-gmail`),
`app/src/components/Scan/`, `app/src/components/Detail/sections/AttachmentsBar.tsx`
**Language** Rust 1.99 (Tauri 2), TypeScript 6 / React 19
**Description** A file name and a media type exist only in the parser's slices and stack; what leaves the parser is a
kind, a count and an estimated size, so no name can reach the database, a status, an error, a CLI line or the UI.
The webview sends `{ request: { accountId, run } }` with `run` in `auto | attachments` (an unknown value, a
`rescan` field or `null` is refused); `rescan`, the window size, connections and limit cannot be set from it. No new
Tauri command, permission, capability entry, CSP or lock-down change (still twelve permissions). No new dependency
(`Cargo.lock` unchanged), no new `Secret::expose`, no `unsafe`.

Verified (round 19): `git diff 4c1642b..b12a67f` touches no file under `app/src-tauri/capabilities`,
`tauri.conf.json`, `Cargo.lock`, a `Cargo.toml` or `.cargo/deny.toml`; `make check-net` ok; `make security`
(cargo-deny): advisories, bans, licenses, sources ok, the two known unmaintained warnings (`chrono`, `pin-utils`);
run-time probe: after a pass over 2,000 fake messages (20 % hostile, the fake's default structure mix), the database,
its `-wal`, `-shm`, `.lock` and the `Debug` text of the final status hold none of the fake's file-name stems
(`Facture_electricite`, `IMG_20260314`, `documents_projet`, `Rapport_annuel`, `Scan_document`, `export_donnees`) nor
`octet-stream` / `wordprocessingml`.
**Rationale** The user's attachment names (often personal) never leave the parse, and the webview can start a pass,
never choose what it reads or resets.
**Limitations**
- (accepted) Page code can start a pass of any connected account (one run at a time); a pass with nothing to do
  costs the control connection.
- (test gap, not a vulnerability; corrects round 20, which said no leak test existed) `crates/cli/tests/attachments_cli/main.rs`
  `no_file_name_reaches_stdout_stderr_the_database_or_a_side_file` drives the real binary (two passes, a `--rescan`,
  `attachments status` as text and JSON, `scan status --json`) and searches stdout, stderr and every file of the test
  folder, the database and its side files included, for the fake's own file names, two media types
  (`application/pdf`, `image/jpeg`), `filename`, `bodystructure` and two token prefixes. It lacks, against I28: the
  `SENTINEL_NAME_<n>` names and the sentinel media types (the other types the fake sends are not searched); the names
  sent as RFC 2231, as a literal, with escapes or in raw UTF-8 (skipped), and the decoded text of the RFC 2047 ones
  (only the encoded word is searched); parts of a name (a stem, an extension); the text output and the progress lines
  of a pass (it runs with `--json --no-progress`). A round-21 probe covered the stored side: after 3,000 messages
  (20 % hostile) no encoded or decoded form, stem or media type was in the database, its side files or the report.

### Step 7: what is now allowed on the wire, and what is still refused (A1, A2, I33, I34)
**Location** `crates/imap/src/wire.rs` (`Policy::TrashMove` L81, branch L230, `check_trash` L247, `arm_cell` L284,
`WireHandle::arm` L546; tables and proptests in the test module from L1578), `crates/imap/src/trash/command.rs`
(`TrashMoveCommand::encode` L50, `parse` L67, `parse_select` L102, `parse_move` L112),
`crates/imap/src/trash/session.rs` (`connect` L52, `arm` L79, `select_all` L104, `uid_move_to_trash` L134),
`crates/imap/src/connect.rs` (`handshake` takes the policy; no `ENABLE` under `TrashMove`, L215),
`crates/imap/src/session.rs` (`run_select_line` L511, `run_move_line` L540, `send_text` L607: the line is written to
the guarded stream, never through `async-imap`), `crates/imap/clippy.toml` (reasons reworded, no entry removed, no
exception added)
**Language** Rust 1.99
**Description**
- Every session but one is a `ReadOnlySession` under `Policy::ReadOnly`, whose grammar (`ReadOnlyCommand::parse`,
  `REFUSED_VERBS`) did not change: `SELECT`, `MOVE`, `UID MOVE`, `STORE`, `COPY`, `EXPUNGE`, `CLOSE`, `UNSELECT` are
  refused there as before. The scan, the sync, the attachments pass, `folders`, `examine`, and the trash move's own
  verification and observation connection use it.
- `TrashMoveSession` is the only session whose guard is `Policy::TrashMove`. Its closed grammar after the tag:
  `CAPABILITY`, `NOOP`, `LOGOUT`, `AUTHENTICATE XOAUTH2` or, since step 9, `AUTHENTICATE PLAIN` (bound to the
  connection's mechanism, and the SASL lines), `LIST "" "*"`, `SELECT "<name>"` and
  `UID MOVE <set> "<name>"`, in capitals, one quoted name, nothing after it, no literal, printable ASCII only. Every
  read (`EXAMINE`, `STATUS`, every `UID FETCH`, `UID SEARCH`), `ENABLE`, `STORE`, `UID STORE`, `COPY`, `UID COPY`, bare
  `MOVE`, `EXPUNGE`, `UID EXPUNGE`, `CLOSE`, `UNSELECT`, `CREATE`, `DELETE`, `RENAME`, `APPEND`, `SUBSCRIBE`, `IDLE`,
  `COMPRESS` and `LOGIN` are refused, and a refusal poisons the stream (nothing more is ever released).
- State rules in the guard: before the scope is armed both write lines are refused; `SELECT` only of the armed `\All`
  name, once per connection; `UID MOVE` only after that `SELECT` and only to the armed `\Trash` name. Names compare as
  decoded quoted strings, byte for byte (case, a trailing space, an extra component are refused).
- The session checks before writing: `MOVE` in the post-login `CAPABILITY` (else nothing is listed), the `UIDVALIDITY`
  of the authorization equal to the one `SELECT` answered, and `[READ-WRITE]` in the `SELECT` answer.

Verified (round 23): reading the files above; in a scratch export of `3855480`, `cargo test -p mailscan-imap --lib
wire` (49 passed, the trash move tables and the byte-soup proptests included), `--lib trash` (33) and
`--test trash` (67) pass. The `wire.rs` table also refuses a `SELECT` with a modifier, which the fake's oracle
misses (S7-5).
**Rationale** The user's rules allow the confirmed trash move and nothing else (A1, A2: `UID MOVE` only). The
write surface is two line shapes, checked on the socket, so a bug in the engine, in `async-imap` or a hostile
database value cannot produce a deletion, a flag change, a copy or a write to another mailbox.
**Limitations**
- Fails closed: a refused line is never sent and the connection is unusable afterwards.
- (by design, A11) A message moved to Gmail's Trash is deleted for good by Gmail after 30 days. WhosMailing never
  empties Trash and never sends `EXPUNGE`; the only expunges are the untagged `* n EXPUNGE` lines Gmail sends as the
  effect of the move. Restoring is the user's job in Gmail (no undo in WhosMailing, D9).
- (accepted) The guard cannot check that a UID set is the confirmed one: it checks the shape and the size (500), and
  layer 1 (`MoveAuthorization`, next section) chooses the UIDs.
- (accepted) A server that holds a certificate for `imap.gmail.com` that `webpki-roots` accepts decides what its own
  `\All` and `\Trash` are; the guard only guarantees the names are the ones its `LIST` gave the roles to.

### Step 7: the armed scope from SPECIAL-USE (D16)
**Location** `crates/imap/src/trash/scope.rs` (`TrashMoveScope::new` L39, `from_list` L63, `unique` L84),
`crates/imap/src/trash/session.rs` (`arm` L79), `crates/imap/src/wire.rs` (`ScopeCell`, a shared `OnceLock`)
**Language** Rust 1.99
**Description** `arm` runs `LIST "" "*"` on the write connection and needs exactly one **selectable** mailbox with the
attribute `\All` and exactly one selectable `\Trash` (`MissingMailbox` or `AmbiguousMailbox` otherwise, a `\Noselect`
one does not count), with distinct names of 1 to 4,096 printable ASCII bytes (a CR, LF, NUL, control or non-ASCII byte
refuses the arming). A mailbox that carries both `\All` and `\Trash` refuses it (same name). The names are installed
once into the guard (`OnceLock`); a second arming fails. The localized name does not matter (`[Gmail]/Corbeille` is
armed by its role); a name that looks right without the role is never armed.
**Rationale** The caller cannot name a mailbox: the destination and the source come from the server's roles, as the
scan's source does (spec 03).
**Limitations**
- Fails closed: no unique `\All` or `\Trash` means no `SELECT` and no `UID MOVE` (`allMailHidden`, `trashHidden`).
- (test gap) The `trashHidden` path of the engine (`conn.rs` and `mover.rs`) is not exercised by an engine or CLI test;
  `scope.rs` unit tests cover the arming refusal itself.
- (accepted) The read-only connection finds its `\All` with its own `LIST`; the two answers are not compared. Only a
  certificate-holding server could make them differ, and the `UIDVALIDITY` must still match the plan's on both.

### Step 7: UID sets and the move authorization (I35, I36)
**Location** `crates/imap/src/fetch/uidset.rs` (`UidSet::from_sorted` L58, `parse` L146, `MAX_SET_UIDS` 500,
`MAX_SET_BYTES` 8,192), `crates/imap/src/trash/authorization.rs` (`MoveAuthorization::new` L43, `set_for` L80,
`MAX_AUTHORIZED_UIDS` 100,000), `crates/engine/src/trash/mover.rs` (`Mover::new` L41, the only constructor call),
`crates/engine/src/trash/run.rs` (`moves` L472: slices of the authorization, the journal before each)
**Language** Rust 1.99
**Description** `from_sorted` takes strictly ascending UIDs (at least 1, at most 500) and merges only integers that are
all present, so a range never covers a UID that is not in the list (`[5, 7, 9]` is `5,7,9`, never `5:9`). `parse`
accepts only that canonical text (no `*`, no zero, no leading zero, no adjacent or overlapping elements, at most 500
UIDs by width, at most 8,192 bytes). `MoveAuthorization` has private fields and one constructor (non-empty, strictly
ascending, at most 100,000, `UIDVALIDITY` and every UID non-zero); `uid_move_to_trash` builds the set of each command
only through `set_for(range)`, a slice of at most 500 of the authorized UIDs. The engine builds the authorization from
the UIDs the verification of the same run classified `Verified`.
**Rationale** A move can name only UIDs that were in the list and passed the verification, in sets that cannot
silently widen.
**Limitations**
- Fails closed: an empty, unordered or oversized list is `Internal`, nothing is sent.
- (resolved, round 24) The authorization is built from S1 intersected with S2 of the run's own in-memory list (D21);
  the items are read once, at the start, and never again.

### Step 7: verification and observation on a read-only connection (D2, D8, D13, A3, I37)
**Location** `crates/imap/src/command.rs` (`IDS_ITEMS` L42, `UidFetchIds` L150), `crates/imap/src/session.rs`
(`uid_fetch_ids` L400), `crates/imap/src/fetch/ids.rs` (`MAX_FLAGS` L32, `response_cap` L51, `parse_ids` L64),
`crates/engine/src/trash/conn.rs` (`Link::establish` L126), `verify.rs` (`classify` L38, `fetch_ids` L64,
`verify_items` L112), `observe.rs` (`observe` L34), `run.rs` (`body` L369, `move_slice` L527)
**Language** Rust 1.99
**Description**
- One new read shape, `UID FETCH <set> (UID X-GM-MSGID FLAGS)`, the item list a constant compared byte for byte and
  `<set>` a canonical `UidSet`; it is sent only on an `EXAMINE`d `ReadOnlySession` (none of the items sets `\Seen`) and
  called only from `verify.rs` and `observe.rs` (check 7). The reader accepts a response whose UID is inside the set and
  not repeated, with an `X-GM-MSGID` of 1 to 20 digits that fits `u64` and a `FLAGS` list of at most 32 entries of at
  most 64 bytes; anything else is skipped, under a cap of `2 x len + 1,000` responses and the 4 KiB skip budget.
- Before any write connection exists, `Link` checks `MOVE` in the capabilities, a selectable `\All` and `\Trash`, and the
  `UIDVALIDITY` of `EXAMINE` against the plan's. Each item is then `Gone` (absent), `Mismatch` (another `X-GM-MSGID`, or
  an item whose stored `X-GM-MSGID` is 0: the whole run stops with `verifyMismatch` before anything is written),
  `Protected` (starred and the plan protects starred mail) or `Verified`. A dry run stops here and writes nothing,
  not even item states.
- After each `UID MOVE`, whatever it answered (`OK`, `NO`, `BAD`, a timeout, a dropped connection), the same read on a
  **fresh view** decides (amended 2026-12-22, see "Step 7 amended: the outcome is observed on a fresh view"): absent
  from All Mail in any round is `Moved` and removed locally; present after the last round is `Failed`. `COPYUID`
  and the `EXPUNGE` count are counted and cross-checked (more `EXPUNGE` lines than UIDs, or a `COPYUID` source outside
  the set, is `Protocol`), never trusted. A refused or failed move is observed, then the run stops: never a second
  write for the same failure (a `THROTTLED` answer is waited out and the same set sent again).
- `Gone` and `Protected` rows are never removed locally (D13).
**Rationale** Stale local rows cannot make WhosMailing move a different message: a UID cannot change its `X-GM-MSGID`
while `UIDVALIDITY` is unchanged, and the outcome of a move is what Gmail shows afterwards, not what it said.
**Limitations**
- Fails closed for the moves: a lie or an unreadable answer in the verification only skips items (`Gone` is a final
  state, the item is never moved by this batch).
- (accepted, spec 07 section 21) A certificate-holding server can make the local cache wrong: an observation that
  omits a UID (or answers it unreadably) records it `Moved` and deletes its local row although it is still in All
  Mail, and the report then counts it as moved. Bounded to the UIDs of the move that was sent; `scan --restart`
  rebuilds the cache.
- (accepted) On resume, a `Sending` or (since 2026-12-22) `Failed` item observed absent is recorded `Moved` even when it
  left All Mail for another reason (the user deleted, spammed or trashed it in Gmail meanwhile). At most one slice
  (500) is `Sending` or `Failed` at a time, because a run stops after a slice that is still shown.
- (**corrected in round 30**) This bullet said that a lagging view only made a moved item `Failed`, then `Gone` at the
  next run, and called that "conservative, unverified on Gmail". The first real move (2026-12-22) showed it is not
  harmless: all its messages had reached the Trash and were all observed as still in All Mail, on a read connection
  `EXAMINE`d before the move. They were reported as failures, and the next run would have read them as `Gone`. Since
  `6dbb789` such items are `Moved` on the rerun.
- (accepted by the user, 2026-12-20, S7-8) The `X-GM-MSGID`, `\Flagged` and, since round 24, `\Draft` are compared
  with Gmail (`IdRecord.draft`, an exact `\Draft` atom, any case; a draft is `Protected` whatever the record says).
  The sender, the size, the date and the sent mark come from the local rows alone.
- (accepted) A real run verifies twice, before and after the window (S1, S2), and not again before each slice: a
  message starred in Gmail while a long batch moves is still moved.
- (accepted) A `UID MOVE` that timed out may still complete on the server after the observation: the item is then
  `Failed` here and, since round 30, found absent and recorded `Moved` by the next run.

### Step 7 amended: the outcome is observed on a fresh view (spec 07 section 5.4, D8, D15, D20, 2026-12-22)
**Location** `crates/imap/src/session.rs:L428` (`refresh_view`), `crates/engine/src/trash/observe.rs:L87`
(`settle`, `ObservePolicy`), `crates/engine/src/trash/conn.rs` (`refresh_view`, `pause`, `renew_planned`),
`crates/engine/src/trash/run.rs:L494` (S2 on a new connection), `L555` (`observe_sent`), `L664` (the stop after a
slice still shown), `crates/fake-imap/src/imap/view.rs` (one view per session, faults `ViewNewConnectionOnly`,
`ViewDelay`)
**Language** Rust 1.99
**Description**
- A slice is observed with `NOOP`, then `UID FETCH <set> (UID X-GM-MSGID FLAGS)` on the read connection. The UIDs still
  present are fetched again on a **new** read-only connection after 1, 3 and 6 s: four rounds, 10 s of waiting in all.
  A UID absent in any round is `Moved`. One present after the last round is `Failed`, and the run stops after that
  slice, so no second `UID MOVE` is sent for it in the run.
- A rerun first observes every `Sending` and `Failed` item on its own new connection. Absent ones are `Moved` and removed
  locally (also when a sync already deleted the rows). Present ones go back to `Queued` and move again only after a
  new S1, a confirmation and a new S2.
- The second verification (S2) always runs on a new connection, `EXAMINE`d afresh. Like every connection it checks
  `UIDVALIDITY` against the plan's, then compares `X-GM-MSGID`, `\Flagged` and `\Draft` for every item.
- `NOOP` is an existing `ReadOnlyCommand`: the read grammar, the guard and `Policy::TrashMove` are unchanged. Its answer
  (one `* n EXPUNGE` per message gone) is streamed by the framing reader under its caps (128 MiB, 60 s idle, 300 s
  total) and dropped; a unit test reads 20,000 `EXPUNGE` lines and the session stays in step.
- A planned renewal logs out the old read connection before it opens the new one, so a run holds at most two (one read,
  one write), within Gmail's 15. Renewals do not spend the reconnect budget; there are at most three per slice and one
  for S2. The waits stop on a cancel. A throttled `NOOP` or fetch is waited out as before.
- Journal: items are `Sending` before the `MOVE`. The ones seen absent are recorded `Moved` before a stop is acted on;
  the ones nobody could look at stay `Sending`; the ones still shown become `Failed`. A kill at any point leaves only
  `Sending` or `Failed` items, and the rerun observes both first.
- Verified (round 30, fake Gmail on loopback): `mailscan-engine --test trash` (115 passed, the new `observe.rs` suite
  included), `mailscan-fake-imap --test trash` (55), the `session` tests of `mailscan-imap` (36), the engine's
  trash move unit tests (45).
**Rationale** A session sees the mailbox as it was at `EXAMINE` or at its last `NOOP`, so a read connection opened before
the move cannot see it.
**Limitations**
- Fails closed for Gmail: a wrong observation never sends a `MOVE`. It fails **open for the local cache**: a UID that one
  round's answer omits or answers unreadably is `Moved` and its row deleted. More rounds mean more chances for that,
  bounded to the UIDs of the confirmed slice; `scan --restart` rebuilds the cache.
- Unverified on Gmail: whether `NOOP` is enough or a new connection or a delay is needed; how long a delay can be (over
  10 s, the items are `Failed` and the rerun finds them); Gmail's login rate for up to three new connections per
  slice (601 at worst on a batch of 100,000).
- (accepted, unchanged rule, longer window) S2 is not repeated before later slices. With the observation rounds, the time
  from S2 to the last `MOVE` of a 100,000-item batch grows from about 3 s on the fake to at most about 35 min, and only
  when every slice needs all four rounds and is then seen absent. A message starred or turned into a draft in that time
  is still moved to the Trash. It is recoverable there for 30 days.
- A rerun sends `UID MOVE` again for an item that Gmail still shows. The rerun relies on IMAP's rule that a message put
  back into All Mail (restored from the Trash) gets a new UID: the old UID is then absent and recorded `Moved`, and the
  restored message is not moved again. That rule is unverified on Gmail.
- (closed in round 31, S7-12) After a slice that is still shown, the rest of the batch stays `Queued`. Since round 31
  the CLI and the page report how many (see the next section).

### Step 7 amended: the rest of a batch, and the update of a batch already moved (spec 07 8.3, 11.2, 2026-12-22)
**Location** `crates/cli/src/cmd/trash.rs` (`still_to_move_or_check` L703, `incomplete_reason` L715,
`waiting_of` L814, `sent_earlier_and_absent` L475, called by `finish_dry_run` L435), `app/src/components/Trash/remaining.ts:L14`
(`untreated`), `app/src/state/stores/trash/store.ts` (`sentEarlierOf` L232, `confirmMove`),
`app/src/components/Trash/ConfirmDialog.tsx:L33` (`updateOnly`)
**Language** Rust 1.99, TypeScript 6
**Description**
- After a run, the CLI prints `remaining N messages still to move or to check` and exits 9 with "trash move is not
  finished". It never prints "done" while the batch is not `Done`. `trash status` has a `WAITING` column. The
  result card and the scan page say "Il reste N messages à déplacer ou à vérifier : relancez pour continuer". The page
  computes N from `itemsTotal` (every planned item of the batch) minus the summary's moved, gone, protected and failed
  counts. N therefore includes `Sending` items (sent, outcome not observed), and the wording ("to check") covers them
  (`f32bb6e`).
- A dry run on a resumed batch writes nothing and leaves out the `Sending` and `Failed` items it finds absent. The CLI
  prints how many (`unchecked`). It reads the open counts back from the store after the run (`Store::open_existing`,
  the full open-time validation, then `trash_move_counts` under the read guard's time budget). The JSON is unchanged.
- The page derives the same number from the batch view and the dry-run report (`sentEarlierOf`). When nothing is left to
  verify and that number is above 0, the dialog offers "Mettre à jour" instead of the confirmation. The button calls
  `trash_apply` with the code of the dry run, exactly like the confirmation. It skips the typed count. It is
  disabled when `nativeConfirm` is not `true`, and `confirmMove` returns without a call in that case as well. Numbers
  that are not safe non-negative integers, or that are incoherent, derive nothing (no line, no button).
- The engine is unchanged: the run observes `Sending` and `Failed` items first. Absent ones are `Moved`. Present ones go
  back to `Queued`, and the run asks the window only when S1 still verifies something. Tests: the engine's
  `qa_obs::failed_items_still_in_all_mail_are_verified_and_asked_for_by_the_update_run_never_moved_silently` and
  `qa_obs::a_declined_update_of_failed_items_still_in_all_mail_moves_nothing_and_keeps_every_row`. The vitest file
  `src/test/qa/trash/observation.test.tsx` covers the double click and the platform gate.
- Verified (round 31, fake Gmail on loopback): `mailscan-engine --test trash qa_obs::` 16 passed; vitest `unit` on
  `src/test/qa/trash/observation.test.tsx` and `src/components/Trash`, 6 files, 84 passed.
**Rationale** After the first real move, its messages were in the Trash, and the only way to record that was a
confirmed run. A rest that nobody reports looks like a finished batch (S7-12).
**Limitations**
- Text only. Every count is derived from the existing fields; the engine decides what moves. A wrong number never moves
  anything. It can only mislead, and the rerun always observes first.
- (fixed, S7-14) The rest mixes items never sent with `Sending` items, whose `MOVE` was sent but whose observation was
  cut short by a cancel or by eight throttle rounds. Neither the CLI nor the page can tell them apart (the summary
  carries no `Sending` count; the CLI would need a store read, the page a wire change), so both say "to move or to
  check" rather than a count of each. `WAITING` in `trash status` keeps its name and covers both.
- "Mettre à jour" promises no move on the basis of the state at the dry run. If Gmail shows an item again at the time of
  the click (same UID), the window opens instead, and the typed count above 1,000 is not asked. The window is the
  authority (S7-4); the typed count is a page-drawn friction, not a recorded protection.
- A server that omits an item from the dry run's answer makes it "absent". The page then says the item "most likely"
  reached the Trash, and the update records it `Moved` and deletes its row if the next observation omits it too (the
  accepted class of round 30, bounded to UIDs whose `MOVE` was sent).
- Fails closed where the native window is not verified: the desktop update is unavailable there, even though it moves
  nothing; the CLI does it with `--confirm`.
- The CLI's extra read happens after the engine released `<db>.lock`. Another process can change the batch in between,
  so `unchecked` can be wrong (text only). If that second open fails (`Timeout`, `Corrupt`, a replaced file), a dry run
  that succeeded ends with exit 3 and no report. Nothing is written, and a rerun repeats it. `starred_protected`
  already opened the store the same way before this range. The handle is read-write (`open_existing`), not
  `open_read_only`. It issues no write.

### Step 7: journal before send and local removal (D8, D12, I39, I40)
**Location** `crates/store/src/trash.rs` (`trash_move_mark_sending` L694, `trash_move_apply_moved` L747,
`trash_move_requeue` L827, `trash_move_set_classes` L644), `crates/engine/src/trash/remove.rs` (`record_moved` L38),
`crates/engine/src/trash/run.rs` (`moves` L472, `resume` L431, `finish` L628)
**Language** Rust 1.99 (SQL through `rusqlite`, parameters only)
**Description** Before each `UID MOVE`, one `IMMEDIATE` transaction turns exactly the slice's items from `Queued` to
`Sending`; every key must be a `Queued` item of a `Confirmed` or `Running` batch, else nothing is written and nothing is
sent. After the observation, one transaction per slice marks the absent items `Moved` (`moved_at`), deletes their
`messages` and `attachments` rows and lowers `exists_count` by the rows deleted (never below 0); `highest_modseq`,
`uidnext`, `max_uid`, the scan times, `scan_chunks` and the dictionaries are untouched. Only `Queued`, `Sending` or
`Failed` items can become `Moved`, so a replay removes nothing twice. A rerun observes the `Sending` items first, then
requeues `Sending` and `Failed` items and verifies everything still queued. The live model tombstones the same UIDs
after the commit.
**Rationale** A crash or a dropped connection at any point leaves a state the next run resolves by observation, and the
sync base stays correct whether or not Gmail bumps `HIGHESTMODSEQ` on an expunge.
**Limitations**
- Fails closed: a journal write that fails stops the run before the line is sent.
- (accepted) `synchronous = NORMAL`: an OS crash can lose the last `Sending` mark; the next run then verifies the item
  again and the observation of a lost move shows it absent (`Gone`, not removed locally).
- (accepted, from reading) `trash_plan` writes its `Draft` without `<db>.lock`; "busy" is checked for this process
  only. A plan made by another process can abort the `Draft` a run is confirming: its items become `Cancelled` and the
  journal refuses them, so the race moves less, never more.
- (resolved, round 24, QA-2) `set_trash_move_batch_state` runs in an `IMMEDIATE` transaction and refuses to leave
  `Done` and to go back to `Draft` (`InvalidInput`). Probe: on `faebb74` `Done` went back to each of the four other
  states; on `40a1b57` all four are refused and the batch stays `Done`. A batch set to `Done` by a database writer
  while the window is open ends the run with `invalidInput`, nothing moved.

### Step 7: the frozen list, its digest and the confirm code (D1, D5, D15, A4)
**Location** `crates/engine/src/trash/plan.rs` (`freeze` L83), `crates/engine/src/trash/api.rs`
(`plan_blocking`, `digest_record`), `crates/store/src/trash_move_digest.rs` (round 24: tag L18, `digest_batch` L135,
`confirm_code` L144, `digest_from_hex` L163), `crates/store/src/trash.rs` (`create_trash_plan` L349,
`trash_move_digest` L566, `cancel_drafts`, `draft_expired` L119), `crates/engine/src/trash/decide.rs` (`decide_apply`
L151), `crates/engine/src/trash/run.rs` (`stage` L211, `digest_of` L319, `commit` L546)
**Language** Rust 1.99
**Description** A plan selects the rows of the user's node once, under one read lock, keeps only rows of the account's
All Mail mailbox, and writes them `Queued` in a `Draft` with its `rule_json` in one transaction that also aborts the
account's earlier `Draft`s (their open items become `Cancelled`). Since round 24 (digest v2, D22) the digest is
SHA-256 over the tag `mailscan-purgatory-v2\0`, **every field of the record** (account, mailbox, `UIDVALIDITY`, count,
bytes, first and last day, last sync, axis, `protectStarred`, `protectDrafts`, the three exclusion counts, the label
and up to 255 sample rows with size, day, look-alike flag and party; strings as a `u16` length and the bytes) and
every non-cancelled `(uid, X-GM-MSGID)` ascending; the code is its first 12 hex characters. A `v` 1 record is
`planExpired` (A14). `trash_plan` refuses a search over 256 characters (`badRequest`) and clears the search before
it selects (a node's rows ignore it, S7-3). The run reads the items **once** (D21, I45): the digest, both
verifications and the move use that vector, and the database digest is computed again in the commit transaction and
must equal the in-memory one before the batch leaves `Draft` (otherwise `planChanged`, nothing written).
`apply` recomputes the digest from the stored items under the **current** `UIDVALIDITY` and refuses,
before any connection: a batch of another account or unknown (`batchNotFound`), demo data, a `Done` batch, a `Draft`
older than 24 hours, a stored `UIDVALIDITY` that is not the plan's, no complete scan, items or a record that name
another mailbox, a recomputed digest that differs from the recorded one (`planChanged`; a superseded `Draft` digests the
empty list and is dead), and a code that is not the digest's (`confirmMismatch`). Without a code it is a dry run.
**Rationale** What moves is a subset of the list the user was shown, under the generation of the mailbox it was planned
in, and a code from one list cannot confirm another.
**Limitations**
- Fails closed on every mismatch (nothing is opened).
- (accepted) The code binds, it does not authenticate: anyone who can read the database can compute it, and the dry run
  returns it (not for a batch that does not protect starred mail, S7-2). It is 48 bits: a writer of the database who
  wanted a different list to match a code the user already saw would need a 2^48 second-preimage search, and every UID
  of that list must still verify by `X-GM-MSGID`.
- (accepted by the user, 2026-12-20, S7-8) The digest is unkeyed: a writer of the database can rewrite the record and
  recompute it. Probe h3: label and sample parties rewritten to `spam.example`, digest recomputed, the run accepted the
  new code and the window facts showed `spam.example` for messages of `dom13.test`. The digest proves the list and the
  record did not change since they were written, not that the plan showed true senders.
- (accepted, S7-8) Item sizes are not in the digest (only `uid` and `X-GM-MSGID` are); the window's size is the sum of
  the item sizes. Probe h2: every item size set to 1, same code, the window facts showed 18 bytes for 22.3 MB.
- (accepted) Only a `Draft` expires; a `Confirmed`, `Running` or `Aborted` batch (an interrupted move) stays resumable
  with its code without limit, after a new verification. A forged `created_at` in the future never expires.
- (accepted) The dry run is not a precondition of a move in the engine, the CLI or the shell: `plan` already returns
  the code. The move re-verifies anyway.
- Fails closed on a change while the window is open (probe h5, a second connection writing while the scripted
  window waits): items set `Moved` or `Cancelled`, deleted, or one `X-GM-MSGID` changed: refused, nothing moved; the
  batch deleted: `notFound`; the batch set `Done`: `invalidInput`. A batch set `Aborted`, or a label edited in
  `rule_json`, while the window is open still moves the 20 messages shown (the run uses the record it read and showed).

### Step 7: default protections (D10, A10)
**Location** `crates/engine/src/trash/plan.rs` (`freeze` L115-L133), `verify.rs` (`classify`), `PlanOptions`
in `crates/engine/src/trash/mod.rs`, `TrashPlanRequest` in `crates/bridge/src/trash.rs`
**Language** Rust 1.99
**Description** A plan leaves out starred mail, drafts, sent mail unless the Box filter is exactly `Sent`, and rows
without an `X-GM-MSGID` (unverifiable), and returns the counts. The verification re-checks the star (when the record
protects starred mail) and, since round 24, the draft flag on Gmail, always. The record's `protectStarred` and
`protectDrafts` are covered by the digest. `decide_apply` refuses a record with `protectDrafts: false` for every caller
and a record with `protectStarred: false` unless the caller sets `ApplyOptions::allow_unprotected_starred`, which only
the CLI sets, **before** the dry-run branch, so the webview never gets the code of such a batch (`unprotectedPlan`).
Only the CLI can set `include_starred`; the shell always passes `PlanOptions::default()` and `ApplyOptions::default()`
and the request DTO has no field for either (`deny_unknown_fields`).
**Rationale** The busiest-domain view of Box=All includes mail the user sent to that domain and mail they starred.
**Limitations**
- Fails closed: a record that turns a protection off is refused before any connection (probe P2: the dry run of a
  CLI `--include-starred` batch answers `unprotectedPlan`; on `faebb74` it handed out a code that moved a starred
  message). Probe P5 on `40a1b57`: five drafts relabelled in `messages` joined the plan and were all `Protected` by
  Gmail's `\Draft` (on `faebb74` all five moved).
- (accepted by the user, 2026-12-20, S7-8) Sent mail is recognised from the local flag only: five sent messages
  relabelled in `messages` joined the plan and moved (P5, same on both trees).
- (accepted, unverified on Gmail, spec 07 section 17 item 17) Whether Gmail sets `\Draft` on every draft was not
  compared with a count of Gmail's Drafts label.
- (accepted) Box=`Sent` lets a plan include sent mail, from the UI too; the native window does not say so (S7-9).
- (accepted) Important and read state are not protections.

### Step 7: the stored names and bytes of the trash move are pinned across the rename
**Location** `crates/store/src/schema.rs` (`TRASH_BATCHES_TABLE`, `TRASH_ITEMS_TABLE`, `V1`),
`crates/store/src/trash_move_digest.rs` (`DIGEST_TAG`, test `the_confirm_code_of_a_stored_draft_never_changes`),
`crates/bridge/src/trash.rs` (test `a_stored_rule_record_keeps_its_bytes`)
**Language** Rust 1.99
**Description** The feature was renamed in the code but not in the database: the tables, the digest tag
`mailscan-purgatory-v2\0` and the JSON of `rule_json` keep their bytes. One test holds a digest and its confirm code as
constants, the other a stored record that must parse and be written back byte for byte. Checked in round 35: the digest
constant equals an independent computation in Python from the layout of the code before the rename, and the record
constant is the text that code's own test already asserted.
**Rationale** The confirm code ties what the user was shown to what moves. A change of the tag or of a field would refuse
every stored `Draft`, and a changed table name would make `Store::open` refuse the user's database.
**Limitations**
- Fails closed: a digest that differs is `planChanged`, a schema that differs is `Corrupt`; nothing moves in either case.
- The tests detect a change when they run; they prevent nothing at run time.
- One record with every field set is pinned. A record with `lastSyncAt` null or an empty sample is covered only by the
  tests of the layout.
- No database file written by an older version was opened in round 35. Since round 36 one is a fixture: a database written
  by the last commit before the product rename (version 0.10.0, the trash names already changed) opens with no migration and gives the same confirm code (`crates/store/tests/compat_0_10.rs`). It
  holds 120 generated messages and one `Draft` of 6; it proves nothing about a batch already moved or a large database.

### Step 7: trash move tables read back from a hostile database (I38, I42, D17, D18)
**Location** `crates/store/src/trash.rs` (`check_batch`, `read_batch`, `trash_move_items_inner`, `item_row`,
`trash_move_digest_inner`, `counts_on`, `list_batches_inner`), `crates/bridge/src/trash.rs`
(`TrashRuleRecord::from_json` L470, `check` L484), `crates/store/src/harden.rs`
**Language** Rust 1.99
**Description** Every read goes through `read_guard` (time budget, watchdog) and `harden::hostile`. A batch row needs a
known state code, non-negative times, an `account_id` that fits, and `rule_json` text of at most 64 KiB (checked in
SQL before it is read). Items need a known state (0 to 6), a UID from 1 to `u32::MAX`, a mailbox id that fits, strictly
ascending `(mailbox, uid)` keys and at most `db_bytes / 10` rows (`push_bounded`); the digest pass streams the rows,
refuses a batch over 100,000 items, a batch spanning two mailboxes and a set that changed while it was read. The
record is parsed with a size cap, version 2 (a `v` 1 record parses for display and is never applied), a label of at
most 200 characters without control or invisible
character, `firstDay <= lastDay` and a 64-character lower-case hex digest. A forged item can only name a UID that the
verification then checks by `X-GM-MSGID`; a planted `Confirmed` batch still needs its code from the caller.
**Rationale** Database files are untrusted (G12, G19); a crafted file must not make WhosMailing move anything that
does not pass the same checks as a genuine plan.
**Limitations**
- Fails closed: any violation is `Corrupt` (or `Timeout`), the run does not start.
- (accepted, spec 07 section 21) A writer of the database can plant a whole batch (the file holds the real UIDs and
  `X-GM-MSGID`s); the user must still enter that batch's code.
- (accepted by the user, 2026-12-20, S7-8) Well-formed but false values are not detected: relabelled rows, item sizes
  and a rewritten record with a recomputed digest. A process running as the user could usually read the refresh
  token too; someone who can only write the file (a shared or synced folder) could not, and for them the native window
  and the protections from Gmail's flags are what stands. S7-1 and S7-7 are resolved (round 24).

### Step 7: the CLI surface and the real-account rail (D6, D14, A5)
**Location** `crates/cli/src/cmd/trash.rs` (`apply` L349, the rail L352, `REAL_ACCOUNT_REFUSAL` L60, `discard`
L737 under `db::lock_target`), `crates/cli/src/args.rs`, `crates/engine/src/config.rs` (a fake connection file must
name loopback hosts)
**Language** Rust 1.99
**Description** `apply` without `--confirm` is a dry run. With `--confirm` and without the hidden `--fake-gmail`, the
command refuses with exit 2 before anything is opened unless `--real-account` is given; `--real-account` without
`--confirm` is a usage error. The release binary refuses `--fake-gmail` (exit 2), and a fake connection file that names
a non-loopback host is refused, so the rail cannot be skipped by pointing the fake flag at Google. `discard` takes
`<db>.lock` and the store re-checks the `Draft` state inside its transaction. Human output escapes the label and the
sample parties (`output::sanitize`); errors carry static texts (the leak suite `trash_cli/leaks.rs` passes).
**Rationale** An agent, a script or a copied command line must not move real mail by forgetting a flag.
**Limitations**
- Fails closed: a missing flag refuses before any connection.
- (accepted, D14) The positive path of `--real-account` is never executed by a test (by rule); it was checked by
  reading only. A human who passes both flags moves mail.

### Step 7: three Tauri commands and the webview residual risk (A6, I37, I43)
**Location** `app/src-tauri/src/trash.rs` (`plan` L87, `batches` L102, `apply` L126), `app/src-tauri/src/commands.rs`
(three wrappers), `app/src-tauri/capabilities/default.json` (fifteen permissions),
`app/src-tauri/permissions/autogenerated/trash_{plan,batches,apply}.toml`, `app/src-tauri/build.rs`,
`scripts/check_network_surface.py` (check 6: `STEP7_PERMISSIONS`, a partial set fails)
**Language** Rust 1.99, JSON, TOML, Python 3
**Description** The page sends an account id, a `Query` and a `PathStep` (plan), or an account id, a batch id and an
optional 12-hex-character code (apply, shape checked before the engine is built); it never sends a path, a mailbox
name, a UID, a limit or `includeStarred` (`deny_unknown_fields`). The shell calls the engine with the default options.
Progress and stop reuse `scan_status` and `scan_cancel`; one run per process. CSP, navigation and new-window lock-down
are unchanged (fifteen permissions, no plugin).
**Rationale** The UI can drive the whole flow; every check that matters (digest, expiry, state, scan completeness,
verification, protections, caps) is in Rust.
**Limitations** (the A6 residual risk, rewritten in round 24 after the user's decision of 2026-12-20)
- A page that runs script in the webview can still call `trash_plan` for any node of any connected account and
  `trash_apply` with the code it gets back, as often as it wants (no cumulative cap). It can no longer move
  anything by itself: every real run waits for a click on the native window ("Step 7: the native confirmation
  window"), which the page can neither draw, script nor click. What remains is a person who clicks "Envoyer à la
  corbeille" on a window they did not expect; the window then moves what it lists, and the page chooses which batch
  and when the window appears (S7-9, S7-10).
- Per batch: at most 100,000 messages; starred mail and drafts are excluded and re-checked on Gmail, and a batch that
  does not protect them is refused by the shell (S7-2 resolved); sent mail is included when the page sets
  Box=`Sent`, and the window does not say so (S7-9).
- Recovery is Gmail's Trash for 30 days; after that Gmail deletes the mail for good.
- (resolved, round 24, S7-3) `trash_plan` refuses a search over 256 characters and ignores the search.

### Step 7: source scans, layer 2 and the fake's oracle (I33, D19)
**Location** `scripts/check_network_surface.py` (check 7: `WRITE_TOKENS` L444-L453, `LINT_OVERRIDE`, 8 self-tests),
`crates/imap/tests/readonly_source_scan.rs`, `crates/imap/clippy.toml`, `crates/fake-imap/src/log.rs`
(`assert_read_only` L592, `assert_trash_moves_only` L628, `classify` L724), `crates/fake-imap/src/imap/trash_move.rs`
(`select` L67, `uid_move`), `crates/fake-imap/src/trash/oracle.rs` (`assert_conservation`)
**Language** Python 3, Rust 1.99
**Description** Check 7 confines `Policy::TrashMove`, `TrashMoveCommand`, `TrashMoveScope`, `UidMove` and the text
`UID MOVE` to `wire.rs` and `trash/` (the text also to `command.rs`), `TrashMoveSession` to that `trash/`
folder, `lib.rs` and `engine/src/trash/mover.rs`, `MoveAuthorization::new` to the folder and `mover.rs`,
`uid_fetch_ids` to its definition, `verify.rs` and `observe.rs`, and forbids any `allow`/`expect` of
`clippy::disallowed_methods` in `crates/imap/src` outside `raw.rs`. `clippy.toml` still bans every write and raw method
of `async-imap` in the whole crate. The fake answers writes `NO [CANNOT]` unless its write mode is on;
`assert_read_only` fails on any `Write`, `SetsSeen` or `Unknown` command (`UNSELECT` is `Unknown`, so it fails both
oracles); `assert_trash_moves_only` fails on any write but `SELECT` of `\All` once per connection and `UID MOVE` to
`\Trash` of UIDs inside the confirmed list (expanded from the requested set, so `5:9` with 6 unconfirmed fails), and on
a log that overflowed; `assert_conservation` compares
snapshots of All Mail and Trash taken before and after with the UIDs moved.
Round 24 (S7-6 fixed, check 8 added): check 7 also matches the bare variant `TrashMove` in `crates/imap/src`,
`Policy::*` and `Policy::{`, `concat!` and `stringify!` there, `<MoveAuthorization>::new`, `MoveAuthorization as` and
a path split over lines. The fake records every `SELECT` it receives (`parsed` false for a malformed one), fails
`assert_trash_moves_only` on a malformed `SELECT`, on `ENABLE` or `STATUS` on a writing connection and when the
logged and recorded counts differ (S7-5 fixed). `make check-net`: ok (897 files, 56 self-tests) on a clean export of
`40a1b57`, round 24; on the shared checkout it failed on an untracked QA file in progress
(`app/src-tauri/tests/qa_confirm.rs`, now `app/src-tauri/tests/qa/qa_confirm.rs`, names `rfd`), not on committed code.
**Rationale** Defence in depth around layers 1 and 3: a write path that leaks into a read path is caught at review
time and by the server's evidence in every test.
**Limitations**
- (resolved, round 24, S7-5) Probe P3 (eleven stray lines after a legal move): on `faebb74` `SELECT "INBOX"
  (CONDSTORE)`, `SELECT "[Gmail]/Spam" (CONDSTORE)`, `SELECT INBOX extra`, a bare `SELECT`, `ENABLE CONDSTORE` and
  `STATUS` passed; on `40a1b57` all nine write-side lines are caught. `XLIST` and `NOOP` pass both (reads).
- (accepted, S7-6 resolved for the reported forms) Check 7 still matches spellings. Run on each form: the round-23
  forms, `Policy` through a type alias and `r#TrashMove` are now caught; `["UID ", "MOVE"].concat()`,
  `format!("UID {}", "MOVE")`, `"UID\x20MOVE"`, a char collection, `type MA = MoveAuthorization; MA::new` and
  `Self::new` inside an `impl` are not. The type system (only `TrashMoveSession` can send a write line, and only
  `mover.rs` builds it) and the wire guard (which parses the bytes) are the authority.
- (accepted, as in steps 4 to 6) The wire guard is the authority; the scans and the oracle only report.

### Step 7: the native confirmation window of the desktop app (D20, I44; S7-4, decided by the user on 2026-12-20)
**Location** `app/src-tauri/src/confirm.rs` (`NativeStrings::parse` L221, `render_text` L319, `clean` L420, `fill` L436,
`answer_from` L466, `OpenGuard` L478, `TauriPresenter::present` L507, the buttons L527, `NativeConfirmer` L544, `ask`
L577, `ANSWER_TIMEOUT` L50), `app/src-tauri/locale/fr.json` (the only native text, embedded), `app/src-tauri/src/lib.rs`
(one `NativeConfirmer` in managed state, L61-L67), `app/src-tauri/src/commands.rs` (`trash_apply` takes it),
`app/src-tauri/src/trash.rs` (`ApplyOptions::default()`), `app/src-tauri/examples/confirm_window.rs` (manual check).
The line numbers above are those of round 26; since round 37 the texts are `locale/fr.json` and `locale/en.json`, and the
confirmer of a run comes from `in_language` (see "Step 11: the window in the language of the page")
**Language** Rust 1.99 (`rfd` 0.18.0: a Windows Task Dialog, an `NSAlert` on macOS, a GTK 3 dialog on Linux)
**Description**
- A modal operating-system message box, parented to the window `main`, built on the main thread
  (`run_on_main_thread`) and driven by a thread of its own; the engine's task only awaits a one-shot channel. It is
  not a Tauri plugin, registers no command and needs no permission (still fifteen): the page cannot draw, script,
  click or close it.
- The buttons are `OkCancelCustom(cancel, go)`: the first is "Annuler" (the default button; Enter, Escape and the close
  box give a refusal, checked by the orchestrator on Windows), the second "Envoyer à la corbeille". `answer_from` is
  the one mapping: `Custom(go label)` is the only yes; `Custom(cancel)`, `Cancel`, `Ok`, `Yes`, `No`, any other
  string, a closed channel, a window that could not be shown, no main window, a missing or invalid strings file, the
  10-minute timeout and a second request while a window is open are refusals. `parse` refuses a strings file whose
  button labels are equal or empty, so no answer is ambiguous.
- Since round 25 (`8fe45d6`): the text names the account (`Compte Gmail : ...`, from the address the run signs in
  with) and, when S1 holds sent mail by the model's `SENT` bit, says so under the summary; a yes that arrives less than
  `MIN_DISPLAY` (1 s, `confirm.rs:L52`) after the window was presented is a refusal; every window that was shown and
  did not end in a real yes starts `COOLDOWN` (3 s, L55), during which requests are refused without a window.
  Since round 26 (`15b6594`, S7-11) the cool-down is one for the whole process (`Gate` L513, `cooling_down` L546,
  `try_open` L551, `confirmed` L561) and starts when the window really closes (`OpenGuard::drop` L576, in the dialog
  thread), also after an abort by the engine, a timeout or a window that could not be shown; a real yes clears it.
- One window at a time: an `AtomicBool` slot is taken before the window is built and freed by `OpenGuard`, which
  lives in the dialog thread; a window left open after a timeout or a cancel keeps the slot, so later requests are
  refused without a window until it is closed. Each request has its own channel, so a click on an old window cannot
  answer a newer request.
- The text is a pure function of `ConfirmFacts` (`render_text`): the count and size of S1, the label, the period, up to
  three sample rows, the exclusions, what this run found gone or protected, a resumed-batch line, then a fixed line
  saying the mail goes to Gmail's Trash for 30 days. Every database string loses NUL, control and invisible
  characters (`is_invisible_or_control`, so U+2028, U+2029, U+0085, CR, LF and bidi controls go; `rfd`'s GTK 3 backend
  would panic on a NUL) and is clipped (label 80 characters, party 60, after the engine's own clip to 80);
  placeholders are substituted in one pass, so a label holding `{count}` stays literal.
- Probes (round 24, through `render_text` in a scratch copy, no window): NUL, U+0085, U+2028/U+2029, CR, 10,000
  combining marks, 200 U+FDFD, NBSP and ideographic-space padding, Hebrew, `&`, HTML and `%s` / `%n` labels: always the
  same number of lines, the selection line at most 96 characters; a label of invisible characters only drops the
  line. The shell suites `confirm` (12 tests) and the unit tests of `confirm.rs` pass.
**Rationale** The user's rule 2 asks for an explicit confirmation that shows what will move. A page that runs script
could call the three commands at will (round 23, S7-4); a window outside the webview, answered only by a click on
its second button, is the boundary.
**Limitations**
- Fails closed: every outcome but the one click is a refusal, nothing is written and the batch stays a `Draft`.
- (resolved, round 25, S7-9) The account and the sent mail of the batch are named.
- (resolved, round 25 and round 26, S7-10, S7-11) A refusal, a timeout, an abort or an unshown window holds back every
  account for 3 s after the window closes; a yes under 1 s is a refusal.
- (accepted) The cool-down is 3 s: a page can still bring the window back every 3 s, with Cancel as the default.
- (accepted) The minimum display time runs from when the window was requested from the main thread, not from when it
  is drawn: a main thread that is slow to build the dialog shortens it (fails open by that delay).
- (accepted, S7-8) The sent warning relies on the local `SENT` bit; a writer of the database can remove it.
- (accepted by the user, S7-8) The label, the sample, the period and the size come from local rows; the count and the
  UIDs are Gmail-checked. A writer of the database controls what the window says about them.
- (accepted) A right-to-left label reorders its own line only (bidi isolates are invisible characters and are
  removed): probe `אב » 3 000 messages` renders a fake closing guillemet inside the selection line; the summary
  line with the real count is separate. Stacks of combining marks are not limited (79 on one letter fit in the clip);
  how the dialog draws them was not checked.
- (unverified) The window was shown by the orchestrator on Windows only (example binary). Linux GTK 3: `rfd`'s
  asynchronous GTK dialog maps its responses to `Ok`, `Cancel`, `Yes`, `No` and never to `Custom`, so **no move can be
  confirmed on Linux** (fails closed; the developer plans a fix in step 8); an unexpected GTK response hits
  `unreachable!()` in a GTK callback, which would abort the process (nothing moves). macOS: not built.
- (accepted) A window orphaned by a cancel or the timeout stays on screen until closed; its click goes nowhere, and
  every move is refused meanwhile.
- (accepted) The confirmation is the click, not the reading: software running as the user can click the window
  (outside the threat model).

### Step 7: the confirmer seam, one frozen list and the second verification (D20, D21, I44, I45)
**Location** `crates/engine/src/trash/confirm.rs` (`MoveConfirmer` L85, `CliConfirm` L98, `ask` L122, `facts`,
`ScriptedConfirmer` under `feature = "fake-endpoints"` L200), `crates/engine/src/trash/run.rs` (`stage` L211, the
one read of the items L239, `digest_of` L319, `body` L400: S1, the question L460, S2 L478, `commit` L546, the move of S2
L494), `crates/engine/src/trash/decide.rs`, `crates/cli/src/cmd/trash.rs` (`CliConfirm`,
`allow_unprotected_starred: true`), `scripts/check_network_surface.py` (check 8: `confirmer_findings` L566,
`check_cli_graph_has_no_rfd` L700)
**Language** Rust 1.99, Python 3
**Description**
- `trash_apply` takes a `MoveConfirmer` (no default). A real run reads the batch items once, digests them, verifies
  them on the read-only connection (S1), builds `ConfirmFacts` from S1 and the digest-bound record, and asks. The
  question runs in its own task, bounded by `confirm_timeout` (600 s) and raced with the cancel token: a panic, the
  timeout, a cancel or `Declined` stops the run (`summary.trash.state: declined`, phase `stopped`), with no write
  connection ever opened. A dry run never asks; an empty S1 commits the classes without asking and moves nothing.
- After a yes, the same verification runs over S1 only (the read connection is renewed after a long wait), the
  database digest is recomputed inside the commit transaction and compared with the in-memory one, and only then does
  the batch leave `Draft`; the authorization is built from S2's verified items, a subset of S1.
- Who can confirm: `NativeConfirmer` in the shell, `CliConfirm` (always yes, after `--confirm` and, against Google,
  `--real-account`) in the CLI, `ScriptedConfirmer` in tests only. Check 8 fails when `MoveConfirmer` is implemented or
  aliased outside the two confirm files, when `CliConfirm` is named outside the engine seam and the CLI command, when
  an item naming `ScriptedConfirmer` lacks the `fake-endpoints` gate, when `rfd` is named outside the shell's
  `confirm.rs`, its examples and the two manifests, when the release graph of `whosmailing-cli` holds `rfd`, and on any
  `.plugin(` or `tauri_plugin_` in the shell.
- Probes (round 24, engine with the fake Gmail): a star, a draft and a deletion made while the scripted window waited
  were left out (23 shown, 20 moved, exactly S1 and S2); 20 rows planted when `itemsTotal` was published moved 20 of 20
  on `faebb74` and 0 on `40a1b57` (`planChanged`); `CliConfirm` is not named anywhere in `app/src-tauri/src`.
**Rationale** The engine, not the caller, decides what the confirmer is shown, and a yes can only shrink what moves.
**Limitations**
- Fails closed: anything but `Confirmed` within the bound moves nothing.
- (accepted) Gmail can change between S2 and each slice; a long batch is not re-verified per slice.
- (accepted, S7-6 class) Check 8 matches spellings: run on each form, a trait alias through `type X = dyn
  MoveConfirmer`, a re-export, an `impl` produced by a macro and a glob import are not flagged; a new Tauri command is
  caught by the capability tests instead. `CliConfirm` is a public type compiled into the shell's graph; only check 8
  and review keep it out of the shell's sources.
- (accepted) `confirm_timeout` is an `ApplyOptions` field; the shell passes the default (10 minutes).

### Step 8: WebView2 kept off the network (I47)
**Location** `app/src-tauri/src/lockdown.rs:L32` (`WEBVIEW2_BROWSER_ARGS`), `L45` (`apply_browser_args`),
`create_main_window`, `app/src-tauri/tests/lockdown_browser.rs`, `scripts/smoke_dist.py:L247` (`netlog_problems`)
**Language** Rust 1.99 (Tauri 2.13, wry 0.58.2), Python 3
**Description**
- The one window is built with `--disable-background-networking`, `--disable-component-update`,
  `--disable-domain-reliability`, `--no-pings`, `--no-proxy-server` and
  `--host-resolver-rules="MAP * ~NOTFOUND"` with `localhost`, `*.localhost` and `127.0.0.1` excluded. The string
  replaces wry's defaults, so it repeats the one wry sets here (`--disable-features=...`, checked in wry's source).
- A source scan fails when a webview of the shell is built without `apply_browser_args`.
- `smoke_dist.py` runs the packaged app for 180 s in a profile of its own and fails when Chromium's network log names a
  host other than the local ones, is missing or is truncated.
- Probe (round 27, headless Edge 159 with these arguments and the release CSP, servers on `127.0.0.1` and
  `127.0.0.2`): the resolver rule **also covers IP literals**. Without the CSP, `fetch`, an image and `preconnect` to
  `http://127.0.0.2` arrive when that address is excluded from the rule and do not arrive under the shipped rule. The
  CSP alone stops `fetch` and the image, but not `preconnect`.
**Rationale** The page needs no host: sign-in uses the system browser, IMAP and OAuth run in Rust.
**Limitations**
- Fails **open**: a flag that a later WebView2 ignores fails silently. The resolver rule is the backstop for names and for
  TCP to IP literals. The page has no way to change the arguments. The local user can, with
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` or an Edge policy.
- (fixed in round 29, S8-3) WebRTC ignores both the CSP and the resolver rule (round-27 probe: STUN packets reached a UDP
  port of `127.0.0.2`). Since `b3c01dc` the arguments carry `--webrtc-ip-handling-policy=disable_non_proxied_udp`; the
  runtime holds that switch in its table that maps switches to prefs, next to `webrtc.ip_handling_policy`. Coordinator's
  measurement (`examples/webrtc_probe.rs`, loopback TURN server on `127.0.0.2`, three runs): 10 datagrams without the
  switch, 0 with the shipped arguments. Fails **open** like every switch: a later WebView2 that drops it would not say so.
- (residual) WebView2 tests IPv6 reachability by connecting a UDP socket to a fixed Microsoft address. A `connect` on UDP
  sends no packet (it only picks a route), so nothing leaves the machine even on a network with an IPv6 route, where the
  connect succeeds. On the coordinator's machine the connect failed (net error -109) and no `BYTES_SENT` event followed.
  `smoke_dist.py` reports it as a note, and only when no byte was sent on that socket or any socket linked to it.
- (residual) The smoke test's UDP rule trusts the log: a send that Chromium did not log as `..._BYTES_SENT` on that
  socket, or on one linked to it through `source_dependency`, would pass as a probe. The event names are those of the
  runtime (`UDP_BYTES_SENT`, `SOCKET_BYTES_SENT`, `UDP_CONNECT` are in its `msedge.dll`), but no run checked that a real
  UDP send shows up in the log (the WebRTC probe counted datagrams at the receiver, not in the log). Sends from other
  processes (crash handler, Windows) are not in this log, and `netstat` shows no UDP peer. Running the probe's control
  variant with `--log-net-log` would close this.
- (accepted) `lockdown::probe_window` is a public function of the shell library that builds a window on any URL with any
  arguments, and with no navigation handler. Only `examples/webrtc_probe.rs` calls it. The page cannot reach it (no
  command), a window labelled `probe` has no capability (`capabilities/default.json` names `main` only), and a source
  test counts exactly two callers of `apply_browser_args_with`. A later Rust caller is the only risk; review keeps it
  out.
- (accepted residual, S8-2) Crash reports go through another process (`crashpad-handler`), which these arguments do not
  stop. Measured by the coordinator on WebView2 159.0.4402.72: the handler starts with no `--url` upload address, and
  `--disable-breakpad` and `--disable-crash-reporter` change nothing (the second switch is not in the runtime at all).
  `IsCustomCrashReportingEnabled` stays unset because wry gives no hook; setting it would mean `unsafe` COM code. An
  upload is not disproven, and Windows Error Reporting is outside all of this.
- (fixed in round 28, S8-4) `smoke_dist.py` now also reads `address` and `address_list` and counts bytes per source. The
  event names it relies on (`UDP_CONNECT`, `UDP_BYTES_SENT`, `SOCKET_BYTES_SENT`) are present in the runtime's
  `msedge.dll`. A UDP socket that connected and sent no byte is only a note.
- What the user loses: component updates carry Chromium's certificate revocation lists. The page loads nothing over
  TLS and Rust's TLS never used them, so nothing in WhosMailing depended on them. SmartScreen was already off (wry's
  default). The WebView2 runtime itself is still updated by Edge's updater, outside the app.
- The coordinator's 180 s net logs of the packaged app, from the archive and installed (WebView2 159.0.4402.72), name only
  the app's own origins, plus the IPv6 probe above. The auditor did not run them. A profile made by an older build is
  reused as it is.
- Windows only. WebKitGTK and WKWebView were never observed: whether they contact anyone is unknown.

### Step 8: no trash move from a desktop whose window was never seen (D5, I49)
**Location** `app/src-tauri/src/confirm.rs:L48` (`NATIVE_CONFIRM_VERIFIED_PLATFORMS`), `CURRENT_PLATFORM`,
`app/src-tauri/src/trash.rs:L111` (`plan_on`), `L128` (`apply_on`), `app/src-tauri/src/commands.rs`,
`app/src/components/Trash/ConfirmDialog.tsx`
**Language** Rust 1.99, TypeScript
**Description** A request with a confirm code on a platform other than `windows` is refused (`trashRefused`,
`unsupportedPlatform`) before the engine is called: no confirmer, no connection, no read. The platform is a constant of
the build, with no variable or feature to change it, and both commands pass it. The plan carries `nativeConfirm: false`
and the dialog disables its button. The Linux variant that would accept `Ok` is under `cfg(any())`, so never compiled.
**Rationale** A window nobody has seen could make Enter mean yes.
**Limitations**
- Fails closed: an unknown platform is refused, whatever the page sends.
- The list is a claim made by a person: nothing proves that the window was seen. `apply` and `plan` without a platform
  stay public functions of the shell crate; only the two commands' use of the gated ones protects the page's path.
- The CLI is not gated: `--confirm` is its confirmation on every system.

### Step 8: `trash plan` under `<db>.lock` (P5)
**Location** `crates/engine/src/trash/api.rs:L236`
**Language** Rust 1.99
**Description** The plan takes the database lock without waiting and holds it until the Draft is written. A run of another
process gives `busy`; a run of the same process gives `scanBusy`, as before.
**Rationale** A plan could cancel the Draft that another process was asking the user to confirm.
**Limitations**
- Fails closed: no lock, no plan. A window left open blocks plans for up to 10 minutes.
- (accepted) As for a scan, the lock comes before the database is opened, so a wrong `--db` path in an existing folder
  leaves an empty `<path>.lock`. `discard` and `status` take no lock.

### Step 8: import of the OAuth client file (P8)
**Location** `crates/auth/src/client.rs:L263` (`import_client_file`), `crates/cli/src/cmd/auth/mod.rs:L117`
(`import_client`)
**Language** Rust 1.99
**Description**
- The source is read from one opened handle that must be a regular file, at most 64 KiB (counted again while reading).
  Only an `installed` client is accepted; id and secret are 1 to 256 visible ASCII characters. Only those two values are
  written, so `auth_uri` and `token_uri` of the download are dropped.
- The result goes to `oauth-client.json.tmp-<pid>`, opened with `create_new` (a planted link or file is never followed),
  then renamed over the destination. A destination that is a link or a folder is refused. Unix: folder `0700` when
  created, file `0600`. Errors are fixed texts, and only the end of the client id is printed.
**Rationale** The user no longer copies a secret by hand, and a failed import leaves the old file.
**Limitations**
- Fails closed: nothing is written for a refused file.
- Windows sets no permission itself: the file inherits those of `%APPDATA%`. On the audited machine these are the user,
  the system and administrators (plus one app-capability entry). Another folder given with the hidden `--config-dir`
  has its own.
- A crash between the write and the rename leaves the secret in the temporary file. A failed import deletes the file at
  that name even when it did not create it (a link is removed, not its target).
- On Unix a pipe given as the source blocks the command until someone writes to it.
- The downloaded original still holds the secret; since `68878f2` the message says so and asks the user to delete it.

### Step 8: packaging, installer and release scripts (D2, D11, D12, I48, I50, I52, I57)
**Location** `app/src-tauri/tauri.conf.json` (`bundle`), `scripts/dist.py`, `scripts/smoke_dist.py`,
`scripts/gen_notices.py`, `crates/cli/build.rs`, `Makefile:L133` (`clean`), `L149` (`clean-bench`), `scripts/tests/`
**Language** JSON, Python 3 (standard library), Rust 1.99, Make
**Description**
- Installer: NSIS for the current user, no administrator rights, no updater, no WebView2 download
  (`webviewInstallMode: skip`), no custom hook. Seven text files (five before round 37) are added by a build-time override; the versioned
  configuration has no `resources` (check 9). The generated script was read: the uninstaller deletes a closed list of
  files and removes its folder only when empty; the database, `oauth-client.json` and the keyring entry are elsewhere
  and never touched.
- `dist.py` refuses a non-empty output folder and deletes nothing. The repository address comes from the environment
  only and is validated in the script and in `build.rs`; a refusal names the rule, not the value.
- `smoke_dist.py` works in a temporary folder, with the web view profile pinned there, and stops only the process it
  started.
- `make clean` refuses, with no override, while a file whose name matches `real*.db*` in any case exists at any depth of
  `target/` or of `$CARGO_TARGET_DIR`. A search that fails (an unreadable folder, Windows' own `find` first on the
  `PATH`) also refuses. `clean-bench` keeps `real*` names in any case and every `bench-*` folder that holds one.
  `TARGET_DIR` is ignored when it comes from the environment, also under `make -e`. Ten cases checked in a scratch copy
  (round 28), all as described. A junction named `bench-j` is removed without touching what it points to.
- `dist.py` builds in `target/dist-build` with `--remap-path-prefix` for the home folder, the cargo home, the toolchain and
  the repository, `/PDBALTPATH:%_PDB%`, and `/d1trimfile` or `-ffile-prefix-map` for C code. At the end it scans every
  file of `dist/` and every archive member: for the home folder and the user name (UTF-8 and UTF-16LE, both slashes;
  only counts are printed), then for secrets (check 9 (c)). Either finding fails the run. The value of `--config`, which
  can hold a signing command, is never printed.
- `smoke_dist.py --installer` refuses to start when WhosMailing is registered (HKCU or HKLM). It deletes only registry
  keys whose value names its own temporary folder, and only a profile folder that holds nothing but its own marker. It
  runs the ticked uninstall only when neither web view profile folder exists in the real profile.
**Rationale** Packaging must not add a destination, a power or a way to lose data.
**Limitations**
- The guards look at names: a real database named otherwise (`mailbox.sqlite`) is not protected; `make clean` fails closed
  on a search error. `dist.py` fails closed.
- (fixed in round 29, S8-12) The needles now cover the 8.3 short form, percent-encoded paths and case variants, and the
  name after a users folder. One `tauri build` makes both the installer and the archive's executable; the archive's copy
  must equal the build folder's (only the 3-letter bundle-type mark may differ). The installed files are scanned by
  `smoke_dist.py --installer`, which reads the installer's compressed payload after it is unpacked.
- (fixed in round 29, S8-13) The installer check also refuses when a `WhosMailing.lnk` exists on the Desktop or in the
  Start Menu (known folders, so a redirection to OneDrive is followed). It removes only the shortcuts that it made.
- `clean` also refuses for any top-level `target/real*` entry, folders included. `clean-bench` refuses a `TARGET_DIR` that
  resolves to the repository root or one of its parents.
- Nothing is signed: `SHA256SUMS` proves integrity, not origin.
- The coordinator measured 0 builder paths or user names in the zip, the source archive, the build-folder executables and
  the installed files of the rebuilt packages; the auditor checked only the remapped CLI. The source archive is made from the tag `v<version>` when it exists;
  since `205e68f` the build stops when that tag is not the current commit (S10-7).

### Step 8: CI and check 9 (I47, I54, I55, I56)
**Location** `.github/workflows/ci.yml`, `scripts/check_network_surface.py` (check 9)
**Language** YAML, Python 3
**Description**
- The workflow has `contents: read` only, no secret, no pull-request or timed trigger, actions of GitHub pinned by
  commit, `persist-credentials: false`, a time limit per job and three days of retention.
- Check 9 refuses a known updater or telemetry crate in the release graphs, an updater, `resources` or `externalBin` in
  `tauri.conf.json`, a destination other than the literals of `endpoints.rs` (six since step 9, one of them
  browser-only), a realistic Google secret in `dist/`, a workflow
  that breaks the rules above, and the address of the `origin` remote or its account name in a versioned file.
- The members of `whosmailing-<ver>-source.tar.gz` follow the rules of the tree: the scanner itself is skipped and the fake
  and the sentinel test may hold token prefixes. A client secret elsewhere, a member outside the expected folder and
  every other archive stay strict (self-tests).
**Rationale** A CI run sees code, never data, and has nothing worth stealing.
**Limitations**
- Fails closed on what it recognizes; it is a text scan: since round 28 every `secrets` inside a `${{ }}` is refused, but a
  job-level `secrets: inherit` is not (no secret exists to pass). The crate list is closed: an
  unknown telemetry crate is not caught. Check 9 could not see the WebView2 traffic, which is in no source file.
- The compressed content of the installer is not read. Since round 28 `dist.py` scans `dist/` at the end of a build (S8-5).
- `npm@12` and the apt packages are not pinned. The `.deb` that CI builds does not go through `dist.py`, so it lacks the
  notices of I48: it is a test artifact, not a release.

### Step 9: the app password and its local filter (D2, D11, I62)
**Location** `crates/auth/src/app_password.rs:L29` (`is_ignored`), `L67` (`parse`), `L88` (the copy of a valid value),
`app/src-tauri/src/accounts.rs:L490` (`login_app_password`), `crates/cli/src/cmd/auth/mod.rs:L332` (`login`),
`crates/engine/src/login_password.rs:L43` (`start`), `app/src/components/Accounts/AppPassword/AppPasswordForm.tsx`
(`looksLikeAppPassword`, `submit`)
**Language** Rust 1.99, TypeScript 6
**Description**
- `AppPassword::parse` refuses a text over 256 bytes before it walks it. Since round 33 (spec 09 D2 amended) it ignores
  every Unicode white space (`char::is_whitespace`) and 17 invisible characters (U+200B to U+200F, U+2060, U+FEFF,
  U+00AD, U+202A to U+202E, U+2066 to U+2069), and accepts exactly 16 characters `a` to `z`. A first pass counts and
  checks without copying anything. Only a valid value is copied, into a buffer of exactly 16 bytes that a `Secret`
  owns at once. The page's check uses the same set and cap. Errors are a closed enum of static texts that never hold
  the input.
  `AppPassword` has a redacted `Debug` and no `Clone`, `Display`, `Serialize` or `Eq`.
- Order at each entry point: the shell checks the address length, then parses the password, and only then reaches the
  engine. The CLI reads and parses the password before it opens the engine or the database. The engine accepts only an
  `AppPassword`. A wrong shape is `appPasswordFormat` (CLI exit 2), with nothing sent, stored or written. The page runs
  the same check first, for a quick answer only.
- A value that passes is sent to Gmail once. If Gmail refuses it (`appPasswordRejected`, exit 6), nothing is stored:
  the keyring write and the account row come after the mailbox check.
- Verified (round 32): `mailscan-auth --lib` (74 passed), `mailscan-engine --test app_password` (24),
  `mailscan-cli --test app_password_cli` (6) and `--test auth_leaks` (9, with a sentinel password). Round 33: the
  `app_password` unit tests of `mailscan-auth` (10), `mailscan-engine --test app_password` (30) and `--test qa_step9`
  (21), `app_password_cli` (6) and `auth_leaks` (9).
**Rationale** A user who pastes their real Google password must be stopped before it leaves the machine or is kept.
**Limitations**
- Fails closed on the shape. A real Google password that is 16 lowercase letters once the ignored characters are
  removed (four four-letter words separated by spaces, for example) passes. It is sent to Gmail once and, if Gmail
  accepts it, stored in the keyring. The round-33 set adds only characters that a password field hardly ever holds
  (other white space, zero-width and direction characters), and none of them reaches the wire.
- (fixed in round 33, S9-1) A refused input is no longer copied. The caller's own buffer is the only copy, and its
  limits are the R1 and R3 residuals of the IPC and CLI sections.

### Step 9: `AUTHENTICATE PLAIN` and a guard bound to the mechanism (D1, D18, I60, I61, I76)
**Location** `crates/imap/src/connect.rs:L154` (`handshake`), `crates/imap/src/plain.rs:L31` (`response`), `L69`
(`PlainAuthenticator`), `crates/imap/src/wire.rs:L120` (`WriteGuard::new`), `L238` (the mechanism check),
`crates/imap/src/command.rs:L109`, `crates/imap/src/trash/command.rs`, `crates/imap/clippy.toml`,
`scripts/check_network_surface.py:L1241` (check 10)
**Language** Rust 1.99 (async-imap 0.12), Python 3
**Description**
- The handshake reads the greeting and the pre-authentication `CAPABILITY`. It sends PLAIN only when that list holds
  the exact token `AUTH=PLAIN`: `AUTH=PLAINX` or a bare `PLAIN` give `MissingCapability`, with nothing built and
  nothing sent. The response `\0<user>\0<password>` is built only after that check, in a zeroized buffer. A NUL, a
  control character, a space or a non-ASCII byte in either field is refused, and the total is capped at 512 bytes.
- The continuation form: `<tag> AUTHENTICATE PLAIN` with no initial response, then one base64 line after the server's
  `+`. A second challenge gets an empty line, never the password again. A tagged `NO` or `BAD` is `AuthRejected`, and
  its text (Gmail's `[ALERT]`) is never read.
- `WriteGuard` is built with the mechanism of the credentials. An `AUTHENTICATE` line of the other mechanism, a second
  `AUTHENTICATE`, `LOGIN`, and any other shape of `AUTHENTICATE` are refused and poison the stream. The same rule holds
  under `Policy::TrashMove`, whose grammar otherwise is unchanged.
- `Client::login` stays banned by clippy. Check 10 allows the variant `AuthenticatePlain` and the literal `"PLAIN"` only
  in four files of `crates/imap/src/` and in `trash/command.rs`, and a literal that starts with `LOGIN` only in
  `command.rs` and `wire.rs`.
- Verified (round 32): `mailscan-imap --lib` (292 passed: handshake against a scripted server, unannounced mechanism,
  refusal with and without `[ALERT]`, two challenges, a 300,000-byte challenge, field injection, guard binding for both
  policies); `mailscan-fake-imap --test app_password` (22); `make check-net` self-test (79 passed).
**Rationale** A password must never travel in a command line, to a server that did not ask for it, or on a connection
opened for a token.
**Limitations**
- Fails closed: any deviation refuses the line or the connection.
- (accepted, R3) The base64 line that `async-imap` builds, the line buffers of the guard and the TLS records hold the
  password and are not wiped, as for the XOAUTH2 line (see "Step 3: `Secret` and token-free errors").
- Check 10 is a review aid: `concat!("PL", "AIN")` and a lowercase `"plain"` pass it (probe, round 32). The guard
  accepts `plain` in any case, so the guard is the protection, not the check.
- Unverified on Gmail (U2): the empty authorization identity and the continuation form with a real app password.

### Step 9: the app-password keyring entry and the method mark (D3, D4, D6, D12, I64, I65, I67, I69)
**Location** `crates/auth/src/keyring_store.rs:L47` (`Slot::accepts`), `L87` (`for_app_passwords`),
`crates/engine/src/accounts.rs:L68` (`MethodMark::parse`), `L218` (`refuse_while_running`), `L244` (`record_account`),
`crates/engine/src/login_password.rs:L78` (`run`), `L133`, `crates/engine/src/login.rs:L419` (the switch back to OAuth),
`crates/engine/src/logout.rs:L24`, `crates/engine/src/credentials.rs:L348` (`remove_oauth_credential`), `L374`
(`delete_app_password`), `crates/bridge/src/account.rs:L219` (`ReplacedAccess`), `crates/cli/src/cmd/auth/mod.rs:L396`
(`replaced_note`), `app/src/components/Accounts/LoginProgress.tsx:L84`
**Language** Rust 1.99 (keyring 3.6.3)
**Description**
- Same service `WhosMailing`, user `apppassword:<lowercase email>`. The slot stores and hands out a value only if it is
  visible ASCII and still parses as an `AppPassword`. A foreign value is `BadValue`: the account shows `missing`, and
  nothing is sent.
- The method mark `account.<id>.auth` is `oauth`, `apppassword` or absent (absent means `oauth`). Any other value is
  `Unknown`: credentials `missing`, no connection. The PLAIN user and the keyring user both come from the one
  `AccountEmail`, so one address's password cannot be sent as another's. A token is never sent through PLAIN, and an
  app password never through XOAUTH2.
- Login order: check the mailbox with the new value, check again that no run holds the account, write the keyring
  entry, then the marks. A failed row deletes an entry that was new. A method switch is refused (`scanBusy`) while a run
  of this process holds the account. After the marks are written, the old credential is removed: the OAuth grant is
  revoked best effort (10 s) and its entry deleted, or the old app password entry is deleted.
- Since round 33 the login status of a switch carries `replaced`: the old method, `removedHere` (`false` only when the
  deletion failed, since round 34; an absent entry counts as removed) and `revokedAtGoogle` (`true` only when Google
  answered revoked or already invalid; `false` offline, after
  the 10 s budget, with no OAuth client or no stored token). The page shows `revokeOldFailed` when an old Google grant
  was not confirmed revoked. After a switch away from an app password it always says the old code still works at
  Google, and offers the button to Google's page. Since round 34, when the old entry could not be deleted, the page
  names it: on Windows the Credential Manager entry of WhosMailing whose name starts with `google:` or `apppassword:`
  and ends with `.WhosMailing` (keyring 3.6.3 builds the target as `<user>.<service>`). The CLI prints the same notes on
  stderr, in both output modes.
- Since round 33 logout deletes both entries of the address (`google:` and `apppassword:`), whatever the mark says. It
  revokes the OAuth grant when a refresh token is stored and an OAuth client exists, and answers `revoked: true` only
  when Google confirmed. A failure on one store does not stop the other. The CLI and the page say where to remove an app
  password at Google.
- Verified (round 32): `mailscan-engine --test app_password` (24 passed: every rollback point, both switches, a switch
  refused during a run, a foreign keyring value, an unknown mark). Round 33: 30 passed, `qa_step9` 21, the CLI's
  `replaced_note` unit test.
**Rationale** One credential per account, written only after it worked, and a crafted entry or mark sends nothing.
**Limitations**
- Fails closed on a foreign value or an unknown mark.
- (fixed in round 33, S9-2, S9-3) The user is told what is left of the old access. A grant that Google did not confirm
  revoked can still be live: the user removes it at Google. A leftover local entry is removed by the next logout.
- (fixed in round 34, S9-7) `removedHere` is `false` only when the keyring deletion returned an error. A missing entry
  is `Ok(false)` from `delete`, which now counts as removed.
- (accepted, deviation 3) The marks are separate writes, not one transaction. A failure between them leaves an
  invisible account row, which the next login completes. A kill between the keyring write and the marks of a new
  account leaves an entry with no visible account, which no command of the app can delete. For an existing account
  the next logout now deletes it.
- The run check is per process: a CLI login can switch the method while the desktop app scans the same account. The
  scan then ends with an authentication error. Nothing is sent with the wrong credential.
- Keyring entries belong to an address, not to a database. Logging out an account that a hostile or foreign database
  lists under the user's address deletes the user's entries of that address and revokes their grant. This was already
  true of the refresh token; since round 33 it is true of the app password too. It needs the user's click on that
  account.
- (accepted) On Windows, keyring 3.6.3 writes with `CRED_PERSIST_ENTERPRISE`: the entry follows a domain roaming
  profile, and any process of the same user can read it. The same is true for the refresh token. An app password is
  the stronger credential (no scope, no expiry).

### Step 9: one credential seam and the refusal gate (D5, D13, D17, I66, I68)
**Location** `crates/engine/src/credentials.rs:L209` (`acquire`), `L242` (`refused`), `L259` (`authenticate`), `L391`
(`pass_gate`), `crates/engine/src/folders.rs:L54`, `crates/engine/src/scan/worker.rs`, `crates/engine/src/sync/conn.rs`,
`crates/engine/src/trash/{mover,conn}.rs`, `crates/engine/src/status.rs`,
`crates/engine/tests/credential_seam_scan.rs`
**Language** Rust 1.99 (tokio 1.54)
**Description**
- Every connection of every operation gets its credentials from `Shared::acquire`. Folders, the scan and its workers,
  the sync, the attachments pass, the trash move's read and write connections and `auth status --check` all go through
  it. A source scan keeps any other file from reading a credential store, building `ImapCredentials` or calling
  `invalidate`.
- Per account and process, the gate is `Unknown`, `Good` or `Rejected`. While it is `Unknown`, connections authenticate
  one at a time. The first success makes it `Good`. A refusal makes it `Rejected`, and every later connect then fails
  with `appPasswordRejected` without a packet. An OAuth refusal still invalidates the token and retries once. A login
  that saved a new password resets the gate.
- `EngineConfig.resolve_client` (round 33) decides whether a missing OAuth client is looked for in the environment and
  the config file. It is `true` in `EngineConfig::production`, and `false` only in `EngineConfig::fake`, which is
  compiled only with `fake-endpoints`. No other constructor exists outside tests. With `false`, the OAuth path answers
  `authNotConfigured`, and the app-password path never needs a client.
- `auth status --check` for an app-password account makes one IMAP authentication and never calls Google's token
  endpoint. `auth status` without `--check` and `account_list` read the keyring only.
- Verified (round 32): `six_connections_with_a_wrong_stored_password_make_one_attempt`, revocation in the middle of a
  scan, a sync, an attachments pass and a trash move run (`mailscan-engine --test app_password` 24 passed,
  `--test trash app_password` 2, `--test credential_seam_scan` 6, the gate's unit tests 4).
**Rationale** Repeated failed attempts can lock a Google account, so a refused password is tried once per process.
**Limitations**
- Fails closed inside a process. The gate lives in memory only (D13). Every CLI command and every start of the app can
  make one more failed attempt with a revoked password, so a scheduled `whosmailing sync` adds one failed attempt per run.
  Gmail's thresholds are unverified (U5).
- Once the gate is `Good`, connections that reconnect at the same time each make an attempt: up to the 10 scan
  connections after a revocation.
- An exchange that times out after the password was sent counts as an attempt at Google, but not in the gate, which
  stays `Unknown`. The next connection tries again.
- Each login (a click on "Ajouter le compte", or one `auth login`) makes one attempt with the value typed. Nothing limits
  repeated logins, but the field is emptied each time, so every attempt needs a new paste.
- `refused` decides "app password" by the presence of a gate, not by the credentials that were used. If a new login
  removes the gate while a connection is in flight, that connection is retried once, with the newly saved value.

### Step 9: the password across the desktop IPC, and Google's page (D7, D8, D19, I63, I70, I71, I72)
**Location** `app/src-tauri/src/accounts.rs:L390` (`PasswordArg`), `L489` (`login_app_password`), `L522`
(`open_app_password_page_at`), `app/src-tauri/src/commands.rs`, `app/src-tauri/capabilities/default.json`,
`app/src-tauri/tests/capabilities.rs` (`no_command_takes_a_path_a_url_or_a_token`), `crates/auth/src/browser.rs:L30`,
`crates/net/src/endpoints.rs:L23`, `app/src/components/Accounts/AppPassword/AppPasswordForm.tsx`,
`app/src-tauri/src/lockdown.rs:L86` (`general_autofill_enabled(false)`)
**Language** Rust 1.99 (Tauri 2.13, wry 0.58.2), TypeScript 6 / React 19
**Description**
- One command, `account_login_app_password(email, password)`, carries the secret, once. Its `password` argument is
  `PasswordArg`. The visitor moves a string into a `Secret` as it is read. Any other JSON type gets a static error
  instead of serde's message, which would repeat the value. The answer is a `LoginStatus` with no secret.
- `account_open_app_password_page` takes no argument. It opens the constant URL after an exact check (https, no
  credentials, no query or fragment, same host, port and path). It answers `busy` within 2 s of the last call.
- Seventeen permissions (check 6 and `tests/capabilities.rs`). The capability test has one closed exception: for this
  one command, exactly `email: String` and `password: accounts::PasswordArg`.
- The page holds the value in an uncontrolled `type="password"` field with `autocomplete="off"` and `spellCheck`
  false. On submit it reads the value through a ref and empties the field before anything else. No store has a field
  for it. A second click finds the field empty, and a second start meets `authBusy`. The Tauri build has no `devtools`
  or `tracing` feature. wry 0.58.2 never touches WebView2's password autosave, whose documented default is off.
- Since round 33 (`d2a880d`) every web view is built with `general_autofill_enabled(false)`, through the same
  `apply_browser_args` that `tests/lockdown_browser.rs` checks for every builder. The field's `maxLength` and the
  page's check follow the engine's 256-byte cap.
- Verified (round 32): `mailscan-app --test capabilities --test accounts` (9 and 27 passed). Round 33: the same, and
  `lockdown_browser` (4).
**Rationale** The permission list stays an honest map of who can send a secret, and the page never names a URL.
**Limitations**
- (accepted, R1) JavaScript strings cannot be wiped. The typed value, the `password` argument and the serialized IPC
  body stay in the web view's memory until garbage collection.
- (accepted, R3) Tauri's request body and the `serde_json::Value` the argument is read from are not wiped either. Only
  the `Secret` is.
- Unverified (U8): that WebView2 shows no "save password" offer, and that Windows clipboard history (Win+V) or the cloud
  clipboard keep the pasted value. Password autosave stays at WebView2's default: turning it off explicitly needs
  `unsafe` COM code.
- (fixed in round 34, S9-8) The hint now says to press Windows + V, then "Effacer tout". Unverified: whether that
  also clears the copies the cloud clipboard has already synced to the user's other devices.
- While the address is empty the submit button is disabled and the typed value stays in the field until the dialog
  closes.
- Crash dumps of the web view (crashpad) or of the shell may hold the value (a recorded residual of step 8).

### Step 9: the CLI's password input (D16)
**Location** `crates/cli/src/cmd/auth/password_input.rs:L36` (`guard_arguments`), `L113` (`read_line`), `L141`
(`from_stdin`), `L155` (`from_prompt`), `crates/cli/src/main.rs:L32`, `crates/cli/src/args.rs`
**Language** Rust 1.99 (rpassword 7.5.5, rtoolbox 0.0.6)
**Description**
- No flag takes the password as a value, and no environment variable is read. `--app-password-stdin` reads one line of
  at most 256 bytes of content (the line break does not count since `be3084d`; an overlong line is still seen and
  refused, never cut to a valid length) and refuses a terminal on stdin. `--app-password-prompt` needs a terminal,
  and `rpassword` prompts
  without echo. The flags exclude each other and `--no-browser`.
- Before clap parses the command line, `main.rs` refuses any `--app-p...` flag other than the two, and any argument
  after `auth login` that parses as an app password. Since round 33 the guard skips the value of an option that takes
  one (read from clap's own definition: `--db`, `--email`, `--timeout` and the global ones), so a 16-letter database
  name passes. The message never repeats the value. Since `b7f5299` it is conditional, because ordinary words can also
  join into 16 letters (`purgatory discard`): if the user typed a code, it may be in the shell history and the process
  list, and must be deleted at Google and replaced; if not, the command is unknown.
- The line buffer is wiped on every error path. The text moves into a `Secret` without a copy.
- `rpassword` and `rtoolbox` are Apache-2.0, with no build script and no proc macro. They are pinned in `Cargo.lock` and
  used by `whosmailing-cli` only. `cargo deny --offline` (round 32): licenses, bans and sources ok, advisories ok against a
  database fetched the same day (the two known unmaintained warnings only).
**Rationale** A password in an argument or the environment is visible to other processes and kept in shell history.
**Limitations**
- (fixed in round 33, S9-5) The message now tells the user to delete the line from the history and to replace the code.
- (fixed in round 34, S9-6) The guard walks the arguments by scope: before the subcommand and after `auth login` it
  joins up to 16 neighbouring positionals (an option or a subcommand name breaks the run) and refuses any tail that
  parses as an app password. Probes (round 34, existing debug binary, fake value): the four groups after `auth login`
  are refused with the message and no echo.
- (fixed after round 34, S9-9, `16e447d`) Positionals between `auth` and its subcommand are checked too, and a
  subcommand name now joins the run before the walk moves on (it leaves the run only then), so `whosmailing auth <code>`,
  `auth abcd efgh ijkl mnop`, `auth abcdefgh login ijklmnop` and four groups ending in `scan` are refused. Checked by
  reading only (no build, no probe).
- (accepted) A code whose groups are themselves root subcommand names, split around the real command
  (`whosmailing abcd efgh scan sync`), is not refused: `scan` moves the walk into a command whose positionals are not
  checked, and clap echoes `sync`. Seven root subcommands have four letters; no `auth` subcommand has four. Fails open.
- A code given as the value of a known option (`--db <code>`, `--email <code>`) is not refused. `--email` fails as
  `invalidEmail` without echo; `--db` would name the database file after the code, and the path is printed.
- A real Google password written as a stray argument does not have the app-password shape. Clap may echo it in its
  usage error, on the user's own terminal.
- `echo <password> | whosmailing auth login --app-password-stdin` puts the password in shell history. A file or a
  password manager's pipe does not.
- (accepted, R3) The standard library's stdin buffer keeps the line. `rpassword` reads until Enter with no length
  bound, and returns a plain `String`, moved at once into a `Secret`.
- Unverified (U9): the prompt on the Windows console and in Git Bash; macOS and Linux never ran.

### Step 10: new storage names, and no path to the data of MailScan (spec 11 D3, D5, D6, I95, I101)
**Location** `crates/auth/src/keyring_store.rs` (`KEYRING_SERVICE`), `crates/auth/src/client.rs` (`DIRS_ORGANIZATION`,
`DIRS_APPLICATION`), `crates/store/src/db.rs:L22` (`default_path`), `app/src-tauri/tauri.conf.json` (`productName`,
`identifier`, `publisher`)
**Language** Rust 1.99, JSON
**Description**
- The keyring service, the data and config folders, the default database name, the web view folder and the installer's
  registry keys all have new names. There is no migration and no fallback: no code names the old ones, and `MAILSCAN_*`
  variables are ignored.
- Tests pin each name: the service, both folders, the database file, the identifier and the product name.
- An account row whose keyring entry does not exist, such as one in a database copied from 0.10.0, is shown as
  `missing`. Folders answer `authRevoked` and no authentication is sent (engine test on the fixture, fake Gmail).
- The generated NSIS script takes every folder, registry key and shortcut from `productName`, `publisher`, the
  executable name and the identifier. The ticked data box deletes `%APPDATA%` and `%LOCALAPPDATA%` of
  `local.whosmailing.desktop` only.
**Rationale** Two programs that share no entry, file or folder cannot damage each other's data.
**Limitations**
- Fails closed: no entry under the new name means no connection.
- What MailScan left stays on the disk until the user removes it: message metadata, `oauth-client.json` with its client
  secret, and its keyring entries. A refresh token or an app password left there still works at Google. The guide gives
  the steps; the app does not detect the leftovers.
- A path given by the user (`--db`, `WHOSMAILING_DB`) can still name the old database, and it is then used like any other.
- The NSIS part was read from the script generated for MailScan 0.10.0. No WhosMailing installer was built or run.

### Step 10: check 12, the former name cannot come back unnoticed (spec 11 I96, I98)
**Location** `scripts/check_network_surface.py` (check 12 and the test
`test_i98_the_names_the_checks_look_for_exist_in_the_project`)
**Language** Python 3 (standard library)
**Description**
- `mailscan` in any case fails `make check-net` in the text or the path of every tracked or not-ignored file. Exceptions,
  a closed list: the digest tag in two files (only the tag: other text on the line is judged), the compat test, the
  fixture, the script itself. Markdown, `docs/specs/` and `docs/bench/` are not judged.
- A self-test proves that the crates, the archive name and the variables that the other checks look for exist in the
  project, so a later rename cannot leave a check that matches nothing.
**Rationale** After a rename, a guard that still looks for the old name passes for ever. And code that cannot name the
old folders cannot touch them.
**Limitations**
- Fails closed when it judged no file. Otherwise it is a text search and fails open on a name that is not written in one
  piece (`concat!("Mail", "Scan")`, an escape, an HTML entity, `Mail Scan`), on the content of a binary file, on a
  git-ignored file, on anything in the compat test, and on a Markdown file, its name included. All were tried.
- Markdown is no code here (no source includes a Markdown file), so this hides at worst an outdated command in a guide.
- It is a guard against mistakes, not against a hostile commit. The tests that pin the storage names are the second line.

### Step 11: the window in the language of the page (spec 12 D7, I106, I112)
**Location** `crates/bridge/src/language.rs` (`UiLanguage`), `crates/bridge/src/trash.rs:L94` (`TrashApplyRequest.language`),
`app/src-tauri/src/confirm.rs` (`native_language`, `parse`, `render_text`, `answer_from`, `in_language`, `ask`), `app/src-tauri/src/commands.rs:L251`, `app/src-tauri/locale/{fr,en}.json`,
`app/src-tauri/tests/confirm.rs`
**Language** Rust 1.99, JSON
**Description**
- The language is a closed enum, required in the request. A missing, `null`, unknown or badly cased code fails the
  decoding, so the command never starts.
- `in_language` builds the confirmer of one run: the strings of that language over the one gate, presenter and time limits of
  the process. The label that means yes is taken from the text that was given to the window.
- The one `match` on the language (`native_language`, a block of strings, plural rule and installer name per language since
  round 38) is exhaustive. There is no fallback: a strings file that fails validation (missing key or
  plural form, missing placeholder, empty value, equal buttons) declines every move asked in that language.
- The engine does not read the language. It is not in the record, the digest or the confirm code.
- `confirm.rs` may take one thing from the bridge, by the exact line `use whosmailing_bridge::UiLanguage;`. The source scan
  removes that line once and refuses any other mention.
- Tried in round 37: a refused English window then a French request, and the reverse, with the real 3 s and 1 s; a request in
  one language while the window of the other is open or orphaned; every wrong label; 9 import variants (alias, group, glob,
  second import, repeated import, full path, crate alias, `extern crate`, request type through a shell module), all caught.
  Four mutations (one gate per language, a fixed French yes, no minimum display, a fallback to French) each fail a test.
  Round 38, after the regrouping: the same probes pass, and five mutations (French strings, plural rule or installer name in
  the English block, a fallback to French, a fixed French yes) each fail a test.
- Since round 38 the last line says that Gmail deletes for good what stays 30 days in its Trash, in both languages.
**Rationale** A user must be able to read the last question before mail moves, in the language of the screen that led to it.
**Limitations**
- Fails closed: an unreadable language, a bad code and any answer but the exact label move nothing.
- (accepted, spec 12 section 5) A page that runs hostile script can choose the language that the user reads less well.
  Cancel stays first and default.
- (unverified) No person has seen the English window. Windows stays on the verified list because the buttons and their
  mapping are the same code; the user looks at it once (spec 12 section 8).
- The import scan is a text search and fails open on a bridge type re-exported by the engine (`ScanStatus`) or by a shell
  module, and on code placed after a `/*` inside a string. All three were true before this change. None of these types
  reaches `render_text`, which takes the engine's facts only.

### Step 11: the language of the page (spec 12 D2 to D5, I102, I105, I107)
**Location** `app/src/locale/{registry,current,index,fr,en}.ts`, `app/src/state/stores/{language,prefs}.ts`,
`app/src/components/LanguageMenu/LanguageMenu.tsx:L30`, `app/src/App.tsx`, `app/src/main.tsx`
**Language** TypeScript 6, React 19
**Description**
- The stored choice and `navigator.languages[0]` count only when they are an own key of the registry (`isUiLanguage`), so
  `__proto__`, `constructor`, another case or another type is ignored. The rule is then the system's language, else English.
- `<html lang dir>` takes its values from the registry only. The dictionaries are part of the bundle: no request, no change
  of the CSP.
- A text is a React text node or attribute. No HTML sink exists in `app/src`, so markup in a translation or a parameter is
  shown as text. Addresses in sentences are still cut out and isolated (`Text dir="ltr"`) in both languages.
- A choice remounts the view tree. The app-password field is uncontrolled, so its value goes with the old field: the new
  one is empty and nothing was sent (probe over three changes, then a normal submit).
- The button is disabled while a trash move runs or its dialog is open, so the screen and the window agree.
**Rationale** The stored preference and the system's list are inputs; neither may choose anything but a listed language.
**Limitations**
- Fails closed on a bad value (it is ignored) and works without storage (the choice is then lost at the next start).
- `localStorage` holds the choice in clear: it says which language the user picked, nothing else.
- The disabled button is a convenience of the page, not a protection; the window's language is fixed by its own request.
- (fixed in round 38, S12-1) The source scan for the word `password` exempts the dictionary files only (`locale/<code>.ts`),
  not the code of `locale/`. It fails open inside a dictionary file.
- The count typed for a large move accepts plain digits, or groups of three separated by a space or by the separator of the
  current language, then compares exactly. Leading zeros pass (`012345`), the value being the same. Fails closed.

### Step 11: the sidebar's sync button (spec 05 D18)
**Location** `app/src/state/flow/syncTarget.ts` (`resolveSyncTarget`), `app/src/components/Sidebar/SyncButton.tsx`,
`app/src/state/stores/scan/store.ts` (`start`)
**Language** TypeScript 6, React 19
**Description**
- The button starts the same run as the account card (`scan_start`, an account id, mode `auto`), only when exactly one account
  is shown, the data is a database, the account is connected with a complete scan, its credentials are neither missing nor
  refused, and nothing runs. Otherwise it is disabled and says why.
- The displayed ids and the connected ids are row ids of the same database (the shell's), so an id cannot name another
  account. A start with `--db` shows one entry with id 0, which matches no account, so the button stays disabled.
**Rationale** A sync must act on what the user is looking at.
**Limitations**
- It is a guard of the page: a hostile page can call `scan_start` for any connected account, as before. The run is read-only.
  The engine refuses a demo database (`demoDatabase`) and a second run (`scanBusy`) by itself.
- Fails closed. After a `--db` start the reason shown ("no longer connected. Add it again") is wrong: the account is there.

### Step 11: two installer languages and seven text files (spec 12 D10, D11, I109)
**Location** `app/src-tauri/tauri.conf.json` (`nsis.languages`), `scripts/dist.py` (`GUIDE_FILES`, `INSTALL_TEXT_FILES`),
`scripts/smoke_dist.py` (`install_file_problems`), `scripts/locale_sheet.py`, `scripts/tests/`
**Language** JSON, Python 3 (standard library)
**Description**
- `INSTALL_TEXT_FILES` is still one closed list, used by the installer, the archive and the smoke test: `LICENSE`, the
  notices, `SOURCE.txt` and two guides per language. Any other file in the install folder is still a finding.
- Since round 38 the guide names are built from the codes of `app/src-tauri/locale/<code>.json` and two fixed titles. A file
  added to `docs/` changes nothing. A name that is no language code, a missing guide, an empty one and a copy of the English
  one stop the build (tried by hand or covered by `scripts/tests`).
- Shell tests keep the installer's languages and the strings files equal to `UiLanguage::ALL`.
- `locale_sheet.py --check` fails on a language without rules, a missing key, a missing error text and a typography fault.
**Rationale** A second language must not open the list of what a package may contain.
**Limitations**
- Since `14a6295` `dist.py` also refuses a locale file whose code is not in the `ui_languages!` list of `language.rs`. It
  reads that list as text and stops when it cannot (fails closed).
- `dist.py` and the smoke test fail closed, as before. The typography check judges form, never meaning: that the English
  warnings are true and as strong as the French ones was read by the auditor, not tested.
- (unverified) Which language NSIS picks without its selector (spec 12 U2), and the uninstaller, whose generated script asks
  for a language when none was saved by the install. No package was built or installed in this round.

### Step 10 (public release): the Store version has its own names (spec 10 section 2.3, I113, I114)
**Location** `app/src-tauri/src/channel.rs`, `core.rs` (`for_channel`, `detect_channel`), `accounts.rs` (`engine_config`),
`lib.rs` (`run`), `lockdown.rs` (`create_main_window`), `crates/engine/src/lib.rs` (`oauth_client`),
`scripts/msix/store-package`
**Language** Rust 1.99
**Description**
- The first thing `run` does is look for the file `store-package` next to the executable. Absent: direct version. A regular
  file of exactly the embedded bytes: Store version. Anything else (other bytes, over 64 bytes, a directory, a link,
  unreadable): exit code 1, nothing opened or created.
- The Store version uses `WhosMailingStore` folders for the database, the client file and the web view profile, and the keyring
  service `WhosMailing.Store`. It ignores `--db` and `WHOSMAILING_DB`.
- It refuses to start when `WEBVIEW2_USER_DATA_FOLDER` is set, whatever the value, empty included (since round 40).
- The client file given to the engine replaces the default one, with no fallback to it. The two OAuth variables still win:
  they hold values, not a path.
- `data_directory` is added to the same builder, after `apply_browser_args`. The network arguments and the autofill setting
  apply to both versions. Tauri creates its default folder only when no other is given (read in tauri 2.13.0).
- A source test keeps the default names in `channel.rs` only.
**Rationale** A packaged app edits an existing AppData file in place while its new side files are private. Two versions on one
SQLite database would lose or corrupt data.
**Limitations**
- The marker fails closed. The start is then silent: a windowed program shows no message.
- The WebView2 policy keys of the registry can still choose the profile folder and are not looked at. They need the rights of
  the same user, who can already open both profiles. The profile holds preferences, no mail and no secret.
- Same rights, same limit: a junction named `WhosMailingStore`, or a program that reads both keyring services.
- Someone who can write next to the direct executable can add the marker: the app then starts with no account, or not at all.
  They could replace the executable, so nothing is gained. The marker is checked, then opened: a file swapped in between must
  still hold the exact bytes.
- Both versions on one account count downloads separately, and each may try a refused app password once.
- **(unverified)** Nothing was registered or installed. How Windows redirects the files and the keyring of the package, and
  what an uninstall removes, is known from Microsoft's pages only (spec 10 section 16).

### Step 10 (public release): the MSIX and its closed contents (I79, I80, I82, I83, I84)
**Location** `scripts/msix.py` (`identity_from_env`, `manifest_text`, `manifest_problems`, `archive_files`, `write_layout`,
`package_problems`, `assemble`), `scripts/msix/`, `scripts/dist.py` (`WINDOWS_DLLS`, `import_problems`, `probe_problems`,
`cli_env`, `build_msix`), `scripts/smoke_dist.py` (`check_layout`)
**Language** Python 3 (standard library), XML
**Description**
- The executable and the texts come from the release zip, each checked against the zip's `SHA256SUMS`. The packed members are
  compared, bytes included, with the layout. A file that is not of the package stops the build; nothing is deleted.
- The manifest has a closed list of elements by their place, each with its closed list of attributes, exactly one
  application (id, executable and entry point compared) and exactly two capabilities, `internetClient` and `runFullTrust`.
- The app must hold the marker's line and the text `WhosMailingStore`, else it was built before the Store version and is
  refused. The archive is checked against the `SHA256SUMS` next to it, which a real identity requires.
- The package is made under a temporary name and gets its own after every check. Identity values are checked before the build.
- Identity values come from the environment, are validated, and are XML-escaped in one pass. Tried: a publisher holding
  `"/><Capability .../>` stays text. An error names the variable, never the value.
- Layout and package are searched for the builder's home path and user name. A size over 25 MB fails.
- An executable that imports a DLL outside a closed Windows list fails the build. The CLI now has a static C runtime.
- The probe has a placeholder identity and its own names. `dist.py` refuses a probe file in `dist/`, inside archives too.
- `smoke_dist.py --layout` first proves that a child process gets both AppData folders inside the temporary profile, else it
  starts nothing.
**Rationale** The Store signs what it is given, so the contents must be checked before.
**Limitations**
- It fails closed. The manifest check does not compare most attribute values: `Windows.Universal` as device family passes
  (tried). `makeappx.exe`, the Store's own checks and the fixed template are what remains there.
- The two texts prove that the code is in the program, not that it works. The unit tests and the marker runs do that.
- `probe_problems` goes by file name. A renamed probe passes it.
- `makeappx.exe` is taken from `WHOSMAILING_MAKEAPPX` or `ProgramFiles(x86)`: the builder's environment is trusted, and the
  tool's signature is not checked. The package is compared with the layout after packing, which limits what it could add.
- The leak search is for plain text (UTF-8 and the forms of `builder_needles`), not inside compressed members of a member.
- The package is unsigned until the Store signs it. The certification kit was not run.

### Step 10 (public release): the site is built from the code and checked (I81, I86, I89 to I92)
**Location** `scripts/public/build_site.py` (`_https`, `read_values`, `Page`, `destinations`, `build`), `scripts/public/check_site.py`,
`site/`
**Language** Python 3 (standard library), HTML, CSS
**Description**
- Every locale text and environment value is escaped. A value is never read again as markup. Tried with a host address holding
  `<script>`, quotes and the marks of the locale files: shown as text.
- Addresses must be plain `https`, without user part, quote, backslash or space.
- The destinations are read from `endpoints.rs`: a new or missing constant stops the build. Hashes and sizes come from the
  files after a check against `SHA256SUMS`.
- `check_site.py` holds its own link allow-list, refuses scripts, forms, frames, inline handlers and external resources, and
  wants each required warning in each language. `--release` refuses a page with a value left to be set.
- Planted and caught: a script, an external style sheet, an unlisted link, a `javascript:` link, a frame, a refresh, a foreign
  language link, a `srcset`.
**Rationale** The privacy page is a promise. What a program can compare with the code must not depend on a reader.
**Limitations**
- It fails closed on what it looks for and **open** on the rest. Not seen in a built page: `ping`, `background`,
  `xlink:href`, and an `@import` added to the output's style sheet (tried). The scan of `site/` for addresses, here and in
  check 11, catches such an address in the sources.
- It checks figures, paths and presence, never truth: the false sentences of S10-2 and S10-3 had passed it.
- No Content-Security-Policy: GitHub Pages sets no header for the site, and the pages hold no `meta` one.
- Images are not searched for metadata or real data. The manifest's `source: demo` is a declaration by a person.

### Step 10 (public release): the public source folder (I87, I93)
**Location** `scripts/public/publish_source.py` (`target_folder`, `checked_members`, `forbidden_patterns`, `readings`, `publish`)
**Language** Python 3 (standard library)
**Description**
- The folder is unpacked from the release source archive, made by `git archive` and checked against `SHA256SUMS`. An ignored or
  uncommitted file and the history cannot be in it.
- Links, `..`, `.git` in any case, names with `:` or a final dot, and more than 200 MB are refused before any write. Files are
  opened in create-only mode, in a new folder under `target/` or an empty one. Nothing is deleted.
- The home folder, the user name and the `--forbid` texts, whole and word by word, are searched in names and contents, without
  case or accents, in UTF-8 and UTF-16. A text under 3 characters is refused before any write. Findings give the file only.
- Checked in round 39: the user name, the machine name, the git name, the git address and the account of the `origin` remote are
  in no tracked file.
**Rationale** A first push to a public place cannot be taken back.
**Limitations**
- The word search fails **open** on a word of 3 or 4 letters glued to others, on a word cut by an invisible character (tried),
  and on compressed content.
- It judges the archive it is given. `dist.py` refuses to build when the version tag is not the current commit (S10-7).
- The offer text may hold the repository address, and that exact address is set aside before its scan. The files of the
  archive get no such exemption.
- It sees nothing of the later commit and push: `verify_repo.py` does. After a `DO NOT PUBLISH` the folder stays, and nothing
  but the reader stops it from being committed (S10-14).
- What the texts tell about the author's habits and tests is listed for reading, not judged.

### Step 10 (public release): the working notes stay out of the source archive (spec 10, evening amendment, point 3)
**Location** `.gitattributes` (`export-ignore`), `scripts/public/publish_source.py` (`PRIVATE`, `broken_links`)
**Language** Git attributes, Python 3 (standard library)
**Description**
- `git archive` leaves out `CLAUDE.md`, `.claude/`, `.claudeignore`, `AGENCEMENT.md`, `docs/DEVELOPMENT.md`,
  `docs/PUBLISHING*.md` and `docs/specs/`, and since `ef2b593` the mock-up `docs/maquette.png`. Checked in round 41: exactly these tracked files are missing from an export.
- `publish_source.py` refuses, before any write, an archive that holds one of them (fails closed). A test compares the two lists.
- It exits 1 on a relative Markdown link that leads nowhere.
- The tests that read a spec skip only where `CLAUDE.md` is absent; where it is present a missing spec is a failure.
**Rationale** The notes speak of the author's habits and are not needed to build the program.
**Limitations**
- The list is closed: a new note, or a note moved elsewhere, is published (fails **open**).
- The attributes are those of the archived commit. The archive built by `dist.py` is only checked by `publish_source.py`: an
  archive attached to a release without running it is not checked.
- Kept files still name the notes and quote the specs. The archive's header holds the id of a private commit.
- `check_project_docs.py` and `gen_agencement.py` skip everything, with exit 0, only when all the notes are missing. One note
  left makes them run and fail (tried with each).

### Step 10 (public release): the repository address in the leak scan (spec 10, evening amendment, point 4)
**Location** `scripts/dist.py` (`validate_repository_url`, `address_patterns`, `allowed_in`, `count_leaks`), `scripts/msix.py`,
`scripts/public/publish_source.py` (`offer_text`)
**Language** Python 3 (standard library)
**Description**
- The owner's handle may be the builder's user name. The value of `WHOSMAILING_REPOSITORY_URL`, in UTF-8 and UTF-16LE, is set
  aside before the search, only in `SOURCE.txt`, `README.txt` and the two executables.
- The value must be exactly `https://github.com/<owner>/<repository>`, in GitHub's own characters. Anything else stops the build.
- It is set aside only where the next character cannot make it a longer name.
- Tried with an invented name, all still found: a home path glued to the address, `/<name>/` under it, a repository whose name
  starts the same (UTF-16 too), `.git`, another case, UTF-16BE, the address in any other file.
**Rationale** Without it a legitimate build fails; a wider exemption would hide a real leak.
**Limitations**
- It fails **closed** when a letter, digit, `.`, `_`, `-`, `~` or `%` follows the address in a file.
- What follows a `/`, a `@` or a non-ASCII character is judged alone: `<address>/issues` passes.
- When the handle is not the user name, the scan never looks for the handle, with or without the exemption.

### Step 10 (public release): the public repository is checked before the push (S10-9)
**Location** `scripts/public/verify_repo.py`, `docs/RELEASE.md` ("First publication on GitHub"), check 11 (b)
**Language** Python 3 (standard library), Git
**Description**
- The procedure sets author and committer in the new folder only, with GitHub's `noreply` address, and chains every command.
- The script only reads: a closed list of Git commands, no server. It wants one commit (or the number given), the given
  `noreply` address for every author, committer and tagger, and as committed files exactly those of the source archive plus
  the offer. The remote, fetch and push, must be the repository address after Git's rewriting rules, and the only tag that of
  the version, on the last commit. A wrong address is reported, never printed.
- Tried on throwaway repositories, all caught: wrong author, wrong committer only, added, changed or symbolic-link file, history
  of three commits, second branch, second remote, other push address, `insteadOf` and `pushInsteadOf` (local, global and by
  environment), wrong tag, tag on a file, `git replace`, this repository and its folders. `GIT_DIR` in the environment is ignored.
- Check 11 lets this one script use `subprocess`, in its function `git`.
**Rationale** A pushed commit keeps its files and its e-mail address for good.
**Limitations**
- It fails **closed** on a bad input or a Git error, but it judges one moment: a later change is not seen (S10-14).
- It does not read the author's name, the commit message or the dates. The next block compares the name.
- With `--commits` above 1 only the files of the last commit are compared: a file added then removed passes (tried).
- It says nothing of a `pre-push` hook, which runs at the push. A `.git/shallow` or grafts file hides history from it; the
  receiving Git refused both pushes (tried locally, not with GitHub).
- Check 11 does not see `from subprocess import run` outside `git`, nor `subprocess` reached through `publish_source`, nor a
  longer list of allowed Git commands (tried). It still sees a written `git push`.

### Step 10 (public release): check 11, no publication by mistake (I80, I81, I88, I91)
**Location** `scripts/check_network_surface.py` (check 11, `DIST_ARCHIVE_SUFFIXES`)
**Language** Python 3 (standard library)
**Description**
- (a) The template and both manifests are judged. (b) The six release scripts import only modules of a closed list and hold no
  listed publishing command; aliases are followed. (c) No address, e-mail, GUID, script or form in `site/`, nor (scripts and forms aside) in
  `scripts/msix/`. (d) No value of a publication variable set in the environment is in a versioned file.
- Check 9 (c) now reads the members of a `.msix`.
- A missing script or an empty `site/` is a finding. Findings name the rule or the variable, never the text.
**Rationale** Publishing belongs to the user, and the identity values must not enter the repository.
**Limitations**
- It is a guard against mistakes, not against a hostile commit, and (b) fails **open**. Not seen (tried): `sys.modules[...]`, a
  module reached through two others (`zipfile.shutil.os`), `dist` under another name, a command built from pieces, a
  PowerShell upload in `dist.py`. A new script is judged only once it is in `SCRIPT_FILES_11` (tried).
- (d) sees only the variables set in the shell that runs it, as exact text of at least 6 characters.
- (c) does not know a Store ID, a postal address or a telephone number.

## Resolved items

| Id | Status | Fixed by | Verification (release build, Windows 11) |
|---|---|---|---|
| G1 | Fixed | `79a2283`, `6bb2e76`, `a15c212` | Recursive and string-bomb views and triggers are rejected in under 0.1 s. The shared-overflow variant is G19. |
| G2 | Fixed | `fcd18c4`, `d2e78ce` | Header injections give no address. DB escape payloads print escaped. |
| G3 | Fixed | `f00614f`, `bdb38af`, `ef5996a` | Canonical Punycode keys. Mixed-script, whole-script and emoji hosts are flagged. In-name addresses are flagged, NFKC forms included (N2). |
| G4 | Fixed | `d2e78ce`, `44a9603`, `b27aa95` | `--force` on non-MailScan files and side-file names is refused, and the MD5 is unchanged. |
| G5 | Fixed | `79a2283`, `6bb2e76` | Absolute paths; `file:` names are refused. |
| G6 | Fixed (loader and bounded reads) | `a15c212`, `7fdf214` | Fallible reserve everywhere a file decides a size. |
| G7 | Fixed | `79a2283`, `d2e78ce`, `a15c212` | Read commands open read-only. |
| G8 | Fixed (code; Unix tests not yet run on Unix) | `a15c212` | `tighten_existing`, `tighten_default_dir`. |
| G9 | Fixed | `d2e78ce` | `tempfile` builder. |
| G10 | Fixed (final component) | `a15c212` | A junction as the DB path is refused. |
| G11 | Fixed | `b27aa95`, `9e09abb` | `make security`, now part of `make ci`. |
| G12 | Fixed | `6bb2e76` | The 260 MiB DAG file fails `info` in about 0.1 s. `message_count` is cut off at its budget. |
| G13 | Fixed | `6bb2e76` | Non-ASCII whitespace in schema SQL is rejected. |
| G14 | Fixed | `44a9603`, `b27aa95` | A foreign `.bak` is kept, and the backup goes to `.bak.1`. |
| G15 | Fixed | `44a9603` | WAL-only rows end up in the `.bak`. |
| G16 | Fixed | `4578f36`, `f00614f` | All spoofing samples yield no address or a clean name. |
| G17 | Fixed | `6bb2e76` | `--db file:plain.db` exits 3 and writes nothing. |
| G18 | Fixed; planted non-empty `-wal` accepted | `a15c212` | Foreign or empty files: exit 3, no side file, same MD5. |
| G19 | Fixed | `a15c212`, `7fdf214` | 260 MiB shared-chain file: exit 3 in about 0.4 s, peak commit 766 MiB (round 3: 1,092 MiB; before G19: 12.25 GiB, then a panic). |
| G20 | Fixed | `b27aa95`, `9e09abb` | Sequential runs give `.bak`, `.bak.1`, `.bak.2`. The concurrent race is N1. |
| G21 | Fixed | `f00614f`, `b27aa95` | The CLI uses the shared class. The Cf table equals Unicode's Cf set. |
| G22 | Fixed | `a15c212`, `7fdf214` | `Timeout { secs, operation }`, nested guards, never `Corrupt`. |
| N1 | Fixed | `9e09abb` | Atomic `create_new` reservation plus a vanished-file check. 0 of 40 trials lost data (round 3: 2 of 30). |
| N2 | Fixed; residual dot-like marks accepted | `bdb38af` | Eight compatibility spellings of `@` / `.` are flagged (unit test and probe). |
| N3 | Fixed | `bdb38af` | LDH-only canonical hosts, STD3 deny list during mapping, validated IP literals, no empty labels. Thirteen samples rejected (probe). |
| N4 | Fixed | `9e09abb` | `timeout` and `outOfMemory` codes. The message names the DB and the operation. |
| F4 | Fixed | `bdb38af` | `MAX_HEADER_BYTES` = 64 KiB and `MAX_ADDRESSES` = 1,024. A 3.6 MB header gives 1,024 addresses in 0.4 ms. |
| F6 | Fixed | `7fdf214` | Every public read is armed, maps hostile errors, checks key order and caps rows with fallible reserve. |
| G19-opt | Fixed | `7fdf214` | The row hint is reserved after the dictionaries. |
| G11-ci | Fixed | `9e09abb` | `ci: … security`. |
| DOC | Fixed | `9e09abb` | The `prepare_new` doc is corrected. `is_local_extra` is narrowed to U+E0100–U+E01EF and pinned by a test. |
| BUG-4 | Fixed | `bdb38af`, `ef5996a` | `cœur.fr`, `æble.dk`, `straße.de`, `café.fr` and `bücher.de` are not flagged. This holds after R4-1 too. |
| R4-1 | Fixed | `ef5996a` | `has_single_letter_lookalike` (Latin/Common only, plus `ʒ` and `ɍ`). Exhaustive probe: 533 of 533 single-ASCII-letter skeletons and 173 of 173 single-ASCII-punctuation skeletons are flagged, 0 missed (round 4 missed 10). 24 legitimate IDNs in 20 scripts and languages stay clean. Known false positives are accepted (see the canonical hosts section). |
| QA4 BUG-1 | Fixed | `2dbe58e` | On Linux, concurrent `--force` left an empty placeholder, moved the winner's DB to `.bak.1`, or failed with `database is locked`. Now `<db>.lock` plus `Store::open_existing` fix it. `c01` (4 runs × 12 trials) and the `hardening.rs` race are active and pass on Windows and WSL2. |
| QA4 BUG-2 | Fixed | `ef5996a`, `0e8e2ab` | A bare `local@[IPv6:...]` in a list was dropped. `i04` is active and passes. |
| R5-1 | Fixed | `0e8e2ab`, `28cf733` | `[IPv6:` + `[` flood: 1.5 s → 0.1 ms. `a@[IPv6:` × 8,192: 0.2 s → 0.8 ms. QA5 `b13`, `b14` and `linear_cases.rs` are active and pass. The residual shape was R6-1. |
| R6-1 | Fixed | `28cf733` | The bracketing pass and `angle_follows` are removed. Literals are found by one forward scan and parsed through IPv4 placeholders, so no second lexer can disagree with `mail-parser`. `@[IPv6:"](" ` × n at 64 KiB: 65–100 ms → 0.53 ms (4 → 64 KiB grows 18.5×, was 170–240×). Its variants (`"x"@…`, `\"`, `((`, `,…(`) are in `linear_cases.rs` and pass. Every other flood probed stays at or under 1.1 ms (table in the header section). |
| QA6 `a02`, `a06` | Fixed | `28cf733` | The quote-toggling units no longer rescan. Both tests are active and pass. |
| IPv6 phrase merge, name `1]` (QA6 `m02`–`m08b`, accepted in round 6) | Fixed | `28cf733` | `d@[IPv6:::1] "q" <real@bank.com>` and `d@[IPv6:::1] n <real@bank.com>` give `real@bank.com` like IPv4. The display names match the IPv4 spelling. The QA6 `m` tests now expect the IPv4 result (`b02`, `m04`, `m05` and `m08b` aligned) and pass. `ipv6_oracle.rs` checks the IPv4 equivalence over 56,399 inputs. |
| QA5 `b10` | Fixed | `216008a`, `28cf733` | `d@[IPv6:::1] <real@bank.com>` gives `real@bank.com`, like the IPv4 spelling (now by construction). |
| QA5 `b11` | Fixed | `0e8e2ab`, `28cf733` | `"a\"b"@[IPv6:::1], e@x.com` keeps both addresses (`mail-parser` reads the quoted string itself). |
| R7-1, R7-3 | Fixed (superseded) | `ad8bff0`, `f61dd99` | Nothing is written back from decoded text any more. `r11`, `r13` and `ipv6_oracle.rs` are active and pass: a decoded `[0.0.0.0]` stays text, and an encoded address keeps the host it spells. |
| R7-2 | Fixed (superseded) | `ad8bff0`, `f61dd99` | No write-back, so no product of references and literal length. `r12` is active and passes. |
| R8-1 | Fixed | `f61dd99` | There are no per-value placeholders to forge: the sentinel is a constant, and only a mailbox's own host is compared with it. QA `d01`–`d04` are active and pass; the UTF-16 and 998-byte-word vectors only change their own field. |
| R9-1 (security) | Fixed | `701ee2a` | A decoded `[IPv6:…]` host is mapped to `[ipv6]` (`map_ipv6_host`); a decoded invalid body is dropped. Unit test and QA9 tests pass. |
| QA9 R9-2 (cap on the written literal) | Fixed | `701ee2a` | The cap counts `local@[ipv6]`, with a 384-byte pre-check; no other host gains room (verified at the 320 / 321 boundaries). |
| QA9 R9-3 (name equal to `local@[ipv6]`) | Fixed | `701ee2a` | Cleared like a name equal to the address. |
| QA9 R9-4 (sentinel text in a local part merges senders) | Fixed (drop accepted) | `701ee2a` | Dropped in a rewritten value; the per-value scope is an accepted limitation (header section). |
| R8-2 | Fixed | `f61dd99` | No write-back. The R8-2 shape costs one parse (it was 50–65 ms). |
| QA5 `l05`, `l06` | Fixed (trade-off accepted) | `216008a` | Turkish `ı` words under `.tr` / `.az` and Icelandic `þ` words under `.is` are clean. Generic TLDs still flag them. |
| QA5 `k03b`, `k04` | Fixed | `6b432c0` | A symlinked `<db>.lock` is refused with `io`, and a dangling one creates nothing (`O_NOFOLLOW` on Unix, reparse-point refusal and `FILE_FLAG_OPEN_REPARSE_POINT` on Windows). |
| QA5 `k11` (FIFO) | Fixed | `6b432c0` | A FIFO at `<db>.lock` is refused at once (`O_NONBLOCK`, then the regular-file check) instead of hanging the run. |
| OOM-code | Fixed | `1c52fcb` | `SQLITE_NOMEM` was `Sqlite`, so the CLI said `sqlite`. It is now `Io(OutOfMemory)`, so the CLI says `outOfMemory`. |
| BUG-5 | Fixed | `7fdf214` | Value limits are exact against SQLite (`value_limits_match_sqlite`). |
| QA-3 a–c | Fixed | `44a9603`, `4578f36` | The former `#[ignore]` tests are active. |
| S2-1 (medium) | Fixed | `d11d92d` | `<Text dir>`: `ltr` at every address and host call site, `auto` for names and labels. `rtl.test.tsx` checks each call site with `אpaypal.comב@evil.net` and statically requires a `dir` on every `<Text>`. RTL runs inside an address still read right to left (accepted, UI section). |
| S2-2 (low) | Fixed (leftovers S2-5, S2-6 fixed in round 14) | `cc5305a` | A non-ASCII stored host is shown in its `canonical_host` form and judged on it. Probe: Cyrillic `аpple.com` gives `xn--pple-43d.com`, flagged. |
| S2-3 (low) | Fixed | `cc5305a`, `d11d92d` | `search` over 256 scalar values is `badRequest` in the bridge (both transports, golden cases). The input has `maxLength` 256 and `buildQuery` clips. A 32 MiB needle: 60.8 s → refused in 30.8 ms. |
| S2-4 (low) | Fixed | `cc5305a` | Names cut to 1,024 chars before analysis; clip, then sanitize. 200 × 1 MiB names: 0.47–5.1 s → 72–105 ms per level. |
| S2-H1 (hardening) | Fixed | `6b0eb2a` | `navigable_dev_url(cfg!(dev), …)`: a `tauri build --debug` binary refuses the dev URL. Unit test `only_a_dev_build_keeps_the_dev_url`. |
| S2-5 (low) | Fixed | `f57b89d` | A subdomain node's sublabel is its `canonical_host` ASCII form. One that cannot be converted flags the node (probe and unit tests). Residual: the IP-literal pairing (crafted only, accepted). |
| S2-6 (low) | Fixed | `f57b89d` | A non-ASCII stored host refused by `canonical_host` is flagged on every axis. `a<ZWSP>b.com`, `bücher.de/x` and `bücher..de` are flagged (probe, unit test `unconvertible_non_ascii_hosts_fail_closed`, QA `stored_unicode_hosts_are_shown_in_ascii_unless_they_are_clean_idn` now committed and passing). |
| S2-Q1 (QA) | Decided: accepted | `6b0eb2a` | Spec 02 §5.3 amended: SQLite's `-wal` / `-shm` may appear next to a database opened by the shell. No other file and no directory is created, and the database file keeps its bytes (`qa_shell.rs`). |
| S3-1 (low) | Fixed | `bd18782` | `ResponseFramer` caps one response at `Limits::max_response` (256 KiB + 1 MiB); the counter resets only at a line end that announces no literal. Probe: the chained-literal `FETCH` that peaked at 521 MiB now fails `TooLarge("response")` at once with a 10 MiB peak; unit test `a_chain_of_literals_is_bounded_per_response` (chunk sizes 1, 7, 4096). |
| S3-2 (low) | Fixed (leftover S3-4) | `e50fb5e` | Only the brace-matched body of a `#[cfg(test)] mod` is exempt, comments and strings are blanked, and `Secret::expose(&s)` is matched; `--self-test` (13 tests) runs first in `make check-net`. The round-15 reproductions (`connect.rs` after its early `#[cfg(test)]`, `mailscan_net::Secret::expose(s)`) are now reported. |
| S3-3 (low) | Fixed | `cdae410` | Bad loopback requests never end the flow; only the issued `state` or the login timeout does. Test `any_number_of_bad_requests_never_ends_the_flow` (100 bad requests, then the valid callback succeeds). |
| S3-4 (low) | Fixed | `d4ccd2a` | `EXPOSE_CALL` is `\bexpose\b` on the blanked source. Round 17: `expose_findings` (loaded with `python -I`) reports both round-16 forms, `s.expose::<>()` and `tok.as_ref().map(Secret::expose)`. |
| S4-1 (low) | Fixed | `4d6e47e` | `check_chunk` makes a stored window that is not `1 <= uid_lo <= uid_hi`, at most 100,000 wide, `corrupt` in `pending_chunks` and `chunk_summary`; the worker builds `UidRange` before any arithmetic. Round-17 probe rerun (release): the rows `1000..900`, `0..4294967295` and `1000..300000` now give `Store(Corrupt(...))` at start, no panic, no false `dailyBudget`. Side effect accepted: the account list of such a file is `corrupt` too (scan-state section). |
| S4-2 (low) | Fixed | `4d6e47e`, `6f495c1` | The lock travels with the store into the blocking closures (`Held`). Round-17 probe rerun: dropping the `restart` start future in `Planning` (33 ms), a second `DbLock::acquire` is now **busy** while the detached planning still writes (60,000 rows, then 0). The CLI message no longer claims nothing changed. |
| S4-3 (low) | Fixed (remainder accepted) | `4d6e47e` | The control connection's bytes before `LOGOUT` are credited to `imap_usage` and the budget, also on a refusal after connecting. `LOGOUT` answers (≤ about 128 B per connection) and a start that fails inside planning stay uncounted (budget section). Verified by reading `start.rs` L160–L176, L390–L398. |
| S5-1 (medium) | Fixed | `7bd659d` | Round 22, the round-18 probe at `88e5464`: 345 rows, 345 distinct UIDs, `exists_count` 345 after the second sync, third sync `upToDate`, also with a reload between the runs. With only the fix removed: 390 rows, 345 distinct, `exists_count` 390, as in round 18, and two committed tests fail (`sync_resume.rs` `a_failed_tail_chunk_recovered_then_requeued_adds_no_duplicate_row`, `qa_step5.rs` `the_live_model_equals_the_database_after_every_kind_of_run_and_across_reuse`). |
| S5-2 (low) | Fixed (leftover S5-3) | `7bd659d` | One window of updates in memory instead of up to 12 queued, at most about 377 MiB (measured) instead of several GB; figures in "Step 5: sync resource bounds and budget". The `sync` test binary passes without the cap or the flush. |
| S5-3 (low) | Fixed | `4224750` | Round 27: the four `cap_tests` of `sync/conn.rs` pass; 201,000 responses of 64 `\Starred` keep a capacity of 0 and the counted size equals the sum of the updates; 64 labels of 256 bytes stop the window within 64 KiB of the cap. The allocator probe of round 22 was not rerun. |
| S8-1 (medium) | Fixed | `f4d596a`, `a502a07` | Round 28: the remapped CLI has 0 hits, against 878 in the old build. Round 29, coordinator's measurement on the rebuilt packages: 0 in the zip, the source archive, the build-folder executables and the installed files. |
| S8-4 (low) | Fixed | `f4d596a` | Round 28, `netlog_findings` on synthetic logs: UDP with bytes, UDP `sendto`, TCP and unnamed event types fail; a UDP probe with no byte is a note. The event names it uses are in the runtime's `msedge.dll`. A truncated log skips the address pass but already fails as truncated. |
| S8-5 (low) | Fixed | `f4d596a` | Reading: `secret_problems(out)` runs at the end of `assemble` and adds to the failures. |
| S8-6 (low) | Fixed (leftover S8-13) | `f4d596a` | Reading: refuses when a registration exists; deletes a key only when its value names its own folder; the ticked round runs only when no real profile folder exists. Not run. |
| S8-8 (low) | Fixed | `f418e1f` | Round 28, scratch copy of the Makefile: `Real.db`, `x/y/REAL.DB-wal` and `real.db` under `CARGO_TARGET_DIR` refuse; `clean-bench` keeps `Real.db` and a `bench-*` folder holding one; `TARGET_DIR` from the environment, with or without `-e`, is ignored; Windows `find` first on the `PATH` and an unreadable folder refuse. |
| S8-9 (low) | Fixed | `f418e1f` | Round 28: `${{secrets.X}}`, `toJSON( secrets )`, a multi-line block and a quoted `#` are flagged; `secrets: inherit` is not (no secrets exist). Self-tests pass (75). |
| S8-10 (low) | Fixed | `f4d596a` | Round 28: `describe` prints `--config <withheld>` and `--config=<withheld>`. |
| S8-11 (low) | Fixed | `68878f2` | The message now says that the download still holds the secret and asks the user to delete it. |
| S8-3 (low) | Fixed | `b3c01dc` | Round 29: the new name `webrtc-ip-handling-policy` is in the runtime's switch table. Coordinator's loopback probe, three runs: 10 datagrams without the switch, 0 with the shipped arguments. The auditor did not run it. |
| S8-7 (low) | Fixed | `0d9399d`, `befc08b` | The spec keeps the box; the committed guide says it removes only the web view profile, never the database, the client file or the keyring entry. |
| S8-12 (low) | Fixed | `a502a07` | Round 29, pure probe: the 8.3 form, a percent-encoded path (both slashes) and a non-ASCII name in upper case are now found. One build, the archive's executable checked against the build folder, the installed files scanned. `describe` also hides `-c`. |
| S8-13 (low) | Fixed | `a502a07` | Reading: the check refuses when a `MailScan.lnk` exists on the Desktop or in the Start Menu, and afterwards deletes only links that did not exist at the start. The coordinator's run found registry, shortcuts and profile folders identical before and after (box unticked; the ticked round was not run). |
| S8-14 (low) | Fixed | `befc08b` | The committed guide has a paragraph on crash reports of the web view. |
| S6-1 (low) | Fixed | `2b12697` | Round 20, the round-19 probe on HEAD: requests `201:204`, `201:201`, `204:204`, `oversized` 0, row 204 equals the ground truth. With only `worker.rs` reverted in a scratch copy: `202:204` again, `oversized` 1, row 204 wrong. Test coverage (round 21): with the fix removed (range cut and narrowing), QA's `qa_step6::s6_1_an_already_scanned_oversized_uid_does_not_poison_its_neighbours` and the corrected `bisect.rs` `a_scanned_oversized_uid_inside_a_window_does_not_poison_its_neighbours` both fail; with only the range cut removed both pass, because the narrowing step alone protects the row. |
| S6-2 (low) | Fixed | `b065827` | Release probe: 27.5 MiB/s before, 138 MiB/s after on the same input; slowest of ten hostile name shapes 116 MiB/s. Word search 75 bytes, charset search 65 bytes, both read from the code. |
| S6-3 (low) | Fixed (leftovers S6-5, S6-6, fixed too) | `2b12697` | Two processes, the second killed between the reset and its first window: the first engine reloads and scans every row. With only the `rev` bump removed in a scratch copy the probe ends `upToDate` with 0 rows scanned, and six committed tests fail (three in `mailscan-engine --test attachments`, three in `mailscan-store`). |
| S6-4 (low) | Fixed (remainder accepted) | `d2cb8ef` | `MAX_WINDOW_SPLITS` 3,584 per run counts splits and narrowings. Round 21: figures in the bisection section. With only the cap removed, `bisect.rs` `splits_that_record_no_row_are_capped_per_run` fails and the probe makes 4,116 splits instead of stopping. |
| S6-5 (low) | Fixed | `d2cb8ef` | The reset reads a `Value`; anything but decimal text is 0. With only that reverted, the probe fails again with `InvalidColumnType(0, "value", Blob)` and the store test `a_hostile_rev_reads_as_zero_in_a_reset_and_the_bump_saturates` fails. |
| S6-6 (low) | Fixed (leftover S6-7, fixed too) | `d2cb8ef` | Completion needs `unscanned_live_rows` equal to the run's absent rows, and a stale model leaves the cache. With only the check reverted, `rescan.rs` `a_stale_model_with_unscanned_rows_does_not_record_completion` fails; with only the cache drop reverted, that test and `a_stale_up_to_date_decision_is_not_complete_and_does_not_loop` fail. |
| S6-7 (low) | Fixed | `88e5464` | Round 22, the real binary on the round-21 database (70 of 300 rows without the scanned bit): a plain pass reads those 70 rows, completes and `attachments status` shows 0 unscanned. With only the engine change removed, `rescan.rs` `a_stale_up_to_date_decision_is_not_complete_and_does_not_loop` fails; with only the loader condition removed, `rows_with_attachments_but_no_scanned_bit_are_read_again_by_a_plain_pass` and the store test `the_loader_keeps_an_unset_scanned_bit` fail. Loader: the same model (flags, sizes, days, attachment entries) with and without the condition for a 100,000-row demo, a scanned mailbox, one after a pass and one after a pass and a sync; 1,040 forged entries of maximum size without the scanned bit are dropped; out-of-range values on such rows are still `Corrupt`. |
| S7-1 (low) | Fixed | `e527ac1` | Round 24: one read of the items per run (D21); the database digest is compared again in the commit transaction. Probe P1 (20 rows inserted by a second SQLite connection when `itemsTotal` was published): 20 of 20 moved on a scratch export of `faebb74`, 0 on `40a1b57` (`planChanged`). With the insert during the window (developer test) also `planChanged`. |
| S7-2 (low) | Fixed | `e527ac1` | `decide_apply` refuses a record without starred protection unless `allow_unprotected_starred` (CLI only), before the dry-run branch. Probe P2: `faebb74` handed out the code and moved a starred message; `40a1b57` answers `unprotectedPlan` to the dry run and to the move with the CLI's code. |
| S7-3 (low) | Fixed | `e527ac1` | `trash_plan` refuses a search over 256 characters and clears it before selecting. Probe P4: 257 and 16 Mi characters accepted on `faebb74` (343 ms for 16 Mi), `badRequest` on `40a1b57` (0 and 3 ms); 256 accepted. |
| S7-4 (low) | Fixed by user decision (2026-12-20) | `40a1b57`, `e527ac1`, `cd7dad4` | The native window ("Step 7: the native confirmation window"); spec 07 A6 and section 21 rewritten. Leftovers S7-9 and S7-10. |
| S7-5 (low, test tool) | Fixed | `d20123c` | Every `SELECT` is recorded; a malformed one, `ENABLE` or `STATUS` on a writing connection fails `assert_trash_moves_only`. Probe P3: six of the nine write-side stray lines passed on `faebb74`, none on `40a1b57`. |
| S7-6 (low, tooling) | Fixed (remainder accepted) | `d20123c`, `4053e04` | Every form reported in round 23 is flagged on `40a1b57` and was not on `faebb74`; other spellings still evade (see "Step 7: source scans"). |
| S7-7 (low) | Fixed | `e527ac1` | Digest v2 covers every field of the record. Probe: `protectStarred` flipped in `rule_json` moved a starred message on `faebb74`; `planChanged` on `40a1b57`. The QA test `the_flag_that_protects_starred_mail_is_not_the_records_to_flip` is no longer ignored and passes. |
| S7-8 (medium), draft half | Fixed | `4053e04`, `e527ac1` | The verification reads `\Draft` from the `FLAGS` it already fetches; a draft is always `Protected`, and `protectDrafts: false` is refused for every caller. Probe P5: five relabelled drafts all moved on `faebb74`, none on `40a1b57`. The sent, sender, size and date half is accepted by the user (see "Accepted limitations"). |
| S7-9 (low) | Fixed | `8fe45d6` | The window names the account (`ConfirmFacts.account`, from the address the run signs in with) and warns about sent mail (`ConfirmFacts.sent`, counted over S1 from the loaded model's `SENT` bit). Probe h4 on `8a8d6ba`: Box=`Received` 54 messages, `a@gmail.com`, sent 0; Box=`Sent` 9 messages, `a@gmail.com`, sent 9. The count is outside the record and the digest; judged acceptable under the S7-8 risk the user accepted (round-25 verdict). |
| S9-1 (low) | Fixed | `550ab3a` | Reading: `parse` counts and checks first, building nothing; only a valid value is copied, into `String::with_capacity(16)` handed at once to a `Secret` (`crates/auth/src/app_password.rs:L88`). Unit tests: 10 passed. |
| S9-2 (low) | Fixed (leftover S9-7) | `550ab3a`, `fff40d3`, `249a5e7` | `remove_oauth_credential` returns `ReplacedAccess`; `revokedAtGoogle` is `true` only on Google's revoked or already-invalid answer. The page shows `revokeOldFailed` otherwise, the CLI a stderr note; the switch note now says MailScan will try and will say if it cannot. Offline and without an OAuth client no revocation is confirmed, so the note shows. |
| S9-3 (low) | Fixed | `550ab3a`, `fff40d3`, `249a5e7` | After a switch away from an app password the page always says the old code still works at Google, with the button to Google's page, and the CLI prints the same on stderr. Logout now deletes both entries, so a leftover local copy is removed by the next logout. |
| S9-4 (low) | Fixed (leftover S9-8) | `249a5e7` | `accounts.appPassword.intro` says the code gives access to all messages (read, send, delete); `accounts.appPassword.know` says it has no expiry, must not be shared, and is cancelled by a change of the Google password. |
| S12-4 (low) | Fixed | `14a6295` | Tried in a scratch copy with a planted `fr copy.json`: the import stops with `DistError` and the name of the file. |
| S10-1 (medium) | Fixed (leftover S10-7) | `54fb864`, `438907f` | Reading: the sources are read before the build (step 7) and the public folder is never edited by hand (step 10). |
| S10-2 (medium) | Fixed | `558d8a5`, `54fb864`, `a61ed18` | Reading, both languages: the privacy page, the Store descriptions, the reviewer notes, the guides, the README and the About panel say that Microsoft gives part of the usage and crash data to the publisher. `say.author` is a required statement. |
| S10-3 (low) | Fixed | `558d8a5` | Reading, both languages: every reason to connect is listed, other programs of the computer can reach `127.0.0.1`, a refused code is tried once more after a restart, file names and attached subjects are received and dropped. |
| S10-4 (low) | Fixed | `558d8a5` | Tried: a full name finds each word, reversed order, glued surname, UTF-16 and accents; `ab` and an empty text are refused with nothing written. |
| S10-5 (low) | Fixed | `54fb864` | Reading, both guides: both pushes name the account in the address, and the author is checked before each. |
| S10-6 (low) | Fixed (limits in "check 11") | `558d8a5`, `a61ed18` | Tried: `asyncio`, an alias of `os`, `getattr` on `os`, a second `Application`, another `Executable`, a foreign attribute: all refused. |
| S10-7 (medium) | Fixed | `205e68f`, `ee50b73` | Reading: `check_source_tag` stops the build when the version tag is not the current commit; the guide sets the tag after the trial. `test_dist_tag.py` passes. |
| S10-8 (medium) | Fixed | `ee50b73` | Reading, and the command blocks of both guides compared: each line of the push blocks runs only if the one before succeeded, the folder must be new, and the folder, remote and author are checked again before the push. Never run for real. |
| S10-9 (medium) | Fixed (leftover S10-14) | `ef2b593` | No written procedure covered the GitHub push, so the author's address depended on the settings of the computer used. Rehearsed with invented names and another global identity: only the `noreply` address reached the receiving folder. Faults tried: see "the public repository is checked before the push". |
| S10-10 (low) | Fixed | `ef2b593` | The scan let through a longer address, an owner-only value and a value holding a home path. Tried again: all three are found or refused. |
| S10-11 (low) | Fixed (leftover S10-15) | `ef2b593` | Reading, both languages: attached subjects and file names, accounts that may be blocked, and the web view profile folder are in the README pages and the guides. |
| S10-12 (low) | Fixed | `ef2b593` | `make docs` was skipped when `CLAUDE.md` alone was missing. Tried with each note left alone: the checks run. |
| S10-13 (low) | Fixed | `ef2b593` | The mock-up that shows another project is no longer in the archive, and `publish_source.py` refuses an archive that holds it. |
| S9-9 (low) | Fixed (accepted limit: groups that are root subcommand names split around the real command) | `16e447d` | Reading only, no build or probe: positionals are checked in the `auth` scope as in the root scope; a command word is pushed and checked before the scope moves on, then popped, so strays before it stay in the run. New refused lines in the unit tests: `auth abcdefghijklmnop login`, `auth abcd efgh ijkl mnop`, `auth login scan sync info demo`, `abcd efgh ijkl scan`, `auth abcdefgh login ijklmnop`; a new test runs every README command form with 16-letter values where a value may stand and expects no refusal. |
| S9-6 (low) | Fixed | `a207717` | Reading: `guard_arguments` walks by scope and refuses any tail of up to 16 joined positionals that parses, before the subcommand and after `auth login`. Probe (existing debug binary, fake value): `auth login --email a@example.com --db <scratch>/x.db abcd efgh ijkl mnop` is refused with the message, no echo, exit 2. |
| S9-7 (low) | Fixed | `1fe262b` | `removed_here` is `delete(..).is_ok()`; `KeyringStore::delete` maps `NoEntry` to `Ok(false)` (`crates/auth/src/keyring_store.rs:L181`), so only a real failure is `false`. |
| S9-8 (low) | Fixed | `d6895e2` | `accounts.appPassword.clipboardHint` says Windows + V, then "Effacer tout"; the note `accounts.replaced.notRemovedHere` names the old entry (`google:` or `apppassword:` … `.MailScan`), checked against keyring 3.6.3's `format!("{user}.{service}")`. |
| S9-5 (low) | Fixed (leftover S9-6) | `fff40d3` | The refusal now says the value is in the shell history and the process list, and that the code must be deleted at Google and replaced. Probe (debug binary, fake value): `auth login --email a@example.com --db <scratch>/x.db abcdefghijklmnop` prints it, exit 2. |
| S7-12 (low) | Fixed | `3b0f711`, `3beb081` | Reading: the CLI prints the rest (`remaining N messages still to move or to check` since `f32bb6e`) and "trash move is not finished" instead of "done" (`crates/cli/tests/trash_cli/s7_12.rs`: three slices, the first stuck behind `ViewDelay(60_000)`); `status` has `WAITING`; the card and the scan page show the rest computed from `itemsTotal`. No wire field was added. The rest includes `Sending` items (S7-14, fixed). |
| S7-14 (low) | Fixed | `f32bb6e` | Reading: `not_attempted` became `still_to_move_or_check`; the CLI line is `remaining N messages still to move or to check`, the reason texts (stuck slice, aborted batch) say "still to move or to check", the card says "Il reste N messages à déplacer ou à vérifier"; no "not attempted", "not sent" or "pas encore été traité" is left in `crates/cli/src` or `app/src` outside negative test assertions and a doc comment. Unit test `an_aborted_batch_counts_what_is_still_to_move_or_check_without_calling_it_unattempted`. Not run in round 31 (coordinator: no test run needed). |
| S7-11 (low) | Fixed | `15b6594` | One process-wide cool-down started by `OpenGuard::drop` when the window closes, cleared by a real yes. Round-25 probes rerun: two accounts alternated now get one window in three requests (three before); an aborted request whose leftover window closes now starts the cool-down (none before). 300 yes rounds: no cool-down left after a yes. |
| S7-10 (low) | Fixed (leftover S7-11, fixed too) | `8fe45d6` | `MIN_DISPLAY` 1 s and `COOLDOWN` 3 s per account in `NativeConfirmer`. Probes (scripted presenter): a yes at 900 ms refused, at 1.15 s confirmed; after a refusal, the same account (also another batch) gets no window for 3 s; a timeout starts the cool-down. The engine still asks once per run (probe h6: 20 refused runs in 492 ms with a scripted confirmer, which has no cool-down by design). |
| QA-3 (step 7, moved bytes) | Fixed | `8fe45d6` | `summary.movedBytes` is the sum of the run's own list for the items observed moved. Probe: item sizes set to 1 while the window was open; 21 moved, 23,701,454 bytes reported, the plan's figure. |
| QA-2 (step 7, batch-state setter) | Fixed | `e527ac1` | `set_trash_move_batch_state` refuses to leave `Done` and to go back to `Draft`, in an `IMMEDIATE` transaction. Probe (store, in memory): `Done` to `Draft`, `Confirmed`, `Running`, `Aborted` all accepted on `faebb74`, all refused on `40a1b57`; QA test `a_done_batch_cannot_be_reopened_by_the_state_setter` passes, not ignored. |

Round 10 (`701ee2a`, Windows 11): `cargo test -p mailscan-headers -p mailscan-cli --release --offline`: 606
passed, 0 failed, 1 ignored (the existing CLI 1M measurement) over 26 binaries; `qa_round9` 15 and
`ipv6_oracle` 8 pass with no `#[ignore]`.

Round 9 (`f61dd99`, Windows 11): `cargo test -p mailscan-headers -p mailscan-cli --release --offline`: every
suite passes, 0 failed (`ipv6_oracle` 8, `linear_cases` 12, `qa_round7` 14, `qa_round8` 16 with `d01`–`d04`
active, `tricky_cases` 73, CLI `hardening` 29); the only ignored test is the pre-existing CLI `qa_round4`
1M measurement. An untracked QA file `crates/headers/tests/qa_round9.rs` was in the tree and passes (1).

Round 8 (`ad8bff0`, Windows 11): only `crates/headers` changed since round 7. `cargo test -p
mailscan-headers --release --offline`: every committed suite passes with 0 ignored (`qa_round7` 14 with
`r11`–`r13` active, `ipv6_oracle` with `o06`–`o08`, `linear_cases` with `l09`). The untracked QA file
`crates/headers/tests/qa_round8.rs` was in the tree: 10 passed, 2 failed (`e03`, `e03b`, in progress), 4
ignored (`d01`–`d04`, pinning R8-1). The other crates are unchanged.

Round 7 (`28cf733`, Windows 11): only `crates/headers` changed since round 6.
`cargo test -p mailscan-headers --release` gives 433 passed, 0 failed, 0 ignored over 16 binaries (unit
tests, doc tests, `ipv6_oracle` 5, `linear_cases` 11, `qa_round5` 20, `qa_round6` 22 with `a02`, `a06` and
`m02`–`m09` active). The uncommitted QA scratch file `crates/headers/tests/qa_round7.rs` was in the tree and
passes (one printing probe, no assertion). The other crates are unchanged, so their round-6 results below
still stand.

`cargo test --workspace --release --no-fail-fast` (round 6, `6b432c0`, Windows 11): the 45 committed suites
give 774 passed, 0 failed, 5 ignored. The ignored tests are the four 260 MiB stall files that wait for the
75 s budget (`e04`, `t02`, `t03`, `padded_shared_page_btree_cannot_hang_the_reader`) and the 1M
measurement. No committed ignored test pins a defect. On Windows without symlink rights, the QA5 symlink
tests (`k03`, `k03b`, `k04`) skip themselves, so the Windows link refusal was checked by probe `r7lock.ps1`
with a junction instead. On Linux (WSL2, debug build of HEAD) the CLI `qa_round5` (13, Unix-only `k10` and
`k11` included) and `hardening` (29) suites pass. The full Linux workspace run is the round-5 one (745
passed, 0 failed).
Linux (WSL2 kernel 6.18, ext4, debug build): 745 passed, 0 failed, 10 ignored. `c01` and the `hardening.rs` race also passed 3 times in a row there.

## Remaining items

> **NOT IMPLEMENTED.** Everything below is missing, accepted or future work.

### Fixable now (GitHub release, round 41)

| Id | Where | What | Fix |
|---|---|---|---|
| S10-14 (low) | `docs/RELEASE.md`, "First publication on GitHub", steps 3, 5 and 6 | The push of step 6 can come long after the check of step 5, and compares neither the files nor the number of commits. Tried: a commit made between the two, by the same author, is sent with its unlisted file. A `DO NOT PUBLISH` of step 3 is not remembered either: the commit block runs and `verify_repo.py` answers ok, since the folder equals the archive. The procedure also has no step that turns on private vulnerability reporting, which this file tells readers to use | Run step 5 again after the yes, as the first line of step 6. Chain step 4 to the success of step 3. Add the reporting setting before the release is made public |
| S10-15 (low) | `docs/GOOGLE-SETUP.md:L9`, `docs/GOOGLE-SETUP.fr.md:L9`, `app/src/locale/en.ts:L395` and its French twin | They still present *Sign in with Google* as the way for work, school and Advanced Protection accounts, without saying that it was never tried and may be blocked | Use the README's sentence |

### Fixable now (public release, round 40)

Nothing left: S10-7 and S10-8 are fixed (see "Resolved items").

### Fixable now (languages, round 38)

Nothing left: S12-1 to S12-3 are fixed (`5129da1`, and the guide's "Uninstall" section), S12-4 too (`14a6295`, see
"Resolved items"). S12-1 to S12-3 were checked by a planted function in `locale/current.ts` (caught), 36 typed texts per
language (`1,2345`, `12.345`, Arabic and full-width digits, signs, another number: refused) and by reading the English label
in the bundler's own texts.

### Fixable now (product rename, round 36)

Nothing: the round opened no item.

### Fixable now (trash naming, round 35)

Nothing: the round opened no item.

### Fixable now (step 9, round 34)

Nothing left: S9-9 is fixed (`16e447d`, see "Resolved items").

### Fixable now (step 9, round 33)

Nothing left: S9-6 to S9-8 are fixed (see "Resolved items").

### Fixable now (step 9, round 32)

Nothing left: S9-1 to S9-5 are fixed (see "Resolved items").

### Fixable now (Trash move reports, round 31)

Nothing left: S7-14 is fixed (see "Resolved items").

### Fixable now (Trash move observation fix, round 30)

Nothing left: S7-12 is fixed (see "Resolved items").

### Fixable now (step 8, round 29)

Nothing. S8-1, S8-3 to S8-14 are fixed (see "Resolved items"); S8-2 is an accepted residual risk (see "Accepted
limitations"). The residuals of round 29 (the IPv6 reachability probe, the smoke test's trust in the log, `probe_window`)
are in "Step 8: WebView2 kept off the network".

### Fixable now (step 7, round 26)

Nothing. S7-1 to S7-7, S7-9 to S7-11, the draft half of S7-8, QA-2 and QA-3 are fixed (see "Resolved items"); the
rest of S7-8 is accepted by the user (see "Accepted limitations").

### Fixable now (step 6, round 22)

Nothing. S6-1 to S6-7 (rounds 19 to 21) are fixed; see "Resolved items".

### Fixable now (step 5, round 22)

S5-1 and S5-2 (round 18) are fixed; see "Resolved items".

Nothing. S5-3 (round 22) is fixed by step 8 (`4224750`); see "Resolved items".

### Fixable now (step 4, round 17)

None. S4-1, S4-2 and S4-3 (opened by round 17) are fixed and re-verified in the round-17 addendum; see
"Resolved items". Their round-17 descriptions, kept for the record:

| Id | Severity | Where | Problem | Reproduction | Fix |
|---|---|---|---|---|---|
| S4-1 | low | `crates/engine/src/scan/worker.rs:L294` (`let window = chunk.hi - chunk.lo + 1;`), source `crates/store/src/scan_state.rs:L382` (`pending_chunks_inner`: no `lo <= hi` / `lo >= 1` / width check) | A crafted database (copied, synced) with a pending `scan_chunks` row whose `uid_lo > uid_hi` (or `0 .. u32::MAX`) overflows the window arithmetic. Debug builds (`tauri dev`, tests): the worker panics (`attempt to subtract with overflow`), contained by the `JoinSet`, the scan fails `internal`. Release: the width wraps to about 4.29e9, the budget estimate exceeds the ceiling, and **every** run stops at once with a false `dailyBudget` ("try again tomorrow") until `--restart`. A too-wide row ends every run `done` with a failed chunk. Breaks "malformed input never panics". | Throw-away probe (scratchpad crate over the engine test rig and the fake Gmail): after a complete 300-message scan, `INSERT INTO scan_chunks (... uid_lo, uid_hi, state ...) VALUES (..., 1000, 900, 0, ...)`, then two scans. Debug: `panicked at crates/engine/src/scan/worker.rs:294:22: attempt to subtract with overflow`, `Internal("a scan worker failed")` twice. Release: `phase=Stopped stop=Some(DailyBudget)` twice. `0 .. 4294967295`: `attempt to add with overflow` in debug, `done` with 1 failed chunk in release. | Validate on read in `pending_chunks_inner` and `chunk_summary_inner`: `1 <= uid_lo <= uid_hi` and `uid_hi - uid_lo < MAX_UID_RANGE_WIDTH`, else `Corrupt`. In the worker, build `UidRange::new(lo, hi)` first and derive the window from it (or use `checked_sub`), before the budget estimate. |
| S4-2 | low | `crates/engine/src/scan/start.rs:L102–L133` (`lock` is a local of the `sequence` future; `prepare` runs in a detached `spawn_blocking`), `crates/cli/src/cmd/scan.rs:L217–L221` (first Ctrl-C drops the start future and prints "nothing was changed") | Dropping the `start_scan` future during the start sequence releases `<db>.lock` while the abandoned `prepare` keeps writing (`ensure_mailbox`, `reset_mailbox` for `--restart`, `plan_chunks`, `set_mailbox_state`). A second run (`scan`, `demo generate --force`) can take the lock and write the same file meanwhile (I13), and the CLI's message is false: a cancelled `--restart` still discards the stored scan. The shell never drops the future. Local cache only, nothing on Gmail. | Probe: after a complete 60,000-message scan, start a `restart` scan, drop the boxed start future as soon as `scan_status().phase == Planning` (33 ms). `DbLock::acquire` on the same file is then **granted**; at that moment `messages` holds 60,000 rows, 3 s later (lock held by the probe) 0 rows and 12 freshly planned chunks. | Keep the lock inside the work that cannot be cancelled: move `DbLock` into the `prepare` closure and return it with `Prepared`, or run the whole start sequence in a spawned task that `start_scan` awaits (dropping the caller's future then leaves the task to finish under the lock). Make the CLI message say "the start was abandoned; rerun to resume". |
| S4-3 | low | `crates/engine/src/scan/start.rs:L218` (`observe`), `crates/engine/src/scan/worker.rs:L136` (`close`) | Invariant I15 says the scan "records every byte it did download", but the control connection (greeting, `CAPABILITY`, `LIST`, `EXAMINE`, `LOGOUT`) and each worker's final `LOGOUT` are not credited to the budget or to `imap_usage`. On Gmail this is a few KB per run against a 250 MB margin. | Reading: `send_usage` is called only by workers, after `connect` and around `uid_fetch_headers`; `observe` and `close` read bytes without crediting them. | Credit `session.bytes_received()` of the control session to the budget (after `DailyBudget` exists, or as the first `Usage` message) and the delta read by `LOGOUT` in `close`; or reword I15. |

### Fixable now (step 2, before step 4)

None. Round 14 closed S2-5 and S2-6. Rounds 12–14 found nothing else that meets the bar (a crafted input
that costs superlinear time or unbounded memory, panics, corrupts or loses data, spoofs the UI or the
terminal, attributes a third-party domain, or breaks an invariant the code claims). S2-1..S2-6 and S2-H1
are in "Resolved items".

Step-1 list: none. Round 10 resolved R9-1 and QA9 R9-2..R9-4 and found nothing that meets the bar (a crafted input that
costs superlinear time or unbounded memory, panics, corrupts or loses data, spoofs the terminal, attributes
a third-party domain, or breaks an invariant the code claims). The per-value R9-4 drop and the trailing-dot
asymmetry of the cap are accepted as Info (header section and the table below).

### Accepted limitations

These are by design or not worth a fix. Each reason is in the protection section named.

| Item | Why it is accepted |
|---|---|
| `quick_check` skipped above 256 MiB | It would cost about 3.3 ms/MiB on every open of a large honest DB. Key order, row caps and the payload cap bound time and memory without it. |
| Memory of a rejected crafted load is linear in the bytes on disk | It is bounded, fallible and of the same order as an honest file of that size. |
| `rootpage` not compared; no cross-column semantic checks; write guard checks only the last pool entry | Whoever writes the file controls its meaning. The loader guarantees index, time and memory safety. |
| Second size test skipped with a non-empty `-wal`; foreign file with a planted `-wal` gets a `-shm` | SQLite validates WAL frames itself, and a real foreign WAL DB has these side files anyway. |
| Writes are never armed | A legitimate long write must never be cut off halfway. |
| Parent links followed; side files not checked for reparse points; Unix check-then-chmod | The path is the user's own, planting needs write access to the directory, and a swap can only narrow a mode. |
| ASCII look-alikes, diacritic look-alikes, non-NFKC dot-like marks in names | This is the limit of UTS 39 skeletons and NFKC. The UI still shows the real address. |
| ccTLD exemption lets `ı` spoofs through inside `.tr` / `.az` and `þ` spoofs inside `.is` (`ısbank.com.tr`, `gıthub.com.tr`) | Without it, ordinary Turkish and Icelandic words get the badge (`l05`, `l06`). The letter stays visible, the host keeps its own key, and generic TLDs still flag it. `ı` + U+0307 is no worse than `i` + U+0307, which no TLD flags. |
| Single-character rule flags the Hawaiian ʻokina, and `ı` / `þ` outside their own ccTLD | It is a warning, not a block, and it catches `gıthub.com`-style attacks. |
| Every IPv6 literal host of a parsed address becomes `[ipv6]`; the exact literal is lost; a name equal to the address (or to `local@[ipv6]`) is dropped even when the literals differ | By design (rounds 9–10): one key for a rare class of senders, name text only. |
| Sentinel text `[198.51.100.77]` / `[198.51.100.256]` shown in names, comments, routes and local parts that held a literal | It replaces a literal the sender wrote in that same field and never comes from another mailbox. |
| QA9 R9-4: in a value that held an IPv6 literal anywhere, a mailbox whose local part holds sentinel text (or a route or local part that held a literal) is dropped | One header has one author, so it only hides the sender's own mailbox; `198.51.100.0/24` is a documentation range. Keeping it would merge senders of different literals. |
| Replace lock keyed on path spelling; `bench --db` takes no lock | Aliasing a DB through a hard link or an 8.3 name is the user's own choice, and the atomic `.bak` reservation still keeps the original once. `bench` never replaces a file. |
| Sidecar `<db>.lock` created before validation, never deleted, not a refused suffix; a hard link at it is accepted | It is empty and holds no data. A refused run leaves only an empty file. A hard-linked target is only locked, never written. Planting one needs write access to the DB directory. |
| IPv4 literals and decoded IPv6 literals kept verbatim (case and spelling split keys) | It only affects grouping of rare IP-literal senders and opens no spoofing path. |
| Hyphen at a label edge allowed | Browsers' non-strict lookups do the same, and it is visible. |
| U+2800 kept in names | It renders as a visible blank, and it is flagged in hosts. |
| Forged `Date` header | Only used without `INTERNALDATE`, and clamped to 1970–2149. |
| `--force` migrates an older schema before the backup | Needed for the WAL checkpoint (G15). The data is kept. |
| Colliding `demo generate` runs: all but one fail with `busy`; a killed run leaves an empty placeholder | No data is lost (QA4 BUG-1 verified on Windows and Linux). A retry is safe, and an empty file is just a taken name. |
| `ensure_rows_fit` probes only the columns | The local user typed the count, and the cap is 50M. |
| No mechanical lint for parameterized SQL | No such lint exists. Review covers it. |
| `make security` skips without cargo-deny installed | Offline local runs must not break. CI must install the tool (design note). |
| Dependency `unsafe`, ICU4X proc-macros, mixed Unicode versions | `cargo deny` gates advisories, licenses and sources. Version skew only affects new code points. |
| F5 hash flooding (`foldhash`, per-process seed) | No collision attack is known against seeded `foldhash` at mailbox scale. Switch to a keyed hasher if profiling ever shows long chains. |
| Allocation failure outside `try_*` paths aborts | Only CLI generation and queries remain. No crafted input is known to reach it. |
| Step 2: shell binaries built without `custom-protocol` (plain `cargo build` / `cargo test`) load their UI from `http://127.0.0.1:5173` with the dev CSP and IPC rights | This is the standard `tauri dev` model, for development binaries only. `make app-build` uses `tauri build`, which embeds the assets and the release CSP. A local process that binds port 5173 first can serve the UI of a dev binary. |
| Step 2: `BackendError.message` (with the database path) reaches the webview | The UI shows only locale texts, release builds have no devtools, and nothing leaves the machine. |
| Step 2: a database can label any host as anything (`[paypal.com]` reported as `ipv4`, a domain column saying `apple.com`) | Whoever writes the file controls its meaning (step-1 rule). Hosts parsed from headers cannot take these forms. |
| Step 2: the worker's network removal only shadows names after `init`; a meta CSP does not reach a same-origin worker | Only our own code and the wasm-bindgen glue run in the worker. A host that serves the web build should send a CSP header. |
| Step 2: no `frame-ancestors` in the web build (a meta CSP cannot carry it) | The browser demo has no action worth clickjacking. |
| Step 2: the debug hook is gated on Vite's `DEV` flag | It is read-only and calls no command. Shipped builds were checked to exclude it. |
| Step 2: `npm audit` is not in `make ci` | It needs the network. It was run by hand (0 vulnerabilities on 2026-12-04). |
| Step 2: RTL text in the screen-reader mirror sentence of the treemap (`dir="auto"`) | Not visible, and the visible views isolate each value. |
| Step 2: ASCII stored hosts are not case-folded (`APPLE.com` and `apple.com` are two groups in a crafted database) | Visible ASCII, exactly what the file holds, not a spoof. Hosts from `whosmailing-headers` are lowercase. |
| Step 2: a stored host or subdomain sublabel with no ASCII form is shown sanitized (flagged); an unconvertible domain next to an IP-literal host is not flagged | There is no ASCII form to show. The badge marks it, and invisible characters are U+FFFD. The IP-literal pairing exists only in a crafted file. |
| Step 3: no certificate pinning; a `webpki-roots` CA that mis-issues for Google hosts is trusted | Pinning breaks on Google's routine key rotation. Validation (chain, name, expiry) is always on, with compiled-in roots and no OS store. |
| Step 3: partial zeroization (copies in `oauth2` strings, HTTP and TLS buffers, the `async-imap` base64 line, the write-guard buffers) | Reading them needs the process memory, i.e. the same user or an admin, who can also read the keyring. The access token lives at most about one hour. |
| Step 3: the CLI prints the authorization URL (with `state`) on stderr | By design (`--no-browser`, SSH). The code needs the PKCE verifier, which never leaves the process. |
| Step 3: four silent connections can delay the loopback callback; a same-user process can bind the loopback port | Local availability only. Same-user processes are outside the threat model (they can read the keyring). |
| Step 3: cancelling during the code exchange can leave a grant at Google whose refresh token nobody received | Nobody holds a token; the grant is listed and removable at myaccount.google.com/permissions. |
| Step 3: revoking during a failed re-login also revokes the token already stored for that Google account | Google revokes the client's whole grant. The account then shows `authRevoked`; a new login repairs it. No access is gained. |
| Step 3: keyring values are read in full before validation on macOS and Linux; same-user programs can read or plant the entry | That is the keyring's trust model. A planted value is validated (visible ASCII, ≤ 2,048 bytes) and only selects the token sent to Google over TLS. |
| Step 3: the account login writes into the shell's `--db` database with `Store::open` (creates, migrates, WAL) and without `<db>.lock` | Spec 03 §7 decision; a foreign file is refused before any write, the write is one row, and the lock moves into the store in step 4 (UI-lock). |
| Step 3: `[READ-ONLY]` is reported, not required; the lint list omits read methods the guard refuses | No write is ever sent; the wire guard is the authority. |
| Step 3: `make test` leaves a fake-capable debug `whosmailing` in `target/debug` | It talks only to a loopback server named in a file the user passes, and stores only fake tokens. Release builds never have the feature. |
| Step 3: unmaintained `chrono` and `pin-utils` (RUSTSEC-2026-0543, RUSTSEC-2026-0441) through `oauth2` / `async-imap` | Unmaintained warnings, no vulnerability; `-W unmaintained` keeps them visible. |
| Step 3 (round 16): a `LIST` name sent as a literal is unescaped like a quoted one | Gmail quotes its names; a literal holding `\\` or `\"` is read one character shorter and its `EXAMINE` answers `mailboxNotFound`. Read-only either way. |
| Step 3 (round 16): a cancel during `account_login_start` is applied after the browser tab opened | The login is cancelled before any code is accepted; the tab shows Google's page and a later redirect finds no listener. |
| Step 4: a hostile `EXISTS` (≤ 10,000,000) commits about 400 MB of untouched model capacity at start | Fallible (`outOfMemory`), and needed so the columns never reallocate during a real scan (spec §17.7). |
| Step 4: rows waiting for the writer are not capped in bytes (since `5713663` at most `2 × connections + 1` batches, fetches in progress included, each ≤ 10,000 rows; theoretical 0.45–0.75 GB with 64 tiny labels per message from a hostile server; unchanged by the 1,000-message default of `4ddc6ef`, which only shrinks honest batches to about 1,000 rows, because a sparse UID range still yields 10,000-UID windows) | Bounded by the window, the 128 MiB command cap and the writer slots; Gmail does not send such label lists. Not measured by the auditor. |
| Step 4: an internet sender can flood one UID window past the 128 MiB command cap; those UIDs stay unscanned (failed chunks) | The run ends `done` with `chunksFailed` and the UI says "lots n'ont pas pu être lus"; nothing wrong is stored. |
| Step 4: the daily budget counts only this database's bytes, estimates before each chunk and uses the UTC day | Gmail's counter is not visible; the 10 % margin and the clean `dailyBudget` stop are the mitigation (spec §17.6). |
| Step 4: `--daily-limit-mb` up to 1,000,000 | The local user's choice; the default is Gmail's 2,500 MB. |
| Step 4: a database marked done for ranges never fetched, or with a matching `uidvalidity` over foreign rows, is trusted | Whoever writes the file controls its meaning (step-1 rule); `--restart` rebuilds from Gmail. |
| Step 4: no per-message parse-time budget (R5-1-scan; the Criterion cases exist since `5713663`) | Header passes are linear and capped at 64 KiB per field (about 1 ms worst case per message); the `headers_hostile` benches would show a super-linear regression. |
| Step 4: a forged `scan_chunks` window makes the whole file's account list `corrupt` (S4-1 fix) | Fails closed like any damaged file; a new database is the way out. |
| Step 4: if the writer thread dies, a batch handed over through its permit is lost (chunk stays pending, its bytes missing from `imap_usage`) | Only a writer bug can kill the thread; the scan then fails and the next run fetches the chunk again. |
| Step 5: within `max(100, EXISTS / 50)` a server can omit UIDs from its `SEARCH` answers and get those rows deleted locally | The slack absorbs mail that arrives or leaves during the run; the rows come back through recovery (10,000 per run) and nothing changes on Gmail. A tighter check would fail honest syncs. |
| Step 5: a server whose `EXISTS` and `SEARCH` agree on a reduced or empty All Mail reduces or empties the local database (also Gmail's own IMAP folder-size limit setting, unverified) | D10: the server is the authority on what exists, and a percentage cap would block a legitimate trash move run (step 7). The data is a cache; `scan --restart` rebuilds it. |
| Step 5: net-zero disappearances are invisible to the count gate without `--verify` | Spec 05 fragile point 2; `--verify` is the escape. |
| Step 5: an unsolicited update without `UID` or outside the window during a changes command marks the run incomplete (exit 9) | Fails safe (the base stays, the next run reads the changes again); unverified on Gmail. |
| Step 5: orphaned label sets accumulate across syncs; the model heap cap is checked on appends only | At most one new set per row per run; honest Gmail creates few. A hostile server with a valid certificate can grow the file over many runs until the loader's caps refuse it. |
| Step 5: the live-model cache trusts a fingerprint of states and chunk summaries, not row content | Single writer per file by `<db>.lock`; a stale cached model converges at the next sync (spec 05 fragile point 11). |
| Step 5: a forged base, `last_full_scan_at` or chunk table steers the sync (skipped changes, syncs over an incomplete scan) | Whoever writes the file controls its meaning (step-1 rule); reads stay bounded, recovery is capped at 10,000 per run, `scan --restart` rebuilds. |
| Step 6: a row whose structure is unreadable or oversized is recorded as scanned and empty until `--rescan`, also when the cause was transient | One hostile message must not block its window for ever (D17, D21); the row is counted in `unreadable` / `oversized` and the UI says so. |
| Step 6: bisection reconnects without backoff; up to 256 oversized rows per run cost at most `2 + 2 ceil(log2 W)` requests each (19 or 21 measured for W = 1,000), and their failing responses count against the daily budget | Spec 06 A10 (approved): no framer cap is raised; the 256-row and 3,584-step caps, the 1.25 MiB retry reservation and the 90 % stop bound it; a recorded row is fetched again only inside the range of unscanned neighbours. Splits and narrowings are capped at 3,584 per run (S6-4, fixed). |
| Step 6: attachment sizes are estimates (D9) and a lying `octets` is only clamped to the row's size | Base64 line length is not in the structure; I30 keeps a 3 KB message from holding gigabytes. |
| Step 6: windows span gaps of up to 256 UIDs, so already scanned rows inside a range are downloaded again | Bytes only (about 450 B a row); fewer, larger windows. Since the S6-1 fix this costs requests and bytes, never a wrong row. |
| Step 7, S7-8 remainder (**accepted by the user on 2026-12-20**, spec 07 section 17 item 16, A14): the sender, size, date and sent status of a planned message come from local rows and are not checked with Gmail; the digest is unkeyed | Closing it needs `X-GM-LABELS` and the `FROM` header in the verification, a new read shape the user declined. A writer of the database can relabel rows and rewrite the record (probes P5 sent, h2, h3); drafts and starred mail stay protected by Gmail's own flags, the count and UIDs are checked, a click on the native window is still needed, and the mail goes to Trash for 30 days. |
| Step 7: no move can be confirmed on Linux (`rfd`'s GTK 3 dialog never returns the go answer) | Fails closed; the developer plans a fix for step 8. Not a user decision; recorded so that nobody reads it as a working Linux path. |
| Step 7: the native window can be made to appear again and again | Since round 25 a 3 s cool-down per account follows each refusal and a yes under 1 s is refused (S7-10); since round 26 it is one for the whole process and starts when the window closes (S7-11). One window at a time, Cancel is the default. |
| Step 8, S8-2 (accepted residual, orchestrator, 2026-12-22): WebView2 crash dumps may reach Microsoft according to the Windows diagnostic setting | Setting `IsCustomCrashReportingEnabled` needs `unsafe` COM code past wry. Measured: `crashpad-handler` starts with no `--url`. No upload has been seen, but none is disproven either. A dump of the page process can hold what is on screen. |
| Step 6: `persist_updates` rewrites whole rows from the live model to change two flag bits | It reuses the transactional step-5 writer; the model equals the database by the fingerprint rule; a count that disagrees at the end drops the model (S6-6). |

### Future-step design notes

| Id | Step | Note |
|---|---|---|
| F1 | 7 (implemented, round 23, with a deviation) | Implemented as a frozen list, a digest and a check on Gmail, not as a recomputation (spec 07 section 20 item 4): a recomputation could differ from what was shown. See "Step 7: the frozen list, its digest and the confirm code" and "Step 7: verification and observation". Round 24: S7-1, S7-7 and the draft half of S7-8 are fixed, the rest of S7-8 is accepted by the user; the desktop move also needs the native window. Original note: Before any `UID MOVE`, recompute the UID set from the confirmed rule against the in-memory model. Show the exact count and size, store a hash of the confirmed list and verify it. Never trust `state`/`confirmed_at` alone. The replay guard on `trash_move_items` is done (F6). |
| F2 | 3 (implemented, round 15) / 4 (implemented, round 17) / 5 (implemented, round 18) / 6 (implemented, round 19) / 7 (implemented, round 23) | Step 7 adds one read shape, `UID FETCH <set> (UID X-GM-MSGID FLAGS)`, and a separate write policy with two lines, `SELECT` of the armed `\All` and `UID MOVE` to the armed `\Trash` ("Step 7: what is now allowed on the wire"). Nothing remains of F2; the "remaining" notes below are history. Step 6 adds exactly one read shape, `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)`, sent only by the attachments worker ("Step 6: one structure read in the read-only grammar"); remaining: the trash move `UID MOVE` (step 7). Step 5 adds exactly two read shapes, `UID FETCH <lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <n>)` and `UID SEARCH UID <lo>:<hi>` ("Step 5: two more read shapes in the read-only grammar"); remaining: `BODYSTRUCTURE` (step 6) and the trash move `UID MOVE` (step 7). Step 4 adds one exact `UID FETCH … BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` shape: "Step 4: one `UID FETCH` shape in the read-only grammar". Remaining: the trash move `UID MOVE` (step 7) and the step-5/6 read shapes, each a new variant with its own constant. Original note: Step 3 implements the read-only design: "Step 3: read-only IMAP by construction" (types, lint, wire guard, fake-server log). Remaining for step 4: no string-built IMAP commands. Quote or literal-encode through the IMAP library, validate UID sets as numbers, and whitelist commands (`EXAMINE`, `UID FETCH … BODY.PEEK`, and `UID MOVE` only from trash move). Add a fake-server test asserting that no `SELECT` outside trash move, `STORE`, `EXPUNGE` or `BODY[` without `.PEEK` is ever sent (the fake already classifies `BODY[` / `RFC822` as `SetsSeen` and `assert_read_only` fails on it). Every new verb enters the guard grammar of `command.rs`, never a bypass. |
| F3 | 3 (implemented, round 15) | Implemented: "Step 3: `Secret` and token-free errors, logs and DTOs", "refresh token in the OS keyring only" and "OAuth installed-app flow" (the scope is the one IMAP requires; the access token is never persisted). Open: S3-4 (two call forms the `expose` check misses), partial zeroization (accepted). The original note: tokens live only in the OS keyring, behind a `Secret` type with redacting `Debug`/`Display` and no `Serialize`. Never put them in SQLite, `meta`, logs or error strings (`StoreError` and `CliError` embed full messages). Use loopback PKCE with `state`, and the least scope IMAP allows. S3-4 is fixed (`d4ccd2a`, verified in round 17); the scan adds no `expose` call. |
| G6-EXISTS | 3 (clamps implemented) / 4 (implemented, round 17) | Step 4: `EXISTS` above 10,000,000 is `mailboxTooLarge`, the plan is capped at 200,000 chunks before it is allocated, the model reserve is `try_reserve_exact` capped at 10,000,000 rows, and the writer refuses rows beyond `EXISTS + 1,000` ("Step 4: scan caps and hostile counters in the engine"). Original note: Step 3 clamps `EXISTS` / `RECENT` (≤ 50,000,000), `UIDVALIDITY` / `UIDNEXT` (≥ 1) and `HIGHESTMODSEQ` (≤ 2^53−1) in `status.rs`. Step 4: still use `Model::try_reserve*` for anything sized from those counters. |
| F4-IMAP | 4 (implemented, round 17) / 6 (round 19) | Round 19: step 6 raised **no** cap for `BODYSTRUCTURE`; a window whose answer is over the caps is bisected down to the one row, which is recorded as oversized (D21, "Step 6: bisection of an oversized window"). The note below about a per-command raise is therefore not needed for step 6; any future raise still needs a review. Step 4 fetches only `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]`, keeps the 256 KiB line, 1 MiB literal and 1.25 MiB response caps at both layers, adds 128 MiB and 300 s per command, and passes the header through `split_header_block` ("Step 4: streaming FETCH reader bounds"). Remaining: a step-6 `BODYSTRUCTURE` larger than 1.25 MiB needs a per-command raise, never a removal. Original note: Step 3 caps each line (256 KiB), each literal (1 MiB) and each whole response (`max_response`, 1.25 MiB; S3-1 fixed in round 16) in `ResponseFramer`. Raise them per command in step 4, never remove them. Fetch only `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]`, cap literal sizes at the IMAP layer too, and pass values through `split_header_block`, which caps them at `MAX_HEADER_BYTES`. |
| UI-render | 2 (implemented; S2-1..S2-6 fixed in rounds 13–14) | Done in step 2: "Wire-level sanitizing and display enrichment", "Untrusted text in the React UI" and "Store error mapping". The original requirement was: render strings with `<bdi>` / `unicode-bidi: isolate`. Show the Punycode host and a badge when `Address::is_suspicious()`, and warn on `name_impersonates_address()`. Show `Timeout` as "too slow" with its operation, never as "corrupt", and `outOfMemory` as a resource error. |
| UI-watchdog | 2 (not needed yet) | The step-2 shell opens one `Store` per `init` and drops it right after `load_model` (`core.rs:L200`), so it never pools stores. The note stands for a future pooling UI: one watchdog thread per `Store` is fine for the CLI. A pooled UI should share one watchdog. |
| UI-open | 2 (implemented in the shell) | The shell opens `--db` / `WHOSMAILING_DB` with `Store::open_read_only` ("No path from the webview"). The rule stands for later writers: open any DB not created by this app instance (sync folders, imports) with `Store::open_read_only`. Memory stays bounded by the bytes on disk. Use `Store::open_existing`, never `Store::open`, for a DB that must already exist. |
| UI-lock | 2 / 4 (implemented, round 17) | Step 4 moved the lock into `whosmailing-store` (`DbLock`, same code) and the CLI and shell scans hold it ("Step 4: `<db>.lock` in the store"). S4-2 (a cancelled start released it early) is fixed by `4d6e47e`; the account write still does not take it (accepted). Original note: Step 3's account write (one row, CLI `auth login` and shell `account_login_start`) does not take the lock (spec 03 §7, accepted). Any writer that replaces or rewrites a DB (UI import, reset, a future `scan` command) takes the same `<db>.lock` as `demo generate` (`db::lock_target`, or move it into the store), so the CLI and the UI exclude each other. If the sidecar is moved into the store, keep `open_lock_file` as it is (`O_NOFOLLOW | O_NONBLOCK`, reparse-point refusal, `FILE_FLAG_OPEN_REPARSE_POINT`, regular-file check). |
| IDN-TLD | 2 | Done in round 6 for `.tr`, `.az` and `.is`. Extend `NATIVE_LETTERS` only for a letter that is in the national alphabet of that ccTLD *and* whose skeleton is one ASCII character. A letter with a longer skeleton is never flagged, so its entry is dead (as `ð` / `Ð` are today). The UI should still show the Unicode form next to the Punycode form for every IDN sender, flagged or not, so `ısbank.com.tr` stays visibly different from `isbank.com.tr`. |
| R5-1-scan | 4 (benches implemented, round 17 addendum; budget not implemented) / 5 | `5713663` adds the Criterion group `headers_hostile` in `crates/headers/benches/parse.rs` (`[IPv6:]` × n, `@[IPv6:"](` × n, the 13,107-start `[A.B.` run, `a@[IPv6:::1], ` × n at 1–64 KiB, through `first_address` and `parse_address_list`; not rerun by the auditor). The per-message parse-time budget does not exist; accepted (linear, capped passes). Original note: Keep a per-message parse-time budget in the IMAP scan anyway (headers are capped and linear, but the scan loops over hundreds of thousands of messages). Add criterion bench cases with 64 KiB values of `[IPv6:]` × n, `@[IPv6:"](" ` × n and a 13,000-start `[A.B.` run, so a regression in `next_ipv6_literal` or `rewrite_ipv6_literals` shows up. |
| IPv6-mail-parser | any (dependency update) | The sentinel design relies on `mail-parser` parsing `[198.51.100.77]` as an ordinary domain literal and returning it unchanged as the host. Re-run `ipv6_oracle.rs`, `linear_cases.rs` and `qa/qa_round8.rs` on every `mail-parser` upgrade. If a future version parses bare IPv6 literals itself, drop `rewrite_ipv6_literals` rather than stack a second fix. Never reintroduce a write-back from decoded text (R7-1..R8-2). |
| Host-migration | 4 (before real data) | Hosts written before `f00614f` are Unicode, hosts written before `bdb38af` may be non-LDH, and hosts written before `f61dd99` may be `[IPv6:…]` where new scans give `[ipv6]`. Re-canonicalize them on reload, or migrate them, so one domain keeps one key. |
| CI | infra | There is no CI yet. When one exists, run `make ci` on Windows and on a Unix runner (so the `cfg(unix)` tests for G8 and G10 run), with cargo-deny installed so `security` cannot print `SKIPPED`. |

## Rules the IMAP, OAuth and UI steps must honour

These are design requirements, not implemented protections. Step 3 implemented F2 for its commands and F3
(see the step-3 sections), step 4 for the scan's `UID FETCH` (see the step-4 sections), step 5 for the
`CHANGEDSINCE` read and the windowed `UID SEARCH` (see the step-5 sections), step 6 for the `BODYSTRUCTURE` read
(see the step-6 sections), step 7 for the trash move (see the step-7 sections); the rules below bind any later step.

- **Read-only by construction (F2).** Open mailboxes with `EXAMINE`, fetch with `BODY.PEEK[…]` only, and
  send `SELECT` and `UID MOVE` only from the trash move, with a frozen, user-confirmed and verified UID set (F1). Never send
  `STORE`/`EXPUNGE`. A fake-server test asserts the command log.
- **No string-built IMAP commands.** Mailbox names come from the server and from a DB file that may be
  hostile. Quote or literal-encode them through the IMAP library, and validate UID sets as numeric ranges.
- **Server data is hostile input.** Cap literal sizes. Parse addresses only through `whosmailing_headers`,
  which caps input bytes and address counts (F4). Sanitize names and hosts only with `whosmailing_headers`
  (`is_invisible_or_control`, `canonical_host`). Clamp `EXISTS`, `UIDNEXT` and `HIGHESTMODSEQ` before any
  reserve or allocation.
- **Every new store read goes through `Store::read_guard`**, maps errors with `harden::hostile`, checks
  strict key order where the table has a key, and collects with `push_bounded`. Writes stay unarmed. New
  free-text columns get a `check_free_text` / `check_max_len` limit on write.
- **Tokens (F3).** Keyring only, behind a redacting `Secret` type. Use loopback PKCE with `state` and the
  least scope. New code that needs a token goes through `Secret::expose` in an allow-listed file, and a new
  logger needs a redaction policy before it is installed (spec 03 §2).
- **Passwords (step 9, I60 to I66).** Only an `AppPassword` (16 letters `a` to `z`) is accepted, parsed before any
  network, keyring or database access. It is a `Secret` from the first statement, stored only in the keyring under
  `apppassword:`, and sent only as the SASL line of `AUTHENTICATE PLAIN` on a connection whose guard is bound to PLAIN,
  after `AUTH=PLAIN` was announced. Never `LOGIN`, never an argument or an environment variable, never in a DTO. Every
  connection gets its credentials from `credentials.rs`, and a refused app password is never retried in the process.
- **The IMAP write guard is the only door.** A new read is a new `ReadOnlyCommand` variant parsed by the guard; a new
  write line in `TrashMoveCommand` is a user decision (A1, A2). Never `#[allow(clippy::disallowed_methods)]` outside
  `raw.rs` (`trash/` needs no exception). Keep bounding each *response*, not only each literal (`Limits::max_response`, S3-1).
- **The UI renders strings itself.** Isolate bidi, show Punycode for suspicious hosts, flag in-name
  addresses (G3), and show `Timeout` as "too slow", never as "corrupt" (G22).
- **Database files from elsewhere** go through `Store::open_read_only`. Code that must not create a DB uses
  `Store::open_existing`.
- **One writer per DB file.** Every replace or rewrite holds `<db>.lock` (UI-lock), and refuses with `busy`
  rather than waiting.
- **Header parsing stays linear.** Any new pass over header bytes needs a release-mode timing test with a
  64 KiB adversarial value (R5-1). Prefer letting `mail-parser` do the lexing (as the IPv6 sentinels do)
  over a second lexer that must agree with it: the round-5/6 bracketing lexer failed on that twice (R5-1,
  R6-1). Never write text back into what `mail-parser` decoded: encoded words, quoted-pairs, folds and
  charsets whose output depends on the rewritten bytes (even their length) let the sender spell any marker
  (R7-1, R7-3, R8-1), and the write-back multiplies (R7-2, R8-2). Map a field to a constant, as `build`
  does for the sentinel host, and only from that field's own value.

## Threats knowingly left uncovered (step 3, spec 03 §15)

Not protected by code in step 3; each is a decision, an external constraint or unverified:

- **Google "Testing" mode** (§15.1): refresh tokens of an unverified external app expire after 7 days
  (`authRevoked`); `https://mail.google.com/` is a restricted scope and the app is not verified. The user
  must click through the unverified-app warning (§15.2), which is also what a phishing clone would show.
- **Broad scope** (§15.3): the grant allows "read, compose, send and permanently delete". WhosMailing's
  restraint is enforced only by its own code (I4); anyone who steals the refresh token and the client
  credentials has full mailbox access until the grant is revoked.
- **Consent at every login** (`prompt=consent`, §15.4) and **typed address vs chosen account** (§15.5):
  detected only after the exchange, then revoked.
- **`HIGHESTMODSEQ` behaviour of Gmail** (§15.6) and **`async-imap` throughput** (§15.7): unverified until the
  real-account check and step 4.
- **Keyring portability** (§15.9): macOS (prompts) and Linux Secret Service are unverified; WSL and headless
  Linux get `keyringUnavailable` (no file fallback by design).
- **`open` on other platforms** and **managed PCs** (§15.11): the PowerShell launcher may be slow or blocked;
  macOS and Linux launchers are unverified.
- **Loopback blocked by a security product** (§15.12): ends in `authTimedOut`.
- **`oauth2` 5.0.0 age and its unmaintained `chrono`** (§15.13); **TLS feature unification** with Tauri's
  reqwest (§15.14): a future Tauri plugin that makes HTTP requests must be reviewed as a new endpoint (I1).
- **Gmail limits** (§15.15) and **a hidden `\All`** (§15.16): step 4 must respect the connection cap and
  refuse to scan when `missingSpecialUse` is not empty; step 3 only reports it.
- **`aws-lc-sys` builds** on Linux and macOS (§15.19): unverified.
- **No real Google endpoint and no real keyring were exercised in this audit** (round 15 used the fake Gmail,
  scripted TLS servers and `MemoryStore` only, as the brief requires).

## Threats knowingly left uncovered (step 4, spec 04 §17)

Not protected by code in step 4; each is a decision, an external constraint or unverified:

- **Gmail's real limits** (§17.4, §17.6, §17.17): the `THROTTLED` / `BYE` texts, the daily-limit counting (UTC
  versus Pacific day, other clients' share) and the 15-connection cap shared with the user's mail clients are
  unverified on a real account; the 10 % margin, the backoff and the clean stops are the mitigation.
- **Token validity beyond one hour** (§17.5): connections are recycled at 45 minutes; a scan over an hour was
  never run against Google.
- **Hidden folders** (§17.3, D1): `\All` or `\Sent` hidden from IMAP refuses the scan; a hidden Trash, Junk or
  Drafts only warns. Spam and Trash are never scanned, so their share is absent from the treemap.
- **The server is trusted for framing and data**: anyone who holds a certificate for `imap.gmail.com` that
  `webpki-roots` accepts can feed the scan any rows, counters and labels within the bounds above (no pinning,
  step-3 decision).
- **The database is trusted for its meaning**: a copied or crafted file can claim ranges as done or hold foreign
  rows; open-time validation and bounded reads keep it safe, not truthful.
- **Memory between the network and the writer** is bounded by counts, not by bytes (see the accepted rows).
- **The real-account check of spec 04 §18** was not part of this audit: round 17 used the fake Gmail, in-memory
  transcripts and scratch databases only. The Unix lock tests were not run (Windows host), and `make ci-all`,
  `make lint` and the vitest suites were not rerun by the auditor.

## Threats knowingly left uncovered (step 5, spec 05 §17)

Not protected by code in step 5; each is a decision, an external constraint or unverified:

- **Gmail's real `CONDSTORE` behaviour** (§17.1, §17.4, §17.5, §17.7): whether a label change or a read mark moves a
  message into a `CHANGEDSINCE` answer on All Mail, whether an expunge moves `HIGHESTMODSEQ`, the shape of `* SEARCH`
  on a window and unsolicited `FETCH` lines are unverified on a real account. A silent label change would only be
  fixed by a rescan; an unknown answer shape fails the sync, never corrupts.
- **The server is the authority on what exists** (D10): the totals check catches damaged answers, not a consistent
  lie. A certificate-holding attacker, a Gmail bug or Gmail's own IMAP folder-size limit can make a sync reduce
  the local copy; nothing on Gmail changes and a rescan rebuilds it.
- **Local deletions are not reversible locally**: removed rows are deleted from the database, not kept in a trash;
  the copy on Gmail and `scan --restart` are the recovery path.
- **Memory between the network and the writer** stays bounded by counts, not bytes, for row batches (the
  step-4 rows); change batches have a byte cap (it undercounted until step 8, S5-3).
- **The live-model cache** is not checked against row content (spec 05 fragile point 11).
- **The real-account check of spec 05 §18** was not part of this audit: round 18 used the fake Gmail, scratch
  databases and a throw-away probe crate only (no real Google endpoint, no OS keyring). The Unix lock tests,
  `make ci-all`, `make lint`, the vitest suites and the sync benchmark were not rerun by the auditor; the
  1M-message memory and timing figures are the developers' (`docs/bench/2026-12-13-sync-windows-x86_64.json`).

## Threats knowingly left uncovered (step 6, spec 06 §18)

Not protected by code in step 6; each is a decision, an external constraint or unverified:

- **Gmail's real `BODYSTRUCTURE`** (§19): the real-account check of 2026-12-14 and 2026-12-15 (README, run by the user
  with the CLI, not by the auditor) read one real mailbox, with no row unreadable or oversized and
  `HIGHESTMODSEQ`, `EXISTS` and `UIDNEXT` unchanged. Still unverified on Gmail: oversized or unreadable structures, a
  real `THROTTLED`, and whether kinds, counts and sizes match Gmail's own. A different shape makes rows unreadable,
  never a write.
- **The sender controls the structure within Gmail's limits**: a message with thousands of named parts makes its
  row oversized (bisection cost, D21), and the
  disposition, file name and media type decide the attachment kind and the counts. Sizes are estimates and only
  clamped (I30). None of this reaches another row (S6-1 is fixed).
- **The server is trusted for framing and data** (as in steps 4 and 5): a certificate-holding attacker can record
  any attachment summary within the bounds, mark rows unreadable or oversized, or spend the daily budget.
- **The model cache trusts its fingerprint** (D14): a foreign process that changes rows or flags without moving a
  state, a chunk or `rev` is not seen when the pass is planned. The check at the end of a pass compares counts and
  drops a model that disagrees (S6-6); a sync or a scan has no such check, and equal counts hide it.
- **The audit's reach**: round 19 used the fake Gmail, in-memory transcripts, scratch databases and two throw-away
  probe crates; rounds 20 to 22 the same, plus scratch copies of the sources with one fix removed each (no real Google
  endpoint, no OS keyring). Not rerun by the auditor: `make ci-all`, `make lint`, the vitest suites,
  `make bench-attachments`, the Unix lock tests. Rerun in round 20 on `e373bab`: every test of `mailscan-imap`,
  `-store`, `-engine` and `-fake-imap` (1,506 passed, 0 failed, 8 ignored), the CLI `attachments_cli` (19) and
  `sync_cli` (32, the key-set test that failed in round 19 included). Rerun in round 21 on `d2cb8ef`: every
  test of `mailscan-store` and `-engine` (705 passed, 0 failed, 8 ignored) and `attachments_cli` (19); the `imap`,
  `fake-imap`, `sync_cli` and shell suites were not rerun. Rerun in round 22 on `88e5464`, in a scratch export: every test of
  `mailscan-store`, `-engine` and `-bridge` (830 passed, 8 ignored, 1 failed only because the export leaves out the
  `app/src` file it reads), `attachments_cli` (19) and `sync_cli` (32); the `imap`, `fake-imap`, shell and UI suites
  were not rerun.

## Threats knowingly left uncovered (step 7, spec 07 §17, §21)

Not protected by code in step 7; each is a decision, an external constraint or unverified:

- **Trash is not for ever**: Gmail deletes a message 30 days after the move. WhosMailing has no undo and no reminder; a wrong
  move that nobody notices for 30 days is a permanent loss.
- **Gmail's real `UID MOVE`** (corrected in round 30): the user ran one on 2026-12-22, and its messages reached the Trash.
  It also showed that a session opened before the move keeps seeing the messages (see "Step 7 amended"). Still
  unverified: the exact answer (`COPYUID`, `EXPUNGE`), whether `NOOP` is enough, the largest set accepted, and the
  labels kept in the Trash. The outcome rests on the observation, not on these. No agent ran it.
- **A compromised webview** can plan and start any batch of any connected account and make the native window appear
  when it wants (held back by a 3 s process-wide cool-down after each window that did not end in a yes); it cannot
  answer the window, which names the account and warns about sent mail since round 25. A person who clicks "Envoyer à
  la corbeille" on a window they did not expect moves what it lists.
- **A writer of the database file** can make the window show a false label, sample, period and size and plan sent mail
  under another sender (S7-8 remainder, **accepted by the user** on 2026-12-20); drafts and starred mail stay
  protected by Gmail's flags and a click is still needed.
- **Linux and macOS**: the native window is unbuilt on macOS and cannot confirm on Linux (fails closed).
- **The server is trusted for data** (as in steps 4 to 6): it can hide items from the verification, which only
  shortens what moves, or falsify an observation, which makes the local copy and the report wrong.
- **The positive path of `--real-account`** is never run by a test (D14), and the engine's `trashHidden` refusal has no
  trash move test.
- **The audit's reach, round 31**: reading of `3b0f711`, `3beb081`, `dc3e7d4`, `8ec9c76` and `f32bb6e` (not run after
  `f32bb6e`); no source of the engine,
  store or shell changed in the range. Run: the engine's `qa_obs::` (16 passed) and two vitest folders (84 passed). Not
  run: the CLI suites `s7_12` and `s7_13`, `make ci-all`. No real account, no network beyond loopback, no window opened.
- **The audit's reach, round 35**: `git diff -M 072f5f1 9385a81` (291 files), compared token by token by a script and read
  where something was left; `005af48` and `26d7a47` change documents only. On an export of the commit: checks 2, 3, 4, 6, 7,
  8 (sources), 9 (b, d) and 10 clean (1,025 files), then 38 violations for `check_network_surface.py` (checks 2, 6, 7, 8 and 10) and 19 for
  `readonly_source_scan`, `credential_seam_scan` and `network_surface`, all caught. On the shared checkout: the script's
  self-test (79), `mailscan-imap --lib` (292), and the `trash` unit tests of `mailscan-store` (13) and `mailscan-bridge`
  (19), all passed. By comparison of the two versions, not by a violation: the paths banned by `clippy.toml`, and
  `lockdown_browser` and the shell's `capabilities`, which were read, not run. Not covered: the checks of
  `make check-net` on the release dependency graphs (1, 5, 8 c), `dist/` and the workflows, the engine, CLI, shell and fake end-to-end suites, the vitest suites, the running app and its
  window, a database written by 0.10.0, `make ci-all`.
- **The audit's reach, round 30**: reading of `a0009bc`, `cb1b33f` and `6dbb789` on `fix/purgatory-observation`, and of
  the end of a run and the rerun decision. Run on the shared checkout (fake Gmail on loopback): the four suites listed
  in "Step 7 amended", all passed. No real account, no network beyond loopback. Not covered: Gmail itself; the QA tests
  being written in parallel; a kill injected between the rounds beyond QA's cancel test; the vitest suites; `make
  ci-all`.
- **The audit's reach, round 26**: a scratch export of `15b6594` with its own target directory, deleted at the end; no
  window opened, no network. Run there: the whole `mailscan-app` package (194 passed, the auditor's probe included).
  `make check-net` on the shared checkout: ok (907 files). Not run in round 26: the engine, store, imap, fake-imap and
  CLI suites (no file of theirs changed since round 25 except the moved store tests, which the docs commit
  regrouped), `cargo deny` (no dependency changed).
- **The audit's reach, round 25**: a scratch export of `8a8d6ba` outside the tree with its own target directory,
  deleted at the end; fake Gmail on loopback; no window opened. Run there: the whole `mailscan-app` package (193
  passed, the auditor's probe included), `mailscan-engine --test trash` (105 passed, 2 of them the auditor's
  probes h4 and h6), then the QA-3 probe alone and the cool-down probe. `make check-net` on the shared checkout: ok
  (910 files, 56 self-tests). Not run in round 25: the other engine, store, imap, fake-imap and CLI suites, `cargo
  deny` (no dependency changed since round 24), the window on any OS, the benchmark itself.
- **The audit's reach, round 24**: scratch exports of `40a1b57` and `faebb74` outside the tree, own target directory,
  fake Gmail on loopback, no window opened, no real account or database. On `40a1b57`: every test of
  `mailscan-engine`, `-store`, `-imap` and `-fake-imap` (1,918 passed, 0 failed, 8 ignored, 15 of the passes being the
  auditor's probes), the whole `mailscan-app` package (183 passed, the auditor's render probe included), the CLI
  `trash_cli` and `trash_args` (31 passed); `check_network_surface.py` on a clean export (ok, 897 files, 56
  self-tests); `cargo deny` offline on the shared checkout. The tracked permission files were unchanged by the shell
  build. Not covered: the window itself on any OS (the orchestrator's manual check on Windows is relied on), Linux and
  macOS builds, the vitest suites and the UI changes of `f265b50` (not reviewed), `make lint` and `make ci-all` (QA ran
  them), the QA files that were still untracked on the shared checkout, `make security` with a fresh advisory fetch
  (no network beyond loopback).
- **The audit's reach, round 23**: the fake Gmail on loopback and scratch exports of `3855480` with throw-away probes.
  Run there, with the QA suites present on 2026-12-20: every test of `mailscan-imap`, `-fake-imap` and `-store` (1,280
  passed, 0 failed, 6 ignored) and of `-engine` (573 passed, 0 failed, 4 ignored), the CLI `trash_cli` and
  `trash_args` (31 passed), the shell's `capabilities`, `commands` and `qa_trash` (32 passed). Two of the
  ignored tests are QA findings on step 7: the one of S7-7, and one on the unchecked batch-state setter. `cargo deny`
  was run offline against an advisory database of 2026-12-17 (advisories, bans, licenses, sources ok). Not run: the
  vitest suites and any real webview, the other CLI and shell suites, `make lint`, `make ci-all`, the benchmarks, the
  Unix lock tests. The UI code was not reviewed beyond a search for the typed count.

## Threats knowingly left uncovered (step 8, spec 08 §19)

- **The web view engine is third-party code**: a later WebView2 can add traffic that the arguments do not stop. Only a new
  measurement would show it. WebKit on Linux and macOS was never measured.
- **A replaced download**: nothing is signed, so someone who replaces both the file and `SHA256SUMS` is not detected.
- **GitHub sees the source and the build logs** of a CI run, never data; a compromised pinned action could alter a
  test artifact, but has no secret and no write access.
- **Linux and macOS packages** are unverified on a desktop.
- **The audit's reach, round 27**: reading of the diff; the installer script and executables already built on the machine
  were read, not run. Run: `cargo test` for the client (7 tests), the byte cap (4), the lock tests of the trash move (2)
  and the shell's `lockdown_browser`, `capabilities` and `qa_trash` (35), all passed; the 111 script tests;
  `make check-net` on the shared checkout (ok, 962 files). **The browser probe went beyond loopback:** although all its
  targets were local, headless Edge's own log also listed an address of the local network and a Microsoft IPv6
  address on port 443. It ran 12 times with empty profiles and was not repeated. Its logs
  were deleted with the profiles, so whether data was sent is unknown. This is Edge, not the app: whether WebView2 does
  the same is for the measurement of the packaged app to say, with S8-4 fixed. Not covered: that measurement, an install,
  an uninstall, a crash of the web view, CI runs, `make security`, the vitest suites, `make ci-all`, the QA files of step
  8 still untracked, and the icons.
- **The audit's reach, round 28**: reading of the four fix commits and `0d9399d`. Run: the 147 script tests and the 75
  self-tests of check 9; `make check-net` on the shared checkout (ok, 968 files); the clean guards in a scratch copy of the
  Makefile with throwaway files (10 cases); pure probes of check 9, the net log reader, the path needles and the command
  printing; byte searches of the local WebView2 runtime (event names and switches) and of the remapped CLI. **No network
  probe, no build, no installer, no app run, no `make clean*` in the repository.** Not covered: the packaged app and the
  installer of the build in progress (path scan, net log); whether `--webrtc-ip-handling-policy` works; the installer
  check itself (never run); the UI part of `fc35b2f` beyond the shell and bridge diff; the QA suites of `e68b8b2`;
  `cargo test` of the shell (only the diff was read); `make ci-all`.
- **The audit's reach, round 29**: reading of `b3c01dc`, `a502a07` and `befc08b`. Run: the script tests (all passed, one
  skipped) and `make check-net` on the shared checkout (ok, 974 files; check 9 (f) ran against the `origin` remote, the
  "skipped" line came from a self-test); the clean guards in a scratch copy of the Makefile (a top-level `realdata`
  folder refuses; `TARGET_DIR` of `./`, `.`, `target/..` and the absolute root refuse); pure probes of the path needles
  and the command printing. Diff review of check 9: no rule was removed or loosened. Two self-test fixtures changed only
  their indentation, because of the new job parser. Nested archives and `..` members are now stricter. Taken from the
  coordinator, not run by the auditor: the WebRTC probe, the path scan of the rebuilt packages, the installer smoke (box
  unticked) and the 180 s net logs. Not covered: the ticked uninstall, a net log that proves a real UDP send is logged,
  the vitest suites, `make ci-all`.

## Threats knowingly left uncovered (step 9, spec 09 §13)

- **An app password is broader than the OAuth grant** (T7): full IMAP access to the mailbox (read, send, delete), no
  scope and no expiry, until the user removes it at Google or changes their Google password. WhosMailing cannot revoke it.
  Read-only is enforced on our side (I4), not by the credential.
- **A real Google password with the app-password shape** (T1) passes the filter: 16 lowercase letters once spaces are
  removed.
- **JavaScript and the IPC** (R1): the typed value stays in the web view's memory until garbage collection, and a
  compromised page could read the field while it is filled. The CSP and the lock-down make that unlikely, not
  impossible.
- **The clipboard** (R2): Windows clipboard history and the cloud clipboard may keep the pasted value.
- **Process memory, swap, hibernation and crash dumps** (R3): copies in `async-imap`, rustls, Tauri, the standard
  library's stdin buffer and the keyring API are not wiped.
- **Lock-out across processes** (T6): one failed attempt per CLI command and per start of the app, with no persisted
  memory of a refusal. Gmail's thresholds are unknown.
- **Phishing** (T11): a fake "WhosMailing" that asks for app passwords cannot be prevented by the app; the release is
  unsigned.
- **Unverified on real Gmail**: U2 to U12 of spec 09 section 19, among them PLAIN with a real app password, the
  app-passwords URL, the lock-out thresholds and the absence of a "save password" offer in WebView2.
- **The audit's reach, round 34**: reading of `git diff 2778f16..0be9aaa -- crates app/src app/src-tauri scripts
  Cargo.toml Cargo.lock` (`b84113f` is file moves) and of `be3084d`; keyring 3.6.3's Windows target format. Probes of
  the CLI guard with the existing debug binary (built after `a207717`) and fake values, on command lines that clap or
  the guard refuses before any file, keyring or network access. No build and no test run: a full run was using
  `target/`. Not covered: the unit tests of the new walk and of `1fe262b` (read, not run), the vitest suites of
  `d6895e2`, the release bump `0be9aaa` beyond its file list.
- **The audit's reach, round 33**: reading of `git diff 902ec3b..9efdab1 -- crates app/src app/src-tauri scripts` (the
  last commit is file moves). Run on the shared checkout, fake Gmail on loopback only: the `app_password` unit tests of
  `mailscan-auth` (10), `mailscan-engine` `app_password` (30), `qa_step9` (21) and `credential_seam_scan` (6), the
  CLI's `auth::` unit tests (11), `app_password_cli` (6) and `auth_leaks` (9), `mailscan-app` `accounts` (27),
  `capabilities` (9) and `lockdown_browser` (4), all passed; `make check-net` ok (1,023 files). Probes of the CLI guard
  with the existing debug binary and fake values, on command lines that clap refuses before any file, keyring or
  network access. No real account, no real password, no window opened. Not covered: QA's uncommitted CLI suites, the
  vitest suites of `249a5e7` and `7617b2e`, the moved test folders beyond their file list, `make ci-all`.
- **The audit's reach, round 32**: reading of `main..d9fa46c` (spec 09, `net`, `auth`, `imap`, `engine`, the shell, the
  UI of the accounts, the CLI, check 10, the `rpassword` 7.5.5 sources) and of wry 0.58.2's WebView2 settings and keyring
  3.6.3's Windows persistence. Run on the shared checkout, fake Gmail on loopback only: `mailscan-auth --lib` 74,
  `mailscan-imap --lib` 292, the engine's credential unit tests 4, `mailscan-engine --test app_password` 24,
  `--test credential_seam_scan` 6, `--test trash app_password` 2, `mailscan-fake-imap --test app_password` 22,
  `mailscan-cli` `app_password_cli` 6, `auth_cli` 12, `auth_leaks` 9 and the `password_input` unit tests 4,
  `mailscan-app` `capabilities` 9 and `accounts` 27, all passed; `cargo deny --offline` (licenses, bans, sources,
  advisories) ok; probes of check 10 in Python. `make check-net`: self-test ok (79), and the real run failed only on
  the untracked QA file `crates/imap/tests/qa_step9.rs:230` (a `ya29.` sentinel, QA's work in progress, not a file of
  the branch). No real account, no real password, no network beyond loopback, no window opened. Not covered: the
  uncommitted docs (guide, Google set-up) beyond a reading of the guide's app-password chapter; QA's untracked
  `qa_step9` suites; the vitest suites of the accounts UI; a heap inspection behind S9-1 (reading only); the
  interactive prompt; WebView2's autosave in a running app; `make ci-all`.

## Threats knowingly left uncovered (product rename, spec 11 §12)

- **Credentials left by MailScan** (D3): see "Step 10: new storage names". Only the user can delete them, or cancel them at
  Google.
- **Two programs on one account**: each counts only its own download against Gmail's daily limit, and each has its own
  refusal gate, so a refused app password can be tried once by each.
- **The new name is not a proof of origin**: the packages are still unsigned (T11).
- **The audit's reach, round 36**: reading of the mapped diff of `bd4177d~1..d956c22`, of the NSIS script generated for
  0.10.0 and of the fixture, table by table (fake addresses under `example.com` and `.test`, no user or machine name, no
  path, no password). Run on Windows, fake Gmail on loopback only, all passed: `whosmailing-store` `compat_0_10` (2) and
  the digest unit tests (8), `whosmailing-net` `network_surface` (4) and `qa_step3` (8), `whosmailing-imap`
  `readonly_source_scan` (20), `whosmailing-engine` `app_password` (33) and `credential_seam_scan` (6),
  `whosmailing-auth --lib` (74), `whosmailing-app` `capabilities` (10), `confirm` (12) and `lockdown_browser` (4),
  `scripts/tests` (232, 1 skipped), `make check-net`'s script (self-test 83; 1,028 files), `cargo deny --offline` (the two
  known unmaintained warnings). The debug CLI on a copy of the
  fixture: the main file stays byte-identical, and SQLite adds an empty `-wal` and a `-shm` next to it. Two of those
  commands (`trash status`, `auth status`) looked up the test address `user@example.com` in the real keyring, under the new service name only, and found
  nothing. Not covered: the vitest suites, `make ci-all`, Linux and macOS, a `dist.py` build, an install or
  uninstall, a running window, the documentation commit `913c6a2` beyond the guide's steps.

## Threats knowingly left uncovered (languages, spec 12)

- **A wrong translation**: no test can tell that a sentence is false or weaker. The French and English texts were compared
  key by key in round 37 (448 of the page, 24 of the window); a later edit is not.
- **The language as a lever**: a hostile page can pick the window's language (accepted, see "Step 11: the window").
- **The audit's reach, round 37**: an export of `31f1b8b` outside the repository, on Windows. Passed there: the shell's
  suites and the bridge's, the whole vitest `unit` project (1,379), `scripts/tests` (239, 2 skipped),
  `check_network_surface.py` (self-test 83, then the real run on 1,052 files; check 9 (f) skipped, the export has no
  remote), `locale_sheet.py --check`, `cargo deny` and the generated bindings, equal to the tracked file. Read only: the
  guides of `73e0bec`, for their warnings. Not covered: the commits after `31f1b8b`, the engine and CLI suites, the
  `headless` vitest project, `make ci-all`, Linux and macOS, a package build or an install, a running window or app, a
  screen reader, Gmail's own English labels. No account, database, keyring or app password was used.
- **The audit's reach, round 38**: an export of `ba192fe`, on Windows. Passed there: the shell's suites, the bridge's, the
  vitest `unit` project (1,485) and `tsc`; in the checkout, `scripts/tests`, `locale_sheet.py --check` and
  `check_network_surface.py`. Not covered: the later commits (guides, version 0.11.0), the engine and CLI suites, a package
  build, a running window or app. No account, keyring or app password was used.

## Threats knowingly left uncovered (public release, spec 10 §12)

- **T1, a trojaned look-alike**: the direct downloads are unsigned and most users will not compare a hash. A matching hash
  proves that a file is intact, not who made it. The Store's identity is the only anchor.
- **T2, the author's identity**: it still depends on the user: the publisher name accepted at Microsoft, the account that
  pushes and publishes the release, the time zone of a commit, the text of the documents. The source archive also
  carries the id of a private commit (`git archive` writes it), which leads nowhere without that repository.
- **T3, values in the repository**: check 11 (d) works only when it runs with the variables set.
- **T4, a broader manifest**: closed for elements, attributes, the application and capabilities, open for other values.
- **T5, other network behavior once packaged**: the layout can be measured outside a package identity only. A later WebView2
  can change it. Its crash reports are not stopped, and the pages say so.
- **T6, a secret left after uninstall**: Windows keeps the `WhosMailing.Store` entries. Only the text says to sign out first.
- **T7, Google may end app passwords**, or object to an app that asks for one. Nothing technical answers that.
- **T8, a script that publishes**: check 11 (b) catches the plain forms only.
- **T9, a page that says more than the code**: only a reader sees it (S10-2 and S10-3 were found that way). The privacy page is read again at each
  release.
- **T10, the source place disappears**: the archive sits next to each download, on the same host.
- **The audit's reach, round 39**: reading of the diff in both languages (the French guide's Store texts only by comparison),
  of tauri 2.13.0's data folder code and of two public Microsoft pages. Passed on Windows: the unit tests of `channel.rs`
  (10), the Store test of `core.rs`, the client-file test of the engine, the shell's `capabilities`, `confirm` and
  `lockdown_browser`, `scripts/tests` (320, 10 skipped), `check_network_surface.py` (self-test 90, then the real run). Site and
  source scripts were tried in a scratch folder with fake release files and planted violations; the packages already in
  `target/msix-trial/` were read; the executable of the latest one was started three times with a bad marker or variable, in
  a redirected profile, and ended at once. Not covered: a package registered or installed, the probe, a run of the Store
  version with a window, `smoke_dist.py --layout`, `make dist`, `make security`, `make ci-all`, the publishing steps
  themselves, the legal texts, the UI suites. No account, keyring entry or real profile was used.
- **The audit's reach, round 40**: reading of `8fd2178..af675cb`, both guides in full for steps 5 to 12, and the uncommitted
  corrections of script paths in `docs/PUBLISHING*.md` and `docs/RELEASE.md`. Passed on Windows: `scripts/tests` and check
  11 (a) to (d) on the checkout. Planted violations went through the check functions, in memory or in scratch folders and
  repositories. Not run: cargo (so neither the changed test of `channel.rs` nor the whole of `check_network_surface.py`), any
  build, the app, the UI suites, a package, the guide's commands with real values.
- **The audit's reach, round 41**: `git archive` of `663101a` and of `ef2b593` unpacked under `target/`, searched and then
  deleted; the code changes of the branch, both README pages, `docs/VERIFICATION.md`, the English publishing guide and the
  GitHub procedure read. `scripts/tests` passed in the exported tree of `663101a` and in the checkout at `ef2b593`, with the
  self-test of `check_network_surface.py`. The procedure was run with invented names from step 3 to step 6, the push going to
  a local folder. Not run: cargo (so the tests that skip without the specs were read only, and the exported tree was not
  built), the UI suites, a package build, anything on GitHub (its settings, the release page, the private form). The files were
  searched, not all read. What Google allows for Advanced Protection was not looked up.
