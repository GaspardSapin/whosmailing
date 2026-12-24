import { describe, expect, it } from "vitest";
import { makeSummary } from "@/test/trashFixtures";
import { untreated } from "./remaining";

describe("untreated", () => {
  const s = (over = {}) => makeSummary({ moved: 100, gone: 10, protected: 5, failed: 20, ...over });

  it("is the total minus moved, gone, protected and failed", () => {
    expect(untreated(500, s())).toBe(365);
  });

  it("is null when everything was settled, or more than the total (an incoherent answer)", () => {
    expect(untreated(135, s())).toBeNull();
    expect(untreated(100, s())).toBeNull();
  });

  it("is null when the total is unknown or not a safe non-negative integer", () => {
    expect(untreated(null, s())).toBeNull();
    expect(untreated(Number.NaN, s())).toBeNull();
    expect(untreated(Number.POSITIVE_INFINITY, s())).toBeNull();
    expect(untreated(-1, s())).toBeNull();
    expect(untreated(1.5, s())).toBeNull();
    expect(untreated(500, null)).toBeNull();
  });

  it("is null when a summary field is negative, fractional or not finite (it could only inflate the rest)", () => {
    expect(untreated(500, s({ moved: -5 }))).toBeNull();
    expect(untreated(500, s({ failed: -1 }))).toBeNull();
    expect(untreated(500, s({ gone: 0.5 }))).toBeNull();
    expect(untreated(500, s({ protected: Number.NaN }))).toBeNull();
  });
});
