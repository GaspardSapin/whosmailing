# scripts/msix

## Purpose
The inputs of `scripts/msix.py`, which builds the unsigned MSIX of the Microsoft Store channel
(`docs/specs/10-public-release.md` D2 to D7, D10, D11) and the probe package of D6. Nothing here installs, registers, signs
or uploads a package.

## Contents
| File | Purpose |
|---|---|
| `AppxManifest.xml.in` | the closed manifest (I80): `internetClient` and `runFullTrust` only, Windows 11 (`Windows.Desktop`, 10.0.22000.0), no alias, extension, startup task or update element |
| `assets.txt` | the closed list of visual assets and their sizes; each is scaled from `app/src-tauri/icons/icon.png` |
| `store-package` | the marker (one LF line) that only `msix.py` puts in a package and that the shell embeds (`app/src-tauri/src/channel.rs`): the packaged app then uses `WhosMailingStore` folders and the keyring service `WhosMailing.Store`; the zip and the installer never hold it |
| `priconfig.xml` | the `makepri.exe` configuration: one `resources.pri` over `Assets/` only |

## Entry points
```sh
python scripts/msix.py --dist dist --out target/msix-trial --layout target/msix-trial/layout   # from an existing portable zip
python scripts/msix.py --probe --out target/msix-trial/probe     # release build of examples/msix_probe.rs, then the probe package
python scripts/msix.py --version-map 1.0.0                       # 1.0.0.0
python scripts/smoke_dist.py --layout target/msix-trial/layout   # 180 s network proof of the layout's executable
```
`dist.py` calls the same code when `makeappx.exe` is there. An existing `.msix` is never overwritten. An archive whose
app executable does not hold the marker's line and `WhosMailingStore` (built before the Store variant) is refused, and so
is a package over 25 MB; a package takes its name only after every check. `msix.py` checks the archive against the
`SHA256SUMS` next to it, says so when there is none, and requires it with a real identity. `--layout` of `smoke_dist.py`
runs the Store variant with every user folder moved into a temporary one (without `WEBVIEW2_USER_DATA_FOLDER`, which the
Store version refuses).

## Environment
| Variable | Meaning |
|---|---|
| `WHOSMAILING_MSIX_IDENTITY_NAME`, `WHOSMAILING_MSIX_PUBLISHER`, `WHOSMAILING_MSIX_PUBLISHER_DISPLAY` | the Partner Center identity: all three or none. None gives `*-unreserved.msix`, never listed in `SHA256SUMS`. A real identity with a 0.x version is refused (exit 2) |
| `WHOSMAILING_MAKEAPPX` | path of `makeappx.exe`; default the newest `x64` one of the Windows Kits. `makepri.exe` is taken beside it |

Version: product `X.Y.Z` is package `X.Y.Z.0`. Manifest languages: the codes of `app/src-tauri/locale/`, English first
(nothing to edit for a new language).

## Probe (run by the user in Windows Sandbox only)
`msix_probe.exe seed` (before registering), then `Add-AppxPackage -Register layout\AppxManifest.xml` with Developer Mode on
**inside the Sandbox**, start "WhosMailing probe" from the Start menu, then `msix_probe.exe` copy outside the package with
`check` after uninstalling, and `clean`. The report is `%USERPROFILE%\msix-probe-report.txt`.

## Facts from Microsoft's documentation (read 2026-12-23)
| Fact | Page under `https://learn.microsoft.com/en-us/` |
|---|---|
| The fourth version part is reserved for the Store and left 0; the first cannot be 0; the others 0 to 65535 | `windows/apps/publish/publish-your-app/msix/app-package-requirements` |
| A Store submission needs no trusted signature; the Store re-signs | same page |
| `Identity` requires `Name`, `Publisher`, `Version` | `uwp/schemas/appxpackage/uapmanifestschema/element-identity` |
| Since Windows 10 1903, **new** files under AppData go to the package's private location; **existing** files are modified in place | `windows/msix/desktop/desktop-to-uwp-behind-the-scenes` |
| Writes under HKCU are copied to a private location | same page |
| A full-trust package declares the restricted `runFullTrust` | `windows/msix/desktop/desktop-to-uwp-manual-conversion` |
| Scaled and target-size logo variants need a `resources.pri` made by `makepri.exe` | same page, `windows/apps/design/style/iconography/app-icon-construction` |
| `Add-AppxPackage -Register AppxManifest.xml` deploys a loose layout | `windows/msix/desktop/desktop-to-uwp-manual-conversion` |

Observed here: `makeappx.exe` 10.0.26100 packs version 0.11.0.0 without complaint (the first-part rule is the Store's).

**Unverified**: everything that needs an installed package (virtualization of this app's files, Credential Manager, loopback,
browser, native window, uninstall), acceptance by Partner Center and the Windows App Certification Kit, the bare language tags
`en` and `fr` at certification (both are in the documented supported list), how the logos look in the Start menu and taskbar.

## Dependencies
Python 3 standard library; `makeappx.exe` and `makepri.exe` of the Windows SDK at build time.

## Tests / usage
`python -m unittest discover scripts/tests` (`release/test_msix.py`: no SDK tool is run).
