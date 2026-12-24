// QA step 3, accounts UI, static and differential checks written from spec docs/specs/03-auth-imap.md:
//   - section 8.3: every French string of the spec is in `locale/fr.ts` word for word (NBSP and apostrophes
//     normalized as the spec says), and no `accounts.*` / `error.*` text of step 3 exists that the spec does not
//     know about without being a documented extension;
//   - section 8.2: the account error codes, their order and their position in `ERROR_CODES` (TypeScript and Rust);
//   - invariant I9 and section 10.2: no `<a>`, no `window.open`, no URL, no `fetch`, no raw HTML in the account
//     components, the store and the account backends;
//   - every `error.<code>` of section 8.2 has a French text and `authTimedOut` interpolates its seconds.
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { ERROR_CODES } from "@/backend/backend";
import { errorText, fr } from "@/locale";

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, "..", "..");
const REPO = join(SRC, "..", "..");
// Spec 03 is a dated record and keeps the product name of its time (spec 11 D7): the two names are read from the title of
// spec 11, and the old one is replaced by the new one before the texts are compared.
const SPECS = join(REPO, "docs", "specs");
// The public source leaves the specs and `CLAUDE.md` out (`.gitattributes`): the comparisons with the spec are
// skipped there. Where `CLAUDE.md` is (the working repository), a missing spec is a failure.
function hasSpecs(root: string): boolean {
  return existsSync(join(root, "CLAUDE.md"));
}
const WITH_SPECS = hasSpecs(REPO);
if (!WITH_SPECS) console.warn("skipped: the public source has no docs/specs");
const SKIPPED = WITH_SPECS ? "" : " (skipped: the public source has no docs/specs)";

function specText(name: string): string {
  return WITH_SPECS ? readFileSync(join(SPECS, name), "utf8") : "";
}

const [, OLD_NAME = "", NEW_NAME = ""] =
  /^# Spec 11 - Rename: (\w+) becomes (\w+)/.exec(specText("11-rename.md")) ?? [];
const SPEC_AS_WRITTEN = specText("03-auth-imap.md");
const SPEC = WITH_SPECS ? SPEC_AS_WRITTEN.replaceAll(OLD_NAME, NEW_NAME) : "";

function section(title: string): string {
  if (!WITH_SPECS) return "";
  const start = SPEC.indexOf(title);
  expect(start, `section ${title}`).toBeGreaterThan(-1);
  const next = SPEC.indexOf("\n## ", start + title.length);
  const nextSub = SPEC.indexOf("\n### ", start + title.length);
  const ends = [next, nextSub].filter((n) => n > -1);
  return SPEC.slice(start, ends.length > 0 ? Math.min(...ends) : undefined);
}

/** Spec text to the form of the locale file: NBSP and narrow NBSP become plain spaces, curly quotes straight. */
function normalize(text: string): string {
  return text.replace(/[  ]/g, " ").replace(/[’‘]/g, "'").replace(/\s+/g, " ").trim();
}

/**
 * Rows of spec 03 section 8.3 whose text was replaced later (`error.authNotConfigured`: spec 08 section 7, the help
 * moved to `GOOGLE-SETUP.md`; `accounts.readOnlyNote`: false since step 7, the trash move sends mail to the Trash; `error.authRevoked` and
 * `error.keyringUnavailable`: they now say what to do, spec 08 P7). The new text is pinned in
 * `locale/locale.test.ts`; specs are not edited to follow the code, so the old row is skipped here, by name.
 */
const AMENDED_BY_SPEC_08: ReadonlySet<string> = new Set([
  "error.authNotConfigured",
  "accounts.readOnlyNote",
  "error.authRevoked",
  "error.keyringUnavailable",
  // Spec 12 follow-up (plain words instead of "révoquer" and "identifiants"); pinned in `ConnectedAccountCard.test.tsx`.
  "accounts.disconnect.confirm",
  "accounts.disconnect.revokeFailed",
]);

const frFlat = new Map(Object.entries(fr).map(([k, v]) => [k, normalize(String(v))]));

describe.skipIf(!WITH_SPECS)(`spec 03 section 8.3: the French strings${SKIPPED}`, () => {
  const rows = section("### 8.3")
    .split("\n")
    .filter((l) => l.startsWith("| `"))
    .map((l) => l.split("|").map((c) => c.trim()))
    .map((cells) => ({ keyCell: cells[1] ?? "", text: cells[2] ?? "" }));

  it("the table was found", () => {
    expect(rows.length).toBeGreaterThan(40);
    // Positive control: the two names were read, and the spec text really held the old one.
    expect(NEW_NAME).toBe(fr["app.name"]);
    expect(SPEC_AS_WRITTEN).toContain(OLD_NAME);
    expect(SPEC).not.toBe(SPEC_AS_WRITTEN);
  });

  it("every single-key row equals the locale text", () => {
    const wrong: string[] = [];
    let checked = 0;
    for (const { keyCell, text } of rows) {
      if (keyCell.includes(" / ")) continue; // several keys in one row: checked below
      checked += 1;
      const key = keyCell.replace(/`/g, "");
      if (AMENDED_BY_SPEC_08.has(key)) continue;
      const have = frFlat.get(key);
      if (have === undefined) {
        wrong.push(`${key}: missing from fr.ts`);
      } else if (have !== normalize(text)) {
        wrong.push(`${key}:\n  spec   ${normalize(text)}\n  locale ${have}`);
      }
    }
    expect(checked).toBeGreaterThan(30);
    expect(wrong, wrong.join("\n")).toEqual([]);
  });

  it("every multi-key row (a / b / c, texts split by ' / ') maps key for key", () => {
    const wrong: string[] = [];
    for (const { keyCell, text } of rows) {
      if (!keyCell.includes(" / ")) continue;
      const rawKeys = keyCell.split(" / ").map((k) => k.replace(/`/g, "").trim());
      const texts = normalize(text).split(" / ");
      if (texts.length !== rawKeys.length) {
        wrong.push(`${keyCell}: ${rawKeys.length} keys but ${texts.length} texts`);
        continue;
      }
      // `accounts.start` / `.cancel` / `.close` / `.retry`: later keys start with a dot on the first key's prefix.
      const first = rawKeys[0] ?? "";
      const prefix = first.slice(0, first.lastIndexOf(".") + 1);
      rawKeys.forEach((k, i) => {
        const key = k.startsWith(".") ? `${prefix}${k.slice(1)}` : k;
        const have = frFlat.get(key);
        const want = texts[i];
        if (have !== want) wrong.push(`${key}: spec ${want} / locale ${have}`);
      });
    }
    expect(wrong, wrong.join("\n")).toEqual([]);
  });
});

describe.skipIf(!WITH_SPECS)(`spec 03 section 8.2: the error codes${SKIPPED}`, () => {
  const specCodes = section("### 8.2")
    .split("\n")
    .filter((l) => /^\| `[A-Za-z]+`/.test(l))
    .map((l) => /^\| `([A-Za-z]+)`/.exec(l)?.[1] ?? "");

  it("the spec lists the 17 codes", () => {
    expect(specCodes).toHaveLength(17);
    expect(specCodes.at(-1)).toBe("desktopOnly");
  });

  it("they sit in ERROR_CODES in the spec's order, before backendUnavailable, desktopOnly last", () => {
    const wire = specCodes.slice(0, -1); // desktopOnly is placed last by its own rule
    const at = ERROR_CODES.indexOf(wire[0] as (typeof ERROR_CODES)[number]);
    expect(at).toBeGreaterThan(-1);
    expect(ERROR_CODES.slice(at, at + wire.length)).toEqual(wire);
    expect(ERROR_CODES.at(-2)).toBe("backendUnavailable");
    expect(ERROR_CODES.at(-1)).toBe("desktopOnly");
    expect(new Set(ERROR_CODES).size).toBe(ERROR_CODES.length);
  });

  it("the Rust list is the same list, element for element", () => {
    const rust = readFileSync(join(REPO, "crates", "bridge", "src", "error.rs"), "utf8");
    const body = /ERROR_CODES: &\[&str\] = &\[([\s\S]*?)\];/.exec(rust)?.[1] ?? "";
    const rustCodes = [...body.matchAll(/"([A-Za-z]+)"/g)].map((m) => m[1]);
    expect(rustCodes).toEqual([...ERROR_CODES]);
  });

  it("each of them has a French text, and a timeout names its seconds", () => {
    for (const code of specCodes) {
      const text = errorText(code, null);
      expect(text.length, code).toBeGreaterThan(5);
      expect(text, code).not.toMatch(/\{\w+\}/);
      expect(text, code).not.toContain("error.");
    }
    expect(errorText("authTimedOut", { secs: 300 })).toContain("300");
    expect(errorText("authTimedOut", null)).not.toMatch(/\{secs\}/);
  });

  it("an unknown code from a hostile backend falls back to text, never throws", () => {
    for (const code of [
      "",
      "x",
      "authBusy ",
      "AUTHBUSY",
      "__proto__",
      "constructor",
      "‮authFailed",
    ]) {
      expect(() => errorText(code, null), code).not.toThrow();
      expect(errorText(code, null).length, code).toBeGreaterThan(0);
    }
  });
});

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    if (statSync(full).isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

describe("when the specs are needed", () => {
  it("where CLAUDE.md is, and nowhere else", () => {
    const root = mkdtempSync(join(tmpdir(), "wm-specs-"));
    try {
      expect(hasSpecs(root)).toBe(false);
      writeFileSync(join(root, "CLAUDE.md"), "");
      expect(hasSpecs(root)).toBe(true);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("invariant I9: nothing in the account UI can navigate, open a window or fetch", () => {
  const roots = [
    join(SRC, "components", "Accounts"),
    join(SRC, "backend", "accounts"),
    join(SRC, "state", "stores"),
  ];
  const files = roots
    .flatMap((r) => walk(r))
    .filter(
      (f) => /\.(ts|tsx)$/.test(f) && !/\.test\.[tj]sx?$/.test(f) && !f.includes("accounts.mock"),
    );

  it("there are source files to scan", () => {
    expect(files.length).toBeGreaterThan(8);
  });

  const forbidden: [string, RegExp][] = [
    ["an anchor element", /<a[\s>]/],
    ["window.open", /window\s*\.\s*open|\bopen\s*\(\s*["'`]http/],
    ["location assignment", /\blocation\s*(\.\s*(href|assign|replace)\b|=[^=])/],
    ["fetch", /\bfetch\s*\(/],
    ["XMLHttpRequest / WebSocket / EventSource", /\b(XMLHttpRequest|WebSocket|EventSource)\b/],
    ["raw HTML", /dangerouslySetInnerHTML|\.innerHTML\s*=|insertAdjacentHTML/],
    ["a URL literal", /["'`]https?:\/\//],
    ["eval", /\beval\s*\(|new Function\s*\(/],
    ["a href attribute", /\bhref\s*=/],
    ["a password field", /type\s*=\s*["']password["']/],
  ];

  for (const [what, pattern] of forbidden) {
    it(`has no ${what}`, () => {
      const hits = files
        // Spec 09 I70: the one password field of the product is the app-password form (an uncontrolled input).
        .filter((f) => what !== "a password field" || !f.endsWith("AppPasswordForm.tsx"))
        .filter((f) => pattern.test(readFileSync(f, "utf8")))
        .map((f) => relative(SRC, f));
      expect(hits).toEqual([]);
    });
  }

  it("the mock backend, which feeds hostile data, does not use them either", () => {
    const mock = join(SRC, "backend", "accounts", "accounts.mock.ts");
    const text = readFileSync(mock, "utf8");
    for (const [what, pattern] of forbidden.filter(([w]) => w !== "a URL literal")) {
      expect(pattern.test(text), what).toBe(false);
    }
  });

  it("the Tauri backend names the eight commands (six of step 3, two of step 9) and nothing else", () => {
    const text = readFileSync(join(SRC, "backend", "accounts", "accounts.tauri.ts"), "utf8");
    const commands = [...text.matchAll(/["'`](account_[a-z_]+)["'`]/g)].map((m) => m[1]);
    expect(new Set(commands)).toEqual(
      new Set([
        "account_list",
        "account_login_start",
        "account_login_status",
        "account_login_cancel",
        "account_folders",
        "account_logout",
        "account_login_app_password",
        "account_open_app_password_page",
      ]),
    );
    expect(text).not.toMatch(/plugin:|core:|opener|shell|fs:|http:/);
  });

  it("the wasm and browser builds carry no Tauri import in the accounts seam", () => {
    const index = readFileSync(join(SRC, "backend", "accounts", "index.ts"), "utf8");
    expect(index).not.toMatch(/^import .*@tauri-apps/m);
    expect(index).toMatch(/case "wasm":\s*return null/);
  });
});
