# crates/headers/tools

Dev-only helpers. Nothing here is part of the build or the published crate.

| File | Contents |
|---|---|
| `gen_cf_table.py` | Generates `../src/cf_table.rs` (every General_Category=Cf code point as sorted inclusive ranges) from a `UnicodeData.txt`. |

Regenerate (Python 3, standard library only):

```sh
# Download ONLY from unicode.org, into a scratch directory outside the repository:
curl -fsSL -o /path/to/scratch/UnicodeData.txt https://www.unicode.org/Public/16.0.0/ucd/UnicodeData.txt
python -I tools/gen_cf_table.py /path/to/scratch/UnicodeData.txt 16.0.0 > src/cf_table.rs
```

Commit the generated table, never the data file. The header of the table records the Unicode version and
the SHA-256 of the input (16.0.0: `ff58e5823bd0...b48f`, 2 175 362 bytes). The Cf set is identical in
Unicode 17.0.0 and 18.0.0 (checked), so the table does not need a refresh for them; for a later version
re-run the script and read the diff. `src/sanitize.rs` has unit tests for the table (sorted, disjoint,
every code point inside the class).

Back to the [crate README](../README.md).
