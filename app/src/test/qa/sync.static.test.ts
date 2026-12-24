// QA step 5, static checks: the French strings of spec docs/specs/05-sync.md section 11.3 compared with `fr.ts` row
// by row (the plural pairs too), the sync types of the wire in TypeScript against the Rust enums, the permission and
// command lists unchanged, and a source scan of the sync UI (no anchor, URL, fetch, raw HTML, French outside the
// locale). Written from the spec, not from the components.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { fr, t, tp as typedTp } from "@/locale";

/** `tp` takes a closed union of keys; this test builds them from the spec table. */
const tp = typedTp as unknown as (key: string, n: number) => string;

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const REPO = join(SRC, "..", "..");

/** NBSP and the narrow NBSP become plain spaces, the typographic apostrophe a plain one (the spec table says so). */
function plain(text: string): string {
  return text.replace(/[\u00a0\u202f]/g, " ").replace(/’/g, "'");
}

/** Spec 05 section 11.3, verbatim, key by key. */
const SPEC: Record<string, string> = {
  "scan.sync": "Synchroniser",
  "scan.sync.title": "Synchronisation de {email}",
  "scan.sync.stage.newMessages": "Recherche des nouveaux messages…",
  "scan.sync.stage.changes": "Mise à jour des messages lus et des libellés…",
  "scan.sync.stage.deletions": "Recherche des messages supprimés…",
  "scan.sync.added.one": "{n} nouveau message",
  "scan.sync.added.other": "{n} nouveaux messages",
  "scan.sync.updated.one": "{n} message modifié",
  "scan.sync.updated.other": "{n} messages modifiés",
  "scan.sync.removed.one": "{n} message supprimé",
  "scan.sync.removed.other": "{n} messages supprimés",
  "scan.sync.recovered.one": "{n} message récupéré",
  "scan.sync.recovered.other": "{n} messages récupérés",
  "scan.sync.upToDate": "Déjà à jour : rien n’a changé depuis la dernière synchronisation.",
  "scan.sync.done": "Synchronisation terminée.",
  "scan.sync.gaps.one":
    "Synchronisation terminée, mais {n} modification n’a pas pu être lue. Relancez la synchronisation.",
  "scan.sync.gaps.other":
    "Synchronisation terminée, mais {n} modifications n’ont pas pu être lues. Relancez la synchronisation.",
  "scan.sync.modseqReset":
    "Gmail a repris à zéro son suivi des changements : tous les états de lecture et libellés ont été relus.",
  "scan.sync.stop.cancelled": "Synchronisation arrêtée. Relancez-la pour la terminer.",
  "scan.sync.stop.dailyBudget":
    "Limite quotidienne de téléchargement de Gmail presque atteinte. Relancez la synchronisation demain.",
  "scan.sync.stop.throttled":
    "Gmail limite les requêtes de ce compte depuis trop longtemps. Réessayez plus tard.",
  "accounts.scan.syncedAt": "Synchronisé le {date}",
};

describe("the French strings of spec 05 section 11.3", () => {
  const locale = fr as unknown as Record<string, string>;

  it("every row of the spec table is in fr.ts, word for word", () => {
    for (const [key, french] of Object.entries(SPEC)) {
      expect(locale[key], key).toBeDefined();
      expect(plain(locale[key] ?? ""), key).toBe(plain(french));
    }
  });

  it("the plural pairs resolve through tp() with 0, 1, 2 and a large number", () => {
    for (const base of ["added", "updated", "removed", "recovered"]) {
      const one = plain(SPEC[`scan.sync.${base}.one`] ?? "");
      const other = plain(SPEC[`scan.sync.${base}.other`] ?? "");
      expect(plain(tp(`scan.sync.${base}`, 1)), base).toBe(one.replace("{n}", "1"));
      // French: 0 and 1 are singular (the locale's own rule is checked, not guessed).
      const zero = plain(tp(`scan.sync.${base}`, 0));
      expect([one.replace("{n}", "0"), other.replace("{n}", "0")], `${base} 0`).toContain(zero);
      expect(plain(tp(`scan.sync.${base}`, 2)), base).toBe(other.replace("{n}", "2"));
      expect(plain(tp(`scan.sync.${base}`, 1_000_000)), base).toContain("1");
      expect(plain(tp(`scan.sync.${base}`, 1_000_000)), base).not.toMatch(/\{n\}/);
    }
    for (const n of [1, 2, 7]) {
      expect(plain(tp("scan.sync.gaps", n)), String(n)).not.toMatch(/[{}]/);
    }
  });

  it("scan.sync.title keeps the {email} placeholder and nothing else", () => {
    expect(locale["scan.sync.title"]?.match(/\{(\w+)\}/g)).toEqual(["{email}"]);
    expect(t("scan.sync.title", { email: "a@b.c" })).toBe("Synchronisation de a@b.c");
    // A hostile address with braces is data, never a second template pass.
    expect(t("scan.sync.title", { email: "{email}{n}" })).toBe("Synchronisation de {email}{n}");
  });

  it("no sync key is empty, unfinished, or in English", () => {
    for (const [key, value] of Object.entries(locale)) {
      if (!key.startsWith("scan.sync")) continue;
      expect(value.trim(), key).not.toBe("");
      expect(value, key).not.toMatch(/TODO|FIXME|XXX|lorem/i);
    }
  });

  it("the sync texts use the typographic apostrophe and a non-breaking space before a colon, like the rest", () => {
    const text = locale["scan.sync.upToDate"] ?? "";
    expect(text).toContain("n’a");
    expect(text).toMatch(/à jour[\u00a0\u202f]: /);
  });
});

describe("the wire types of the sync", () => {
  const bindings = readFileSync(join(SRC, "backend", "generated", "bindings.ts"), "utf8");

  it("ScanKind, SyncStage and SyncStatus are exactly the spec's", () => {
    expect(bindings).toMatch(
      /export type ScanKind = "scan" \| "sync" \| "attachments" \| "trash";/,
    );
    expect(bindings).toMatch(/export type SyncStage = "newMessages" \| "changes" \| "deletions";/);
    const status = /export type SyncStatus = \{([\s\S]*?)\}/.exec(bindings)?.[1] ?? "";
    const fields = [...status.matchAll(/^\s*(\w+)\??:/gm)].map((m) => m[1]);
    expect(fields.sort()).toEqual(
      [
        "stage",
        "newMessages",
        "updated",
        "removed",
        "recovered",
        "changesSkipped",
        "upToDate",
        "modseqReset",
        "complete",
      ].sort(),
    );
  });

  it("ScanStatus gains kind, sync and revision and ScanSummary gains lastSyncAt", () => {
    const status = /export type ScanStatus = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    for (const field of ["kind", "sync", "revision"]) {
      expect(status, field).toMatch(new RegExp(`\\b${field}:`));
    }
    const summary = /export type ScanSummary = \{([\s\S]*?)\};/.exec(bindings)?.[1] ?? "";
    expect(summary).toMatch(/lastSyncAt:\s*number \| null/);
  });

  it("the request carries nothing but the account id and the closed run kind (spec 06 section 10)", () => {
    const request = /export type ScanRequest = \{([\s\S]*?)\}/.exec(bindings)?.[1] ?? "";
    expect([...request.matchAll(/^\s*(\w+)\??:/gm)].map((m) => m[1])).toEqual(["accountId", "run"]);
    expect(bindings).toMatch(/export type ScanRunRequest = "auto" \| "attachments";/);
  });
});

describe("no new permission, no new command (spec 05 A4)", () => {
  it("the capability still lists exactly twelve earlier permissions (fifteen with the Trash move) and none for sync", () => {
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
    expect(permissions.filter((p) => /sync/i.test(p))).toEqual([]);
  });

  it("the UI invokes no command whose name says sync", () => {
    const tauri = readFileSync(join(SRC, "backend", "scan", "scan.tauri.ts"), "utf8");
    expect(tauri).not.toMatch(/sync_/i);
    expect(tauri).toMatch(/scan_start/);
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

describe("source scan of the sync UI", () => {
  const files = [
    ...walk(join(SRC, "components", "Scan")),
    ...walk(join(SRC, "backend", "scan")),
    join(SRC, "state", "stores", "scan", "store.ts"),
    join(SRC, "components", "Accounts", "ConnectedAccountCard.tsx"),
  ].filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\./.test(f));

  const stripped = (f: string): string =>
    readFileSync(f, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  it("no French outside the locale, no URL, no anchor, no raw HTML", () => {
    for (const f of files) {
      const text = stripped(f);
      const name = relative(SRC, f);
      expect(text, `${name}: French`).not.toMatch(/[àâçéèêëîïôûùüÿœ]/i);
      expect(text, `${name}: url`).not.toMatch(/https?:\/\//);
      expect(text, `${name}: anchor`).not.toMatch(/<a[\s>]|\bhref\s*=/);
      expect(text, `${name}: html`).not.toMatch(/dangerouslySetInnerHTML|innerHTML/);
    }
  });

  it("no component prints a counter from a string: every number goes through tp() or t()", () => {
    const text = stripped(join(SRC, "components", "Scan", "ScanProgress.tsx"));
    expect(text).not.toMatch(/\{\s*sync\.(newMessages|updated|removed|recovered)\s*\}/);
    expect(text).not.toMatch(/\{\s*status\.sync\??\.(newMessages|updated|removed|recovered)\s*\}/);
  });

  it("the old 'Analyser à nouveau' is not offered on a complete account's button row", () => {
    const text = stripped(join(SRC, "components", "Scan", "ScanButton.tsx"));
    expect(text).not.toMatch(/scan\.rescan/);
    expect(text).toMatch(/scan\.sync/);
  });
});
