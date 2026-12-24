import { describe, expect, it } from "vitest";
import { formatDuration } from "./duration";

const NBSP = "\u00a0";

describe("formatDuration", () => {
  it("shows seconds under a minute", () => {
    expect(formatDuration(0)).toBe(`0${NBSP}s`);
    expect(formatDuration(45.9)).toBe(`45${NBSP}s`);
  });

  it("shows minutes and seconds under an hour", () => {
    expect(formatDuration(60)).toBe(`1${NBSP}min 0${NBSP}s`);
    expect(formatDuration(252)).toBe(`4${NBSP}min 12${NBSP}s`);
  });

  it("shows hours and two-digit minutes from an hour on", () => {
    expect(formatDuration(3600)).toBe(`1${NBSP}h 00${NBSP}min`);
    expect(formatDuration(7500)).toBe(`2${NBSP}h 05${NBSP}min`);
  });

  it("never shows a negative or non-finite value", () => {
    expect(formatDuration(-5)).toBe(`0${NBSP}s`);
    expect(formatDuration(Number.NaN)).toBe(`0${NBSP}s`);
    expect(formatDuration(Number.POSITIVE_INFINITY)).toBe(`0${NBSP}s`);
  });
});
