// All user-facing English text of the application (spec 12). Same keys as `fr.ts`, which defines them: a missing
// or extra key does not compile. Plain English: typographic quotes and apostrophes, no space before punctuation or
// `%`. Gmail and Google pages and folders are named as those pages name them in English (spec 12 D8).
import type { LocaleKey } from "./fr";

export const en: Record<LocaleKey, string> = {
  "app.name": "WhosMailing",

  "language.button": "Language: {name}",
  "language.menu": "Languages",
  "language.blocked": "Finish the move to Trash first.",

  "boot.loading.demo": "Loading the demo data…",
  "boot.loading.database": "Loading the database…",
  "boot.failed.title": "The data could not be loaded",
  "boot.retry": "Try again",
  "boot.crash.title": "Something went wrong on this screen",
  "boot.crash.reload": "Reload the screen",

  "sidebar.accounts": "Accounts",
  "sidebar.addAccount": "Add an account",
  "sidebar.accountOptions": "Account options",
  "sidebar.surface": "Measure by",
  "sidebar.surface.size": "Size",
  "sidebar.surface.count": "Count",
  "sidebar.box": "Mail",
  "sidebar.box.all": "All",
  "sidebar.box.received": "Received",
  "sidebar.box.sent": "Sent",
  "sidebar.read": "Read status",
  "sidebar.read.all": "All",
  "sidebar.read.unread": "Unread",
  "sidebar.read.read": "Read",
  "sidebar.groupBy": "Group by",
  "sidebar.addAxis": "Add a level",
  "sidebar.axis.moveUp": "Move up",
  "sidebar.axis.remove": "Remove",
  "sidebar.axis.drag": "Drag to reorder",
  "sidebar.axis.leaf": "The messages level, always last",
  "sidebar.demoData": "Demo data",
  "sidebar.sync": "Sync",
  "sidebar.sync.noAccount": "Add an account first.",
  "sidebar.sync.notConnected":
    "The account shown is not connected on this computer. Add it to sync it.",
  "sidebar.sync.noScan": "First scan this account’s whole mailbox and show its results.",
  "sidebar.sync.severalAccounts": "Several accounts are shown: pick just one.",
  "sidebar.sync.reconnect": "Reconnect this account first.",
  "sidebar.sync.running": "Wait until the current operation is finished.",
  "account.demo": "Demo",
  "account.local": "Local database",

  "common.comingSoon": "Coming soon",
  "common.comingSoonStep": "Available at step {step}",
  "common.close": "Close",

  "axis.domain": "Domain",
  "axis.sender": "Sender",
  "axis.message": "Message",
  "axis.year": "Year",
  "axis.label": "Label",
  "axis.subdomain": "Subdomain",

  "header.allMessages": "All messages",
  "header.toggleSidebar": "Show or hide the filters",
  "header.toggleDetail": "Show or hide the details",
  "header.view": "View",
  "header.view.treemap": "Map",
  "header.view.list": "List",
  "header.search": "Search",
  "header.search.clear": "Clear the search",
  "header.up": "Up one level",
  "header.breadcrumb": "Path",
  "header.subtitle": "{size} · {count}",

  "trash.title": "Trash",
  "trash.send": "Move to Trash",
  "trash.disabled.demo": "Not available on demo data.",
  "trash.disabled.noScan": "Scan the whole account first.",
  "trash.disabled.browser": "Available in the desktop app only.",
  "trash.disabled.severalAccounts": "Choose a single account in the sidebar.",
  "trash.disabled.others": "Choose a specific group, not “Others”.",
  "trash.disabled.running": "A scan or a move is in progress.",
  "trash.disabled.platform":
    "Moving to Trash is not available in this version on this system: use the command line (whosmailing trash).",
  "trash.header.open": "See the moves to Trash",
  "trash.planning": "Preparing the selection…",
  "trash.verify.title": "Checking with Gmail",
  "trash.verify.readOnly": "Read only: nothing is moved during this step.",
  "trash.verify.progress": "{done} of {total} messages checked",
  "trash.confirm.title": "Move to Gmail Trash",
  "trash.confirm.summary.one": "{n} message ({size}) will be moved to Trash.",
  "trash.confirm.summary.other": "{n} messages ({size}) will be moved to Trash.",
  "trash.confirm.node": "Selection",
  "trash.confirm.period": "Period: {first} – {last}",
  "trash.confirm.sample": "Examples (the largest)",
  "trash.confirm.col.size": "Size",
  "trash.confirm.col.date": "Date",
  "trash.confirm.col.party": "Address",
  "trash.confirm.leftOut": "Not included: {starred} starred, {drafts} drafts, {sent} sent.",
  "trash.confirm.vanished":
    "Left as they are: {gone} no longer in Gmail, {protected} now starred or drafts.",
  "trash.confirm.where":
    "The moved messages go to Gmail Trash. Gmail keeps them for 30 days, then deletes them permanently. WhosMailing itself never deletes anything permanently.",
  "trash.confirm.stale": "Your last sync was {days} days ago: sync first for an up-to-date result.",
  "trash.confirm.typeCount": "To confirm, type the number of messages ({n}).",
  "trash.confirm.typeCount.label": "Number of messages",
  "trash.confirm.typeCount.mismatch": "This is not the number of messages.",
  "trash.confirm.nothing":
    "There is no message left to move: they no longer exist in Gmail or are now protected.",
  "trash.confirm.earlier.one":
    "{n} message already sent to Trash no longer appears in All Mail: the move very probably succeeded. WhosMailing can update its list without moving anything.",
  "trash.confirm.earlier.other":
    "{n} messages already sent to Trash no longer appear in All Mail: the move very probably succeeded. WhosMailing can update its list without moving anything.",
  "trash.confirm.earlierPlus.one":
    "{n} other message, already sent to Trash, no longer appears in All Mail: it is not counted above and WhosMailing will update its list.",
  "trash.confirm.earlierPlus.other":
    "{n} other messages, already sent to Trash, no longer appear in All Mail: they are not counted above and WhosMailing will update its list.",
  "trash.confirm.update": "Update",
  "trash.confirm.cancel": "Cancel",
  "trash.confirm.continue": "Continue",
  "trash.confirm.nativeNote": "A system window will ask you to confirm.",
  "trash.run.title": "Moving to Trash for {email}",
  "trash.run.verifying": "Checking with Gmail…",
  "trash.run.moving": "Moving: {done} of {total}",
  "trash.run.observing": "Checking the result…",
  "trash.run.awaiting": "Confirm in the window that just opened.",
  "trash.run.stop": "Stop",
  "trash.result.done.one": "{moved} message is in Gmail Trash and can be recovered for 30 days.",
  "trash.result.done.other":
    "{moved} messages are in Gmail Trash and can be recovered for 30 days.",
  "trash.result.nothing": "No message was moved.",
  "trash.result.undo":
    "WhosMailing cannot restore them: open Trash in Gmail and move them to the inbox.",
  "trash.result.partial.one":
    "WhosMailing could not confirm the move of {failed} message. It may already be in Gmail Trash: check there. Running it again is safe: WhosMailing checks first and only moves what is still in All Mail.",
  "trash.result.partial.other":
    "WhosMailing could not confirm the move of {failed} messages. They may already be in Gmail Trash: check there. Running it again is safe: WhosMailing checks first and only moves what is still in All Mail.",
  "trash.result.rest.one": "{n} message is still to move or to check: run it again to continue.",
  "trash.result.rest.other":
    "{n} messages are still to move or to check: run it again to continue.",
  "trash.result.stopped": "Stopped. Run it again to continue: nothing is lost.",
  "trash.result.retry": "Run again",
  "trash.result.declined": "You cancelled: nothing was moved.",
  "trash.result.resume": "Resume",
  "trash.error.title": "The move to Trash could not continue",
  "trash.error.rerun": "You can run it again: messages already moved are in Gmail Trash.",
  "trash.panel.title": "Moves to Trash",
  "trash.panel.subtitle": "This lists the moves made by WhosMailing, not what is in Gmail Trash.",
  "trash.panel.staged": "Waiting",
  "trash.panel.history": "History",
  "trash.panel.empty": "No moves.",
  "trash.panel.resume": "Resume",
  "trash.panel.loading": "Reading the moves…",
  "trash.panel.detail": "{count} · {size} · {date}",
  "trash.panel.moved.one": "{n} moved",
  "trash.panel.moved.other": "{n} moved",
  "trash.state.draft": "Not confirmed yet",
  "trash.state.confirmed": "Confirmed",
  "trash.state.running": "In progress",
  "trash.state.done": "Finished",
  "trash.state.aborted": "Interrupted",

  "level.empty": "No message matches these filters.",
  "level.emptySearch": "No result for “{query}”.",
  "level.others": "Others",
  "level.othersGroups.one": "Others ({n} group)",
  "level.othersGroups.other": "Others ({n} groups)",
  "level.truncated": "Showing {shown} of {total}",
  "level.multiMembership": "A message can count in several labels.",
  "level.loading": "Updating…",

  "node.unknown.domain": "(unknown domain)",
  "node.unknown.sender": "(unknown sender)",
  "node.unknown.subdomain": "(unknown host)",
  "node.unknown.label": "(no label)",
  "node.unknown.message": "(unknown sender)",
  "node.unknown.year": "(unknown year)",

  "badge.suspicious": "Suspicious",
  "warn.suspiciousHost":
    "This domain mixes alphabets or imitates other letters: it may pretend to be a domain you know. Be careful with its messages: do not click their links or give any information. It is shown in plain letters (it can start with “xn--”) and is never grouped with the domain it imitates.",
  "warn.impersonation":
    "The displayed name contains an email address other than the sender’s. Go by the sender’s real address, not the name, and be careful with these messages.",
  "warn.impersonation.name": "Displayed name: {name}",
  "host.ipv6": "IPv6 (literal address)",
  "host.ipv6.hint":
    "These senders write their address with a literal IP; they are all grouped here.",
  "host.ipv4": "Literal IP address",
  "detail.idn": "Technical form: {ascii}",
  "detail.empty": "Select a rectangle to see its details.",
  "detail.empty.list": "Select a row to see its details.",
  "detail.volume": "Size",
  "detail.messages": "Messages",
  "detail.share": "Share of this level",
  "detail.period": "Period",
  "detail.byYear": "By year",
  "detail.yearSummary.one": "{year} · {n} message",
  "detail.yearSummary.other": "{year} · {n} messages",
  "detail.topSenders": "Top senders",
  "detail.colMessages": "Messages",
  "detail.colVolume": "Size",
  "detail.attachments": "Attachments",
  "detail.attachments.none": "No attachments",
  "detail.attachments.notScanned": "Attachments not scanned",
  "detail.attachments.partial":
    "{scanned} messages scanned of {total}: these figures only count those.",
  "detail.attachments.noneOfScanned": "No attachments among the {scanned} messages scanned.",
  "detail.attachments.estimated": "Sizes are estimated from the structure of the messages.",
  "detail.attachments.howTo": "Start the attachment scan from the Accounts section.",
  "detail.groups": "Groups",
  "detail.loading": "Loading the details…",
  "attach.pdf": "PDF",
  "attach.images": "Images",
  "attach.archives": "Archives",
  "attach.other": "Other",

  "list.label": "List of groups",
  "list.col.name": "Name",
  "list.col.messages": "Messages",
  "list.col.volume": "Size",
  "list.col.share": "Share",
  "list.col.last": "Last message",

  "unit.o": "B",
  "unit.ko": "kB",
  "unit.mo": "MB",
  "unit.go": "GB",
  "unit.to": "TB",
  "unit.msgShort": "msg",
  "unit.messages.one": "{n} message",
  "unit.messages.other": "{n} messages",

  "treemap.label": "Map of rectangles, {count} items",
  "treemap.option": "{label}, {size}, {share}",
  "tooltip.unread": "{n} unread",
  "debug.title": "Diagnostics",

  "error.emptyGroupBy": "Choose at least one grouping level.",
  "error.duplicateAxis": "A grouping level appears twice.",
  "error.messageNotLast": "The Message level must always be last.",
  "error.pathTooDeep": "This level does not exist: the path is too deep.",
  "error.pathAxisMismatch": "The path no longer matches the chosen levels.",
  "error.missingGeneration": "Incomplete request: the data version is missing.",
  "error.unknownKey": "This item no longer exists in the data. Back to the top.",
  "error.staleGeneration": "The data changed during the request. Refreshing…",
  "error.sqlite": "The database reported an error.",
  "error.io": "The database file could not be read.",
  "error.outOfMemory":
    "Not enough memory to load this database. Close other applications and try again.",
  "error.timeout":
    "Reading the database took more than {secs} s. The disk or folder may be slow (network, cloud). This does not mean the database is damaged: try again.",
  "error.timeout.plain":
    "Reading the database took too long. The disk or folder may be slow (network, cloud): the file is not to blame. Try again.",
  "error.schemaTooNew": "This database was created by a newer version of WhosMailing.",
  "error.corrupt": "The database cannot be read or is damaged. It was not changed.",
  "error.invalidInput": "A path or value was refused for security reasons.",
  "error.notFound": "Database not found.",
  "error.store": "Unexpected storage error.",
  "error.busy":
    "The database is in use by another WhosMailing window or command. Try again in a moment.",
  "error.badRequest": "Invalid request.",
  "error.notInitialized": "The data is not loaded yet.",
  "error.unsupported": "This feature is not available in this version.",
  "error.internal":
    "Unexpected internal error. Try again; if it persists, restart the application.",
  "error.backendUnavailable": "The part of WhosMailing that processes the data could not start.",
  "error.authNotConfigured": "No Google OAuth client is configured.",
  "error.authBusy": "An account sign-in is already in progress.",
  "error.authCancelled": "Sign-in cancelled.",
  "error.authTimedOut": "No answer from the browser after {secs} s. Try again.",
  "error.authTimedOut.plain": "No answer from the browser. Try again.",
  "error.authDenied": "Google did not grant access. The account was not added.",
  "error.authFailed":
    "Signing in to Google failed. Try again; if the problem persists, check the OAuth setup.",
  "error.authRevoked":
    "The authorization has expired or was removed. Reconnect this account: while WhosMailing is in Google’s testing phase, you have to sign in again every 7 days.",
  "error.authRevoked.appPassword":
    "The app password of this account is no longer stored on this computer. Enter a new one.",
  "error.imapAuthFailed.appPassword":
    "Gmail refused this app password. Check the address, then enter a new one.",
  "error.keyringUnavailable":
    "The system’s password store cannot be accessed: WhosMailing can neither read nor save your sign-in details. On Windows, Credential Manager is not responding: restart the computer, then try again. On Linux, install a password store (for example GNOME Keyring) and unlock it, then try again.",
  "error.appPasswordFormat":
    "This is not an app password: it must be exactly 16 lowercase letters (spaces are ignored). Your usual Google password does not work and must never be typed here.",
  "error.appPasswordRejected":
    "Gmail refused this app password. WhosMailing will not try again until you enter a new code, so that your account is not locked. Check the address, create a new app password at Google, then paste it.",
  "error.browserUnavailable": "The default browser could not be opened.",
  "error.imapAuthFailed":
    "Gmail refused the sign-in. Check the address you typed and that IMAP access is allowed, then reconnect the account.",
  "error.networkUnavailable": "Google cannot be reached. Check your Internet connection.",
  "error.tlsFailed":
    "The secure connection was refused: the server’s certificate is not valid. Nothing was sent.",
  "error.imapProtocol": "Unexpected answer from the Gmail server.",
  "error.mailboxNotFound": "This folder does not exist on this account.",
  "error.accountNotFound": "This account is unknown.",
  "error.invalidEmail": "Enter a valid email address.",
  "error.scanBusy": "A scan is already in progress.",
  "error.scanRefused": "The scan cannot start for this account.",
  "error.scanRefused.allMailHidden":
    "The “All Mail” folder is hidden in Gmail’s IMAP settings: the scan would be incomplete. Show it (Gmail Settings > Labels > IMAP), then try again.",
  "error.scanRefused.sentHidden":
    "The “Sent” folder is hidden in Gmail’s IMAP settings: sent messages could not be told apart. Show it, then try again.",
  "error.scanRefused.demoDatabase":
    "This database holds demo data. Use another database for a real scan.",
  "error.scanRefused.mailboxTooLarge": "This mailbox holds more messages than WhosMailing accepts.",
  "error.scanRefused.noCompleteScan":
    "No complete scan exists yet for this account: start a scan first.",
  "error.scanRefused.fullScanNeeded":
    "Gmail renewed the identifier of this folder: a new full scan is needed.",
  "error.trashRefused": "This request was refused: nothing was moved.",
  "error.trashRefused.demoDatabase": "This database holds demo data: nothing can be moved.",
  "error.trashRefused.noCompleteScan": "Scan the whole account first.",
  "error.trashRefused.fullScanNeeded":
    "Gmail renewed the identifier of this folder: a new full scan is needed.",
  "error.trashRefused.planEmpty":
    "No message to move: starred messages, drafts and sent messages are left out.",
  "error.trashRefused.planTooLarge": "Too many messages: narrow the selection (year, sender).",
  "error.trashRefused.planExpired": "This move has expired: prepare it again.",
  "error.trashRefused.planChanged":
    "This move no longer matches what was prepared: prepare it again.",
  "error.trashRefused.confirmMismatch":
    "The confirmation code does not match this move: nothing was done.",
  "error.trashRefused.batchNotFound":
    "This move does not exist or does not belong to this account.",
  "error.trashRefused.alreadyDone": "This move is already finished.",
  "error.trashRefused.allMailHidden":
    "The “All Mail” folder is hidden in Gmail’s IMAP settings: nothing was done.",
  "error.trashRefused.trashHidden":
    "The “Trash” folder is hidden in Gmail’s IMAP settings: nothing was done.",
  "error.trashRefused.moveUnsupported":
    "Gmail does not allow moving the messages of this account: nothing was done.",
  "error.trashRefused.realAccountNotAllowed": "This action is not allowed from the application.",
  "error.trashRefused.unprotectedPlan":
    "This move was prepared on the command line without protecting starred messages: it can only be confirmed from the command line.",
  "error.trashRefused.unsupportedPlatform":
    "Moving to Trash is not available in this version on this system: nothing was done. Use the command line (whosmailing trash).",
  "error.desktopOnly": "Available in the desktop app only.",
  "error.unknown": "An unexpected error occurred.",

  "welcome.title": "Welcome to WhosMailing",
  "welcome.what":
    "WhosMailing shows who fills your Gmail mailbox, as a map by address or by domain.",
  "welcome.demo":
    "What you see is a demonstration generated on this computer: nothing is read from your mailbox.",
  "welcome.connect":
    "To scan your own mailbox, add your Gmail account with an app password: no developer account is needed. WhosMailing reads your mailbox in read-only mode during the scan.",
  "oauthHelp.title": "How to add your OAuth client",
  "oauthHelp.intro": "To sign in, WhosMailing needs your own Google OAuth client:",
  "oauthHelp.step1":
    "Create a client of type “Desktop app” in the Google Cloud console, following the GOOGLE-SETUP.md file delivered with the application.",
  "oauthHelp.step2":
    "Save the downloaded JSON file as oauth-client.json in the WhosMailing configuration folder (GOOGLE-SETUP.md says where it is). If you have the command line, “whosmailing auth client --import” with this file makes the copy for you.",
  "oauthHelp.step3":
    "Come back here and click “Try again” (or “Continue in the browser” if the form is shown): WhosMailing reads the file again at each attempt, so there is no need to restart it.",
  "about.open": "About",
  "about.title": "About WhosMailing",
  "about.version": "Version {version}",
  "about.license": "License: GNU AGPL v3 (AGPL-3.0-only).",
  "about.local":
    "Your mail is read directly from Gmail. WhosMailing itself sends nothing to us or to anyone else. In the Microsoft Store version, Microsoft may collect usage and crash data and pass some of it to us.",
  "about.sourceUnknown":
    "The SOURCE.txt file delivered with the application says where to find the source code.",
  "about.notices":
    "The licenses of third-party components are in the THIRD-PARTY-NOTICES.md file delivered with the application.",
  "accounts.dialog.title": "Add a Gmail account",
  "accounts.dialog.intro":
    "WhosMailing opens Google’s sign-in page in your browser. It never sees your password.",
  "accounts.tabs.label": "Sign-in method",
  "accounts.method.appPassword": "App password",
  "accounts.method.google": "Sign in with Google",
  "accounts.method.badge.appPassword": "App password",
  "accounts.method.badge.google": "Google",
  "accounts.appPassword.intro":
    "Create an “app password” at Google: a 16-letter code. Treat it like a password: it gives access to all your messages (read, send, delete).",
  "accounts.appPassword.steps.label": "The three steps",
  "accounts.appPassword.step1":
    "At Google, turn on 2-Step Verification for your account (if it is not already on).",
  "accounts.appPassword.step2":
    "Open the App passwords page, type WhosMailing as the name, then click Create.",
  "accounts.appPassword.step3": "Copy the 16 letters Google shows and paste them below.",
  "accounts.appPassword.openPage": "Open the Google page",
  "accounts.appPassword.noPage":
    "Google does not show this page? That means 2-Step Verification is not yet on for this account: do step 1 first, then open the page again.",
  "accounts.appPassword.field.label": "App password",
  "accounts.appPassword.field.hint": "16 letters. Paste it as it is: spaces are ignored.",
  "accounts.appPassword.neverReal":
    "Never type your real Google password here: only a 16-letter app password is accepted.",
  "accounts.appPassword.stored":
    "WhosMailing keeps this code on your computer, in the system’s password store (on Windows: Credential Manager). It is only sent to Gmail and is never shown.",
  "accounts.appPassword.know.title": "Good to know about this code",
  "accounts.appPassword.know":
    "This code has no expiry date. Do not share it and do not keep it anywhere else. Changing your Google password cancels it; you can also delete it at Google at any time.",
  "accounts.appPassword.unavailable.title": "This method does not work for your account?",
  "accounts.appPassword.unavailable":
    "Google does not offer app passwords to work or school accounts, to accounts under Advanced Protection, or to accounts whose only second step is a security key. Such accounts may be able to use “Sign in with Google” (more technical, not tried with such an account). Google also advises against this method when signing in with Google is possible.",
  "accounts.appPassword.submit": "Add the account",
  "accounts.appPassword.switchNote":
    "This account is already signed in with Google. The app password replaces it; WhosMailing will try to remove the old Google access, and will tell you if it cannot.",
  "accounts.appPassword.replaceNote":
    "This account already has an app password. The new one replaces it.",
  "accounts.appPassword.clearedOnError": "The field was cleared: paste the app password again.",
  "accounts.appPassword.retry": "Enter the app password again",
  "accounts.credentialsRejected": "App password refused: enter a new one",
  "accounts.menu.newPassword": "Enter a new app password",
  "accounts.disconnect.confirmAppPassword":
    "Delete the app password from this computer? WhosMailing cannot delete it at Google: do it yourself in your Google Account (Security, then App passwords). Your messages and the data already scanned are not affected.",
  "accounts.disconnect.doneAppPassword":
    "App password deleted from this computer. Remember to remove it at Google too.",
  "accounts.disconnect.openPage": "Open the Google page",
  "accounts.replaced.appPasswordStillWorks":
    "The old app password still works until you delete it at Google: do it in your Google Account (Security, then App passwords).",
  "accounts.replaced.notRemovedHere":
    "The old access could not be deleted from this computer. On Windows, open Credential Manager and delete the WhosMailing entry whose name starts with “{prefix}” and ends with “.WhosMailing” (“.WhosMailing.Store” for the Microsoft Store version) (keep the other one, it is for the new access); on another system, delete this entry from the system’s password store.",
  "accounts.appPassword.clipboardHint":
    "The code may still be in the clipboard. On Windows, press Windows + V, then “Clear all”.",
  "accounts.disconnect.revokeOldFailed":
    "The old Google access could not be removed. Remove it yourself in your Google Account (Security, then third-party apps with account access).",
  "oauthHelp.orPassword": "Simpler: sign in with an app password, without an OAuth client.",
  "oauthHelp.usePassword": "Use an app password",
  "accounts.readOnlyNote":
    "Signing in and scanning are read-only. WhosMailing only moves messages to Trash if you confirm it, and never deletes them permanently.",
  "accounts.email.label": "Gmail address",
  "accounts.email.placeholder": "first.last@gmail.com",
  "accounts.start": "Continue in the browser",
  "accounts.cancel": "Cancel",
  "accounts.close": "Close",
  "accounts.retry": "Try again",
  "accounts.scanNow": "Scan my mailbox",
  "accounts.later": "Later",
  "accounts.folders.detected": "Folders found",
  "accounts.rejectedHint": "Enter a new app password first.",
  "accounts.phase.starting": "Preparing…",
  "accounts.phase.waitingForBrowser": "Waiting for your approval in the browser…",
  "accounts.phase.exchangingCode": "Secure exchange with Google…",
  "accounts.phase.checkingMailbox": "Checking the mailbox…",
  "accounts.phase.done": "Account added.",
  "accounts.phase.cancelled": "Sign-in cancelled.",
  "accounts.phase.failed": "Sign-in failed.",
  "accounts.elapsed": "{secs} s of {max} s elapsed",
  "accounts.connected": "Connected",
  "accounts.credentialsMissing": "Reconnection needed",
  "accounts.credentialsMissing.appPassword":
    "App password missing from this computer: enter a new one",
  "accounts.menu.folders": "See the folders",
  "accounts.menu.disconnect": "Sign out",
  "accounts.menu.reconnect": "Reconnect",
  "accounts.disconnect.confirm":
    "Remove WhosMailing’s access to {email} at Google and delete the sign-in details from this computer? Your messages and the data already scanned are not affected.",
  "accounts.disconnect.revokeFailed":
    "Access could not be removed at Google; you can remove it yourself in your Google Account settings. The sign-in details are deleted from this computer.",
  "accounts.disconnect.working": "Signing out…",
  "accounts.disconnect.done": "Account signed out.",
  "accounts.folders.title": "Folders",
  "accounts.folders.loading": "Loading the folders…",
  "accounts.folders.others.one": "{n} other label",
  "accounts.folders.others.other": "{n} other labels",
  "accounts.folders.missing":
    "Folders hidden in Gmail’s IMAP settings: {names}. The scan would be incomplete.",
  "accounts.use.all": "All Mail",
  "accounts.use.sent": "Sent",
  "accounts.use.trash": "Trash",
  "accounts.use.junk": "Spam",
  "accounts.use.drafts": "Drafts",
  "accounts.use.important": "Important",
  "accounts.use.flagged": "Starred",
  "accounts.use.archive": "Archive",
  "accounts.use.inbox": "Inbox",
  "accounts.desktopOnly": "Available in the desktop app only.",
  "accounts.scan.never": "Never scanned",
  "accounts.scan.summary.one": "{n} message scanned",
  "accounts.scan.summary.other": "{n} messages scanned",
  "accounts.scan.incomplete": "Scan incomplete",
  "accounts.scan.syncedAt": "Synced on {date}",
  "accounts.attachments.start": "Scan the attachments",
  "accounts.attachments.update": "Update the attachments",
  "accounts.attachments.never": "Attachments: not scanned",
  "accounts.attachments.doneAt": "Attachments scanned on {date}",
  "accounts.attachments.stale": "New messages have arrived since the last attachment scan.",
  "accounts.attachments.cost":
    "Reads the structure of messages, never their content or their attachments.",

  "duration.seconds": "{s}\u00a0s",
  "duration.minutes": "{m}\u00a0min {s}\u00a0s",
  "duration.hours": "{h}\u00a0h {m}\u00a0min",

  "scan.start": "Scan",
  "scan.resume": "Resume the scan",
  "scan.rescan": "Scan again",
  "scan.sync": "Sync",
  "scan.view": "See the results",
  "scan.cancel": "Stop",
  "scan.retry": "Try again",
  "scan.title": "Scanning {email}",
  "scan.readOnlyNote":
    "Read only: only the headers are downloaded. The scan does not read the content of messages, and neither moves nor deletes any.",
  "scan.notScanned": "The Spam and Trash folders are not scanned.",
  "scan.phase.connecting": "Connecting to Gmail…",
  "scan.phase.planning": "Preparing the scan…",
  "scan.phase.scanning": "Scanning…",
  "scan.phase.finishing": "Saving…",
  "scan.phase.done": "Scan finished.",
  "scan.phase.stopped": "Scan interrupted.",
  "scan.phase.failed": "The scan failed.",
  "scan.percent": "{percent}% scanned (estimate)",
  "scan.counts": "{done} of {total} messages",
  "scan.rate": "{rate} messages/s",
  "scan.eta": "Estimated time left: {eta}",
  "scan.connections.one": "{n} connection",
  "scan.connections.other": "{n} connections",
  "scan.bytesToday": "Downloaded today: {used} of {limit}",
  "scan.throttled": "Gmail is slowing the requests down. Resuming automatically in {secs}\u00a0s.",
  "scan.stop.cancelled": "Scan stopped. Progress is saved: you can resume it.",
  "scan.stop.dailyBudget":
    "Gmail’s daily download limit is almost reached. Progress is saved: resume the scan tomorrow.",
  "scan.stop.throttled":
    "Gmail has been limiting this account’s requests for too long. Progress is saved: try again later.",
  "scan.gaps.one":
    "Scan finished, but {n} batch could not be read. Run the scan again to retry it.",
  "scan.gaps.other":
    "Scan finished, but {n} batches could not be read. Run the scan again to retry them.",
  "scan.restarted":
    "Gmail renewed the identifier of this folder: the scan started over from the beginning.",
  "scan.skipped.one": "{n} message could not be read and was skipped.",
  "scan.skipped.other": "{n} messages could not be read and were skipped.",
  "scan.engineLost": "The progress cannot be read right now. Trying again…",
  "scan.refused.title": "Scan not possible",
  "scan.sync.title": "Syncing {email}",
  "scan.sync.stage.newMessages": "Looking for new messages…",
  "scan.sync.stage.changes": "Updating read messages and labels…",
  "scan.sync.stage.deletions": "Looking for deleted messages…",
  "scan.sync.added.one": "{n} new message",
  "scan.sync.added.other": "{n} new messages",
  "scan.sync.updated.one": "{n} message changed",
  "scan.sync.updated.other": "{n} messages changed",
  "scan.sync.removed.one": "{n} message deleted",
  "scan.sync.removed.other": "{n} messages deleted",
  "scan.sync.recovered.one": "{n} message recovered",
  "scan.sync.recovered.other": "{n} messages recovered",
  "scan.sync.upToDate": "Already up to date: nothing has changed since the last sync.",
  "scan.sync.done": "Sync finished.",
  "scan.sync.gaps.one": "Sync finished, but {n} change could not be read. Run the sync again.",
  "scan.sync.gaps.other": "Sync finished, but {n} changes could not be read. Run the sync again.",
  "scan.sync.modseqReset":
    "Gmail restarted its tracking of changes: all read states and labels were read again.",
  "scan.sync.stop.cancelled": "Sync stopped. Run it again to finish it.",
  "scan.sync.stop.dailyBudget":
    "Gmail’s daily download limit is almost reached. Run the sync again tomorrow.",
  "scan.sync.stop.throttled":
    "Gmail has been limiting this account’s requests for too long. Try again later.",
  "scan.sync.failed": "The sync failed.",
  "scan.attachments.title": "Scanning the attachments of {email}",
  "scan.attachments.running": "Reading the structure of messages…",
  "scan.attachments.progress": "{done} messages of {total}",
  "scan.attachments.percent": "{percent}%",
  "scan.attachments.found.one": "{n} message with an attachment",
  "scan.attachments.found.other": "{n} messages with attachments",
  "scan.attachments.unreadable.one":
    "{n} message whose structure cannot be read (counted as having no attachment)",
  "scan.attachments.unreadable.other":
    "{n} messages whose structure cannot be read (counted as having no attachment)",
  "scan.attachments.upToDate": "Already up to date: all messages have been scanned.",
  "scan.attachments.done": "Attachment scan finished.",
  "scan.attachments.gaps.one":
    "Scan finished, but {n} batch could not be read. Run the scan again.",
  "scan.attachments.gaps.other":
    "Scan finished, but {n} batches could not be read. Run the scan again.",
  "scan.attachments.mismatch":
    "Scan finished, but the local data does not match the database. Run the scan again.",
  "scan.attachments.stop.cancelled": "Scan stopped. Run it again to finish it.",
  "scan.attachments.stop.dailyBudget":
    "Gmail’s daily download limit is almost reached. Run the scan again tomorrow.",
  "scan.attachments.stop.throttled":
    "Gmail has been limiting this account’s requests for too long. Try again later.",
  "scan.attachments.failed": "The attachment scan failed.",
};
