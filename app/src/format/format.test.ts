import { describe, expect, it } from "vitest";
import { formatBytes, scaleBytes } from "./bytes";
import { dayToYear, formatDay, formatPeriod, isEmptyDay } from "./date";
import { formatInt, formatPercent, ratio, surfaceShare } from "./number";
import { nodeTitle, surfaceText } from "./text";
import { makeNode } from "@/test/fixtures";

/** Spaces of any kind (NBSP, narrow NBSP) compare as a plain space. */
const plain = (s: string): string => s.replace(/[\u00a0\u202f]/g, " ");

describe("formatBytes (spec 10 table)", () => {
  const cases: [number, string][] = [
    [952_000_000, "952 Mo"],
    [1_400_000_000, "1,4 Go"],
    [16_200_000_000, "16,2 Go"],
    [57_000_000, "57 Mo"],
    [812_000, "812 ko"],
    [0, "0 o"],
    [999, "999 o"],
    [1000, "1 ko"],
    [9_500, "10 ko"], // never a decimal for o and ko
    [9_500_000, "9,5 Mo"],
    [99_900_000_000, "99,9 Go"],
    [150_000_000_000, "150 Go"],
    [2_500_000_000_000, "2,5 To"],
  ];
  it.each(cases)("%d is %s", (bytes, expected) => {
    expect(plain(formatBytes(bytes))).toBe(expected);
  });

  it("promotes the unit when rounding reaches 1000", () => {
    expect(plain(formatBytes(999_600_000))).toBe("1,0 Go");
    expect(scaleBytes(999_600_000).unit).toBe(3);
  });

  it("is safe on garbage", () => {
    expect(plain(formatBytes(Number.NaN))).toBe("0 o");
    expect(plain(formatBytes(-5))).toBe("0 o");
    expect(plain(formatBytes(Number.POSITIVE_INFINITY))).toBe("0 o");
  });

  it("keeps the number and the unit together", () => {
    expect(formatBytes(952_000_000)).toContain("\u00a0");
  });
});

describe("numbers", () => {
  it("groups thousands with a narrow no-break space", () => {
    expect(formatInt(3733)).toBe("3\u202f733");
    expect(formatInt(123456)).toBe("123\u202f456");
    expect(formatInt(Number.NaN)).toBe("0");
  });

  it("formats a percent with one decimal and a comma", () => {
    expect(plain(formatPercent(0.059))).toBe("5,9 %");
    expect(plain(formatPercent(1))).toBe("100,0 %");
    expect(plain(formatPercent(0))).toBe("0,0 %");
  });

  it("ratio and share guard the denominator and clamp", () => {
    expect(ratio(1, 0)).toBe(0);
    expect(ratio(5, 2)).toBe(1);
    expect(ratio(-1, 2)).toBe(0);
    const totals = { count: 200, bytes: 1000, unread: 0 };
    expect(surfaceShare({ count: 50, bytes: 100 }, "size", totals)).toBeCloseTo(0.1);
    expect(surfaceShare({ count: 50, bytes: 100 }, "count", totals)).toBeCloseTo(0.25);
  });
});

describe("dates", () => {
  it("formats a day count like 16 nov. 2026", () => {
    const day = Date.UTC(2026, 10, 16) / 86_400_000;
    expect(plain(formatDay(day))).toBe("16 nov. 2026");
    expect(dayToYear(day)).toBe(2026);
  });

  it("renders the sentinels of an empty group as an en dash", () => {
    expect(formatDay(0)).toBe("\u2013");
    expect(formatDay(4294967295)).toBe("\u2013");
    expect(formatDay(Number.NaN)).toBe("\u2013");
    expect(isEmptyDay(4294967295)).toBe(true);
    expect(isEmptyDay(1)).toBe(false);
    expect(dayToYear(0)).toBe(0);
  });

  it("formats a period", () => {
    expect(plain(formatPeriod(2011, 2026))).toBe("2011 \u2192 2026");
    expect(formatPeriod(0, 0)).toBe("\u2013");
  });
});

describe("node text", () => {
  it("uses a placeholder for an empty label (id 0), never a blank", () => {
    expect(nodeTitle(makeNode({ label: "", displayLabel: "", axis: "domain" }))).toBe(
      "(domaine inconnu)",
    );
    expect(nodeTitle(makeNode({ label: "", displayLabel: "", axis: "label" }))).toBe(
      "(sans libell\u00e9)",
    );
    expect(nodeTitle(makeNode({ label: "x.com", displayLabel: "x.com" }))).toBe("x.com");
  });

  it("shows the display label, which is the Unicode host only when clean", () => {
    expect(nodeTitle(makeNode({ label: "xn--bcher-kva.de", displayLabel: "b\u00fccher.de" }))).toBe(
      "b\u00fccher.de",
    );
  });

  it("shows a size on the size surface and a message count on the count surface", () => {
    const n = { count: 3733, bytes: 952_000_000 };
    expect(plain(surfaceText(n, "size"))).toBe("952 Mo");
    expect(plain(surfaceText(n, "count"))).toBe("3 733 msg");
  });
});
