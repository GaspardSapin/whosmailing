# site/templates

## Purpose
The structure of each page (`<page>.html`, the body only; `scripts/public/build_site.py` adds the head, header and footer).

## Contents
One file per name of `PAGES` in `scripts/public/build_site.py`. `{{key}}` is a text of `../locale/`, `{{@name}}` a fragment
built by the script (downloads, Store button, example picture, destinations, screenshots).

## Entry points
`scripts/public/build_site.py`.

## Dependencies
`../locale/`.

## Tests
`python scripts/public/check_site.py`.
