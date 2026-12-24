# site/assets/screens

## Purpose
Screenshots of **demonstration data only** (spec 10 D12, I92), taken by the user from the demo (`make dev` or
`make run`). Never a real mailbox, even blurred. None exists yet; the pages are complete without them.

## Contents
`MANIFEST.json`: three slots (`treemap`, `addAccount`, `trashConfirm`). To fill one, put the image here and name it per
language, for example `"files": {"en": "treemap-en.png", "fr": "treemap-fr.png"}`. The alt text of each slot is the key
`screens.<id>.alt` of `site/locale/`. Every image in this folder must be listed.

## Entry points
`scripts/public/build_site.py`.

## Dependencies
None.

## Tests
`python scripts/public/check_site.py`.
