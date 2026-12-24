# Verification record and technical details

What was verified, and where, with the technical details that the [`README.md`](../README.md) for visitors
([French](../README.fr.md)) leaves out. This was the content of the root README until version 1.0.0. Cells change only for
what was actually run (spec 08 I49).

WhosMailing shows **who fills your Gmail mailbox**, the way WinDirStat shows who fills your disk. It reads the headers of
your mail over IMAP, keeps only metadata (sender, size, date, labels, flags) and draws a treemap by sender address or
registrable domain (`apple.com`, `amazon.com`...), by year or by label. Then, if you ask, it moves chosen mail to the
Gmail's Trash: **never a permanent deletion**.

- **Your mail data stays on your machine.** The app itself sends nothing to its author: no server of ours, no account of
  ours, no telemetry. A Microsoft Store version is a later stage and is not available; for it, Microsoft may collect usage and crash data
  under your Windows settings and gives part of it to the publisher. The app never checks for updates.
- **Read-only, except when you move mail to Trash.** Scanning uses `EXAMINE` and `BODY.PEEK`, so no message becomes "read" and nothing
  moves. The only write WhosMailing can make is `UID MOVE` to Gmail's Trash, when you ask for it, after a confirmation
  window. It never lists or empties Gmail's Trash.
- **Fast.** On a demo mailbox of 1,000,000 messages the treemap reloads and answers in milliseconds
  ([benchmarks](BENCHMARKS.md)). It was tried on one real Gmail account, by one user.
- The interface is in French and English (a button at the top right; the command line is in English). License: AGPL-3.0-only.

**WhosMailing was called MailScan until version 0.10.0.** The name changed because another company's mail-security
product has it. Every release, package and real-account result below that dates from 0.10.0 or earlier was obtained with
MailScan. **With the new name, on 2026-12-23 the user installed WhosMailing 0.11.0 with the installer, used a real account and
moved real messages to the Trash; the app announced the right number** (number of messages and details not given; never run
by an agent).
If you used MailScan, see [*If you used MailScan*](USER-GUIDE.md#if-you-used-mailscan).

The user guide and the Google set-up page also exist in French: [`USER-GUIDE.fr.md`](USER-GUIDE.fr.md),
[`GOOGLE-SETUP.fr.md`](GOOGLE-SETUP.fr.md).

The source tree is at version **1.0.0**, the version prepared for the first public release (GitHub Releases: unsigned installer and zip; Microsoft Store and site later,
`PUBLISHING.md` (working notes, not published) for the later stage); automated tests use fake data only; the user's own check, made with 0.11.0, is
above. It is **Windows only**, with **unsigned builds**. MailScan 0.10.0, the former name, was packaged for Windows
on 2026-12-22 and used by the user on 2026-12-23; its packages were tried on **one Windows 11 machine and one real Gmail
account**.
Read the table below before you rely on it.

## What was verified, and where

| | Windows 11 x86-64 | Windows 10 | Linux | macOS |
|---|---|---|---|---|
| Build and automated tests (fake Gmail, never Google) | yes (3,931 Rust tests, 1,156 UI tests, 232 script tests, 2026-12-22) | no | yes, on fake data (WSL Ubuntu and GitHub, see below) | yes, on fake data (GitHub, Apple Silicon, see below) |
| Sign-in with Google, scan, sync, attachments on a real Gmail account | yes (one account, French locale) | unverified | unverified | unverified |
| **Sign-in with an app password** (step 9, new in 0.10.0) | tested against the fake Gmail; **on 2026-12-23 the user signed in with a real app password on one real account with MailScan 0.10.0 and it worked** (nothing else recorded); the hidden prompt of the command line was never tried by hand | unverified | unverified | unverified |
| Desktop app on a real database | yes (one user, no detailed check of every panel) | unverified | unverified | unverified |
| The portable archive and the installer you download | the installer was installed silently, run 180 s and uninstalled on one PC (see below); the zip was run by the same script | unverified | not released | not released |
| Moving mail to Trash, against the fake Gmail | yes | unverified | unverified (the desktop window fails closed) | unverified |
| **Moving real mail to Trash** | 0.9.0 (MailScan): reached the Trash, reported wrongly; **0.11.0 (2026-12-23): moved by the user, right number announced** (one account, count not given) | unverified | not released | not released |

**What was run for 1.0.0** (2026-12-23, the same kind of PC, a **trial** build with a placeholder Store identity, not the
files to publish): the release checks and checksums passed, and the portable archive ran 180 s and sent no byte outside
(only Chromium's IPv6 reachability probe, whose connect failed). The installer test was not run for 1.0.0 (not run on that PC) and the Store package was never installed.

**What was run for WhosMailing 0.11.0** (2026-12-23, one Windows 11 PC, packages built from `main` at `36cc1fa`, checksums ok):
the portable archive ran 180 s and sent no byte outside (only Chromium's IPv6 reachability probe, whose connect failed);
the installer installed silently in 2.0 s, the installed app ran 180 s and sent no byte, and the uninstall with the data box
unticked (0.8 s) passed every check. With the box **ticked**, run for the first time, the test script **has not passed
yet**: it failed twice, because it was run by a Python that redirects the AppData folders it creates, so the
uninstaller could not see its markers. The same case checked without Python, by a PowerShell script, deleted both web-view
profile folders and the uninstall entry. **Not seen:**
the interactive installer and uninstaller windows and their language, SmartScreen, a PC without WebView2, the English
confirmation window. The user's own real-account use of 0.11.0 is recorded above.

**What was run for MailScan 0.10.0** (2026-12-22, commit `a2c0d90`): the package build (`make dist`), checksums checked, and the
smoke test of the portable archive (180 s, no byte sent outside). The installer test (install, uninstall) was **not run**.
Since 0.9.0 there is also a green GitHub run of all four jobs on commit `61492c9` (fake data only, no window).

**What was actually run for MailScan 0.9.0** (all of it on 2026-12-22 unless stated, commit `befc08b`, fake data only, never Google). For 0.9.1 only the Windows full check was run again (commit `e316901`: 3,987 Rust tests passed, 0 failed, 20 ignored; UI 1,207 passed, 2 skipped; scripts 232 run, 1 skipped); **there was no new run on GitHub Actions, WSL or macOS for 0.9.1**, so the Linux and macOS lines below are 0.9.0 evidence:

- **Windows 11 x86-64**, the full check (`make ci-all`, every step): 3,931 Rust tests passed, 0 failed, 20 ignored; UI 1,156
  passed, 2 skipped; scripts 232 passed, 1 skipped.
- **Linux**: WSL Ubuntu 26.04 x86-64, run on 2026-12-21: the workspace tests, 3,158 passed and 2 failed (the
  configuration-folder paths, fixed in commit `74910ca`, rerun green); the 369 tests that drive the fake Gmail are a
  separate command, in addition. GitHub run 50934118191 on `ubuntu-24.04`: workspace 3,723 Rust tests passed, 0 failed, 20
  ignored; desktop shell 222 passed and a `.deb` built; UI job success.
- **macOS** (Apple Silicon, `macos-15`), same GitHub run: 4,008 tests passed, 0 failed, 20 ignored, and a `.dmg` built. This
  is the first macOS result ever.
- What none of the Linux and macOS runs covers: no app window was opened, there was no real keyring and no real Gmail, and
  neither the `.deb` nor the `.dmg` was installed. They stay test artifacts: 0.9.0 is Windows only.
- **Packages** (one rehearsal build, one `tauri build`): zip 12.4 MiB, installer 5.6 MiB, source tarball 4.2 MiB,
  `mailscan-app.exe` 17.9 MiB (the spec's 14 MiB target for the executable is **missed**; the gate is 20 MiB),
  `mailscan --version` in 18 ms. No builder path or user name was found in any artifact or installed file.
- **Installer test, first real run, passed**: silent install 2.5 s; the installed app ran 180 s and sent no byte outside the
  machine; uninstall 0.8 s with the data box unticked; the database and the stand-in files were byte-identical, and the
  registry, shortcuts and profile folders identical before and after. **Not run:** the ticked data box
  (not run on that PC), the interactive installer and uninstaller windows, a machine without WebView2, and SmartScreen.
- **Network**: 180 s twice, only the app's own local origins. Chromium's IPv6 reachability probe names one Microsoft address;
  the connect failed and no byte was sent. WebRTC, measured by a loopback
  probe (`app/src-tauri/examples/webrtc_probe.rs`): 10 datagrams without the switch, 0 with it.

Also never checked: the 7-day expiry of Google's Testing-mode sign-in in practice, a scan longer than one hour, a real
`THROTTLED` answer, a mailbox near 1,000,000 real messages, and whether the sizes of attachments (an estimate) match what
Gmail shows. The full list is the *Known limitations* of [`CHANGELOG.md`](../CHANGELOG.md).

## Install

Downloads exist only once a release has been published. A release holds the files below and `whosmailing-<version>-source.tar.gz`, the corresponding source code
(AGPL: it travels with every binary).

| File | What it is |
|---|---|
| `WhosMailing_<version>_x64-setup.exe` | Windows installer, for your user only (no administrator rights); the same seven text files (`LICENSE`, `THIRD-PARTY-NOTICES.md`, `SOURCE.txt`, `USER-GUIDE.md`, `GOOGLE-SETUP.md`, `USER-GUIDE.fr.md`, `GOOGLE-SETUP.fr.md`) sit in its install folder |
| `WhosMailing-<version>-windows-x86_64.zip` | portable: the desktop app (`whosmailing-app.exe`), the `whosmailing.exe` command line, `README.txt`, `LICENSE`, `THIRD-PARTY-NOTICES.md`, `SOURCE.txt`, `USER-GUIDE.md`, `GOOGLE-SETUP.md`, `USER-GUIDE.fr.md`, `GOOGLE-SETUP.fr.md` |
| `SHA256SUMS` | the SHA-256 of every file above |
| Linux `.deb`, macOS `.dmg` | **not released**: for 0.9.0 the automatic job built them (run 50934118191) but nobody installed or started them |

**Check the download** (integrity only: it proves the file was not damaged, not who made it):

```sh
certutil -hashfile WhosMailing-<version>-windows-x86_64.zip SHA256     # Windows
sha256sum --check SHA256SUMS                                         # Linux, macOS
```

**The builds are not signed.** Windows SmartScreen shows "Windows protected your PC": choose *More info*, then *Run
anyway*. On macOS Gatekeeper will refuse an unsigned app until you allow it in System Settings, Privacy & Security.
There is no auto-update: to upgrade, install the new version over the old one. Downgrading is not supported; copy
`whosmailing.db` somewhere before an upgrade if you want to keep a way back.

**Needs:** Windows 11, or Windows 10 with the Evergreen WebView2 runtime (Windows 10 is unverified). The command line has
no such need. On Linux the sign-in token goes to the Secret Service (a desktop keyring), and a box without one cannot sign
in: there is no file fallback, on purpose.

**Microsoft Store (a later stage, not available).** A package is prepared for the Store; it shares no data with the installer or zip
version (its own `WhosMailingStore` folders and `WhosMailing.Store` keyring service). It was never installed, so its behavior
and its uninstall are unverified ([`USER-GUIDE.md`](USER-GUIDE.md)).

## First run

1. Start WhosMailing. With no account it shows **demo data** (marked "Demo data"): generated, nothing is read
   from your mailbox. Click around to see the treemap.
2. **Connect your Gmail with an app password** (about five minutes, no technical knowledge). In the app, *Add an
   account*, first tab *App password*: turn on 2-Step Verification in your Google account, create a code
   named `WhosMailing` at `myaccount.google.com/apppasswords` (the button *Open the Google page* opens it), paste the 16
   letters with your address and click *Add the account*, then *Scan my mailbox*. Details, what to do when Google
   does not show the page, when a code is refused and how to remove access:
   [`USER-GUIDE.md`](USER-GUIDE.md). **Honest limits:** the code gives full access to the mailbox until you
   remove it at Google, WhosMailing cannot cancel it there for you, it has no expiry, and Google recommends *Sign in with
   Google* wherever it is available. Not available for work or school accounts, Advanced Protection, or an account
   whose only second step is a security key. The screen repeats the essentials (*Good to know about this code*): the code
   gives access to all your messages (read, send, delete), has no expiry, must not be shared or kept elsewhere, and a
   change of your Google password cancels it. Spaces and invisible characters in the pasted code are ignored. If you later
   replace one way of signing in with the other, the app says what became of the old access: an old app password still
   works until you delete it at Google. The code may stay in the Windows clipboard: press Windows + V, then *Clear all*.
3. **Advanced, instead:** *Sign in with Google* (second tab) with **your own Google OAuth client** (about 10 minutes,
   once): WhosMailing has no key of its own. Steps: [`GOOGLE-SETUP.md`](GOOGLE-SETUP.md). Short version: a Google
   Cloud project, the Gmail API enabled, a consent screen *External* in *Testing* mode with your address as *Test
   user*, the scope `https://mail.google.com/`, a **Desktop app** client. Then
   `whosmailing auth client --import <downloaded file>.json` (or the two variables `WHOSMAILING_GOOGLE_CLIENT_ID` and
   `WHOSMAILING_GOOGLE_CLIENT_SECRET`) tells WhosMailing where it is. In the app, *Add an account*, type your address,
   approve in the browser. Google says "Google hasn't verified this app": it is your own client, choose *Advanced*,
   then *Go to WhosMailing (unsafe)*. The consent page says "Read, compose, send, and permanently delete all your email":
   that is Google's wording for the only scope IMAP offers.
4. **With Google, in Testing mode, Google expires the sign-in after 7 days.** The app then says "The authorization has expired
   or was removed": sign in again, one click. An app password has no such expiry.

Common errors with Google sign-in: `access_denied` means your address is not listed as a *Test user*;
`redirect_uri_mismatch` means the client is not of type *Desktop app*; `authNotConfigured` means WhosMailing found no
client. More in [`USER-GUIDE.md`](USER-GUIDE.md).

## Scan, sync, attachments

| Button / command | What it reads | Takes |
|---|---|---|
| *Scan* / `whosmailing scan` | for each message of All Mail: UID, size, date, flags, labels and the `From`, `To`, `Date` headers (`BODY.PEEK`). No body, no subject, no attachment | tried on one real Gmail account |
| *Sync* / `whosmailing sync` | only what changed: new mail, read marks and labels (CONDSTORE), deletions | seconds; an up-to-date run downloads a few KB |
| *Scan the attachments* / `whosmailing attachments` | the MIME structure only (`BODYSTRUCTURE`): a kind, a count and an **estimated** size per message. Opt-in, never automatic | tried on one real Gmail account |

The scan can be stopped at any time and resumes where it stopped. Gmail limits IMAP downloads to about 2.5 GB a day;
WhosMailing counts its own bytes and stops cleanly at 90 % of it, and you resume the next day (1,000,000 messages would
use about 0.4 GB, an estimate). Spam and Trash are not part of All Mail, so they are not scanned.

## Move mail to Trash

From a node of the treemap, *Move to Trash* freezes a list of at most **100,000** messages, checks it again on
Gmail **read-only**, shows a **native confirmation window** (outside the web view, "Cancel" is the default), and only then
moves the mail to **Gmail's Trash**, where Gmail keeps it **30 days**, then deletes it permanently. WhosMailing has **no undo**: Gmail's Trash is the
undo. The *Moves to Trash* panel of WhosMailing lists only the moves WhosMailing made, not the content of Gmail's Trash. Starred mail, drafts and sent mail are left out by default.

**Real mail was moved once, with MailScan (the former name): a real move by the user on 2026-12-22 with the 0.9.0 desktop app, confirmation window included, reached Gmail's Trash.** 0.9.0 then wrongly reported them as not moved; 0.9.1
fixes that. On 2026-12-23 the user moved real messages with WhosMailing 0.11.0 and the app announced the right number (count
not given). Do it first on one message you do not care about. The developers'
tools never run a move on a real account. On any
other system the desktop app prepares and checks a batch but refuses to move it, and says so; the command line
(`whosmailing trash ...`, confirmed with `--confirm` and `--real-account`) works everywhere.

## Privacy

- The program talks to exactly five places: `imap.gmail.com:993`, Google's three OAuth addresses (authorization, token,
  revocation, only with *Sign in with Google*) and a listener on `127.0.0.1` for the sign-in redirect. A sixth address,
  Google's app-passwords page, is only **opened in your browser** by the app; WhosMailing never connects to it. It does so only when you sign in, list folders,
  scan, sync, read attachments or move mail to Trash. The demo, the queries and the browser mode never use the network.
- The database holds **metadata only**: sender, recipient, size, date, labels, flags. No subject, no body, no attachment,
  no file name. On Windows it is `%APPDATA%\WhosMailing\WhosMailing\data\whosmailing.db`; the app never asks you for a path.
- The Google refresh token **or the app password** lives only in the system keyring (Windows Credential Manager); the
  access token only in memory. An app password is sent only to Gmail's mail server, over an encrypted connection, with
  `AUTHENTICATE PLAIN` (never `LOGIN`).
- Threats and protections: [`SECURITY.md`](../SECURITY.md).

## Uninstall, and what stays

Uninstalling **never deletes your data**. It leaves behind: the database and its side files (`whosmailing.db`, `-wal`, `-shm`,
`.lock`, `.bak*`), `oauth-client.json` in the config folder, the keyring entry (service `WhosMailing`, user
`google:<your address>` or `apppassword:<your address>`) and the web-view profile of the app. To remove everything, in this order: sign out
(*Sign out* in the app, or `whosmailing auth logout --email you@gmail.com`), delete the data and config folders, then
remove the grant at `myaccount.google.com/permissions`, or, for an app password, remove the code in your Google
account's *App passwords* page (**WhosMailing cannot cancel it at Google**). The installer's uninstaller shows one unticked box, *Delete the application
data*: ticked, it removes only the web-view profile (a rendering cache), **never** the database, the
Google configuration or the stored sign-in. Paths and details: [`USER-GUIDE.md`](USER-GUIDE.md).

## License and notices

AGPL-3.0-only ([`LICENSE`](../LICENSE)). You may use and change WhosMailing; if you distribute a build, or run a modified one
for others over a network, you must give them the source. The licenses of every shipped dependency are in
`THIRD-PARTY-NOTICES.md` (in each archive), including the Public Suffix List data (MPL-2.0).
WhosMailing is an independent implementation inspired by [Purgatorius](https://github.com/louis49/purgatorius) by
[louis49](https://github.com/louis49) (AGPL-3.0), and contains none of its code.

## For developers

| Document | Content |
|---|---|
| [`BENCHMARKS.md`](BENCHMARKS.md) | every benchmark table |
| [`RELEASE.md`](RELEASE.md) | the release checklist |
| [`CHANGELOG.md`](../CHANGELOG.md) | what changed, and the known limitations |
| [`crates/`](../crates/README.md), [`app/`](../app/README.md), [`scripts/`](../scripts/README.md), [`site/`](../site/README.md) | the Rust workspace, the UI and desktop shell, the release and documentation tooling, the sources of the public site |
| [`SECURITY.md`](../SECURITY.md) | threat model |

A plain `cargo clean` typed by hand is **not** guarded: it would delete `target/real*`, the maintainer's real database. Use
`make clean`, which refuses while such a file exists.
