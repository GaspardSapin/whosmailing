// Unit tests of the Tauri scan transport: command names, the `request` argument key, error mapping (spec 04 section 10).
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BackendFailure } from "@/backend/backend";
import { MOCK_IDLE } from "./scan.mock";
import { createTauriScanBackend, SCAN_COMMANDS, type InvokeFn } from "./scan.tauri";

async function failureOf(p: Promise<unknown>): Promise<BackendFailure> {
  try {
    await p;
  } catch (e) {
    expect(e).toBeInstanceOf(BackendFailure);
    return e as BackendFailure;
  }
  throw new Error("expected a rejection");
}

afterEach(() => clearMocks());

describe("createTauriScanBackend", () => {
  it("calls the three commands with the argument key of the spec", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue(MOCK_IDLE);
    const backend = await createTauriScanBackend(invoke);
    await backend.start(7);
    await backend.status();
    await backend.cancel();
    expect(invoke.mock.calls).toEqual([
      ["scan_start", { request: { accountId: 7, run: "auto" } }],
      ["scan_status", undefined],
      ["scan_cancel", undefined],
    ]);
  });

  it("sends the closed run kind of the attachments pass and nothing else", async () => {
    const invoke = vi.fn<InvokeFn>().mockResolvedValue(MOCK_IDLE);
    const backend = await createTauriScanBackend(invoke);
    await backend.start(7, "attachments");
    expect(invoke.mock.calls).toEqual([
      ["scan_start", { request: { accountId: 7, run: "attachments" } }],
    ]);
  });

  it("names the three commands of the capability manifest", () => {
    expect(Object.values(SCAN_COMMANDS).sort()).toEqual([
      "scan_cancel",
      "scan_start",
      "scan_status",
    ]);
  });

  it("returns what the command resolves with, untouched", async () => {
    const backend = await createTauriScanBackend(vi.fn<InvokeFn>().mockResolvedValue(MOCK_IDLE));
    await expect(backend.status()).resolves.toBe(MOCK_IDLE);
  });

  it("turns a serialized BackendError into a BackendFailure with its details", async () => {
    const error = { code: "scanRefused", message: "x", details: { reason: "sentHidden" } };
    const backend = await createTauriScanBackend(vi.fn<InvokeFn>().mockRejectedValue(error));
    const failure = await failureOf(backend.start(1));
    expect(failure.error).toEqual(error);
  });

  it("turns a bare string rejection (capability or argument refusal) into internal", async () => {
    const backend = await createTauriScanBackend(
      vi.fn<InvokeFn>().mockRejectedValue("scan_start not allowed"),
    );
    expect((await failureOf(backend.status())).error.code).toBe("internal");
  });
});

describe("through the real Tauri invoke (mockIPC)", () => {
  it("sends `request` to scan_start and nothing to the other two", async () => {
    const seen: { cmd: string; payload: unknown }[] = [];
    mockIPC((cmd, payload) => {
      seen.push({ cmd, payload });
      return MOCK_IDLE;
    });
    const backend = await createTauriScanBackend();
    await backend.start(3);
    await backend.status();
    await backend.cancel();
    expect(seen.map((s) => s.cmd)).toEqual(["scan_start", "scan_status", "scan_cancel"]);
    expect(seen[0]?.payload).toEqual({ request: { accountId: 3, run: "auto" } });
    expect(seen[1]?.payload).toEqual({});
    expect(seen[2]?.payload).toEqual({});
  });

  it("maps a rejected command to a BackendFailure", async () => {
    mockIPC(() => {
      throw { code: "scanBusy", message: "busy", details: null };
    });
    const backend = await createTauriScanBackend();
    expect((await failureOf(backend.start(1))).error.code).toBe("scanBusy");
  });
});
