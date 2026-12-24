import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadPrefs, PREFS_KEY, savePrefs, validatePrefs } from "./prefs";
import { resolveSelection } from "../flow/selection";
import { createViewStore, persistPrefs, type ViewStore } from "./view";
import { makeLevel, makeNode, makeNodes } from "@/test/fixtures";
import type { StoreApi } from "zustand/vanilla";

function memoryStorage(initial: Record<string, string> = {}): Storage {
  const data = new Map(Object.entries(initial));
  return {
    get length() {
      return data.size;
    },
    clear: () => data.clear(),
    getItem: (k) => data.get(k) ?? null,
    key: (i) => [...data.keys()][i] ?? null,
    removeItem: (k) => void data.delete(k),
    setItem: (k, v) => void data.set(k, v),
  };
}

describe("view store actions", () => {
  let store: StoreApi<ViewStore>;
  beforeEach(() => {
    store = createViewStore({ axes: ["domain", "sender", "year"] });
  });
  const s = () => store.getState();
  const drillInto = (axis: "domain" | "sender", key: number) =>
    s().drill({ axis, key, displayLabel: `k${key}`, drillable: true });

  it("filters keep the path", () => {
    drillInto("domain", 4);
    s().setSurface("count");
    s().setBox("sent");
    s().setRead("unread");
    s().setSources([0]);
    expect(s().path).toHaveLength(1);
    expect([s().surface, s().box, s().read, s().sources]).toEqual(["count", "sent", "unread", [0]]);
  });

  it("drill pushes a crumb with the display label and resets search and selection", () => {
    s().select({ kind: "node", key: 9 });
    s().setSearch("abc");
    s().drill({ axis: "domain", key: 4, displayLabel: "b\u00fccher.de", drillable: true });
    expect(s().path).toEqual([{ axis: "domain", key: 4, label: "b\u00fccher.de" }]);
    expect([s().search, s().searchApplied, s().selected]).toEqual(["", "", null]);
  });

  it("refuses to drill a leaf, and never past the axes", () => {
    s().drill({ axis: "domain", key: 1, displayLabel: "x", drillable: false });
    expect(s().path).toHaveLength(0);
    drillInto("domain", 1);
    drillInto("sender", 2);
    s().drill({ axis: "year", key: 2020, displayLabel: "2020", drillable: true });
    s().drill({ axis: "message", key: 5, displayLabel: "m", drillable: true });
    expect(s().path).toHaveLength(3); // axes.length: the next level is the message leaf
  });

  it("ignores a node that does not belong to the current level (stale tile, double Enter)", () => {
    const a = { axis: "domain" as const, key: 1, displayLabel: "a", drillable: true };
    s().drill(a);
    s().drill({ ...a, key: 2, displayLabel: "b" }); // still a depth-0 node while the depth-1 level loads
    expect(s().path.map((c) => c.key)).toEqual([1]);
    s().drill({ axis: "sender", key: 5, displayLabel: "s", drillable: true });
    expect(s().path.map((c) => c.axis)).toEqual(["domain", "sender"]);
    s().path.forEach((c, i) => expect(c.axis).toBe(s().axes[i]));
  });

  it("goTo cuts the path and clamps the depth", () => {
    drillInto("domain", 1);
    drillInto("sender", 2);
    s().goTo(1);
    expect(s().path.map((c) => c.key)).toEqual([1]);
    s().goTo(99);
    expect(s().path).toHaveLength(1);
    s().goTo(0);
    expect(s().path).toEqual([]);
    expect(s().selected).toBeNull();
  });

  it("adding an axis keeps the path; the message leaf is never an axis", () => {
    drillInto("domain", 1);
    s().addAxis("label");
    expect(s().axes).toEqual(["domain", "sender", "year", "label"]);
    expect(s().path).toHaveLength(1);
    s().addAxis("label"); // duplicate
    s().addAxis("message" as never);
    expect(s().axes).toHaveLength(4);
    expect(s().axes).not.toContain("message");
  });

  it("an axis change keeps the longest valid path prefix", () => {
    drillInto("domain", 1);
    drillInto("sender", 2);
    s().moveAxis(1, 2); // domain, year, sender: only `domain` still matches
    expect(s().axes).toEqual(["domain", "year", "sender"]);
    expect(s().path.map((c) => c.axis)).toEqual(["domain"]);
    s().moveAxis(0, 2); // year, sender, domain: nothing matches
    expect(s().path).toEqual([]);
  });

  it("removing the last drilled axis cuts the path, and axes never drop below one", () => {
    drillInto("domain", 1);
    drillInto("sender", 2);
    s().removeAxis(1);
    expect(s().axes).toEqual(["domain", "year"]);
    expect(s().path.map((c) => c.axis)).toEqual(["domain"]);
    s().removeAxis(1);
    s().removeAxis(0);
    expect(s().axes).toEqual(["domain"]);
  });

  it("caps the axes at five", () => {
    s().addAxis("label");
    s().addAxis("subdomain");
    expect(s().axes).toHaveLength(5);
    s().removeAxis(0);
    s().addAxis("domain");
    expect(s().axes).toHaveLength(5);
  });

  it("an axis change resets the search and the selection", () => {
    s().select({ kind: "node", key: 3 });
    s().setSearch("x");
    s().addAxis("label");
    expect([s().search, s().searchApplied, s().selected]).toEqual(["", "", null]);
  });

  it("setListSort: a new key is descending, label ascending, the same key toggles", () => {
    store = createViewStore({ listSort: { key: "surface", descending: true } });
    store.getState().setListSort("bytes");
    expect(store.getState().listSort).toEqual({ key: "bytes", descending: true });
    store.getState().setListSort("bytes");
    expect(store.getState().listSort).toEqual({ key: "bytes", descending: false });
    store.getState().setListSort("label");
    expect(store.getState().listSort).toEqual({ key: "label", descending: false });
  });

  it("panels toggle", () => {
    s().setSidebarOpen(false);
    s().setDetailOpen(false);
    expect([s().sidebarOpen, s().detailOpen]).toEqual([false, false]);
  });
});

describe("search debounce", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sets `search` at once and `searchApplied` after 150 ms (trailing)", () => {
    const store = createViewStore();
    store.getState().setSearch("a");
    vi.advanceTimersByTime(100);
    store.getState().setSearch("ap");
    vi.advanceTimersByTime(100);
    expect(store.getState().search).toBe("ap");
    expect(store.getState().searchApplied).toBe("");
    vi.advanceTimersByTime(60);
    expect(store.getState().searchApplied).toBe("ap");
  });

  it("a drill cancels a pending debounce", () => {
    const store = createViewStore();
    store.getState().setSearch("zz");
    store.getState().drill({ axis: "domain", key: 1, displayLabel: "x", drillable: true });
    vi.advanceTimersByTime(500);
    expect(store.getState().searchApplied).toBe("");
  });
});

describe("selection policy", () => {
  const level = makeLevel(makeNodes(3), {
    others: { groups: 2, count: 1, bytes: 1, unread: 0 },
  });

  it("keeps a selection that is still in the level", () => {
    expect(resolveSelection({ kind: "node", key: 2 }, level)).toEqual({ kind: "node", key: 2 });
    expect(resolveSelection({ kind: "others" }, level)).toEqual({ kind: "others" });
  });

  it("falls back to the first node", () => {
    expect(resolveSelection({ kind: "node", key: 99 }, level)).toEqual({ kind: "node", key: 1 });
    expect(resolveSelection(null, level)).toEqual({ kind: "node", key: 1 });
    expect(resolveSelection({ kind: "others" }, makeLevel(makeNodes(2)))).toEqual({
      kind: "node",
      key: 1,
    });
  });

  it("is null for an empty level", () => {
    expect(resolveSelection({ kind: "node", key: 1 }, makeLevel([]))).toBeNull();
    expect(resolveSelection(null, makeLevel([makeNode()]))).toEqual({ kind: "node", key: 1 });
  });
});

describe("prefs", () => {
  it("validates against a whitelist and drops invalid fields", () => {
    expect(
      validatePrefs({
        surface: "count",
        box: "nope",
        read: 3,
        axes: ["year", "year"],
        view: "list",
        listSort: { key: "lastDate", descending: true },
        sidebarOpen: "yes",
        detailOpen: false,
      }),
    ).toEqual({
      surface: "count",
      view: "list",
      listSort: { key: "lastDate", descending: true },
      detailOpen: false,
    });
  });

  it("rejects axes with the message leaf, too many axes, or unknown axes", () => {
    expect(validatePrefs({ axes: ["domain", "message"] })).toEqual({});
    expect(validatePrefs({ axes: [] })).toEqual({});
    expect(
      validatePrefs({ axes: ["domain", "sender", "year", "label", "subdomain", "domain"] }),
    ).toEqual({});
    expect(validatePrefs({ axes: ["domain", "bogus"] })).toEqual({});
    expect(validatePrefs({ axes: ["label", "domain"] })).toEqual({ axes: ["label", "domain"] });
    expect(validatePrefs("garbage")).toEqual({});
    expect(validatePrefs(null)).toEqual({});
    expect(validatePrefs([1, 2])).toEqual({});
  });

  it("round-trips through storage", () => {
    const storage = memoryStorage();
    const store = createViewStore({ surface: "count", axes: ["year", "domain"] });
    savePrefs(store.getState(), storage);
    expect(loadPrefs(storage)).toMatchObject({ surface: "count", axes: ["year", "domain"] });
  });

  it("survives a corrupt value and unavailable storage", () => {
    expect(loadPrefs(memoryStorage({ [PREFS_KEY]: "{not json" }))).toEqual({});
    const throwing = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
    } as unknown as Storage;
    expect(loadPrefs(throwing)).toEqual({});
    expect(() => savePrefs(createViewStore().getState(), throwing)).not.toThrow();
    expect(loadPrefs(null)).toEqual({});
  });

  it("persists only the persisted fields, and only when they change", () => {
    const store = createViewStore();
    const save = vi.fn();
    persistPrefs(store, save);
    store.getState().select({ kind: "others" }); // not persisted
    store.getState().setSearch("x"); // not persisted
    store.getState().drill({ axis: "domain", key: 1, displayLabel: "x", drillable: true }); // not persisted
    expect(save).not.toHaveBeenCalled();
    store.getState().setSurface("count");
    expect(save).toHaveBeenCalledTimes(1);
    expect(save.mock.calls[0]?.[0]).toMatchObject({ surface: "count" });
    expect(Object.keys(save.mock.calls[0]?.[0] as object).sort()).toEqual(
      ["axes", "box", "detailOpen", "listSort", "read", "sidebarOpen", "surface", "view"].sort(),
    );
  });
});
