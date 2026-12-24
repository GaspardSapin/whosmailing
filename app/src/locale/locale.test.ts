// Locale completeness (spec 02-ui sections 5.2, 10 and 13.1): every `t("...")` literal exists, every error code
// has its text, placeholders match, no French outside `locale/`.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { ERROR_CODES } from "@/backend/backend";
import { errorKey, errorText, fr, t, tp } from "./index";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..");
const REPO = join(SRC, "..", "..");

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    if (name === "node_modules" || name === "target" || name === "generated") continue;
    if (statSync(full).isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

const keys = Object.keys(fr);
const isTest = (f: string): boolean => /\.test\.[tj]sx?$/.test(f);
const sourceFiles = walk(SRC).filter((f) => /\.(ts|tsx)$/.test(f));

function placeholders(text: string): string[] {
  return [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1] ?? "").sort();
}

describe("t()", () => {
  it("interpolates placeholders and formats numbers in French", () => {
    expect(t("common.comingSoonStep", { step: 7 })).toContain("7");
    expect(t("level.truncated", { shown: 1200, total: 3000 })).toBe(
      "1\u202f200 affich\u00e9s sur 3\u202f000",
    );
  });

  it("picks the French plural form (0 and 1 are singular)", () => {
    expect(tp("unit.messages", 0)).toBe("0 message");
    expect(tp("unit.messages", 1)).toBe("1 message");
    expect(tp("unit.messages", 2)).toBe("2 messages");
    expect(tp("level.othersGroups", 1)).toBe("Autres (1 groupe)");
  });

  it("leaves an unknown placeholder untouched", () => {
    expect(t("level.truncated", { shown: 1 })).toContain("{total}");
  });

  it("maps an error code to its key, unknown codes to error.unknown", () => {
    expect(errorKey("corrupt")).toBe("error.corrupt");
    expect(errorKey("somethingNew")).toBe("error.unknown");
    expect(errorKey("__proto__")).toBe("error.unknown");
    expect(errorText("timeout", { secs: 12 })).toContain("12");
    // missing details: never a raw placeholder
    expect(errorText("timeout", null)).not.toMatch(/\{\w+\}/);
    expect(errorText("timeout", {})).not.toMatch(/\{\w+\}/);
    expect(errorText("timeout", null)).toMatch(/pas en cause/);
  });
});

describe("locale completeness", () => {
  it("has error.<code> for every ERROR_CODES entry, and error.unknown", () => {
    for (const code of ERROR_CODES) expect(keys, code).toContain(`error.${code}`);
    expect(keys).toContain("error.unknown");
  });

  it("only the corrupt error speaks of damage; timeout only denies it", () => {
    for (const [key, text] of Object.entries(fr)) {
      if (!/endommag|corrompu/i.test(text)) continue;
      expect(["error.corrupt", "error.timeout"], key).toContain(key);
    }
    expect(fr["error.timeout"]).toMatch(/pas le signe/);
    expect(fr["error.timeout"]).toContain("{secs}");
  });

  it("has a .one and a .other form for every plural", () => {
    for (const key of keys.filter((k) => k.endsWith(".one"))) {
      expect(keys).toContain(key.replace(/\.one$/, ".other"));
    }
  });

  it("uses typographic apostrophes only", () => {
    for (const [key, text] of Object.entries(fr)) expect(text, key).not.toContain("'");
  });

  it("puts a no-break space before : ; ? ! and inside guillemets", () => {
    for (const [key, text] of Object.entries(fr)) {
      expect(text, key).not.toMatch(/ [:;?!]/);
      expect(text, key).not.toMatch(/\u00ab (?!$)/);
      expect(text, key).not.toMatch(/ \u00bb/);
    }
  });

  it("every t() and tp() literal in the sources exists", () => {
    const missing: string[] = [];
    for (const file of sourceFiles.filter((f) => !isTest(f))) {
      const text = readFileSync(file, "utf-8");
      for (const m of text.matchAll(/\bt\(\s*"([a-zA-Z0-9_.]+)"/g)) {
        if (!keys.includes(m[1] ?? "")) missing.push(`${relative(SRC, file)}: ${m[1]}`);
      }
      for (const m of text.matchAll(/\btp\(\s*"([a-zA-Z0-9_.]+)"/g)) {
        if (!keys.includes(`${m[1]}.one`) || !keys.includes(`${m[1]}.other`)) {
          missing.push(`${relative(SRC, file)}: ${m[1]} (plural)`);
        }
      }
    }
    expect(missing).toEqual([]);
  });

  it("every dynamic key family used in templates is complete", () => {
    for (const axis of ["domain", "sender", "message", "year", "label", "subdomain"]) {
      expect(keys).toContain(`axis.${axis}`);
      expect(keys).toContain(`node.unknown.${axis}`);
    }
  });

  it("placeholders of the spec'd messages match the ones the code fills", () => {
    expect(placeholders(fr["error.timeout"])).toEqual(["secs"]);
    expect(placeholders(fr["level.emptySearch"])).toEqual(["query"]);
    expect(placeholders(fr["detail.idn"])).toEqual(["ascii"]);
    expect(placeholders(fr["detail.yearSummary.one"])).toEqual(["n", "year"]);
    expect(placeholders(fr["header.subtitle"])).toEqual(["count", "size"]);
  });
});

describe("accounts texts (spec 03 section 8.3)", () => {
  const specKeys = [
    "accounts.dialog.title",
    "accounts.dialog.intro",
    "accounts.readOnlyNote",
    "accounts.email.label",
    "accounts.email.placeholder",
    "accounts.start",
    "accounts.cancel",
    "accounts.close",
    "accounts.retry",
    "accounts.phase.starting",
    "accounts.phase.waitingForBrowser",
    "accounts.phase.exchangingCode",
    "accounts.phase.checkingMailbox",
    "accounts.phase.done",
    "accounts.phase.cancelled",
    "accounts.phase.failed",
    "accounts.elapsed",
    "accounts.connected",
    "accounts.credentialsMissing",
    "accounts.menu.folders",
    "accounts.menu.disconnect",
    "accounts.menu.reconnect",
    "accounts.disconnect.confirm",
    "accounts.disconnect.revokeFailed",
    "accounts.folders.title",
    "accounts.folders.others.one",
    "accounts.folders.others.other",
    "accounts.folders.missing",
    "accounts.use.inbox",
    "accounts.desktopOnly",
  ];

  it("has every key of the spec table", () => {
    for (const key of specKeys) expect(keys, key).toContain(key);
  });

  it("has a role name for every SPECIAL-USE role of the wire contract", () => {
    for (const role of [
      "all",
      "archive",
      "drafts",
      "flagged",
      "important",
      "junk",
      "sent",
      "trash",
    ]) {
      expect(keys).toContain(`accounts.use.${role}`);
    }
  });

  it("fills the placeholders the dialogs fill", () => {
    expect(placeholders(fr["error.authTimedOut"])).toEqual(["secs"]);
    expect(placeholders(fr["accounts.elapsed"])).toEqual(["max", "secs"]);
    expect(placeholders(fr["accounts.disconnect.confirm"])).toEqual(["email"]);
    expect(placeholders(fr["accounts.folders.missing"])).toEqual(["names"]);
    expect(placeholders(fr["accounts.folders.others.other"])).toEqual(["n"]);
  });

  it("never shows a raw placeholder when the timeout has no details", () => {
    expect(errorText("authTimedOut", { secs: 300 })).toBe(
      "Aucune réponse du navigateur après 300 s. Réessayez.",
    );
    expect(errorText("authTimedOut", null)).not.toMatch(/\{\w+\}/);
  });

  it("the desktop-only text is the same sentence for the error code and the sidebar line", () => {
    expect(fr["accounts.desktopOnly"]).toBe(fr["error.desktopOnly"]);
    expect(fr["accounts.desktopOnly"]).toBe("Disponible uniquement dans l’application de bureau.");
  });

  it("the read-only notes of the add-account dialog and the welcome card stay true since the Trash move", () => {
    expect(fr["accounts.readOnlyNote"]).toContain(
      "La connexion et l’analyse sont en lecture seule",
    );
    expect(fr["accounts.readOnlyNote"]).toContain("que si vous le confirmez");
    expect(fr["accounts.readOnlyNote"]).toContain("jamais définitivement");
    expect(fr["accounts.readOnlyNote"]).not.toMatch(/ne déplace et ne supprime aucun/);
    expect(fr["welcome.connect"]).toContain("pendant l’analyse");
  });

  it("authNotConfigured is short and the help points to GOOGLE-SETUP.md and to the retry", () => {
    expect(fr["error.authNotConfigured"]).toBe("Aucun client OAuth Google n’est configuré.");
    expect(fr["oauthHelp.step1"]).toContain("GOOGLE-SETUP.md");
    expect(fr["oauthHelp.step3"]).toContain("Réessayer");
    const restart = /redémarrez WhosMailing/;
    expect("Puis redémarrez WhosMailing.").toMatch(restart); // positive control (spec 11 I98)
    expect(fr["oauthHelp.step3"]).not.toMatch(restart);
  });

  it("no account text mentions a token, a URL or a path", () => {
    for (const [key, text] of Object.entries(fr)) {
      if (
        !key.startsWith("accounts.") &&
        !/^error\.(auth|keyring|browser|imap|network|tls|mailbox|account|invalidEmail|desktopOnly)/.test(
          key,
        )
      )
        continue;
      expect(text, key).not.toMatch(/https?:|token|jeton|[\/]Users[\/]/i);
    }
  });
});

describe("scan texts (spec 04 section 11.3)", () => {
  const specKeys = [
    "scan.start",
    "scan.resume",
    "scan.rescan",
    "scan.view",
    "scan.cancel",
    "scan.retry",
    "scan.title",
    "scan.readOnlyNote",
    "scan.notScanned",
    "scan.phase.connecting",
    "scan.phase.planning",
    "scan.phase.scanning",
    "scan.phase.finishing",
    "scan.phase.done",
    "scan.phase.stopped",
    "scan.phase.failed",
    "scan.percent",
    "scan.counts",
    "scan.rate",
    "scan.eta",
    "scan.bytesToday",
    "scan.throttled",
    "scan.stop.cancelled",
    "scan.stop.dailyBudget",
    "scan.stop.throttled",
    "scan.restarted",
    "accounts.scan.never",
    "accounts.scan.incomplete",
    "error.scanBusy",
    "error.busy",
    "error.scanRefused",
    "error.scanRefused.allMailHidden",
    "error.scanRefused.sentHidden",
    "error.scanRefused.demoDatabase",
    "error.scanRefused.mailboxTooLarge",
  ];

  it("has every key of the spec table (the counted ones in a .one and a .other form)", () => {
    for (const key of specKeys) expect(keys, key).toContain(key);
    for (const base of ["scan.connections", "scan.gaps", "scan.skipped", "accounts.scan.summary"]) {
      expect(keys, base).toContain(`${base}.one`);
      expect(keys, base).toContain(`${base}.other`);
    }
  });

  it("every scan stop reason and phase of the wire contract has its text", () => {
    for (const reason of ["cancelled", "dailyBudget", "throttled"]) {
      expect(keys).toContain(`scan.stop.${reason}`);
    }
    for (const phase of [
      "connecting",
      "planning",
      "scanning",
      "finishing",
      "done",
      "stopped",
      "failed",
    ]) {
      expect(keys).toContain(`scan.phase.${phase}`);
    }
  });

  it("fills the placeholders the components fill", () => {
    expect(placeholders(fr["scan.title"])).toEqual(["email"]);
    expect(placeholders(fr["scan.percent"])).toEqual(["percent"]);
    expect(placeholders(fr["scan.counts"])).toEqual(["done", "total"]);
    expect(placeholders(fr["scan.rate"])).toEqual(["rate"]);
    expect(placeholders(fr["scan.eta"])).toEqual(["eta"]);
    expect(placeholders(fr["scan.bytesToday"])).toEqual(["limit", "used"]);
    expect(placeholders(fr["scan.throttled"])).toEqual(["secs"]);
    expect(placeholders(fr["scan.gaps.other"])).toEqual(["n"]);
    expect(placeholders(fr["duration.minutes"])).toEqual(["m", "s"]);
  });

  it("uses the French plural of a count (0 and 1 are singular)", () => {
    expect(tp("accounts.scan.summary", 1)).toBe("1 message analysé");
    expect(tp("accounts.scan.summary", 2)).toBe("2 messages analysés");
    expect(tp("scan.connections", 1)).toBe("1 connexion");
    expect(tp("scan.gaps", 1)).toContain("1 lot n’a pas pu être lu");
  });

  it("picks the text of the refusal reason, else the generic one, else error.unknown", () => {
    const reasons = ["allMailHidden", "sentHidden", "demoDatabase", "mailboxTooLarge"] as const;
    for (const reason of reasons) {
      expect(errorText("scanRefused", { reason })).toBe(fr[`error.scanRefused.${reason}`]);
    }
    expect(errorText("scanRefused", { reason: "somethingNew" })).toBe(fr["error.scanRefused"]);
    expect(errorText("scanRefused", { reason: 3 })).toBe(fr["error.scanRefused"]);
    expect(errorText("scanRefused", null)).toBe(fr["error.scanRefused"]);
    expect(errorText("scanBusy", { reason: "allMailHidden" })).toBe(fr["error.scanBusy"]);
    expect(errorText("nope", { reason: "allMailHidden" })).toBe(fr["error.unknown"]);
    expect(errorText("scanRefused", { reason: "__proto__" })).toBe(fr["error.scanRefused"]);
  });

  it("explains how to show the hidden folders, in the wording of the spec", () => {
    expect(fr["error.scanRefused.allMailHidden"]).toContain("Paramètres Gmail > Libellés > IMAP");
    expect(fr["scan.notScanned"]).toBe("Les dossiers Spam et Corbeille ne sont pas analysés.");
  });

  it("no scan text speaks of a deletion as something WhosMailing does", () => {
    expect(fr["scan.readOnlyNote"]).toMatch(
      /L’analyse ne lit pas le contenu des messages, n’en déplace et n’en supprime aucun/,
    );
  });
});

describe("no French outside locale/", () => {
  // An accented Latin letter in code, a comment or a string is a French leak. Files that hold deliberate
  // non-ASCII test data are exempt: the mock backend, fixtures and every test.
  const accented = /(?![\x00-\x7f])\p{L}/u;
  const scanned = ["components", "treemap", "list", "state", "format", "debug", "color"].map((d) =>
    join(SRC, d),
  );
  const exempt = (f: string): boolean => isTest(f) || f.endsWith("fixtures.ts");

  it("has no accented letter in components, treemap, list, state, format, debug", () => {
    const leaks: string[] = [];
    for (const dir of scanned) {
      try {
        statSync(dir);
      } catch {
        continue;
      }
      for (const file of walk(dir).filter((f) => /\.(ts|tsx|css)$/.test(f) && !exempt(f))) {
        const text = readFileSync(file, "utf-8");
        const hit = accented.exec(text);
        if (hit) leaks.push(`${relative(SRC, file)}: ${hit[0]}`);
      }
    }
    expect(leaks).toEqual([]);
  });

  it("has none in App.tsx, main.tsx either", () => {
    for (const f of ["App.tsx", "main.tsx"])
      expect(accented.test(readFileSync(join(SRC, f), "utf-8")), f).toBe(false);
  });

  it("has none in the Rust bridge and the Tauri shell sources (when present)", () => {
    const dirs = [join(REPO, "crates", "bridge", "src"), join(REPO, "app", "src-tauri", "src")];
    for (const dir of dirs) {
      try {
        statSync(dir);
      } catch {
        continue;
      }
      for (const file of walk(dir).filter((f) => f.endsWith(".rs") && !f.endsWith("fixture.rs"))) {
        const text = readFileSync(file, "utf-8");
        // Rust sources may quote deliberate IDN test data in unit tests; only look at lines outside `mod tests`.
        const body = text.split(/#\[cfg\(test\)\]/)[0] ?? text;
        expect(accented.exec(body)?.[0] ?? "", relative(REPO, file)).toBe("");
      }
    }
  });
});

describe("trash move texts (spec 07 section 11.3)", () => {
  // The reasons of `trashRefused` (spec 07 section 9, `TrashRefusal::ALL` in the bridge).
  const reasons = [
    "demoDatabase",
    "noCompleteScan",
    "fullScanNeeded",
    "planEmpty",
    "planTooLarge",
    "planExpired",
    "planChanged",
    "confirmMismatch",
    "batchNotFound",
    "alreadyDone",
    "allMailHidden",
    "trashHidden",
    "moveUnsupported",
    "realAccountNotAllowed",
    "unprotectedPlan",
  ];

  it("has a text for every refusal reason, picked by errorText from details.reason", () => {
    for (const reason of reasons) {
      expect(keys, reason).toContain(`error.trashRefused.${reason}`);
      expect(errorText("trashRefused", { reason })).toBe(
        fr[`error.trashRefused.${reason}` as keyof typeof fr],
      );
    }
    expect(errorText("trashRefused", { reason: "unknownReason" })).toBe(fr["error.trashRefused"]);
  });

  it("has the plural pairs and the placeholders the components fill", () => {
    for (const base of [
      "trash.confirm.summary",
      "trash.result.done",
      "trash.result.partial",
      "trash.panel.moved",
    ]) {
      expect(keys, base).toContain(`${base}.one`);
      expect(keys, base).toContain(`${base}.other`);
    }
    expect(placeholders(fr["trash.confirm.summary.other"])).toEqual(["n", "size"]);
    expect(placeholders(fr["trash.confirm.leftOut"])).toEqual(["drafts", "sent", "starred"]);
    expect(placeholders(fr["trash.confirm.vanished"])).toEqual(["gone", "protected"]);
    expect(placeholders(fr["trash.run.moving"])).toEqual(["done", "total"]);
    expect(placeholders(fr["trash.panel.detail"])).toEqual(["count", "date", "size"]);
  });

  it("says Gmail's Trash keeps the mail 30 days and that nothing is deleted for good", () => {
    expect(fr["trash.confirm.where"]).toMatch(/Corbeille de Gmail.*30 jours/);
    expect(fr["trash.confirm.where"]).toMatch(/ne supprime jamais rien définitivement/);
    expect(fr["trash.result.undo"]).toMatch(/ne peut pas les restaurer/);
  });
});
