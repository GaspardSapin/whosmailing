// Static guard of spec docs/specs/09-app-password.md I63 and I70: the identifier `password` (the word, as an
// identifier, an attribute value or an argument) appears only in the files that must carry it: the one form, the
// accounts store that hands the value on, and the three accounts backends. No other module may name it, so a
// store, a toast, an error boundary or a log line cannot reach it by accident. Comments and the dictionary
// files of the registry's languages (which say "mot de passe" and "password" in their texts) are not scanned.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { LANGUAGE_CODES } from "@/locale/registry";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const ALLOWED = new Set([
  "components/Accounts/AppPassword/AppPasswordForm.tsx",
  "state/stores/accounts.ts",
  "backend/accounts/index.ts",
  "backend/accounts/accounts.tauri.ts",
  "backend/accounts/accounts.mock.ts",
]);

function walk(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "generated" || entry.name === "node_modules" || entry.name === "test")
        continue;
      walk(full, out);
    } else if (/\.(ts|tsx)$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

/** The code of a file without `//` lines and the lines inside block comments. */
function codeOf(text: string): string {
  let inBlock = false;
  return text
    .split("\n")
    .filter((line) => {
      const trimmed = line.trim();
      if (inBlock) {
        if (trimmed.includes("*/")) inBlock = false;
        return false;
      }
      if (trimmed.startsWith("/*")) {
        if (!trimmed.includes("*/")) inBlock = true;
        return false;
      }
      return !trimmed.startsWith("//") && !trimmed.startsWith("*");
    })
    .join("\n");
}

/** The dictionary files, one per language of the registry (`locale/<code>.ts`): their texts say the word. */
const DICTIONARIES = new Set(LANGUAGE_CODES.map((code) => `locale/${code}.ts`));

/** The files, given as `[path under src, content]`, that name `password` and may not. */
function offenders(files: readonly (readonly [string, string])[]): string[] {
  return files
    .filter(([, text]) => /\bpassword\b/i.test(codeOf(text)))
    .map(([file]) => file)
    .filter((file) => !ALLOWED.has(file) && !DICTIONARIES.has(file));
}

describe("the identifier `password`", () => {
  it("is named only by the form, the accounts store and the accounts backends", () => {
    const files = walk(SRC).map(
      (file) => [relative(SRC, file).split("\\").join("/"), readFileSync(file, "utf8")] as const,
    );
    expect(offenders(files)).toEqual([]);
  });

  it("catches a use planted outside the dictionaries, the rest of locale/ included", () => {
    const planted = "export const leak = (password: string): string => password;";
    expect(offenders([["locale/index.ts", planted]])).toEqual(["locale/index.ts"]);
    expect(offenders([["locale/registry.ts", planted]])).toEqual(["locale/registry.ts"]);
    for (const code of LANGUAGE_CODES) {
      expect(offenders([[`locale/${code}.ts`, planted]])).toEqual([]);
    }
  });

  it("is named by each allowed file that really needs it (the list does not drift)", () => {
    for (const file of ALLOWED) {
      expect(/\bpassword\b/i.test(codeOf(readFileSync(join(SRC, file), "utf8"))), file).toBe(true);
    }
  });

  it("the store has no field for it: `password` is only the parameter of the one action that hands it on", () => {
    const text = codeOf(readFileSync(join(SRC, "state/stores/accounts.ts"), "utf8"));
    expect(text).not.toMatch(/^\s*password\??\s*:/m);
    expect(text).not.toMatch(/set\(\{[^}]*\bpassword\b/s);
    expect(text.match(/\bpassword\b/g)?.length ?? 0).toBeLessThanOrEqual(4);
  });

  it("the form logs nothing and keeps the input uncontrolled", () => {
    const text = codeOf(
      readFileSync(join(SRC, "components/Accounts/AppPassword/AppPasswordForm.tsx"), "utf8"),
    );
    expect(text).not.toMatch(/console\./);
    const input = text.slice(
      text.indexOf('type="password"') - 200,
      text.indexOf('type="password"') + 400,
    );
    expect(input).not.toMatch(/\bvalue=|defaultValue=|onChange=/);
    expect(input).toMatch(/autoComplete="off"/);
    expect(input).toMatch(/ref=\{field\}|ref=\{/);
  });
});
