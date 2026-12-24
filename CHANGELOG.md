# Changelog

All notable changes to WhosMailing (called MailScan until 0.10.0; the entries of released versions keep that name). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
project uses [Semantic Versioning](https://semver.org/) (0.9.0 is the first release; 1.0.0 is reserved for the day
WhosMailing has moved real mail to Gmail's Trash by hand and the app has reported it correctly). Releases are tagged `vX.Y.Z` by the orchestrator after
[`docs/RELEASE.md`](docs/RELEASE.md).

## [1.0.0] - 2026-12-23

The first version prepared for public release. This entry was written before anything was published: its date is that of
the preparation, and it does not say what is online. The real check this version waited for was done on 2026-12-23:
with 0.11.0 from the installer, the user moved real messages to Gmail's Trash and the app announced the right number.

The first public channel is **GitHub Releases**: an unsigned installer and a portable zip for Windows. The Microsoft Store
and the website are a later stage, and are not available.

### Added
- A README for visitors, in English and in French ([`README.fr.md`](README.fr.md)).
- Prepared for the later stage, not available: a Microsoft Store package (never installed; it shares no data with the
  installer or zip version) and a website in French and English.

### Changed
- What the app and the site say about privacy is now exact: WhosMailing itself sends nothing to its author or to anyone
  else; in a later Microsoft Store version, Microsoft may collect usage and crash data and pass part of it to the author.

### Fixed
- The command line of the portable archive no longer needs the Visual C++ redistributable (not yet tried on a clean
  Windows).

## [0.11.0] - 2026-12-23

The feature called Purgatory until 0.10.0 is now called **Trash**. It does the same thing: it moves the mail you chose
to Gmail's Trash, after a confirmation window, and never deletes for good.

### Added
- **The interface in French and English.** A button at the top right (a globe and the current language) opens a menu of
  every supported language; a choice applies at once and is remembered. The first language is the system's if the app has
  it, else English. It is also on the start-up screens and is disabled during a move to the Trash. The confirmation window
  follows the language of the screen it was asked from. The installer follows Windows' language. The command line stays in
  English.
- The user guide and the Google set-up page exist in French too; the installer and the portable archive hold seven text
  files instead of five.

### Changed
- **The product is now called WhosMailing** (it was MailScan; another company's mail-security product has that name).
  The command is `whosmailing`, the app `whosmailing-app`, the variables `WHOSMAILING_*`, the database `whosmailing.db`.
- **It is a new program, with no migration**: it uses its own data and settings folders, keyring entry and installer
  entry, and never reads, moves or deletes what MailScan left. MailScan users sign out, uninstall it, install WhosMailing,
  sign in with a new app password and scan again: see [*If you used MailScan*](docs/USER-GUIDE.md#if-you-used-mailscan).
- In the app, the button reads *Envoyer à la corbeille* and the header button *Corbeille* opens the panel *Envois à la corbeille*, which lists the moves
  WhosMailing made, not the content of Gmail's Trash.
- On the command line, `mailscan purgatory ...` is now `whosmailing trash plan|apply|status|discard`; the old command name
  is gone, so update your scripts. The error code `purgatoryRefused` is now `trashRefused`.
- Nothing changes in your database: batches prepared before the rename are read as before.
- Clearer French texts about the Trash: the confirmation says which messages go to Gmail's Trash and what is left as it
  is, the panel is called *Envois à la corbeille*, and counts read well for 0, 1 and many.
- Before a move, the confirmation says that Gmail keeps the messages 30 days in its Trash, then deletes them permanently.
- The count typed to confirm a large move accepts the thousands separators of the language, and the app says when the
  number is not the right one.
- Plainer words in both languages: warnings about suspicious senders, sign-in and error messages; an app password is
  never called just a password.
- The header adapts to its own width, so that the current level stays readable in a small window, and buttons grow with
  their text.

### Fixed
- The advice after a refused or missing app password fits that way of signing in: it no longer speaks of the 7-day expiry
  of the Google sign-in, and the command line no longer tells you to delete an app password you may not have typed.
- A command run against a database file that does not exist says so, instead of only reporting an unknown account.
- The *Synchroniser* button of the sidebar works; when it cannot, it is greyed out and says why.
- The button of the first-run welcome card is visible.
- `trash status` no longer shows messages waiting for a batch that can never move (discarded, replaced or expired).

### Known limitations
- Not checked by hand: the English screens and the English confirmation window, the language taken at first start, the
  installer on an English Windows, and how long labels fit at small window sizes.

## [0.10.0] - 2026-12-22

A second way to sign in: anyone with a Gmail address can now connect it with a Google app password, with no Google
developer project to create.

### Added
- **Sign in with a Google app password.** In *Ajouter un compte*, the first tab, *Mot de passe d'application*, walks you
  through it: turn on 2-Step Verification in your Google account, create a code of 16 letters at Google (the button
  *Ouvrir la page Google* opens the page in your browser), paste it with your address, click *Ajouter le compte*. No
  Google Cloud project, consent screen or OAuth client is needed, and this way has no 7-day expiry. Spaces and invisible
  characters in the pasted code are ignored; a digit, a look-alike letter or your usual Google password is refused
  **before anything is sent to Google**.
- **The command line does the same**: `mailscan auth login --email ADDR --app-password-stdin` (one line from a pipe) or
  `--app-password-prompt` (a hidden prompt). The code is never accepted as an argument or an environment variable.
- **The sign-in with Google stays**, as the advanced way (second tab), unchanged, with your own OAuth client.
- **An account card says which way it uses**, offers *Saisir un nouveau mot de passe* when Gmail refused the code, and
  says plainly when the code is missing on this computer.
- **Replacing one way with the other** for the same address is allowed. The app says what became of the old access: an
  old Google access is removed best effort and the app says when that failed; an old app password **still works until
  you delete it at Google**.

### What this gives access to, and who cannot use it
- **The code gives full access to the mailbox**, not only reading: whoever holds it can read, send and delete mail. It
  has no expiry and no scope, which is weaker than *Connexion avec Google*, and Google recommends the latter wherever it
  is available. MailScan itself still only reads (and, only in the Purgatory, moves to the Trash).
- **MailScan cannot cancel an app password at Google.** *Se déconnecter* deletes the code from this computer (and any
  Google entry of the same address) and says where to remove it at Google, with a button that opens the page. Changing
  your Google password cancels every app password.
- **Not available** for work or school accounts, accounts in the Advanced Protection Program, or accounts whose only
  second step is a security key. Use the Google sign-in there.
- The code is kept only in the operating system's password store (on Windows, Credential Manager, user
  `apppassword:<address>`). The form is emptied at once; **Windows clipboard history may keep the pasted code**, and the
  app tells you how to clear it (Windows + V, then *Effacer tout*). General autofill is off in the web view.
- After Gmail refuses a code MailScan does not try again until you type a new one (at most one attempt per open
  connection, none afterwards), so a refusal cannot lock your account by repetition.

### Changed
- The app's network surface grows by one address that is only opened in your browser, Google's app-passwords page. The
  desktop window now has seventeen permissions (two new commands: sending the code once, and opening that page).
- New dependencies for the command line only: `rpassword` 7.5.5 and `rtoolbox` 0.0.6 (Apache-2.0), for the hidden prompt.

### Known limitations
- **Tested against a simulated Gmail only.** On real Gmail only the list of sign-in methods announced before any sign-in
  was read, without an account, on 2026-12-22 (it includes the one MailScan uses). **No real app password was ever used**
  by the developers, and the hidden prompt of the command line was never tried by hand. Unverified: that Gmail accepts
  the sign-in line, that `myaccount.google.com/apppasswords` is the current page address, how many refusals lock an
  account, Workspace and Advanced Protection behavior, whether WebView2 offers to save the field, macOS and Linux
  keyrings, and the scan speed with this method on 1,000,000 real messages.
- The value passes through the window's JavaScript, which cannot erase it from memory, and some libraries keep
  intermediate copies.
- A real Google password that happens to be exactly 16 lowercase letters cannot be told from an app password.
- Windows 11 x86-64 only has been exercised; Linux and macOS are unverified.

## [0.9.1] - 2026-12-22

A fix release for the Purgatory, found the first time the user moved real mail with 0.9.0.

### Fixed
- **After a move, MailScan could say that nothing had moved although the mail was in the Trash.** In a real move, the messages
  reached the Gmail Trash, and 0.9.0 reported them as not moved. The likely cause (inferred, not proven) is
  that Gmail shows a connection the mailbox as it was when that connection looked at it, so MailScan read the old picture;
  a short delay on Gmail's side would explain it too. It now asks Gmail for an up-to-date list
  and, if needed, looks again on new connections for a few seconds before it decides. A message that a later run finds gone
  from All Mail is counted as moved and removed from the local view.
- **A star added while the confirmation window is open is now always seen.** The second check before the move now runs on a
  new connection, so mail you star or turn into a draft while the window is open is protected, not moved.
- **After an interrupted batch, MailScan says how many messages are still to move or to check.** A batch now stops after a
  slice that Gmail still shows, so the rest of it was not sent (the count can also include messages that were sent and
  whose outcome is not known yet). The result card in the app (*Il reste N messages à déplacer ou à vérifier*) and the
  `mailscan purgatory apply` report (a `remaining` line) say how many, and no longer call the batch done; the app offers to
  relaunch, and `mailscan purgatory status` has a WAITING column.
- **A batch whose mail already reached the Trash can be finished from the batch list.** After such a move, the batch list shows the
  batch; *Reprendre* now explains that the messages sent earlier no longer
  appear in All Mail, and the button *Mettre à jour* brings MailScan's list up to date. Nothing is moved and no
  confirmation window opens. The dry run of the command line counts these messages too.
- **The message no longer claims a failure it cannot prove.** When MailScan cannot confirm a move, the result card says so,
  says the mail may already be in the Gmail Trash, and tells you to check it. Running again is safe: MailScan checks first
  and moves only what is still in All Mail.

### Known limitations
- 0.9.1 itself has not yet been tried on real Gmail. Whether asking for an up-to-date list is enough there, or Gmail also
  needs a short delay, is not known. Gmail's exact answer to the move command, its size limits and a real throttle during a
  move are still unverified. The rule is unchanged: no automated agent ever runs a move on a real account.
- 1.0.0 now waits for one more real move by the user with 0.9.1, reported correctly by the app.
- The 0.9.0 known limitation "the Purgatory has never moved a real message" is out of date: it did, once, on 2026-12-22.

## [0.9.0] - 2026-12-22

The first release. **Windows only**: the installer and the portable archive are built and checked on Windows 11 x86-64.
Linux and macOS are not released (see *Known limitations*). Builds are unsigned.

### Added
- **See who fills your mailbox.** MailScan reads the headers of your Gmail over IMAP, keeps only metadata (sender, size,
  date, labels, flags) and draws a treemap by sender address, by domain, by year or by label, with a list view, filters,
  search and a detail panel. The interface is in French. A demo mailbox of 1,000,000 messages reloads and answers in
  milliseconds; one real Gmail account was scanned.
- **Sign in with your own Google client.** MailScan ships no Google client: you create one (`docs/GOOGLE-SETUP.md`), and
  `mailscan auth client --import FILE` checks the file you downloaded and saves it in the right place. The sign-in token
  lives only in the Windows Credential Manager. A first-run screen explains what is missing and where to read how.
- **A read-only scan of All Mail**, over several connections, that resumes where it stopped and fills the treemap while it
  runs; then a **sync** that reads only what changed (new mail, flag and label changes, deletions).
- **An opt-in attachments pass** that reads only the structure of each message (never a body or an attachment) and shows
  estimated sizes.
- **The Purgatory**: choose a node of the treemap, MailScan freezes the list, checks every message again on Gmail without
  changing anything, asks for confirmation in a window of its own, then moves the mail to the Gmail Trash. It never
  deletes anything for good and never empties the Trash. Starred mail, drafts and sent mail are left out by default.
- **Windows installer and portable archive.** The installer is for your user only (no administrator rights). Both carry
  the licenses, the list of third-party components, the source offer and the two guides. `SHA256SUMS` lets you check the
  download. An "À propos" panel and `mailscan --version` name the license and where the source is.
- A user guide (`docs/USER-GUIDE.md`) with where the files are, what each action does on Gmail, what each message means,
  and how to remove everything MailScan leaves on your disk.
- Tests on Linux and macOS runners (GitHub, on fake data only, started by hand or from a `ci/` or `release/` branch).

### Changed
- The desktop app's web view (WebView2 on Windows) no longer contacts Microsoft on its own: background networking,
  component updates and similar services are switched off, and the release check reads the web view's own network log.
  Before this release every Windows desktop build made such connections.
- `mailscan purgatory plan` now refuses to run while another MailScan run holds the database (exit 3, `busy`) instead of
  possibly cancelling the draft that run was confirming.
- On a system where the confirmation window has not been seen working, the desktop app still prepares and checks a batch
  but refuses to move it and points to the command line. Today only Windows is on that list.
- The root `README.md` is now the user guide; the build log and benchmark tables moved to `docs/DEVELOPMENT.md` and
  `docs/BENCHMARKS.md`.

### Fixed
- The messages for a missing keyring and for an expired sign-in now say what to do.
- A very large sync no longer holds more memory than its safety cap counts.
- Release builds no longer contain the builder's folder names or user name; the build checks every file for them.

### Security
- The web view is locked down, TLS is always validated, a guard on the connection refuses every IMAP command outside a
  read-only list (plus the one `UID MOVE` of the Purgatory), and `make check-net` keeps test-only network code and
  secrets out of the release builds. The only network destinations are Gmail's IMAP server, Google's three OAuth
  addresses and a local redirect while you sign in. No update check, no telemetry. See [`SECURITY.md`](SECURITY.md).

### Known limitations
These are the "unverified" cells of the table in [`README.md`](README.md).
- Builds are **unsigned**: Windows SmartScreen warns, and the web view's crash reports, if Windows' diagnostic setting
  allows them, may be sent to Microsoft (a recorded risk that MailScan cannot switch off without unsafe code).
  `SHA256SUMS` proves integrity, not origin.
- Only Windows 11 x86-64 has run the desktop app and a real Gmail account (one account, French locale). Windows 10 is
  unverified. Linux and macOS were only tried on fake data (WSL Ubuntu and GitHub runners, see the README): no app window was opened, no real keyring or Gmail was used there, and neither the `.deb` nor the `.dmg` that the runs built was installed.
- **The Purgatory has never moved a real message.** Gmail's real answer to `UID MOVE`, a move of 100,000 messages and a
  real throttle during a move are unverified. The confirmation window was opened by hand as a separate example, but never
  inside the running app. On Linux and macOS the desktop app declines every real move; the command line still works.
- The 7-day expiry of Google's Testing-mode sign-in, a sync after it, a scan over one hour, a real `THROTTLED` answer, a
  `UIDVALIDITY` change, and a mailbox of 1,000,000 real messages are unverified.
- The accuracy of attachment kinds and estimated sizes against Gmail's own counts is unverified.
- No update check and no auto-update; downgrades are unsupported.
- The accessibility checklist of `docs/DEVELOPMENT.md` has not been run.
