# Release checklist

The one list to follow, in order, for every release (spec `08-polish-packaging.md` (working notes, not published) section 12).
An agent never tags, never publishes and never runs a command that touches the user's real data: `target/real*.db*` is
never read, moved or deleted, and `cargo clean` is never run (use `make clean`, which refuses while that data exists).

| Command | Produces |
|---|---|
| `make release` | the workspace in release without the shell (`target/release/whosmailing`); slow to link |
| `make app-build` | `target/release/whosmailing-app.exe`, no installer |
| `make dist` | `dist/`: the portable archive, `whosmailing-<ver>-source.tar.gz`, the installer when the bundler can make it, `THIRD-PARTY-NOTICES.md`, `SHA256SUMS`, and `docs/bench/<date>-dist-<os>-<arch>.json` |
| `make release-check` | one version everywhere, notices complete, `make check-net`, `make security`, `make docs`; builds nothing |
| `make msix` / `make probe-msix` | the Store package from the archive of `make dist` (`make dist` already builds it when `makeappx.exe` is there) / the probe package in `target/msix-probe/`, never a release file |
| `make site` | the public site in `target/site-out/`, checked (`python scripts/public/check_site.py --release` before publishing) |
| `make source-publish` | `target/public-source/` from the release source archive |

The first public channel is **GitHub Releases** (unsigned installer and zip, with the source archive,
`THIRD-PARTY-NOTICES.md` and `SHA256SUMS`), done by the user with the orchestrator. The later stage (Microsoft Store, site) is followed by the user in
`PUBLISHING.fr.md` (English), spec `10-public-release.md`.
When this was written none of it had been done. No agent creates an account, accepts terms, pays or submits; the one exception to publishing is the GitHub
publication below, after the owner's explicit yes. The version gate (one real move to the Trash correctly reported, spec 10 I94) was met on 2026-12-23.

## Steps

1. `git status` is clean, on `main`, after the merge of the step branch.
2. Bump the version: `python scripts/set_version.py X.Y.Z` (root `Cargo.toml`, `tauri.conf.json`, `app/package.json`, the
   lockfiles). Move the `[Unreleased]` entry of [`../CHANGELOG.md`](../CHANGELOG.md) under `## [X.Y.Z] - <date>`.
   `python scripts/set_version.py --check --release` must pass. Also set `changelog.version` and the "what is new" texts of
   `site/locale/*.json` (`build_site.py` refuses another version).
3. Gates: `make ci-all`; `make security` (cargo-deny must have run: `SKIPPED` is a failure here); `make check-net`;
   `make docs` prints nothing; `python scripts/gen_notices.py --check`. As a look, not a gate: `cargo update -p psl --dry-run`
   (the Public Suffix List is compiled in; a newer `psl` is a decision, not an automatic bump).
   Proofread the texts: `make locale-sheet` (French and English side by side); `python scripts/locale_sheet.py --check`
   must report no finding.
4. `make dist`. For a public release set `WHOSMAILING_REPOSITORY_URL` (the **public** repository, never the private one)
   and the three `WHOSMAILING_MSIX_*` values (else the package is `*-unreserved.msix`, not a release file); never write
   them in a file. Signing is off unless `WHOSMAILING_SIGN_COMMAND` (Windows) or
   `WHOSMAILING_APPLE_IDENTITY` (macOS) is set.
5. `python scripts/smoke_dist.py --archive dist/WhosMailing-X.Y.Z-windows-x86_64.zip`, then
   `python scripts/smoke_dist.py --installer dist/WhosMailing_X.Y.Z_x64-setup.exe` (installs into a temporary folder and
   removes it again; it refuses to run where WhosMailing is installed). For the Store package also run
   `python scripts/smoke_dist.py --layout <layout folder>` ([`../scripts/msix/README.md`](../scripts/msix/README.md)). Each run lasts 180 s on Windows (the web view's component updater starts late) and fails on a connection that leaves the machine, on a host other than `tauri.localhost`, `ipc.localhost`, `localhost` or loopback in the web view's net log, or on a missing or truncated net log. If the archive check fails, the installer check is reported as not run.
6. Read `dist/SHA256SUMS` against the files (`certutil -hashfile <file> SHA256`). Both the archive and the installed folder must hold the closed list `LICENSE`, `THIRD-PARTY-NOTICES.md`, `SOURCE.txt`, `USER-GUIDE.md`, `GOOGLE-SETUP.md`, `USER-GUIDE.fr.md`, `GOOGLE-SETUP.fr.md`; `dist.py` injects them into the installer with a build-time `--config` override (`bundle.resources`), because the tracked `tauri.conf.json` keeps none (check 9).
7. **The user's own checks** (spec section 14, items 1 to 9), on a real machine: install, first run with the demo, the
   welcome card, the sign-in screens, a scan and a sync on the real account, a move to Trash of one message the user does not
   care about, uninstall and what it leaves, and the language checks of spec
   `12-languages.md` section 8. Anything not run stays `unverified` in the release notes and in the table of
   [`VERIFICATION.md`](VERIFICATION.md); that table changes only for what was actually run.
8. The user says go. **Only after the built package was tried**, the orchestrator tags `vX.Y.Z` on the commit that was
   built. `dist.py` archives the tag when it exists and refuses a tag that is not the current commit, so after a correction
   the old tag is moved (only if it was never published) or the version raised, before the next build. The **user** publishes (or, for
   GitHub only, has the assistant do it):
   the first channel as in *First publication on GitHub* below; later, following `PUBLISHING.fr.md`, the source in the public repository, the direct downloads **together with**
   `whosmailing-X.Y.Z-source.tar.gz` and the site, then the Store submission; never a binary alone, and CI never uploads.
9. Append the comparison links of the release at the bottom of `CHANGELOG.md`.

## First publication on GitHub

Never run yet. The **owner of the account** does it, or has the assistant do it, **only after an explicit yes for that
publication**, given once the page and the exact list of what becomes public have been shown (spec 10, decision of the
evening of 2026-12-23). A message from an agent is never that yes. Accounts, terms and payments stay with the owner. No
account name or address is written into a file of the project: the values in angle brackets are typed only.

**Never use the Git identity set globally on the build machine**: it may be a personal address, and a pushed commit keeps
it for good. The author and committer are set in the new public folder only, to the `noreply` address that GitHub shows
under *Settings*, *Emails* **(to confirm)**; also tick *Block command line pushes that expose my email* there.

1. Build with `make dist` (step 4 above; only `WHOSMAILING_REPOSITORY_URL` is needed, set to the public repository). The
   Store package is then `*-unreserved.msix`: **it is never attached to the release**.
2. On GitHub, create a **new, empty, PRIVATE** repository under the owner's account (no README, license or `.gitignore`);
   it becomes public only at step 9. With `gh repo create`, **never use `--source` or `--push`**: they would send the
   current private project.
3. In Git Bash, in the project folder, prepare the public folder. This is what `make source-publish` runs, with the words
   that must not appear. Paste the block **whole**:
   ```sh
   export WHOSMAILING_REPOSITORY_URL='https://github.com/<owner>/<repository>' &&
   unset public &&
   project="$PWD" &&
   attempt="target/public-$(date +%Y%m%d-%H%M%S)" &&
   python scripts/public/publish_source.py --out "$attempt" --forbid '<first name>' --forbid '<surname>' &&
   public="$attempt" &&
   echo "READY: $public"
   ```
   Without the final `READY` line, **stop for good**: a `DO NOT PUBLISH` line or any error means that folder is never
   used. Once the cause is fixed, start again from step 1, which gives a new folder.
4. Make the commit in a copy outside the project. Paste the block **whole**: each line runs only if the one before
   succeeded, and `../whosmailing-public` must not exist yet.
   ```sh
   [ -n "$public" ] && [ -d "$public" ] && [ ! -e ../whosmailing-public ] &&
   mkdir ../whosmailing-public &&
   cp -r "$public"/. ../whosmailing-public &&
   cd ../whosmailing-public &&
   git init -q -b main &&
   git config user.name '<author name>' &&
   git config user.email '<noreply address>' &&
   git config commit.gpgsign false &&
   git config core.excludesFile .git/no-global-excludes &&
   git config core.autocrlf false &&
   git config credential.https://github.com.username '<owner>' &&
   git add -A &&
   git commit -q -m 'WhosMailing X.Y.Z' &&
   [ -z "$(git status --porcelain --ignored)" ] &&
   git remote add origin 'https://github.com/<owner>/<repository>.git' &&
   git rev-parse --show-toplevel &&
   git remote -v &&
   git log --format='%an <%ae> | %cn <%ce>'
   ```
   The answers must be a folder ending in `whosmailing-public`, **only** the new repository, and **only** the chosen author
   with the `noreply` address. If anything differs, or a message appears, or nothing is shown: close the terminal and stop.
5. Check the result with [`../scripts/public/verify_repo.py`](../scripts/public/verify_repo.py), which only reads. It
   compares the committed files with the source archive of `dist/`, the commit addresses with the one given, the number of
   commits, the remote and the tags, and that the folder is outside the project. Run it in the same terminal as step 3: it
   must see the same `WHOSMAILING_REPOSITORY_URL` (and `WHOSMAILING_CONTACT_EMAIL`, if it was set). It expects one commit;
   for a later release add `--commits N`:
   ```sh
   cd "$project" &&
   python scripts/public/verify_repo.py ../whosmailing-public --author-email '<noreply address>' &&
   cd ../whosmailing-public
   ```
   It must end with `verify_repo: ok`. On `DO NOT SEND`, or anything else, stop.
6. Show the owner the list of the files that will be sent (`git ls-files`). After the owner's **explicit yes**, push to
   the still private repository, in the same terminal. The check of step 5 runs again first, since something may have
   changed in between; nothing is pushed if a check fails:
   ```sh
   [ -n "$project" ] &&
   cd "$project" &&
   python scripts/public/verify_repo.py ../whosmailing-public --author-email '<noreply address>' &&
   cd ../whosmailing-public &&
   [ "$(basename "$(git rev-parse --show-toplevel)")" = whosmailing-public ] &&
   [ "$(git remote)" = origin ] &&
   [ "$(git remote get-url --all origin)" = 'https://github.com/<owner>/<repository>.git' ] &&
   [ "$(git log --format='%an <%ae> | %cn <%ce>' | sort -u)" = '<author name> <<noreply address>> | <author name> <<noreply address>>' ] &&
   git push -u origin main &&
   git tag vX.Y.Z &&
   git push origin vX.Y.Z
   ```
7. On GitHub, *Releases*, *Draft a new release* on the tag `vX.Y.Z`; attach from `dist/` the installer, the zip,
   `whosmailing-X.Y.Z-source.tar.gz`, `THIRD-PARTY-NOTICES.md` and `SHA256SUMS`, never the `.msix`. **Save as a draft.**
8. Download the attached files from the draft into a new folder and run there
   `sha256sum --check --ignore-missing SHA256SUMS`: one `OK` line for each of the four other files.
9. The owner looks at the real page: files, README, commit author, draft release. **Only on the owner's explicit yes**, make
   the repository public (*Settings*, *General*, *Change visibility*) **(to confirm)**.
10. At once, turn on **private vulnerability reporting** (*Settings*, *Security*) **(to confirm: GitHub offers it on public
    repositories)**: `SECURITY.md` sends readers there.
11. *Publish release*. Open the repository in a private window and follow the download link of the README.

## What a failure of each script means

| Script | Failure | Meaning |
|---|---|---|
| `set_version.py --check` | two version numbers differ, or the changelog's first entry is not the version | run `set_version.py X.Y.Z` |
| `gen_notices.py --check` | a shipped package has no license text, or a required notice (MPL-2.0, Unicode, CDLA, OFL) is missing | add the text to `scripts/notices_extra/` after reading the package's license |
| `dist.py` | a dirty tree, a non-empty `--out`, a size over its gate (20 MB archive, 25 MB installer), the builder's home folder or user name found in a file or an archive member (I59), a secret found by check 9 (c) on the finished `dist/`, an executable that imports a DLL outside `WINDOWS_DLLS`, an MSIX over 25 MB | fix the cause; `dist.py` deletes nothing; a path finding prints the file and a count, never the text |
| `smoke_dist.py` | wrong layout, wrong version, a secret-looking sentinel in output, a live non-loopback connection, a host or address other than loopback in the web view's net log, an installed WhosMailing found before `--installer` (refused, nothing changed) | do not publish |

## The build folder and the path rule

`dist.py` builds into `target/dist-build/` (not `target/release/`) with `--remap-path-prefix` for the home folder, the cargo
home, the toolchain and the repository, `/PDBALTPATH:%_PDB%` for the PE header and `/d1trimfile` (or `-ffile-prefix-map`)
for C code, all computed at run time and passed through `CARGO_ENCODED_RUSTFLAGS`, `CFLAGS` and `AWS_LC_SYS_CFLAGS`, so a
developer's own builds are not rebuilt by them. The first release build there compiles every dependency again. After the
build `dist.py` searches every file and archive member for the home folder and the user name (UTF-8 and UTF-16, both
slashes) and fails if one is found. The installer's compressed payload is not read, but the executable that goes into it is.

## Net log and installer notes for the person who runs the smoke test

- Two runs of 150 s of the fixed app showed only `tauri.localhost` and `ipc.localhost` in the web view's net log.
- Chromium's IPv6 reachability probe connects a UDP socket to a public address and sends no packet. The net log shows it as
  one socket under two sources (`UDP_SOCKET` and `UDP_CLIENT_SOCKET`, tied by `source_dependency`), with a `UDP_CONNECT` and
  a `SOCKET_CONNECT` that both carry the address (and usually a failed `net_error`). It is reported as a note, never excused
  by its address, and only when the source type is one of those two and neither that source nor a linked one sent a byte.
  A TCP socket, an unnamed source type, missing log constants, or any byte sent on the source or a linked one, fails.
- `--installer` needs WhosMailing not to be installed for this user. Its ticked-box round is skipped, and says so, when the
  web view profile folders of the real profile already exist (a developer machine that ran the app).

## What the path scan covers, and what it does not

The needles are the home folder and the user name as Python and Windows spell them (including the 8.3 short name computed
with `GetShortPathNameW`), both slashes, percent-encoded, in upper, lower and title case (a non-ASCII name too), UTF-8 and
UTF-16LE; a bare name at the end of a path counts only after a `Users` or `home` folder. Not covered: Unicode
normalisation forms of a non-ASCII name, a path split by the compiler, and the installer's compressed payload, which only
`smoke_dist.py --installer` reads, on the installed files. With an installer, `dist.py` runs ONE `tauri build --bundles nsis` (`deb`, `dmg` elsewhere) and makes the zip from the executable
it leaves; with `--no-installer` it runs `tauri build --no-bundle`. A second build of the shell is never made: the bundler would
relink it (other PE timestamp and PDB id). The installer's seven text files are staged before that build, since they need
no executable. After the build `dist.py` proves that the executables inside the archive equal the build folder's files (only
Tauri's bundle type, `__TAURI_BUNDLE_TYPE_VAR_UNK` against `..._NSS`, may differ, and is a note), and scans the build folder's
copies, which are the ones the installer carries. `--no-build` builds no installer. Everything is written in `<out>.partial`
and renamed to `<out>` only when every check passed; a failed run leaves the `.partial` folder (remove it by hand) and no
finished-looking `dist/`.
