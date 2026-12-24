// QA step 6, static checks: the French strings of spec docs/specs/06-attachments.md section 12.3 compared with `fr.ts`
// row by row (the plural pairs through tp()), the wire types of the pass in TypeScript against the Rust DTOs, the
// permission list unchanged (twelve) and no command named after the pass, and a source scan of the attachments UI (no
// French outside the locale, no URL, no anchor, no raw HTML, no file name field). Written from the spec, not from the
// components.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { fr, t, tp as typedTp } from "@/locale";

/** `tp` takes a closed union of keys; this test builds them from the spec table. */
const tp = typedTp as unknown as (key: string, n: number) => string;

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const REPO = join(SRC, "..", "..");

/** NBSP and the narrow NBSP become plain spaces, the typographic apostrophe a plain one (the spec table says so). */
function plain(text: string): string {
  return text.replace(/[\u00a0\u202f]/g, " ").replace(/’/g, "'");
}

/** Spec 06 section 12.3, verbatim, key by key (plain spaces and apostrophes). */
const SPEC: Record<string, string> = {
  "accounts.attachments.start": "Analyser les pièces jointes",
  "accounts.attachments.update": "Mettre à jour les pièces jointes",
  "accounts.attachments.never": "Pièces jointes : non analysées",
  "accounts.attachments.doneAt": "Pièces jointes analysées le {date}",
  "accounts.attachments.stale":
    "Des messages sont arrivés depuis la dernière analyse des pièces jointes.",
  "accounts.attachments.cost":
    "Lit la structure des messages, jamais leur contenu ni leurs pièces jointes.",
  "scan.attachments.title": "Analyse des pièces jointes de {email}",
  "scan.attachments.progress": "{done} messages sur {total}",
  "scan.attachments.found.one": "{n} message avec pièce jointe",
  "scan.attachments.found.other": "{n} messages avec pièces jointes",
  "scan.attachments.unreadable.one":
    "{n} message dont la structure est illisible (compté sans pièce jointe)",
  "scan.attachments.unreadable.other":
    "{n} messages dont la structure est illisible (comptés sans pièce jointe)",
  "scan.attachments.upToDate": "Déjà à jour : tous les messages ont été analysés.",
  "scan.attachments.done": "Analyse des pièces jointes terminée.",
  "scan.attachments.gaps.one":
    "Analyse terminée, mais {n} lot n’a pas pu être lu. Relancez l’analyse.",
  "scan.attachments.gaps.other":
    "Analyse terminée, mais {n} lots n’ont pas pu être lus. Relancez l’analyse.",
  "scan.attachments.stop.cancelled": "Analyse arrêtée. Relancez-la pour la terminer.",
  "scan.attachments.stop.dailyBudget":
    "Limite quotidienne de téléchargement de Gmail presque atteinte. Relancez l’analyse demain.",
  "scan.attachments.stop.throttled":
    "Gmail limite les requêtes de ce compte depuis trop longtemps. Réessayez plus tard.",
  "detail.attachments.partial":
    "{scanned} messages analysés sur {total} : ces chiffres ne comptent que ceux-là.",
  "detail.attachments.noneOfScanned": "Aucune pièce jointe parmi les {scanned} messages analysés.",
  "detail.attachments.estimated": "Tailles estimées d’après la structure des messages.",
  "detail.attachments.howTo": "Lancez l’analyse des pièces jointes depuis la fenêtre Comptes.",
};

describe("the French strings of spec 06 section 12.3", () => {
  const locale = fr as unknown as Record<string, string>;

  it("every row of the spec table is in fr.ts, word for word", () => {
    for (const [key, french] of Object.entries(SPEC)) {
      expect(locale[key], key).toBeDefined();
      expect(plain(locale[key] ?? ""), key).toBe(plain(french));
    }
  });

  it("the placeholders of every row are exactly the spec's", () => {
    for (const [key, french] of Object.entries(SPEC)) {
      const want = [...french.matchAll(/\{(\w+)\}/g)].map((m) => m[1]);
      const got = [...(locale[key] ?? "").matchAll(/\{(\w+)\}/g)].map((m) => m[1]);
      expect(got, key).toEqual(want);
    }
  });

  it("the plural pairs resolve through tp() with 0, 1, 2 and a large number", () => {
    for (const base of ["found", "unreadable", "gaps"]) {
      const one = plain(SPEC[`scan.attachments.${base}.one`] ?? "");
      const other = plain(SPEC[`scan.attachments.${base}.other`] ?? "");
      const key = `scan.attachments.${base}`;
      expect(plain(tp(key, 1)), base).toBe(one.replace("{n}", "1"));
      const zero = plain(tp(key, 0));
      expect([one.replace("{n}", "0"), other.replace("{n}", "0")], `${base} 0`).toContain(zero);
      expect(plain(tp(key, 2)), base).toBe(other.replace("{n}", "2"));
      expect(plain(tp(key, 1_000_000)), base).not.toMatch(/[{}]/);
    }
  });

  it("the title keeps {email} and a hostile address is data, never a second template pass", () => {
    expect(t("scan.attachments.title", { email: "a@b.c" })).toBe(
      "Analyse des pièces jointes de a@b.c",
    );
    expect(t("scan.attachments.title", { email: "{email}{n}" })).toBe(
      "Analyse des pièces jointes de {email}{n}",
    );
    expect(t("scan.attachments.progress", { done: 5, total: 7 })).toBe("5 messages sur 7");
  });

  it("no attachments key is empty, unfinished, or in English", () => {
    for (const [key, value] of Object.entries(locale)) {
      if (!/attachments/.test(key)) continue;
      expect(value.trim(), key).not.toBe("");
      expect(value, key).not.toMatch(/TODO|FIXME|XXX|lorem/i);
    }
  });

  it("the old keys of the detail panel are kept", () => {
    expect(locale["detail.attachments.notScanned"]).toBeDefined();
    expect(locale["detail.attachments.none"]).toBeDefined();
  });

  it("typography: the typographic apostrophe and a no-break space before a colon", () => {
    expect(locale["scan.attachments.upToDate"] ?? "").toMatch(/à jour[\u00a0\u202f]: /);
    expect(locale["accounts.attachments.never"] ?? "").toMatch(/jointes[\u00a0\u202f]: /);
    for (const key of ["scan.attachments.gaps.one", "detail.attachments.estimated"]) {
      expect(locale[key] ?? "", key).not.toContain("'");
    }
  });
});

describe("the wire types of the pass", () => {
  const bindings = readFileSync(join(SRC, "backend", "generated", "bindings.ts"), "utf8");

  it("AttachmentsStatus has exactly the twelve fields of section 10", () => {
    const body = /export type AttachmentsStatus = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    const fields = [...body.matchAll(/^\s*(\w+)\??:\s*([^,;]+)/gm)].map((m) => [
      m[1],
      m[2]?.trim(),
    ]);
    expect(fields.map((f) => f[0]).sort()).toEqual(
      [
        "rowsTotal",
        "rowsDone",
        "withAttachments",
        "parts",
        "unreadable",
        "oversized",
        "windowsSplit",
        "absent",
        "windowsFailed",
        "upToDate",
        "complete",
        "rescan",
      ].sort(),
    );
    for (const [name, type] of fields) {
      expect(
        ["upToDate", "complete", "rescan"].includes(String(name)) ? "boolean" : "number",
        String(name),
      ).toBe(type);
    }
  });

  it("ScanStatus.attachments is nullable and ScanSummary.attachmentsDoneAt is number | null", () => {
    const status = /export type ScanStatus = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    expect(status).toMatch(/attachments:\s*AttachmentsStatus \| null/);
    const summary = /export type ScanSummary = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    expect(summary).toMatch(/attachmentsDoneAt:\s*number \| null/);
  });

  it("no field of the pass can hold text from the peer", () => {
    const body = /export type AttachmentsStatus = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    expect(body).not.toMatch(/string/);
  });
});

describe("no new permission, no new command (spec 06 D13)", () => {
  it("the capability still lists exactly twelve earlier permissions (fifteen with the Trash move) and none for the pass", () => {
    const caps = readFileSync(
      join(REPO, "app", "src-tauri", "capabilities", "default.json"),
      "utf8",
    );
    const permissions = (JSON.parse(caps) as { permissions: string[] }).permissions;
    // Spec 07 A6 added three Trash move permissions (fifteen) and spec 09 D19 two for the app password (seventeen):
    // twelve of them are from steps 2 to 6.
    expect(permissions).toHaveLength(17);
    expect(
      permissions.filter((p) => !p.startsWith("allow-trash-") && !p.includes("app-password")),
    ).toHaveLength(12);
    expect(permissions.filter((p) => /attach/i.test(p))).toEqual([]);
  });

  it("the UI invokes no command named after the pass; the run is an argument of scan_start", () => {
    const tauri = readFileSync(join(SRC, "backend", "scan", "scan.tauri.ts"), "utf8");
    expect(tauri).not.toMatch(/attachments_(start|status|cancel)/i);
    expect(tauri).toMatch(/scan_start/);
    expect(tauri).toMatch(/run/);
  });
});

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    if (name === "node_modules" || name === "generated") continue;
    if (statSync(full).isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

describe("source scan of the attachments UI", () => {
  const files = [
    ...walk(join(SRC, "components", "Scan")),
    ...walk(join(SRC, "components", "Detail", "sections")),
    ...walk(join(SRC, "backend", "scan")),
    join(SRC, "state", "stores", "scan", "store.ts"),
    join(SRC, "components", "Accounts", "ConnectedAccountCard.tsx"),
  ].filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\./.test(f));

  const stripped = (f: string): string =>
    readFileSync(f, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  it("no French outside the locale, no URL, no anchor, no raw HTML", () => {
    expect(files.length).toBeGreaterThan(8);
    for (const f of files) {
      const text = stripped(f);
      const name = relative(SRC, f);
      expect(text, `${name}: French`).not.toMatch(/[àâçéèêëîïôûùüÿœ]/i);
      expect(text, `${name}: url`).not.toMatch(/https?:\/\//);
      expect(text, `${name}: anchor`).not.toMatch(/<a[\s>]|\bhref\s*=/);
      expect(text, `${name}: html`).not.toMatch(/dangerouslySetInnerHTML|innerHTML/);
    }
  });

  it("no component reads a file name, a media type or a path from the status", () => {
    for (const f of files) {
      const text = stripped(f);
      const name = relative(SRC, f);
      expect(text, name).not.toMatch(/\.(fileName|filename|mediaType|mimeType|path)\b/);
    }
  });

  it("the UI never sends the rescan or a window to the backend", () => {
    for (const f of [
      join(SRC, "backend", "scan", "scan.tauri.ts"),
      join(SRC, "state", "stores", "scan", "store.ts"),
    ]) {
      const text = stripped(f);
      expect(text, relative(SRC, f)).not.toMatch(/rescan(Attachments)?\s*:/);
      expect(text, relative(SRC, f)).not.toMatch(/windowRows|attachWindow/);
    }
  });
});
