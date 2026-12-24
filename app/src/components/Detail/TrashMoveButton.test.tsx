// The detail button (spec 07 section 11.2 point 1): every disabled reason, and the click that plans the selection.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BackendInfo, ConnectedAccount } from "@/backend/types";
import { t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { levelStore } from "@/state/stores/level";
import { trashStore } from "@/state/stores/trash";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { makeBatch, trashStatus } from "@/test/trashFixtures";
import { TrashMoveButton } from "./TrashMoveButton";

const INITIAL = trashStore.getState();
const DB: BackendInfo["source"] = { kind: "database", file: "whosmailing.db", schemaVersion: 1 };
const ME: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: {
    messages: 10,
    complete: true,
    lastScanAt: 1,
    lastSyncAt: null,
    attachmentsDoneAt: null,
    chunksPending: 0,
    chunksFailed: 0,
    trash: null,
  },
};
const backend = { plan: vi.fn(), batches: vi.fn(), apply: vi.fn() };

function ready(
  over: {
    source?: BackendInfo["source"];
    connected?: ConnectedAccount[];
    hasBackend?: boolean;
  } = {},
) {
  const nodes = makeNodes(3);
  act(() => {
    trashStore.setState(INITIAL, true);
    trashStore.setState({ backend: over.hasBackend === false ? null : backend });
    viewStore.setState({
      ...DEFAULT_PREFS,
      sources: null,
      path: [],
      selected: { kind: "node", key: 2 },
    });
    backendStore.setState({
      status: "ready",
      info: makeInfo({
        source: over.source ?? DB,
        accounts: [{ id: 1, email: "me@gmail.com", sources: [0] }],
      }),
    });
    accountsStore.setState({ connected: over.connected ?? [ME] });
    scanStore.setState({ status: IDLE_SCAN, starting: false });
    levelStore.setState({
      level: makeLevel(nodes, { generation: 9 }),
      levelQuery: {
        surface: "size",
        box: "all",
        read: "all",
        sources: [],
        groupBy: ["domain", "message"],
        path: [],
        search: null,
        limit: 200,
        sort: "surface",
        descending: true,
        generation: null,
      },
      levelStatus: "ready",
    });
  });
}

const button = () => screen.getByRole("button", { name: t("trash.send") });

beforeEach(() => {
  backend.plan.mockReset();
  backend.batches.mockReset().mockResolvedValue([makeBatch()]);
  backend.apply.mockReset();
});

describe("TrashMoveButton", () => {
  it("is enabled for a concrete group of a scanned account on the desktop", () => {
    ready();
    render(<TrashMoveButton />);
    expect(button()).toBeEnabled();
    expect(button()).not.toHaveAttribute("title");
  });

  it("each disabled reason has its text as the tooltip", () => {
    const cases: [Parameters<typeof ready>[0], string][] = [
      [{ hasBackend: false }, t("trash.disabled.browser")],
      [{ source: { kind: "demo", count: 5, seed: "1" } }, t("trash.disabled.demo")],
      [{ connected: [] }, t("trash.disabled.noScan")],
    ];
    for (const [setup, text] of cases) {
      ready(setup);
      const { unmount } = render(<TrashMoveButton />);
      expect(button()).toBeDisabled();
      expect(button()).toHaveAttribute("title", text);
      unmount();
    }
  });

  it("is disabled while a run works, and for the Autres bucket", () => {
    ready();
    act(() => scanStore.setState({ status: trashStatus("scanning") }));
    const { unmount } = render(<TrashMoveButton />);
    expect(button()).toHaveAttribute("title", t("trash.disabled.running"));
    unmount();
    ready();
    act(() => viewStore.setState({ selected: { kind: "others" } }));
    render(<TrashMoveButton />);
    expect(button()).toBeDisabled();
    expect(button()).toHaveAttribute("title", t("trash.disabled.others"));
  });

  it("a click plans the selected node with the current query and the level generation", () => {
    ready();
    const open = vi.fn().mockResolvedValue(undefined);
    act(() => trashStore.setState({ open }));
    render(<TrashMoveButton />);
    fireEvent.click(button());
    expect(open).toHaveBeenCalledTimes(1);
    const [accountId, query, node] = open.mock.calls[0] ?? [];
    expect(accountId).toBe(1);
    expect(query).toMatchObject({ groupBy: ["domain", "message"], generation: 9 });
    expect(node).toEqual({ axis: "domain", key: 2 });
  });
});
