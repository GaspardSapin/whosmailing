// The arrangement of the header next to the language button (spec 12 sections 2 and 7). jsdom does no layout, so the
// style rules themselves are checked; the sizes were looked at in a browser at 1316x804, 1000x640 and 900x600.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const header = readFileSync(join(here, "Header.module.css"), "utf8");
const menu = readFileSync(join(here, "..", "LanguageMenu", "LanguageMenu.module.css"), "utf8");

/** The body of the `@container header (max-width: <px>)` block. */
function under(px: number): string {
  const start = header.indexOf(`@container header (max-width: ${px}px)`);
  expect(start, `${px}px block`).toBeGreaterThanOrEqual(0);
  const next = header.indexOf("@container", start + 1);
  return header.slice(start, next < 0 ? undefined : next);
}

describe("header layout", () => {
  it("decides by its own width, not the window's", () => {
    expect(header).toContain("container: header / inline-size");
    expect(header).not.toContain("@media");
  });

  it("shortens the trash card in two steps, then takes two rows", () => {
    expect(under(939)).toMatch(/\.tracks\s*\{\s*display: none/);
    expect(under(719)).toMatch(/\.trashTitle\s*\{[^}]*clip-path/);
    expect(under(719)).not.toMatch(/\.trashTitle\s*\{[^}]*display: none/); // the name stays readable to a screen reader
    expect(under(599)).toContain("flex-wrap: wrap");
  });

  it("never hides the icon or the name of the language button", () => {
    expect(menu).not.toContain("display: none");
    expect(header.replace(/\/\*[\s\S]*?\*\//g, "")).not.toMatch(/language/i);
    expect(menu).toMatch(/\.root\s*\{[^}]*flex: none/);
  });
});
