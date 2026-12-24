// QA step 4, static checks: the French strings of spec docs/specs/04-scan.md section 11.3 compared with
// `fr.ts` row by row, the error codes in the spec's order in both languages, the argument names of the three Tauri
// commands, and a source scan of the scan UI (no anchor, no `window.open`, no URL, no `fetch`, no raw HTML, no
// French outside the locale, wire types only from `@/backend/types`).
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { ERROR_CODES } from "@/backend/backend";
import { createTauriScanBackend, SCAN_COMMANDS } from "@/backend/scan/scan.tauri";
import { errorText, fr, t, tp } from "@/locale";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const REPO = join(SRC, "..", "..");

/** NBSP and the narrow NBSP become plain spaces, the typographic apostrophe a plain one (the spec table says so). */
function plain(text: string): string {
  return text.replace(/[  ]/g, " ").replace(/’/g, "'");
}

/** Spec 04 section 11.3, verbatim, key by key (placeholders included). */
const SPEC: Record<string, string> = {
  "scan.start": "Analyser",
  "scan.resume": "Reprendre l’analyse",
  "scan.rescan": "Analyser à nouveau",
  "scan.view": "Voir les résultats",
  "scan.cancel": "Arrêter",
  "scan.retry": "Réessayer",
  "scan.title": "Analyse de {email}",
  "scan.readOnlyNote":
    "Lecture seule : seuls les en-têtes sont téléchargés. L’analyse ne lit pas le contenu des messages, n’en déplace et n’en supprime aucun.",
  "scan.notScanned": "Les dossiers Spam et Corbeille ne sont pas analysés.",
  "scan.phase.connecting": "Connexion à Gmail…",
  "scan.phase.planning": "Préparation de l’analyse…",
  "scan.phase.scanning": "Analyse en cours…",
  "scan.phase.finishing": "Enregistrement…",
  "scan.phase.done": "Analyse terminée.",
  "scan.phase.stopped": "Analyse interrompue.",
  "scan.phase.failed": "L’analyse a échoué.",
  "scan.percent": "{percent} % analysé (estimation)",
  "scan.counts": "{done} sur {total} messages",
  "scan.rate": "{rate} messages/s",
  "scan.eta": "Temps restant estimé : {eta}",
  "scan.bytesToday": "Téléchargé aujourd’hui : {used} sur {limit}",
  "scan.throttled": "Gmail ralentit les requêtes. Reprise automatique dans {secs} s.",
  "scan.stop.cancelled":
    "Analyse arrêtée. La progression est enregistrée : vous pouvez la reprendre.",
  "scan.stop.dailyBudget":
    "Limite quotidienne de téléchargement de Gmail presque atteinte. La progression est enregistrée : reprenez l’analyse demain.",
  "scan.stop.throttled":
    "Gmail limite les requêtes de ce compte depuis trop longtemps. La progression est enregistrée : réessayez plus tard.",
  "scan.restarted":
    "Gmail a renouvelé l’identifiant de ce dossier : l’analyse a recommencé depuis le début.",
  "accounts.scan.never": "Jamais analysé",
  "accounts.scan.incomplete": "Analyse incomplète",
  "error.scanBusy": "Une analyse est déjà en cours.",
  "error.scanRefused.allMailHidden":
    "Le dossier « Tous les messages » est masqué dans les réglages IMAP de Gmail : l’analyse serait incomplète. Affichez-le (Paramètres Gmail > Libellés > IMAP), puis réessayez.",
  "error.scanRefused.sentHidden":
    "Le dossier « Messages envoyés » est masqué dans les réglages IMAP de Gmail : les messages envoyés ne pourraient pas être distingués. Affichez-le, puis réessayez.",
  "error.scanRefused.demoDatabase":
    "Cette base contient des données de démonstration. Utilisez une autre base pour une vraie analyse.",
  "error.scanRefused.mailboxTooLarge":
    "Cette boîte contient plus de messages que WhosMailing n’en accepte.",
};

describe("the French strings of spec 04 section 11.3", () => {
  it("every key of the table exists in fr.ts with the spec's words", () => {
    const wrong: string[] = [];
    for (const [key, text] of Object.entries(SPEC)) {
      const have = (fr as Record<string, string>)[key];
      if (have === undefined) wrong.push(`${key}: missing`);
      else if (plain(have) !== plain(text))
        wrong.push(`${key}: "${plain(have)}" instead of "${plain(text)}"`);
    }
    expect(wrong).toEqual([]);
  });

  it("the keys the spec lists once and fr.ts splits in singular and plural keep the spec text for the plural", () => {
    // The spec has one text per key ("{n} connexions", "{n} lots n'ont pas pu être lus", ...). fr.ts adds a
    // singular form (French counts 0 and 1 as singular); the plural form is the spec's.
    expect(plain(tp("scan.connections", 6))).toBe("6 connexions");
    expect(plain(tp("accounts.scan.summary", 12_000))).toBe(
      "12 000 messages analysés".replace(/ /g, " "),
    );
    expect(plain(tp("scan.gaps", 3))).toBe(
      "Analyse terminée, mais 3 lots n'ont pas pu être lus. Relancez l'analyse pour les reprendre.",
    );
    // Singular forms must at least say the same thing in the singular.
    expect(plain(tp("scan.connections", 1))).toBe("1 connexion");
    expect(plain(tp("accounts.scan.summary", 1))).toBe("1 message analysé");
    expect(plain(tp("scan.gaps", 1))).toMatch(/^Analyse terminée, mais 1 lot n'a pas pu être lu\./);
  });

  // QA4-5, accepted deviation: the spec's "illisibles" is reserved for `error.corrupt` (geometry.test.ts), so
  // `scan.skipped` keeps the fr.ts wording, with its one/other pair.
  it("scan.skipped keeps the accepted fr.ts wording in both forms", () => {
    expect(plain(tp("scan.skipped", 5))).toBe(
      "5 messages n'ont pas pu être lus et ont été ignorés.",
    );
    expect(plain(tp("scan.skipped", 1))).toBe("1 message n'a pas pu être lu et a été ignoré.");
  });

  it("placeholders of the table are the ones fr.ts uses (no missing or extra one)", () => {
    for (const [key, text] of Object.entries(SPEC)) {
      const spec = [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      const have = [...((fr as Record<string, string>)[key] ?? "").matchAll(/\{(\w+)\}/g)]
        .map((m) => m[1])
        .sort();
      expect(have, key).toEqual(spec);
    }
  });

  it("the typography of the file: a no-break space before : and % in the scan texts, never a straight apostrophe", () => {
    for (const [key, text] of Object.entries(fr)) {
      if (!key.startsWith("scan.") && !key.startsWith("error.scan")) continue;
      expect(text, key).not.toContain("'");
      expect(/[^   ]:/.test(text) && / :/.test(text), `${key}: a plain space before a colon`).toBe(
        false,
      );
      expect(/ %/.test(text) && !/ %| %/.test(text), `${key}: a plain space before %`).toBe(false);
    }
  });

  it("an unknown scanRefused reason falls back to the generic text and never shows the reason string", () => {
    for (const reason of [
      "unknownReason",
      "",
      "__proto__",
      "constructor",
      "<script>alert(1)</script>",
    ]) {
      const text = errorText("scanRefused", { reason });
      expect(text).toBe(t("error.scanRefused"));
      expect(text).not.toContain(reason === "" ? "\u0000" : reason);
    }
    expect(errorText("scanRefused", null)).toBe(t("error.scanRefused"));
    expect(errorText("scanRefused", { reason: 7 })).toBe(t("error.scanRefused"));
    expect(errorText("scanRefused", { reason: "allMailHidden" })).toBe(
      t("error.scanRefused.allMailHidden"),
    );
  });
});

describe("error codes", () => {
  it("scanBusy and scanRefused sit after invalidEmail and before backendUnavailable; desktopOnly is last", () => {
    const codes = [...ERROR_CODES];
    const i = codes.indexOf("invalidEmail");
    // `trashRefused` (step 7) joined the family between `scanRefused` and the frontend-only codes.
    // `appPasswordFormat` and `appPasswordRejected` (step 9) sit between `trashRefused` and the frontend codes.
    expect(codes.slice(i, i + 7)).toEqual([
      "invalidEmail",
      "scanBusy",
      "scanRefused",
      "trashRefused",
      "appPasswordFormat",
      "appPasswordRejected",
      "backendUnavailable",
    ]);
    expect(codes[codes.length - 1]).toBe("desktopOnly");
    expect(codes).toContain("busy");
    expect(new Set(codes).size, "no duplicate").toBe(codes.length);
  });

  it("the Rust list is the same list in the same order", () => {
    const rust = readFileSync(join(REPO, "crates", "bridge", "src", "error.rs"), "utf8");
    const block = rust.slice(rust.indexOf("pub const ERROR_CODES"));
    const list = block.slice(0, block.indexOf("];"));
    const rustCodes = [...list.matchAll(/"([A-Za-z]+)"/g)].map((m) => m[1]);
    expect(rustCodes).toEqual([...ERROR_CODES]);
  });

  it("every code has its French text and no text holds a raw placeholder when shown without details", () => {
    for (const code of ERROR_CODES) {
      const text = errorText(code, null);
      expect(text.length, code).toBeGreaterThan(3);
      expect(text, code).not.toMatch(/\{\w+\}/);
    }
  });
});

describe("the three Tauri commands", () => {
  it("send exactly the documented arguments and nothing else", async () => {
    const invoke = vi.fn().mockResolvedValue({});
    const backend = await createTauriScanBackend(invoke);
    await backend.start(7);
    await backend.status();
    await backend.cancel();
    expect(SCAN_COMMANDS).toEqual({
      start: "scan_start",
      status: "scan_status",
      cancel: "scan_cancel",
    });
    expect(invoke.mock.calls).toEqual([
      ["scan_start", { request: { accountId: 7, run: "auto" } }],
      ["scan_status", undefined],
      ["scan_cancel", undefined],
    ]);
  });

  it("forwards extreme account ids untouched and turns every rejection shape into a BackendFailure", async () => {
    for (const id of [0, 1, 4_294_967_295]) {
      const invoke = vi.fn().mockResolvedValue({});
      await (await createTauriScanBackend(invoke)).start(id);
      expect(invoke.mock.calls[0]?.[1]).toEqual({ request: { accountId: id, run: "auto" } });
    }
    for (const rejection of [
      { code: "scanBusy", message: "x", details: null },
      "plain string from Tauri",
      new Error("boom"),
      null,
      undefined,
      42,
      { weird: true },
    ]) {
      const invoke = vi.fn().mockRejectedValue(rejection);
      const backend = await createTauriScanBackend(invoke);
      for (const call of [() => backend.start(1), () => backend.status(), () => backend.cancel()]) {
        const e: unknown = await call().then(
          () => null,
          (err: unknown) => err,
        );
        expect(e, String(rejection)).toBeInstanceOf(Error);
        const code = (e as { error?: { code?: unknown } }).error?.code;
        expect(typeof code, String(rejection)).toBe("string");
      }
    }
  });

  it("the Rust manifest, the handler and the capability name the same three scan commands", () => {
    const build = readFileSync(join(REPO, "app", "src-tauri", "build.rs"), "utf8");
    const caps = readFileSync(
      join(REPO, "app", "src-tauri", "capabilities", "default.json"),
      "utf8",
    );
    for (const [js, permission] of [
      ["scan_start", "allow-scan-start"],
      ["scan_status", "allow-scan-status"],
      ["scan_cancel", "allow-scan-cancel"],
    ]) {
      expect(build).toContain(`"${js}"`);
      expect(caps).toContain(permission);
    }
    const permissions = (JSON.parse(caps) as { permissions: string[] }).permissions;
    // Spec 07 A6 added three Trash move permissions (fifteen) and spec 09 D19 two for the app password (seventeen):
    // twelve of them are from steps 2 to 6.
    expect(permissions).toHaveLength(17);
    expect(
      permissions.filter((p) => !p.startsWith("allow-trash-") && !p.includes("app-password")),
    ).toHaveLength(12);
    expect(permissions.some((p) => p.startsWith("core:"))).toBe(false);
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

describe("source scan of the scan UI", () => {
  const files = [
    ...walk(join(SRC, "components", "Scan")),
    ...walk(join(SRC, "backend", "scan")),
    join(SRC, "state", "stores", "scan", "store.ts"),
    join(SRC, "components", "Accounts", "ConnectedAccountCard.tsx"),
  ].filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\./.test(f));

  it("has files to scan", () => {
    expect(files.length).toBeGreaterThanOrEqual(8);
  });

  it("no anchor, no window.open, no URL, no fetch, no raw HTML, no eval", () => {
    for (const f of files) {
      const text = readFileSync(f, "utf8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/^\s*\/\/.*$/gm, "");
      const name = relative(SRC, f);
      expect(text, `${name}: <a`).not.toMatch(/<a[\s>]/);
      expect(text, `${name}: href`).not.toMatch(/\bhref\s*=/);
      expect(text, `${name}: window.open`).not.toMatch(
        /window\.open|location\.(href|assign|replace)/,
      );
      expect(text, `${name}: url`).not.toMatch(/https?:\/\//);
      expect(text, `${name}: fetch`).not.toMatch(
        /\bfetch\s*\(|XMLHttpRequest|WebSocket|sendBeacon/,
      );
      expect(text, `${name}: raw html`).not.toMatch(
        /dangerouslySetInnerHTML|innerHTML|insertAdjacentHTML/,
      );
      expect(text, `${name}: eval`).not.toMatch(/\beval\s*\(|new Function\s*\(/);
    }
  });

  it("no French outside the locale, no hard-coded user-facing string", () => {
    for (const f of files) {
      const text = readFileSync(f, "utf8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/^\s*\/\/.*$/gm, "");
      expect(text, relative(SRC, f)).not.toMatch(/[àâçéèêëîïôûùüÿœ]/i);
    }
  });

  it("wire types come from @/backend/types, never from generated/", () => {
    for (const f of files) {
      expect(readFileSync(f, "utf8"), relative(SRC, f)).not.toMatch(/generated\//);
    }
  });

  it("an address or a name shown by the scan UI goes through <Text>", () => {
    const progress = readFileSync(join(SRC, "components", "Scan", "ScanProgress.tsx"), "utf8");
    expect(progress).toMatch(/<Text dir="ltr">\{email\}<\/Text>/);
  });

  it("the Tauri module is the only one that names a command", () => {
    for (const f of files) {
      if (f.endsWith("scan.tauri.ts")) continue;
      const code = readFileSync(f, "utf8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/^\s*\/\/.*$/gm, "");
      expect(code, relative(SRC, f)).not.toMatch(/\binvoke\b|scan_start|scan_status|scan_cancel/);
    }
  });
});
