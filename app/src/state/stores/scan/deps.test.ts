// The default wiring of the scan store to the application's stores: what `showAccount` and `refreshData` do to the
// backend store, the view and the accounts (spec docs/specs/04-scan.md section 11.1 point 2).
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "@/backend/backend";
import type { InitConfig } from "@/backend/types";
import { makeInfo } from "@/test/fixtures";
import { accountsStore } from "../accounts";
import { backendStore } from "../backend";
import { defaultScanDeps } from "./store";
import { viewStore } from "../view";

const LIVE = makeInfo({
  source: { kind: "database", file: "live.db" } as never,
  accounts: [
    { id: 0, email: "other@gmail.com", sources: [0] },
    { id: 1, email: "me@gmail.com", sources: [7, 8] },
  ],
});

let inits: InitConfig[];

beforeEach(() => {
  inits = [];
  const backend: Backend = {
    mode: "mock",
    init: (config) => {
      inits.push(config);
      return Promise.resolve(LIVE);
    },
    queryLevel: () => Promise.reject(new Error("unused")),
    nodeDetail: () => Promise.reject(new Error("unused")),
    dispose: () => {},
  };
  backendStore.setState({ status: "ready", info: makeInfo(), backend, revision: 0 });
  accountsStore.setState({
    connected: [
      { id: 5, email: "me@gmail.com", method: "oauth", credentials: "present", scan: null },
    ],
  });
  viewStore.setState({ sources: null, path: [] });
});

describe("defaultScanDeps", () => {
  it("refreshData reloads in place with the account source and no path or id", async () => {
    await defaultScanDeps().refreshData();
    expect(inits).toEqual([{ source: "account", demoCount: null, demoSeed: null }]);
    expect(backendStore.getState().info).toBe(LIVE);
    expect(backendStore.getState().revision).toBe(1);
    expect(backendStore.getState().status).toBe("ready");
  });

  it("showAccount goes back to the root and filters on the sources of that account's email", async () => {
    viewStore.setState({
      path: [{ axis: "domain", key: 3, label: "x" }],
      search: "abc",
      searchApplied: "abc",
    });
    await defaultScanDeps().showAccount(5);
    expect(viewStore.getState().path).toEqual([]);
    expect(viewStore.getState().search).toBe("");
    expect(viewStore.getState().sources).toEqual([7, 8]);
    expect(inits).toHaveLength(1);
  });

  it("showAccount shows every account when the email is not in the loaded data", async () => {
    accountsStore.setState({
      connected: [
        { id: 5, email: "nobody@gmail.com", method: "oauth", credentials: "present", scan: null },
      ],
    });
    viewStore.setState({ sources: [0] });
    await defaultScanDeps().showAccount(5);
    expect(viewStore.getState().sources).toBeNull();
  });

  it("showAccount rejects when the backend cannot load the account", async () => {
    backendStore.setState({
      backend: {
        mode: "mock",
        init: () => Promise.reject(new Error("unsupported")),
        queryLevel: vi.fn(),
        nodeDetail: vi.fn(),
        dispose: vi.fn(),
      },
    });
    await expect(defaultScanDeps().showAccount(5)).rejects.toThrow("unsupported");
  });

  it("uses a monotonic clock", () => {
    const deps = defaultScanDeps();
    const a = deps.now();
    expect(deps.now()).toBeGreaterThanOrEqual(a);
  });
});
