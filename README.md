[Français](README.fr.md)

<img src="app/src-tauri/icons/128x128.png" width="96" alt="WhosMailing icon">

# WhosMailing

WhosMailing shows who fills your Gmail mailbox, as a map: the bigger the tile, the more room a sender takes. You can group by
address or by domain, filter by year or label, and send the mail you choose to Gmail's Trash. It runs on your own computer.

![The WhosMailing map, drawn from invented demonstration data](docs/images/map-en.png)

## What it does, and never does

- It reads, for each message, the sender, recipient, size, date, labels and read marks. Scanning marks nothing as read.
- It moves mail only when you ask, after a confirmation window, and only to Gmail's Trash. Gmail keeps it there 30 days,
  then deletes it for good.
- It never deletes mail permanently itself, and never empties Gmail's Trash.
- It does not download the text of your messages or the content of attachments, and keeps no subject.
- The optional analysis of attachments receives from Gmail the names of the attached files, and the subject of a message
  that is itself attached to another. WhosMailing drops them without storing them.

## Download

For **Windows 11**, on the [Releases page](../../releases/latest):

| File | For whom |
|---|---|
| `WhosMailing_<version>_x64-setup.exe` | **recommended**: the installer, for your own user, no administrator rights |
| `WhosMailing-<version>-windows-x86_64.zip` | portable: unzip and run, for those who prefer not to install; also holds the command line |

The same page holds `SHA256SUMS` and the source code of that version. There is no version for Linux or macOS.

## Install

1. Download the installer from the [Releases page](../../releases/latest).
2. Check the file (advised). In a terminal opened in the download folder, type
   `certutil -hashfile <file name> SHA256` and compare the result with the line of that file in `SHA256SUMS`. This shows
   the file arrived intact; it does not prove who made it.
3. Run the installer. Windows may show **"Windows protected your PC"**: this is because the program is **not signed** with
   a paid certificate, so Windows does not know its author. If you downloaded it from the page above and the check matches,
   choose *More info*, then *Run anyway*. If you have a doubt, do not run it.
4. Start WhosMailing from the Start menu. Until you connect an account, it shows invented demonstration data.

There is no automatic update: to upgrade, download and run the newer installer.

## Connect your Gmail

WhosMailing asks for an **app password**: 16 letters that Google creates for one program. Never type your usual Google
password.

1. Turn on 2-Step Verification in your Google account.
2. In WhosMailing, click *Add an account*. On the *App password* tab, click *Open the Google page*, name the app password
   `WhosMailing` and create it.
3. Paste the 16 letters with your Gmail address, click *Add the account*, then *Scan my mailbox*.

Know before you do it:

- An app password gives **full access to your mail** (read, send, delete) and has no expiry date. Google recommends
  *Sign in with Google* wherever it is available.
- Google does not offer app passwords to work or school accounts, to accounts in Advanced Protection, or to accounts whose
  only second step is a security key. Those users may be able to use *Sign in with Google*, which needs some
  [technical set-up](docs/GOOGLE-SETUP.md). This was not tried with such an account, and Google or your organization may
  block it.
- To remove the access: *Sign out* in WhosMailing, **then delete the app password in your Google account** (*Security*,
  *App passwords*). WhosMailing cannot delete it there for you.

More, and what to do when something fails: [user guide](docs/USER-GUIDE.md).

## Privacy

- Nothing is sent to the author: no server, no account, no telemetry, no update check.
- The app itself connects only to Google, to sign you in and to read or move your mail.
- What it keeps (no text, no subject, no attachment) stays in a database on your computer.
- Your app password is kept in Windows Credential Manager.
- This direct download does not go through the Microsoft Store. Windows and its web view component follow your own
  Windows diagnostic settings, and could send a crash report to Microsoft.

Details and limits of the protections: [`SECURITY.md`](SECURITY.md).

## Limits

- This is **new software**. Real Gmail use was tried by **one user on one account**, with earlier versions; everything else
  is tested against a simulated Gmail. Try a move to the Trash on one message you do not care about first.
- **Windows only.** Windows 11; Windows 10 was not tried.
- The programs are not signed, and do not update themselves.
- Attachment sizes are estimates.
- What was tried, and what was not: [verification record](docs/VERIFICATION.md).

## Uninstall

First *Sign out* of every account, and delete the app password at Google. Then remove WhosMailing in Windows Settings,
*Apps* (or delete the unzipped folder). Uninstalling does not delete your data: to remove it too, delete
`%APPDATA%\WhosMailing` and `%LOCALAPPDATA%\local.whosmailing.desktop`. Details: [user guide](docs/USER-GUIDE.md).

## Build from source

You need Windows with Git Bash, Rust (rustup), the Visual Studio C++ build tools, Node 24, Python 3 and GNU Make. In the
project folder, with everything committed:

```sh
make install
make dist
```

The packages are written to `dist/`. Folders: `crates/` (Rust code), `app/` (interface and desktop shell), `scripts/`
(build and checks), `site/` (a website, for later), `docs/` (guides and the
[verification record](docs/VERIFICATION.md)).

## Credits

WhosMailing is an independent implementation inspired by [Purgatorius](https://github.com/louis49/purgatorius) by
[louis49](https://github.com/louis49) (AGPL-3.0), and contains none of its code.

## License

AGPL-3.0-only ([`LICENSE`](LICENSE)). If you distribute a build, or run a modified one for others over a network, you must
give them the source. The licenses of the included components are in `THIRD-PARTY-NOTICES.md`.

WhosMailing is **not affiliated with, or endorsed by, Google**. Gmail is a trademark of Google.
