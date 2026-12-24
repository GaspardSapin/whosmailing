*[Français](USER-GUIDE.fr.md)*

# User guide

The details behind the short `README.md` of the project: where things live, what each error means, how to remove
WhosMailing. Facts only; what was never run is said as such. The interface exists in French and in English; the English texts are quoted below.

## If you used MailScan

WhosMailing was called MailScan until version 0.10.0; the name changed because another company's mail-security product
has it. **WhosMailing is a new program.** It does not read, move or delete anything MailScan left on your computer: not
its database, not its settings, not the code saved in the Windows Credential Manager. Installing it does not remove
MailScan either. Do the move by hand, in this order (nobody has made this move yet, so these
steps were never run):

1. In **MailScan**, finish or discard every move to the Trash still waiting (that history does not follow you).
2. In MailScan, *Sign out* for each account.
3. Uninstall MailScan.
4. Install WhosMailing and sign in. With an app password you will need a **new** one, because Google shows a code only
   once. With *Sign in with Google*, import your client file again (`whosmailing auth client --import FILE`). Then
   *Scan my mailbox* to scan again, and run the attachments analysis again if you want it.
5. Remove the old code in your Google account (*Security*, *App passwords*).
6. When you are satisfied, delete the old folder `%APPDATA%\MailScan` by hand (it holds your message metadata and, if you
   used *Sign in with Google*, the client file with its secret), an old portable folder, and any `MailScan` entry left
   in the Credential Manager.

*For advanced users, optional:* to keep the scanned data instead of scanning again, close both programs and copy
`mailscan.db`, with `mailscan.db-wal` and `mailscan.db-shm` if they exist, from `%APPDATA%\MailScan\MailScan\data\` to
`%APPDATA%\WhosMailing\WhosMailing\data\`, naming the copies `whosmailing.db`, `whosmailing.db-wal` and
`whosmailing.db-shm`. The account then says its code is missing on this computer until you enter it again. This was tested
on a sample database only, never on a real one.

## A Microsoft Store version (later, not available)

No Microsoft Store version is available. A package is prepared for a later stage and has never been installed, so what
follows comes from the code and from Microsoft's documentation, not from a test.

- Windows 11 only. No command line in this version. The Store installs and updates it; the app itself never checks for
  updates. The app itself sends nothing to its author; for a Store app, Microsoft may collect usage and crash data under your
  Windows settings and gives part of it to the publisher.
- **It shares no data with the installer or zip version.** It has its own folders (`WhosMailingStore`) and its own entries in
  the Credential Manager (`WhosMailing.Store`). It starts with no account: you sign in again (a new app password, or the same
  code pasted again). One of the two versions is enough; signing out of one does not sign out the other.
- *Sign in with Google* in this version reads its own client file,
  `%APPDATA%\WhosMailingStore\WhosMailingStore\config\oauth-client.json`, which you place there by hand (the
  `--import` command writes the other version's folder), or the two environment variables.
- Removing it: **sign out of every account first**, then uninstall from Windows. Windows should remove its files; a
  Credential Manager entry that was not signed out stays. **Not verified.**

## Language

The app speaks French and English. The button at the top right shows a globe and the name of the current language; it
opens a menu of every supported language, each written in its own name. A choice takes effect at once and is remembered.
At the first start the app takes your system's language if it has it, else English. The button is disabled during a move
to the Trash. The command line stays in English.

## First start: connect your Gmail

You need a Gmail address and about five minutes. WhosMailing does not ask for your usual Google password, ever: it asks
for a **code of 16 letters that Google creates for it**, called an *app password*. Treat that code like a password:
the screen says it gives access to all your messages (read, send, delete). Under *Good to know about this code*, the app adds
that the code has no expiry date, that you must not share it or keep it elsewhere, that changing your Google password
cancels it, and that you can also remove it at Google at any time.

1. **Turn on 2-Step Verification** on your Google account (Google account, *Security*). If it is already on, go on.
2. **Create the code.** In WhosMailing, click *Add an account*. The first tab, *App password*, lists the
   three steps. Click *Open the Google page*: your usual browser opens Google's page for app passwords (its address is
   `myaccount.google.com/apppasswords`, taken from Google's help pages and not yet checked by the developers on a real
   account). Give the code the name `WhosMailing` and create it. Google shows 16 letters, often in four groups.
3. **Paste it.** Back in WhosMailing, type your Gmail address, paste the 16 letters (spaces do not matter, and neither do invisible characters that a copy from a web page may carry) and click
   *Add the account*. The field is emptied at once and the code is never shown again. The code may still be in the
   Windows clipboard: press Windows + V, then *Clear all* (the form says so).
4. **Analyze.** Once the account is connected, click *Scan my mailbox*. WhosMailing reads only the sender, size, date and
   labels of each message (never the text, the subject or the attachments), and the picture fills in while it works. Only the optional analysis of
   attachments receives more: the names of the attached files, and the subject of a message that is itself attached to
   another. WhosMailing drops them without storing them.

If something does not go as written here, look at the table at the end of this section.

### What does not work, and what to do

| What you see | What it means | What to do |
|---|---|---|
| Google does not show the app-passwords page, or sends you to another page | 2-Step Verification is not on yet for this account | do step 1 first, then open the page again |
| *This is not an app password* | the text is not 16 lowercase letters (white space and invisible characters are ignored, anything visible is not: a digit or a look-alike letter is refused); a normal Google password is refused on purpose, before anything is sent to Google | copy the code again from Google's page; never type your usual password |
| *Gmail refused this app password* | Google did not accept the code. WhosMailing does not try again until you type a new code, on purpose: repeated failures can lock an account | create a new code, check that IMAP is on in Gmail's settings, paste the new one |
| the account card says *App password refused: enter a new one* | the code was cancelled at Google (you removed it, or **you changed your Google password, which cancels every app password**), or Google stopped accepting it | create a new code and use the card's menu, *Enter a new app password* |
| the method is not offered for your account | Google does not give app passwords to **work or school accounts**, to accounts in the **Advanced Protection Program**, or to accounts whose only second step is a **security key** | you may be able to use *Sign in with Google* (the second tab), which needs your own Google OAuth client: [`GOOGLE-SETUP.md`](GOOGLE-SETUP.md). Not tried with such an account; Google or your organization may block it |

### Removing access

Two things, in this order, because the app cannot do the second one for you:

1. In WhosMailing, the card's menu, *Sign out*. WhosMailing deletes the code from this computer, and any Google sign-in entry of the same address (it keeps your messages'
   data in its database; delete the database as described below if you want that gone too).
2. At Google, open your account's *Security*, then *App passwords* (the page above) and remove the code named
   `WhosMailing`. **WhosMailing cannot cancel the code at Google.** Until you remove it there, it still works for any program
   that has a copy of it.

### The honest limits

- **The code gives full access to your mail**, not only reading: anything that holds it can read, send and delete mail
  in this Gmail account. It has no expiry and no limit of scope. Google's own sign-in (*Sign in with Google*) is safer
  in both ways, and **Google itself recommends it wherever it is available**; the app-password way exists because it
  needs no technical set-up.
- WhosMailing keeps the code **only in the operating system's password store** (on Windows: *Credential
  Manager*, an entry named `WhosMailing`, user `apppassword:<your address>`). It is not in a file and not in the
  database. It travels only to Gmail's mail server, over an encrypted connection.
- When you paste it, it passes through the window of the app. The app cannot erase every trace of a copied text:
  **Windows clipboard history (Windows + V) may keep the code**; clear it afterwards with *Clear all*.
- WhosMailing never tries again after Google refuses the code, and asks you for a new one. It makes at most one attempt per
  open connection, none afterwards: if a code is cancelled while a scan runs, a few attempts (one per open connection)
  may already have been made.
- **If you replace one way of signing in with the other** for the same address, the app says what became of the old
  access. An old *Sign in with Google* access is removed by WhosMailing on a best-effort basis, and the app tells you when it
  could not (then remove it in your Google account, *Security*, *Third-party apps with account access*). An old app
  password **still works until you delete it at Google**: the app says so and is never able to cancel it itself.
- **Tried once on a real Gmail account.** On 2026-12-23 the user signed in with a real app password with MailScan 0.10.0, the former name,
  and it worked. Everything else about this way of signing in was tested only against a simulated Gmail, and the
  hidden prompt of the command line was never tried by hand. If the connection fails in a way not described here,
  please report what the app says.

## Where the files are

| What | Windows | Linux | macOS |
|---|---|---|---|
| The database (`whosmailing.db`, found by the app and the CLI without asking) | `%APPDATA%\WhosMailing\WhosMailing\data\` | `~/.local/share/whosmailing/` | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |
| The OAuth client file `oauth-client.json` (only for *Sign in with Google*; an app password needs none) | `%APPDATA%\WhosMailing\WhosMailing\config\` | `~/.config/whosmailing/` | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |
| The sign-in secret: the Google refresh token, **or** the app password | Credential Manager, service `WhosMailing`, user `google:<your address>` (Google) or `apppassword:<your address>` (app password) | Secret Service, same names | Keychain, same names |
| The web-view profile (cache of the desktop window) | `%LOCALAPPDATA%\local.whosmailing.desktop\` (**unverified path**) | unverified | unverified |

The Microsoft Store version uses its own places instead (**not verified**, the package was never installed): database
`%APPDATA%\WhosMailingStore\WhosMailingStore\data\`, client file `%APPDATA%\WhosMailingStore\WhosMailingStore\config\oauth-client.json`, web-view profile
`%LOCALAPPDATA%\WhosMailingStore\WhosMailingStore\data\`, secrets under the service `WhosMailing.Store`. Windows is expected
to keep what it writes inside the package's private storage and to remove it at uninstall.

`whosmailing auth client` prints which source of client is in use; `whosmailing scan status` prints what the database holds.
The Linux and macOS paths come from the code and were never looked at on those systems. `whosmailing.db` is accompanied while in use by
`whosmailing.db-wal`, `whosmailing.db-shm` and `whosmailing.db.lock`; `--force` of `demo generate` leaves `whosmailing.db.bak*` backups.

## What each action does on Gmail

| Action | On Gmail | On your disk |
|---|---|---|
| Sign in with an app password | `AUTHENTICATE PLAIN` over the encrypted connection (never `LOGIN`), then `LIST` of folders; no retry after a refusal | the account row, a mark of the method, the code in the keyring |
| Sign in with Google | the consent page, then `LIST` of folders | the account row, the token in the keyring |
| *Scan* | `EXAMINE` and `UID FETCH ... BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` on All Mail | one row per message |
| *Sync* | `UID FETCH ... CHANGEDSINCE`, `UID SEARCH UID lo:hi` | updates and removals of local rows |
| *Scan the attachments* | `UID FETCH ... (UID BODYSTRUCTURE)` | a kind, a count and an estimated size per message |
| Move to Trash, dry run | read-only `UID FETCH` of the frozen list | nothing |
| Move to Trash, confirmed | `SELECT` once per connection, `UID MOVE <set> <Trash>` by 500 | the moved rows are removed locally |

Nothing else is ever sent: a guard on the connection refuses every other command before it reaches the network.

The *Sync* button at the bottom of the sidebar synchronizes the account shown, like the one on the account card. It is
greyed out when it cannot (no account, first scan not done, several accounts shown, another operation running...), and
its tooltip says why.

## Stopping and resuming

The scan, the sync and the attachments pass save as they go. Stop with the *Stop* button (or Ctrl-C in the CLI); the
same command resumes. Exit code 9 of the CLI means "stopped or incomplete, progress saved: run it again". If Gmail changes
the mailbox identity (`UIDVALIDITY`) the scan restarts by itself.

## Troubleshooting

| Text in the app | Cause | What to do |
|---|---|---|
| authNotConfigured: no client | WhosMailing found neither the two variables nor `oauth-client.json` | [`GOOGLE-SETUP.md`](GOOGLE-SETUP.md); save the file, then try again (no restart needed for the file) |
| Google says `access_denied` ("Google did not grant access") | your address is not a *Test user* of your consent screen | add it in the Google Cloud console |
| `redirect_uri_mismatch` | the client is not of type *Desktop app* | create a Desktop-app client |
| "The authorization has expired or was removed" | the 7-day expiry of Testing mode, or you revoked the grant | sign in again |
| "The default browser could not be opened" | no default browser (headless box) | `whosmailing auth login --no-browser`, open the printed address in a browser that can reach the machine |
| keyringUnavailable | on Windows the Credential Manager does not answer; on WSL or headless Linux there is no keyring service | on Windows, restart the computer and try again; on Linux, install and unlock a keyring service: there is deliberately no file fallback (an app password is stored there too) |
| *App password refused* on the card, or *Gmail refused this app password* | see "What does not work" above | create a new app password; WhosMailing does not retry |
| "Google cannot be reached" | no network, or a firewall | check the connection; the program uses no proxy |
| scanRefused: All Mail or Sent hidden | Gmail Settings, Labels, IMAP hides the folder | show it, then retry |
| "A scan is already in progress" | another run holds `whosmailing.db.lock` (exit 3, `busy`) | wait for it or stop it |
| "This database was created by a newer version" | downgrade | install the newer WhosMailing; downgrades are not supported |
| "The database cannot be read or is damaged" | damaged or foreign file; WhosMailing did not change it | restore your copy of `whosmailing.db` |
| Move to Trash: "This move has expired" / "no longer matches" | a draft older than 24 h, or the list changed | prepare the batch again |
| Move to Trash: "is not available in this version on this system" (not Windows) | the desktop confirmation window has not been seen working there, so the app prepares and checks a batch but refuses to move it | use `whosmailing trash ...` |

The exact text of every message is in the proofreading sheet that `make locale-sheet` writes.

## Move mail to Trash, step by step

1. Choose a node of the treemap (a sender, a domain, a year...), *Move to Trash*. WhosMailing freezes the list (at most
   100,000 messages) and shows how many starred, draft and sent messages it left out.
2. The dry run reads the list again from Gmail, read-only. A message that is gone is skipped; one that became starred or a
   draft is protected; a different message behind a UID stops everything and nothing is written.
   Above 1,000 messages the app also asks you to type their number (with or without the thousands separator) before
   the button can be used; it says so when the number is not the right one.
3. A native window asks for confirmation; "Cancel" is the first and default button, an answer within one second is
   refused, and after any window that did not end in a yes the next one waits 3 seconds.
4. Mail moves to Gmail's Trash in slices of 500. Gmail keeps it there for 30 days, then deletes it permanently. To undo, restore it from Gmail's Trash before then: WhosMailing has no
   undo, and never lists or empties Gmail's Trash. The *Moves to Trash* panel of WhosMailing (opened by the *Trash* header button) shows the moves WhosMailing made, not
   what Gmail's Trash holds.

On 2026-12-22 the user made a real move with the MailScan 0.9.0 desktop app, window included; the messages reached Gmail's
Trash, but 0.9.0 reported them wrongly (fixed in 0.9.1). On 2026-12-23, with WhosMailing 0.11.0 installed from the installer, the
user moved real messages to the Trash and the app announced the right number (how many messages and other details were not
recorded). Do it first on one message you
do not care about. The developers' tools never run a move on a real account. Not verified: whether the app confirms a move on
real Gmail every time, Gmail's exact answer to `UID MOVE`, its size limits, a real throttle during a move, a move of
thousands of real messages, mailboxes of 1,000,000 real messages, the accuracy of attachment kinds and sizes against Gmail's
own counts, and everything on macOS.

### "WhosMailing could not confirm the move"

After a move WhosMailing asks Gmail whether the mail has left All Mail. When Gmail still shows it, the result card says that
WhosMailing could not confirm the move of N messages, that they may already be in the Trash, and what to do:

1. Open the **Trash** in Gmail and look for the messages. If they are there, the move worked.
2. Bring WhosMailing up to date, in either of two ways. In the app, open the panel *Moves to Trash* (header button *Trash*, section *Waiting*), click
   *Resume* on the batch and then *Update*: WhosMailing sees that the messages sent earlier are no longer in All
   Mail, records them as moved and removes them from the treemap. **Nothing is moved and no confirmation window opens.**
   Or click *Sync*: a message that is no longer in All Mail then disappears from the
   treemap, and a later run of the same batch counts it as moved.
3. If the card says that some messages *remain to move or to check* (*N messages are still to move or to check*), the
   run stopped after a slice that Gmail still showed and sent no further slice; the count can include messages that were
   sent and whose outcome is not known yet. Check the Trash as above, then relaunch (*Resume*): the same applies on
   the command line, where `whosmailing trash status` shows the count in its WAITING column.
4. Running the same batch again is safe: WhosMailing checks every message first and moves only what is still in All Mail. It
   never sends the same message twice in one run.

If the mail is in neither place, nothing was lost on Gmail's side: WhosMailing only moves to the Trash and never deletes.

## Windows warnings, the 7-day sign-in, and crash reports

- **The programs are unsigned.** Windows SmartScreen may show "Windows protected your PC" when you start the installer or
  `whosmailing-app.exe` (and a browser may flag the downloaded zip). Check the download against `SHA256SUMS` first (that proves
  the file is intact, not who made it), then choose *More info*, *Run anyway*.
- **Sign in again after 7 days (only with *Sign in with Google*).** An app password has no expiry. While your own Google OAuth app is in *Testing* mode, Google expires the sign-in after 7
  days; WhosMailing then says "The authorization has expired or was removed". Sign in again from the account card. This was
  never watched to the end on a real account.
- **Crash reports of the web view.** The desktop window is drawn by Microsoft's WebView2, a separate program. WhosMailing
  switches off its background connections (the packaged app was recorded contacting only `tauri.localhost` and
  `ipc.localhost`), but the part of WebView2 that writes crash reports is not switched off: depending on the Windows
  diagnostic setting it may send a crash report to Microsoft after a crash of the web view. That is a recorded residual
  risk, not mitigated (stopping it would need `unsafe` COM code and two new dependencies); a measurement on one packaged
  build showed the crash handler starting without an upload address, so an upload looks unlikely but is not disproven.
  Windows' own error reporting is not covered either. Only Windows was observed; Linux and macOS web views never were.

## Uninstall and what is left on disk

This section is about the installer and the zip; for the Store version see [its section](#a-microsoft-store-version-later-not-available).

The uninstaller (or deleting the extracted zip) never deletes your data. Its one box, *Delete the application
data* (unticked by default; the wording is the one in Tauri's English installer texts and was not yet read by the
installer test), removes **only the web-view profile**, a rendering cache. Ticked or not, it **never** removes the
database, the Google client file (`oauth-client.json`) or the stored sign-in (token or app password) in Credential Manager: signing out and the
steps below are yours. To remove everything, in this order:

1. Sign out: *Sign out* on the account card, or `whosmailing auth logout --email you@gmail.com`. This deletes the
   keyring entry and, for an account connected with Google, revokes the grant at Google. **For an app password it
   revokes nothing**: remove the code named `WhosMailing` yourself in your Google account (*Security*, *App passwords*).
2. Delete the data folder (database, `-wal`, `-shm`, `.lock`, `.bak*`) and the config folder (`oauth-client.json`) from the
   table above, and the web-view profile (`%LOCALAPPDATA%\local.whosmailing.desktop`).
3. If you could not sign out, remove "WhosMailing" at `myaccount.google.com/permissions` (Google sign-in) or the app password
   in your Google account's *App passwords* page, and delete the keyring entry by hand (Windows: Credential Manager,
   Windows Credentials, `WhosMailing`).

## Builds from source

Every binary comes with `whosmailing-<version>-source.tar.gz`. To build, read `docs/DEVELOPMENT.md` in that archive. The release
tooling is described there too; nothing in it sends data anywhere.
