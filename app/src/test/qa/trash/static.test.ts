// QA step 7, static checks (spec docs/specs/07-trash.md sections 11.2, 11.3, 20 item 8): the French strings of
// the spec table against `fr.ts` row by row, no French and no network or raw-HTML API in the Trash move UI, the
// fifteen permissions, no `includeStarred` anywhere in the UI. Written from the spec, not from the components.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { t, tp as typedTp } from "@/locale";

const tp = typedTp as unknown as (key: string, n: number) => string;
const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const APP = join(SRC, "..");

function plain(text: string): string {
  return text.replace(/[\u00a0\u202f]/g, " ").replace(/’/g, "'");
}

/** Spec 07 section 11.3, verbatim (plain spaces and apostrophes). */
const SPEC: Record<string, string> = {
  "trash.title": "Corbeille",
  "trash.send": "Envoyer à la corbeille",
  "trash.disabled.demo": "Indisponible sur les données de démonstration.",
  "trash.disabled.noScan": "Analysez d'abord le compte complètement.",
  "trash.disabled.browser": "Disponible dans l'application de bureau seulement.",
  "trash.verify.title": "Vérification auprès de Gmail",
  "trash.verify.readOnly": "Lecture seule : rien n'est déplacé pendant cette étape.",
  "trash.confirm.title": "Envoyer à la corbeille de Gmail",
  "trash.confirm.sample": "Exemples (les plus volumineux)",
  "trash.confirm.where":
    "Les messages déplacés vont dans la Corbeille de Gmail. Gmail les y garde 30 jours, puis les supprime définitivement. WhosMailing lui-même ne supprime jamais rien définitivement.",
  "trash.confirm.cancel": "Annuler",
  "trash.confirm.continue": "Continuer",
  "trash.confirm.nativeNote": "Une fenêtre du système va vous demander de confirmer.",
  "trash.run.awaiting": "Confirmez dans la fenêtre qui vient de s'ouvrir.",
  "trash.result.declined": "Vous avez annulé : rien n'a été déplacé.",
  "error.trashRefused.unprotectedPlan":
    "Cet envoi a été préparé en ligne de commande sans protéger les messages suivis : il ne peut être confirmé que depuis la ligne de commande.",
  "trash.run.stop": "Arrêter",
  "trash.result.undo":
    "WhosMailing ne peut pas les restaurer : ouvrez la Corbeille dans Gmail et déplacez-les vers la boîte de réception.",
  "trash.panel.title": "Envois à la corbeille",
  "trash.panel.subtitle":
    "Ici figurent les envois faits par WhosMailing, pas le contenu de la Corbeille de Gmail.",
  "trash.panel.staged": "En attente",
  "trash.panel.history": "Historique",
  "trash.panel.empty": "Aucun envoi.",
  "trash.panel.resume": "Reprendre",
};

describe("the French strings of spec 07 section 11.3", () => {
  it("match fr.ts row by row", () => {
    for (const [key, french] of Object.entries(SPEC)) {
      expect(plain((t as (k: string) => string)(key)), key).toBe(french);
    }
  });

  it("plural pairs and placeholders", () => {
    expect(plain(tp("trash.confirm.summary", 1).replace("{n}", "1"))).toContain("sera envoyé");
    expect(plain(tp("trash.confirm.summary", 2))).toContain("seront envoyés");
    expect(plain(t("trash.confirm.continue"))).toBe("Continuer");
    const typeCount = plain(
      (t as (k: string, v: Record<string, number>) => string)("trash.confirm.typeCount", {
        n: 1234,
      }),
    );
    expect(typeCount.replace(/(\d) (\d)/g, "$1$2")).toBe(
      "Pour confirmer, saisissez le nombre de messages (1234).",
    );
    const where = plain(t("trash.confirm.where"));
    expect(where).toContain("30 jours");
    expect(where).toContain("jamais rien définitivement");
  });

  it("the Trash sentence is never a promise of deletion", () => {
    const all = Object.keys(SPEC)
      .map((k) => plain((t as (k: string) => string)(k)))
      .join(" ");
    expect(all).not.toMatch(/supprim(er|é)s? (définitivement|pour toujours)|effac/i);
  });
});

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else out.push(p);
  }
  return out;
}

describe("source scan of the Trash move UI", () => {
  const files = [
    ...walk(join(SRC, "components", "Trash")),
    ...walk(join(SRC, "state", "stores", "trash")),
    ...walk(join(SRC, "backend", "trash")),
  ].filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\.|mock|fixtures/.test(f));

  it("reads some files", () => {
    expect(files.length).toBeGreaterThan(5);
  });

  it("has no network API, anchor, raw HTML or window.open", () => {
    for (const f of files) {
      const text = readFileSync(f, "utf8");
      for (const bad of [
        /\bfetch\(/,
        /XMLHttpRequest/,
        /WebSocket/,
        /dangerouslySetInnerHTML/,
        /\.innerHTML/,
        /window\.open/,
        /<a[ >]/,
        /https?:\/\//,
        /eval\(/,
      ]) {
        expect(bad.test(text), `${f}: ${bad}`).toBe(false);
      }
    }
  });

  it("holds no French outside the locale", () => {
    for (const f of files) {
      const text = readFileSync(f, "utf8")
        .replace(/\/\/.*$/gm, "")
        .replace(/\/\*[\s\S]*?\*\//g, "");
      expect(/\b(corbeille|Corbeille|Annuler|Envoyer|Arrêter|messages? )\b/.test(text), f).toBe(
        false,
      );
    }
  });

  it("never names the CLI-only override, a mailbox, a UID list or a path", () => {
    for (const f of files) {
      const text = readFileSync(f, "utf8")
        .replace(/\/\/.*$/gm, "")
        .replace(/\/\*[\s\S]*?\*\//g, "");
      expect(/includeStarred|include_starred|maxMessages|mailboxName|uidList/.test(text), f).toBe(
        false,
      );
    }
  });
});

describe("the contract the UI sends", () => {
  it("TrashApplyRequest and TrashPlanRequest in bindings.ts have exactly the spec's fields", () => {
    const bindings = readFileSync(join(SRC, "backend", "generated", "bindings.ts"), "utf8");
    const block = (name: string): string => {
      const at = bindings.indexOf(`export type ${name} =`);
      expect(at, name).toBeGreaterThan(-1);
      const body = bindings.slice(at, bindings.indexOf(", };", at) + 4);
      return body.replace(/\/\*[\s\S]*?\*\//g, "");
    };
    const fields = (b: string): string[] =>
      [...b.matchAll(/(\w+)\??:\s/g)].map((m) => m[1] as string).sort();
    expect(fields(block("TrashApplyRequest"))).toEqual([
      "accountId",
      "batchId",
      "confirmCode",
      // Spec 12 D7: the language of the native window, a closed code and the only addition.
      "language",
    ]);
    expect(fields(block("TrashPlanRequest"))).toEqual(["accountId", "node", "query"]);
  });

  it("the capability file has the seventeen permissions (fifteen of step 7, two of step 9)", () => {
    const cap = JSON.parse(
      readFileSync(join(APP, "src-tauri", "capabilities", "default.json"), "utf8"),
    ) as { permissions: string[] };
    expect(cap.permissions).toHaveLength(17);
    expect(cap.permissions.filter((p) => p.startsWith("allow-trash-")).sort()).toEqual([
      "allow-trash-apply",
      "allow-trash-batches",
      "allow-trash-plan",
    ]);
    expect(cap.permissions.some((p) => /^(core|dialog|opener|shell|fs|http)/.test(p))).toBe(false);
  });
});
