// The scripted session of spec 13.3 against the real wasm engine on a 100k demo: real stores, real data loop,
// no DOM. Needs `make wasm-pkg`. Timings are printed, not asserted (noisy).
import { describe, expect, it } from "vitest";
import { createEngineBackend } from "@/backend/engine";
import { loadNodeEngine, wasmPackageExists } from "@/backend/worker/nodeEngine";
import { runScriptedSession } from "@/test/session";

describe.skipIf(!wasmPackageExists())("scripted session (real wasm engine, 100k demo)", () => {
  it("keeps every invariant across the whole session", async () => {
    const backend = createEngineBackend(await loadNodeEngine());
    const result = await runScriptedSession(backend, {
      source: "demo",
      demoCount: 100_000,
      demoSeed: null,
    });
    expect(result.toasts).toEqual([]);
    expect(result.steps.length).toBeGreaterThanOrEqual(12);
    console.info(
      "session timings (ms):",
      result.steps.map((s) => `${s.name}=${s.ms.toFixed(0)}`).join(" "),
    );
  }, 120_000);
});
