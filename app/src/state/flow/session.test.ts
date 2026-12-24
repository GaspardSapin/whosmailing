// The scripted session of spec 13.3 against the mock backend (unit project). The same script runs against the
// real wasm engine in `session.headless.test.ts`.
import { describe, expect, it } from "vitest";
import { createMockBackend } from "@/backend/mock";
import { runScriptedSession } from "@/test/session";

describe("scripted session (mock backend)", () => {
  it("keeps every invariant across boot, filters, drills, axes, search, list and back", async () => {
    const backend = await createMockBackend({ latencyMs: 0 });
    const result = await runScriptedSession(backend, {
      source: "auto",
      demoCount: null,
      demoSeed: null,
    });
    expect(result.steps.length).toBeGreaterThanOrEqual(12);
    expect(result.toasts).toEqual([]);
  }, 60_000);
});
