// Static checks of the design tokens: every `var(--x)` of the sources names a custom property that something defines
// (an undefined one silently falls back, which once made the welcome button white on light grey), and the colors of
// the first-run button reach WCAG 4.5:1.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..");

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, out);
    else out.push(path);
  }
  return out;
}

const sources = walk(SRC).filter(
  (f) =>
    /\.(css|ts|tsx)$/.test(f) &&
    !/\.test\.(ts|tsx)$/.test(f) &&
    !f.includes(`${join("backend", "generated")}`) &&
    !f.includes(`${join("test", "")}`),
);

describe("custom properties", () => {
  it("every var(--x) names a property that a stylesheet or a component sets", () => {
    const defined = new Set<string>();
    const used = new Map<string, string>();
    for (const file of sources) {
      const text = readFileSync(file, "utf-8");
      if (file.endsWith(".css")) {
        for (const m of text.matchAll(/(--[a-z0-9-]+)\s*:/gi)) defined.add(m[1] ?? "");
      } else {
        // Set from TSX: style={{ "--x": ... }} or style.setProperty("--x", ...).
        for (const m of text.matchAll(/["'`](--[a-z0-9-]+)["'`]\s*[:,]/gi)) defined.add(m[1] ?? "");
      }
      for (const m of text.matchAll(/var\(\s*(--[a-z0-9-]+)/gi)) {
        if (!used.has(m[1] ?? "")) used.set(m[1] ?? "", relative(SRC, file));
      }
    }
    expect(used.size).toBeGreaterThan(10);
    const undefinedVars = [...used].filter(([name]) => !defined.has(name));
    expect(undefinedVars).toEqual([]);
  });
});

function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  const channel = (v: number): number => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  return (
    0.2126 * channel((n >> 16) & 255) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255)
  );
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

describe("the welcome button colors", () => {
  it("use the tokens of the dialog's primary button and reach 4.5:1", () => {
    const tokens = readFileSync(join(SRC, "styles", "tokens.css"), "utf-8");
    const css = readFileSync(join(SRC, "components", "Welcome", "Welcome.module.css"), "utf-8");
    const block = /\.add\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    const bg = /background:\s*var\((--[a-z-]+)\)/.exec(block)?.[1];
    const ink = /(?:^|[\s;])color:\s*var\((--[a-z-]+)\)/.exec(block)?.[1];
    expect([bg, ink]).toEqual(["--btn-light", "--btn-light-ink"]);
    const value = (name: string): string =>
      new RegExp(`${name}:\\s*(#[0-9a-f]{6})`, "i").exec(tokens)?.[1] ?? "";
    expect(contrast(value(ink ?? ""), value(bg ?? ""))).toBeGreaterThanOrEqual(4.5);
  });
});
