# `app/src-tauri/icons`

## Purpose
The icon set of the desktop shell: `bundle.icon` of `../tauri.conf.json` (installer, executable, shortcuts) and the
window icon (`icon.png`). Everything is generated from one hand-written vector source, `whosmailing-mark.svg`.

## Contents
| File | Contents |
|---|---|
| `whosmailing-mark.svg` | The source (spec `docs/specs/08-polish-packaging.md` A7, P2): an envelope whose body is a treemap, five rounded tiles on a 1024 unit square, transparent background, fills only from the palette of `crates/model/src/color.rs`. No gradient, text, image or filter |
| `32x32.png`, `128x128.png`, `128x128@2x.png` (256 px), `icon.png` (512 px) | RGBA PNGs |
| `icon.ico` | Windows icon: 16, 24, 32, 48, 64 and 256 px |
| `icon.icns` | macOS icon |

## Regenerate
From the repository root, with the Tauri CLI already in `app/node_modules` (no download):
`npm run tauri --prefix app -- icon app/src-tauri/icons/whosmailing-mark.svg -o <scratch folder>`, then copy the six files
above and nothing else (the command also writes Android, iOS and Store logo files that the product does not use).

## Dependencies
None at run time.

## Tests / usage
`python -m unittest discover scripts/tests` (`test_icon_palette.py`): the palette and forbidden elements of the SVG,
and that every file named in `bundle.icon` exists with the size its name says. `cargo build -p whosmailing-app` fails on
Windows when `icon.ico` is missing or invalid.
