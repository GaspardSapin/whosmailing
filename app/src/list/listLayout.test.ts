// The name column of the list view stays usable when a side panel takes room. jsdom does no layout, so the style
// rules are checked; the sizes were looked at in a browser at 900x600 and 1000x640 with the detail panel open.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const CSS = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "ListView.module.css"),
  "utf8",
);

function under(px: number): string {
  const start = CSS.indexOf(`@container list (max-width: ${px}px)`);
  expect(start, `${px}px block`).toBeGreaterThanOrEqual(0);
  const next = CSS.indexOf("@container", start + 1);
  return CSS.slice(start, next < 0 ? undefined : next);
}

describe("list columns", () => {
  it("drop the share, then the last date, so the name keeps the free width", () => {
    expect(CSS).toContain("container: list / inline-size");
    expect(under(619)).toContain("minmax(0, 1fr) 92px 92px 140px");
    expect(under(619)).toContain(".row > :nth-child(4)");
    expect(under(539)).toContain("minmax(0, 1fr) 84px 84px");
    expect(under(539)).toContain(".row > :nth-child(5)");
  });
});
