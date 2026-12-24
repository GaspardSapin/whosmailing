// QA step 8, the French strings of the step (spec docs/specs/08-polish-packaging.md P2, P3, P7, D5, D10): every
// visible string of the new components comes from the locale file, the files the text names are the files the release
// ships, and the typography is the project's. QA-S8-2 is a defect found here and since fixed; no test is skipped.
import { LANGUAGE_CODES } from "@/locale/registry";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { fr, type LocaleKey } from "@/locale";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const REPO = join(SRC, "..", "..");
const read = (rel: string): string => readFileSync(join(SRC, rel), "utf-8");

const STEP8_PREFIXES = ["welcome.", "oauthHelp.", "about."];
const STEP8_KEYS = (Object.keys(fr) as LocaleKey[]).filter(
  (k) =>
    STEP8_PREFIXES.some((p) => k.startsWith(p)) ||
    k === "trash.disabled.platform" ||
    k === "error.trashRefused.unsupportedPlatform",
);

function componentFiles(): string[] {
  return ["components/Welcome", "components/About"].flatMap((dir) =>
    readdirSync(join(SRC, dir))
      .filter((f) => /\.tsx$/.test(f) && !/\.test\./.test(f))
      .map((f) => `${dir}/${f}`),
  );
}

describe("every visible string of the new components is a locale key", () => {
  it("has no JSX text node and no literal label attribute with letters outside t()", () => {
    const files = componentFiles();
    expect(files.length).toBeGreaterThanOrEqual(3);
    for (const file of files) {
      const code = read(file)
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/^\s*\/\/.*$/gm, "");
      const textNodes = [
        ...code.matchAll(/(?<!=)>([^<>{}();]*[A-Za-z\u00c0-\u024f][^<>{}();]*)</g),
      ].map((m) => m[1]?.trim());
      expect(
        textNodes.filter((x) => x && !/^[=&|?:;,.()[\]-]+$/.test(x)),
        file,
      ).toEqual([]);
      const attrs = [
        ...code.matchAll(/\b(aria-label|title|placeholder|alt)="([^"]*[A-Za-z][^"]*)"/g),
      ].map((m) => m[0]);
      expect(attrs, file).toEqual([]);
    }
  });

  it("uses only keys that exist, and every step-8 key is used by a component", () => {
    const used = new Set<string>();
    for (const file of componentFiles()) {
      for (const m of read(file).matchAll(/\bt\("([\w.]+)"/g)) used.add(m[1] ?? "");
    }
    for (const key of used) expect(key in fr, key).toBe(true);
    const everything = readdirSyncRecursive(SRC)
      .filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\./.test(f) && !f.includes("/locale/"))
      .map((f) => readFileSync(f, "utf-8"))
      .join("\n");
    for (const key of STEP8_KEYS) {
      // A key reached through a dynamic family (`error.${code}.${reason}`) is used by errorText.
      if (key.startsWith("error.")) continue;
      expect(everything.includes(`"${key}"`), `${key} is never used`).toBe(true);
    }
  });
});

function readdirSyncRecursive(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name === "generated") continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) readdirSyncRecursive(full, out);
    else out.push(full.replace(/\\/g, "/"));
  }
  return out;
}

describe("the typography of the step-8 strings", () => {
  it("has no ASCII apostrophe, no ASCII space before : ; ? !, no space inside guillemets", () => {
    for (const key of STEP8_KEYS) {
      const text = fr[key];
      expect(text, key).not.toContain("'");
      expect(/ [:;?!]/.test(text), `${key}: ASCII space before a high punctuation`).toBe(false);
      expect(/«[^\u00a0\u202f]|[^\u00a0\u202f]»/.test(text), `${key}: guillemets need NBSP`).toBe(
        false,
      );
      expect(text, key).not.toMatch(/\s{2,}|^\s|\s$/);
    }
  });

  it("holds no URL, no path, no address, and no English function word", () => {
    for (const key of STEP8_KEYS) {
      const text = fr[key];
      expect(text, key).not.toMatch(/https?:|www\.|[A-Za-z]:\\|\/home\/|\/Users\/|@/);
      expect(text, key).not.toMatch(/\b(the|and|your|please|click|error|failed)\b/i);
    }
  });
});

describe("the files the text names are the files the release ships and the command that exists", () => {
  const dist = readFileSync(join(REPO, "scripts", "dist.py"), "utf-8");
  // `INSTALL_TEXT_FILES` of `dist.py`: its literal names, and each guide of `GUIDES` in each language of the
  // registry (`<guide>.md` in English, `<guide>.<code>.md` otherwise, spec 12 D11).
  const names = (tuple: string): string[] =>
    [
      ...(new RegExp(`^${tuple} = \\(([^)]*)\\)`, "m").exec(dist)?.[1] ?? "").matchAll(
        /"([^"]+)"/g,
      ),
    ].map((m) => m[1] ?? "");
  const shipped = new Set(names("INSTALL_TEXT_FILES"));
  for (const guide of names("GUIDES")) {
    for (const code of LANGUAGE_CODES) {
      shipped.add(code === "en" ? `${guide}.md` : `${guide}.${code}.md`);
    }
  }

  it("the five install files include every *.md and *.txt the UI names", () => {
    expect(shipped.size).toBeGreaterThanOrEqual(5);
    const named = new Set<string>();
    for (const key of STEP8_KEYS) {
      for (const m of fr[key].matchAll(/\b([A-Z][A-Z0-9-]+\.(?:md|txt))\b/g)) named.add(m[1] ?? "");
    }
    expect([...named].sort()).toEqual(
      expect.arrayContaining(["GOOGLE-SETUP.md", "SOURCE.txt", "THIRD-PARTY-NOTICES.md"]),
    );
    for (const file of named) expect(shipped.has(file), `${file} is not shipped`).toBe(true);
  });

  it("the help names the exact client file and a real CLI flag", () => {
    expect(fr["oauthHelp.step2"]).toContain("oauth-client.json");
    expect(fr["oauthHelp.step2"]).toContain("whosmailing auth client --import");
    const args = readFileSync(join(REPO, "crates", "cli", "src", "args.rs"), "utf-8");
    expect(args).toMatch(/pub import: Option<PathBuf>/);
    const auth = readFileSync(join(REPO, "crates", "auth", "src", "client.rs"), "utf-8");
    expect(auth).toContain('CLIENT_FILE_NAME: &str = "oauth-client.json"');
  });
});

describe("error texts name an action (P7)", () => {
  it("QA-S8-2: keyringUnavailable says what to install and authRevoked says the 7 days", () => {
    const keyring = fr["error.keyringUnavailable"].toLowerCase();
    expect(keyring).toMatch(/install|gnome|kwallet|keepass|service de trousseau/);
    expect(fr["error.authRevoked"]).toMatch(/7\s*jours/);
  });

  it("the refusal of an unsupported platform says nothing was done and where to go", () => {
    const text = fr["error.trashRefused.unsupportedPlatform"];
    expect(text).toMatch(/rien n’a été fait/);
    expect(text).toMatch(/ligne de commande/);
  });
});
