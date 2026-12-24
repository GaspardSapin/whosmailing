# whosmailing-headers

Pure, wasm-compatible header parsing for WhosMailing (spec: `docs/specs/01-core-model.md` (working notes, not published) §4).

## Role

Turns raw `From`, `To` and `Date` header values into normalized addresses, hosts and registrable
domains (Public Suffix List via `psl`, compiled in), with a salvage path for broken fields.
Wraps `mail-parser` (`full_encoding`) for RFC 2047 encoded words and legacy charsets. Never panics
on malformed input.

## Public API

| Item | Purpose |
|---|---|
| `Address { name, local, domain }` | normalized mailbox, `domain` in canonical ASCII; `addr()` → `local@domain`, `registrable()` → PSL domain |
| `HeaderFields<'a> { from, to, date }` | field values borrowed from a header block |
| `split_header_block(&[u8]) -> HeaderFields` | split a `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` block |
| `parse_address_list(&[u8]) -> Vec<Address>` | all mailboxes, groups flattened, document order |
| `first_address(&[u8]) -> Option<Address>` | first mailbox with a non-empty local part (stops early) |
| `registrable_domain(&str) -> &str` | PSL registrable domain, subslice of the input, host as fallback |
| `parse_date(&[u8]) -> Option<i64>` | `Date` value → Unix seconds (UTC) |
| `canonical_host(&str) -> Option<String>` | UTS 46 canonical host: lowercase ASCII (Punycode); `None` for invalid IDNA, an unsafe character, a non-LDH ASCII byte or a bracketed host that is not an IP literal; valid IP literals verbatim, and the fixed IPv6 host `[ipv6]` as is |
| `IPV6_LITERAL_HOST: &str` | `"[ipv6]"`: the host of every address written with a bare IPv6 literal (`local@[IPv6:...]`); the exact literal is not kept (round 9, spec 01 section 4) |
| `display_host(&str) -> Cow<str>` | Unicode form of a host for display (`xn--bcher-kva.de` → `bücher.de`); other hosts unchanged |
| `is_suspicious_host(&str) -> bool` | mixed-script or look-alike host (UTS 39), Unicode or Punycode spelling |
| `name_impersonates_address(name, local, domain) -> bool` | the display name holds an address other than the real one |
| `Address::display_domain()`, `display_registrable()`, `is_suspicious()`, `name_impersonates_address()` | the same helpers on a parsed address (computed on demand: `Address` keeps its three fields) |
| `is_invisible_or_control(char) -> bool` | the shared "control or invisible" class, all of General_Category=Cf included |
| `MAX_HEADER_BYTES` (64 KiB), `MAX_ADDRESSES` (1,024) | input caps, see "Input caps" below |

## Behaviour notes

- Header-block values are trimmed of surrounding whitespace and the final line break; inner folding
  (`\r\n` + WSP) is kept for `mail-parser` to unfold.
- Display names that still contain encoded words after `mail-parser` (encoded words inside quotes)
  are decoded a second time with `mail-parser`'s unstructured-text parser.
- **Sanitization of untrusted text** (SECURITY.md G2/G3):
  - An address whose local part or host contains a C0 control (ESC, BEL, NUL...), DEL, a C1 control
    (U+0080..U+009F), a bidi control or a zero-width / invisible character is **invalid**: it is not
    returned by `parse_address_list` / `first_address` (mail-parser path and salvage path alike). It
    is dropped, not repaired.
  - Display names: bidi controls (U+061C, U+200E, U+200F, U+202A..U+202E, U+2066..U+2069),
    **every General_Category=Cf (format) character** (170 code points, see the Cf table below) and the
    other zero-width / invisible characters (U+034F, U+115F/U+1160, U+17B4/U+17B5, U+180B..U+180F,
    U+3164, U+FFA0, tag characters U+E0000..U+E007F, reserved default-ignorables U+FFF0..U+FFF8 and
    U+E0080..U+E0FFF without the variation selectors) are
    **removed** (not replaced by a space: `Pay<ZWSP>Pal` becomes `PayPal`). Variation selectors
    (U+FE00..U+FE0F, U+E0100..U+E01EF) are kept so emoji render. Unicode spaces (U+00A0, U+2000..U+200A,
    U+2028/U+2029, U+202F, U+205F, U+3000, ...) and other control characters in names are treated as
    whitespace (collapsed to one regular space). Removal runs before quote stripping, truncation and the
    name-equals-address check.
  - The address rule also rejects variation selectors and every non-ASCII space (U+00A0, ...), and
    the invisible set above (U+2028/U+2029, U+2061..U+2064, U+206A..U+206F, tag characters, ...).
  - Hosts use the same character classes, then UTS 46 (`domain::normalize_host` = `canonical_host`, `None` when rejected).
  - **Cf table (SECURITY.md G21):** `src/cf_table.rs` is generated from Unicode 16.0.0
    `UnicodeData.txt` by `tools/gen_cf_table.py` (see [`tools/`](tools/README.md)); the Cf set is
    identical in Unicode 17 and 18. `is_format` is a binary search over its 21 sorted ranges after an
    ASCII / below-U+00AD fast path. It adds U+0600..U+0605, U+06DD, U+070F, U+0890/U+0891, U+08E2,
    U+110BD, U+110CD, U+13430..U+1343F and the rest of Cf to the old hand-written set, so
    `a@x\u{0600}.com` is now rejected.
  - **Shared classifier (SECURITY.md G16):** `whosmailing_headers::is_invisible_or_control(char)` (also
    `whosmailing_headers::sanitize::is_invisible_or_control`) is the single definition of "control or
    invisible character". The CLI and the future UI bridge must call it instead of keeping their own
    list. It excludes variation selectors and non-ASCII spaces, which are context-dependent.
  - Result: no `name`, `local` or `domain` of a returned `Address` contains a control, bidi or
    zero-width character. `registrable_domain` is a pure `&str` function and does not filter.
- `registrable_domain` ignores ASCII case for the lookup and treats `[...]` literals and hosts whose
  last label is numeric (IPv4) as their own registrable domain.
- `parse_date` rejects out-of-range fields (including `31 Feb`) and month names `mail-parser`
  accepts by hash but that are not real (`Foo`); RFC 3339 dates are accepted as a fallback.

## Input caps (SECURITY.md F4)

- `MAX_HEADER_BYTES = 64 * 1024`: a longer value is truncated, at a UTF-8 character boundary (a cut
  inside a multi-byte sequence moves back to its start; at most 3 bytes), before `mail-parser` sees
  it in `parse_address_list` / `first_address` (both go through the private `for_each_address`), and
  each value returned by `split_header_block` is capped the same way, then trimmed again. Invalid UTF-8
  is cut at the same offset. A truncated last address can therefore be a prefix of the real one
  (`x@exam`); callers that act on a list should treat a list of exactly the cap size as incomplete.
- `MAX_ADDRESSES = 1024`: `for_each_address` stops after that many returned addresses (rejected
  addresses do not count). One 3.2 MB `To:` header now yields at most 1,024 `Address` values.
- Both constants are `pub` and re-exported at the crate root.

## Spoofing helpers (SECURITY.md G3)

- **`canonical_host`** (`domain.rs`) runs UTS 46 through the `idna` crate (`Uts46::to_ascii`:
  non-transitional processing, hyphens and DNS length not checked, so `-x.example.com` stays valid).
  **STD3 ASCII rules are on, with the underscore allowed** (`AsciiDenyList::new(true, ...)`, so
  `a_b.example.com` and `_dmarc.example.com` stay valid, as on the ASCII fast path): unlike the old
  `domain_to_ascii` (no deny list), the deny list is also applied to what UTS 46 *maps to*, so
  U+FF20 (`@`), U+FF0F (`/`), U+2474 (`(1)`) or U+00A8 (a space) can no longer produce punctuation
  (QA BUG-1, SECURITY.md N3). Defense in depth: after both the fast path and the IDNA path every byte of
  the result must be in `[a-z0-9._-]`, and the *decoded* form of an `xn--` label must hold no ASCII
  character outside that set either (`xn--a b-dma.com`; the deny list never sees decoded text), so
  `display_domain()` never has a space or ASCII punctuation other than `.`, `-` and `_`. Empty labels
  (leading dot, `a..b`) are invalid and give `None`; trailing dots are stripped first. The result is ASCII, so `Bücher.DE`,
  `bu\u{0308}cher.de` and `xn--bcher-kva.de` give `xn--bcher-kva.de`. ASCII hosts without an `xn--` label
  skip IDNA and are only lowercased (this keeps `headers/from_simple` flat). A malformed `xn--` label, a
  disallowed code point or a Punycode label whose decoded form holds an unsafe character (a zero-width
  joiner after a virama, which IDNA allows) gives `None`.
  **Bracketed hosts (QA BUG-2):** `[...]` is accepted only as `[` IPv4 `]` or `[IPv6:` IPv6 `]` (tag
  matched case-insensitively, content parsed by `std::net`) and is then kept **verbatim**; any other
  bracketed text drops the address. Casing decision: no case folding of valid literals (RFC 5321 treats
  the tag and the hex digits as case-insensitive, but `idna_cases::i02` and `qa_idna::l05` pin
  `[IPv6:2001:DB8::1]` unchanged), so two spellings of one IPv6 literal do not group at this level.
  Address parsing is different: `parse_address_list` and `first_address` give every address written
  with a bare `local@[IPv6:...]` the one fixed host `[ipv6]` (`IPV6_LITERAL_HOST`, which `canonical_host`
  accepts as is, so such an address parses back to itself), so every IPv6 sender groups under one host (a literal that only exists after decoding included; the 320-byte cap counts `local@[ipv6]`; a rewritten value drops a mailbox whose local part holds sentinel text; a sender who writes `[ipv6]` only relabels their own address).
- **`is_suspicious_host`** (`spoof.rs`, `unicode-security`) judges each label of the Unicode form on its
  own and flags it when it is not **Highly Restrictive** (UTS 39: one script, or Latin with
  Han+Hiragana+Katakana / Han+Bopomofo / Han+Hangul; this also flags characters outside the General
  Security Profile such as emoji), or when it holds a **non-Latin script** character and its UTS 39
  skeleton is all ASCII (a label written entirely in look-alike letters, for example all-Cyrillic
  `аррӏе`), or when the host is invalid IDNA. A Latin-only label is never flagged by the skeleton rule
  (QA BUG-4): `cœur.fr`, `œuvre.fr`, `æble.dk` and `straße.de` are clean (UTS 39 maps `œ` to `oe`).
  A label is also flagged when it holds a **Latin (or Common) non-ASCII character whose skeleton is exactly one
  ASCII character** (R4-1): `ı`, `ɩ`, `ƒ`, `þ`, `ɣ`, `ʋ` (so `gıthub.com`, `lınkedın.com`, `paypaɩ.com`), plus `ʒ` and `ɍ`
  from a short list (their skeletons are not a single ASCII character). Two-letter (`œ`, `æ`) and non-ASCII
  (`ß`, `é`) skeletons stay clean, and so do `ø`, `ł`, `đ`; characters of another script (Cyrillic `р`, Katakana `ノ`)
  never trigger this rule, so `пример.рф` stays clean.
  **Per-TLD exemption (QA `l05`, `l06`; SECURITY.md "IDN-TLD"):** this single-letter rule (and only it) skips the national
  letters of a few ccTLDs, judged by the **last label** of the host (so `com.tr` counts as `tr`): under `tr` and `az` the
  dotless `ı` is not counted (`kırmızı.com.tr`, `ışık.tr`); under `is` `þ`/`Þ` and `ð`/`Ð` are not counted
  (`þingvellir.is`). Rationale: these are ordinary letters of Turkish, Azerbaijani and Icelandic, so every mailbox of such a
  host would otherwise get the badge. The table is `NATIVE_LETTERS` in `spoof.rs`. **Generic TLDs stay conservative**:
  `gıthub.com`, `paypaɩ.com` and `þ` under `.com` are still flagged, and so are `ı` under `.is` and `ɩ` under `.tr`. The
  trade-off is accepted: `gıthub.com.tr` is not flagged by this rule. Cyrillic/Greek mixing and whole-script look-alikes are
  judged by the other rules and stay flagged under every TLD.
  Common and Inherited characters (digits, hyphen, combining marks) do not count as non-Latin. *Why Highly Restrictive and not Moderately Restrictive:* Moderately Restrictive also allows Latin
  mixed with one other Recommended script (Arabic, Thai, Armenian, ...); no legitimate host label needs
  that, and the cost of a false positive is one badge in the UI. Both levels flag Latin+Cyrillic and
  Latin+Greek, the case that matters. Not detected: ASCII look-alikes (`paypa1.com`, `rnicrosoft.com`) and
  non-ASCII local parts.
- **`name_impersonates_address`** splits the name on whitespace, brackets and quotes, takes each token with
  a non-empty local part and a dotted host, and compares it with the real address after lowercasing and
  host canonicalization. Before that the name is folded with **NFKC** (`unicode-normalization`, a direct
  dependency; ASCII names skip it) plus U+3002 and U+FF61 as `.` and U+FE6B and U+FF20 as `@`, so
  `support＠apple.com`, `support﹫apple.com` and `support@apple。com` are caught (SECURITY.md N2). The name
  itself is never changed or rejected.
- **UI rule:** show `display_domain()` only when `is_suspicious()` is `false`; otherwise show `domain` as
  is (the browser policy). `display_host` does not judge the host.

## Canonical ASCII `Address.domain` (decided)

`Address.domain` and `registrable()` are the UTS 46 canonical ASCII (Punycode) host, so `u@Bücher.de`,
`u@BÜCHER.DE.` and `u@xn--bcher-kva.de` all group under `xn--bcher-kva.de`; `display_domain()` gives
`bücher.de` back. An address whose host is invalid IDNA is dropped like any other invalid address. This
replaced the earlier "no IDNA conversion" rule (spec 01 §4 amended); the six assertions that expected a
Unicode `domain` were updated to the canonical form (`unicode_host_kept`, `s20_non_listed_unicode_is_untouched`,
`simple_shapes`, `spec_table`, `split_address_rejects_unsafe_chars`, `normalize_host_rules`).
`registrable_domain(&str)` stays a pure function without IDNA mapping.

## Known gaps

- `registrable_domain` is a pure `&str` function and does no IDNA mapping; give it a canonical host
  (`Address::registrable()` does).
- A Cyrillic `аpple.com` has its own registrable domain (`xn--pple-43d.com`); it is only **flagged**
  (`Address::is_suspicious`), never merged with or rejected in favour of `apple.com`.
- A legitimate zero-width non-joiner (U+200C, used in Persian) in a local part or host makes the
  address invalid under this policy (it is Cf).
- A name that merely contains a different *domain* (no `@`) is not flagged.

## Features

| Feature | Default | Effect |
|---|---|---|
| `serde` | no | `Serialize`/`Deserialize` on `Address` |

## Contents

| Path | Contents |
|---|---|
| [`src/`](src/README.md) | `lib.rs` (public types), `address.rs`, `salvage.rs`, `domain.rs`, `sanitize.rs`, `cf_table.rs` (generated), `spoof.rs`, `block.rs`, `date.rs` |
| [`tools/`](tools/README.md) | `gen_cf_table.py`: dev-only generator of `src/cf_table.rs` |
| [`tests/`](tests/README.md) | `tricky_cases.rs` (QA table §4), `domain_cases.rs`, `block_cases.rs`, `no_panic.rs` (proptest), `sanitize_cases.rs` (control / bidi / zero-width / Cf policy), `idna_cases.rs` (UTS 46, mixed-script, impersonation), `qa/` (one test binary `--test qa`: modules `qa_regress` (sanitization fixed point and G16 regression), `qa_idna`, `qa_round4`..`qa_round9` (adversarial suites per round)), `ipv6_oracle.rs` (differential oracle of the bare IPv6 literal rule), `linear_cases.rs` (linear time on hostile 64 KiB values), `proptest-regressions/` — owned by QA, 8 test files and the `qa/` folder (8 modules) |
| [`benches/`](benches/README.md) | `parse.rs` (Criterion, `harness = false`) |

## How to test

```sh
cargo test -p whosmailing-headers
cargo test -p whosmailing-headers --features serde
cargo clippy -p whosmailing-headers --all-targets -- -D warnings
cargo build -p whosmailing-headers --target wasm32-unknown-unknown --no-default-features
cargo bench -p whosmailing-headers
```
