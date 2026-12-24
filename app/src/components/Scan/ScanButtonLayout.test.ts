// The scan buttons must grow with their label (the narrow account card wraps "Analyser les pièces jointes", and other
// languages are longer). jsdom does no layout, so the style rule itself is checked.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const CSS = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "Scan.module.css"), "utf8");

/** The declarations of the one rule whose selector list is exactly `selector`. */
function rule(selector: string): string {
  const escaped = selector.replace(/[.\\]/g, "\\$&").replace(/,\s*/g, ",\\s*");
  return new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(CSS)?.[1] ?? "";
}

describe("the scan buttons of the account card", () => {
  const style = rule(".primary,.secondary");

  it("have no fixed height, only a minimum, and padding above and below the text", () => {
    expect(style).toContain("min-height: 28px");
    expect(style).not.toMatch(/(^|\n)\s*height\s*:/);
    expect(style).toMatch(/padding: [1-9]\d*px \d+px;/);
  });

  it("never exceed the card and may break a long word", () => {
    expect(style).toContain("max-width: 100%");
    expect(style).toContain("overflow-wrap: anywhere");
    expect(style).not.toContain("white-space: nowrap");
  });
});
