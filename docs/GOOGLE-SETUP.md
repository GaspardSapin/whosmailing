*[Français](GOOGLE-SETUP.fr.md)*

# Your Google OAuth client

**Most people do not need this page.** The normal way to connect a Gmail account is an *app password* (16 letters that
Google creates for WhosMailing), described in [`USER-GUIDE.md`](USER-GUIDE.md), with no Google Cloud project at all. Use this
page only for the advanced way, *Sign in with Google*, which is the one to choose when you can: it gives WhosMailing a
revocable token with an expiry, instead of a code that opens the whole mailbox until you remove it, and Google recommends
it wherever it is available. Accounts that cannot have an app password (work or school
accounts, Advanced Protection, a security key as the only second step) may be able to use it. This was not tried with such
an account, and Google or your organization may block it.

WhosMailing has no Google key of its own. You create your own OAuth client once (about 10 minutes); nobody else's key is
involved and nothing secret is stored in the program. Google renames console screens now and then, so trust the intent
over the exact labels.

## Where the client file goes

Save the file you download in step 4 below as **`oauth-client.json`** in WhosMailing's config folder:

| System | Config folder |
|---|---|
| Windows | `%APPDATA%\WhosMailing\WhosMailing\config\` |
| Linux | `~/.config/whosmailing/` |
| macOS | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |

Or let WhosMailing do it: `whosmailing auth client --import <downloaded file>.json` checks the file (it must be a Desktop-app
client), writes `oauth-client.json` there with private permissions and prints the folder. `whosmailing auth client` tells you
which source is in use. The other way is to set the environment variables `WHOSMAILING_GOOGLE_CLIENT_ID` and
`WHOSMAILING_GOOGLE_CLIENT_SECRET` before starting WhosMailing.

**No restart is needed after saving the file**: the next sign-in attempt reads it again. Environment variables are read
when WhosMailing starts, so those need a restart.

## Steps in Google Cloud Console

1. Open the Google Cloud Console and create a project (for example `WhosMailing`).
2. **Enable the Gmail API**: *APIs & Services* > *Library* > *Gmail API* > *Enable*. (IMAP does not call this API, but
   the consent screen only lists the `https://mail.google.com/` scope for projects that enabled it.)
3. **Consent screen** (*Google Auth platform* in the current console, formerly *OAuth consent screen*):
   *Branding*: app name `WhosMailing`, your e-mail as support and contact address. *Audience*: user type **External**,
   publishing status **Testing**, and under **Test users** add every Gmail address you will connect.
   *Data access* > *Add or remove scopes* > add `https://mail.google.com/` (paste it under "Manually add scopes").
4. **Create the client**: *Clients* (or *Credentials* > *Create credentials* > *OAuth client ID*) > application type
   **Desktop app** > name `WhosMailing` > *Create*. Download the JSON file and put it where the section above says.
   The "client secret" of a desktop app is not confidential, but do not share the file or publish it.
5. **First sign-in.** In the app, *Add an account*, tab *Sign in with Google*, or `whosmailing auth login --email you@gmail.com`. Google shows
   "Google hasn't verified this app": click *Advanced* then *Go to WhosMailing (unsafe)* (it is your own client, in
   Testing mode). The consent page describes the scope as "Read, compose, send, and permanently delete all your
   email"; that is Google's wording for the only scope IMAP offers. WhosMailing uses it to read headers without marking
   anything read (`EXAMINE`, `BODY.PEEK`), and the one thing it can write is moving mail you chose
   to Gmail's Trash, after a confirmation window. It never deletes for good, and nothing else writes; this is enforced
   in the code, not only promised.
6. **In Testing mode Google expires the sign-in after 7 days.** The account then shows that the authorization expired:
   sign in again (one click, one consent page).
7. To remove access: *Sign out* in the app, or `whosmailing auth logout --email you@gmail.com`, or revoke "WhosMailing" at
   `myaccount.google.com/permissions`.

## Errors

- `access_denied`: your address is not listed under *Test users*; add it in the consent screen.
- `redirect_uri_mismatch`: the client type is not *Desktop app*; create a new client of that type.
- `authNotConfigured`: WhosMailing found neither the environment variables nor `oauth-client.json`; save the file in the
  folder above and try again (no restart).
