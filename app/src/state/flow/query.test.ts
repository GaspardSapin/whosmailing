import { describe, expect, it } from "vitest";
import { buildQuery, LIST_LIMIT, limitFor, TREEMAP_LIMIT, type QueryInput } from "./query";

const base: QueryInput = {
  surface: "size",
  box: "all",
  read: "all",
  sources: null,
  axes: ["domain", "sender"],
  path: [],
  searchApplied: "",
  view: "treemap",
  listSort: { key: "count", descending: false },
};

describe("buildQuery", () => {
  it("maps every field and appends the message leaf", () => {
    const q = buildQuery(
      {
        ...base,
        surface: "count",
        box: "sent",
        read: "unread",
        sources: [0],
        path: [{ axis: "domain", key: 7, label: "apple.com" }],
      },
      TREEMAP_LIMIT,
      3,
    );
    expect(q).toEqual({
      surface: "count",
      box: "sent",
      read: "unread",
      sources: [0],
      groupBy: ["domain", "sender", "message"],
      path: [{ axis: "domain", key: 7 }],
      search: null,
      limit: 200,
      sort: "surface",
      descending: true,
      generation: 3,
    });
  });

  it("sends an empty sources array for 'all accounts'", () => {
    expect(buildQuery(base, 200, null).sources).toEqual([]);
  });

  it("does not leak the crumb label to the wire", () => {
    const q = buildQuery({ ...base, path: [{ axis: "domain", key: 1, label: "x" }] }, 200, null);
    expect(q.path[0]).toEqual({ axis: "domain", key: 1 });
  });

  it("uses the list sort only in the list view", () => {
    const tm = buildQuery(base, TREEMAP_LIMIT, null);
    expect([tm.sort, tm.descending]).toEqual(["surface", true]);
    const list = buildQuery({ ...base, view: "list" }, LIST_LIMIT, null);
    expect([list.sort, list.descending, list.limit]).toEqual(["count", false, 500]);
  });

  it("picks the limit by view", () => {
    expect(limitFor("treemap")).toBe(200);
    expect(limitFor("list")).toBe(500);
  });

  it("turns a blank search into null and trims the rest", () => {
    expect(buildQuery({ ...base, searchApplied: "   " }, 200, null).search).toBeNull();
    expect(buildQuery({ ...base, searchApplied: " app " }, 200, null).search).toBe("app");
  });

  it("clips an overlong needle to 256 code points before it goes out (the bridge answers badRequest above)", () => {
    const long = "\u00e9".repeat(1000);
    const q = buildQuery({ ...base, searchApplied: long }, 200, null);
    expect(Array.from(q.search ?? "")).toHaveLength(256);
    const emoji = "\u{1F600}".repeat(300);
    const q2 = buildQuery({ ...base, searchApplied: emoji }, 200, null);
    expect(Array.from(q2.search ?? "")).toHaveLength(256); // code points, never half a surrogate pair
    expect(buildQuery({ ...base, searchApplied: "x".repeat(256) }, 200, null).search).toHaveLength(
      256,
    );
  });
});
