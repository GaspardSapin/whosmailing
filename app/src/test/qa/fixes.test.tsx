// QA of step 2, verification of the fixes (security S2-1 bidi isolation, S2-Q2 drill guard, S2-Q3 placeholder,
// S2-3 search cap) with attacks that go beyond the tests that landed with the fixes.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ERROR_CODES } from "@/backend/backend";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { Header } from "@/components/Header/Header";
import { ListView } from "@/list/ListView";
import { errorText, fr } from "@/locale";
import { buildQuery } from "@/state/flow/query";
import { backendStore } from "@/state/stores/backend";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { createViewStore, DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNode } from "@/test/fixtures";

beforeEach(() => {
  act(() => {
    viewStore.setState({
      ...DEFAULT_PREFS,
      path: [],
      selected: null,
      sources: null,
      search: "",
      searchApplied: "",
    });
    levelStore.setState({ level: null, levelStatus: "idle" });
    hoverStore.getState().clearHover();
    backendStore.setState({ status: "ready", info: makeInfo() });
  });
});

const RTL_ADDRESS = "\u05d0paypal.com\u05d1@evil.net";

describe("S2-Q3: no raw placeholder, for any error, with any details", () => {
  const details: (Record<string, string | number> | null)[] = [
    null,
    {},
    { foo: 1 },
    { secs: 12 },
    { secs: 0 },
    { secs: "abc" },
    { SECS: 3 },
  ];
  it("errorText never contains `{name}` and never says the database is damaged unless it is `corrupt`", () => {
    for (const code of [...ERROR_CODES, "unheard-of", "", "__proto__", "constructor"]) {
      for (const d of details) {
        const text = errorText(code, d);
        expect(text, `${code} ${JSON.stringify(d)}`).not.toMatch(/\{\w+\}/);
        expect(text.length).toBeGreaterThan(0);
        if (code !== "corrupt")
          expect(text, code).not.toMatch(/corrompu|illisible|n’a pas été modifiée/);
      }
    }
    expect(errorText("timeout", { secs: 12 })).toContain("12");
    expect(errorText("timeout", null)).toBe(fr["error.timeout.plain"]);
    expect(fr["error.timeout.plain"]).not.toMatch(/endommag|corrompu/);
  });
});

describe("S2-Q2: the drill guard", () => {
  const node = (axis: "domain" | "sender" | "year" | "message", key = 1) =>
    makeNode({ key, axis, label: `n${key}`, displayLabel: `n${key}` });

  it("ignores every node whose axis is not the one of the level being extended", () => {
    const s = createViewStore({ axes: ["domain", "sender", "year"] });
    s.getState().drill(node("sender")); // wrong level at the root
    s.getState().drill(node("message"));
    s.getState().drill(node("year"));
    expect(s.getState().path).toEqual([]);
    s.getState().drill(node("domain", 4));
    s.getState().drill(node("domain", 5)); // stale node of the previous level
    s.getState().drill(makeNode({ axis: "sender", key: 6, drillable: false }));
    expect(s.getState().path.map((c) => [c.axis, c.key])).toEqual([["domain", 4]]);
    s.getState().drill(node("sender", 6));
    s.getState().drill(node("year", 7));
    s.getState().drill(node("year", 8)); // the message leaf is beyond the axes: never drillable
    expect(s.getState().path.map((c) => c.axis)).toEqual(["domain", "sender", "year"]);
    // after going up the same drill works again
    s.getState().goTo(1);
    s.getState().drill(node("sender", 9));
    expect(s.getState().path.map((c) => c.key)).toEqual([4, 9]);
  });

  it("a node of a level that an axis change made stale cannot be drilled", () => {
    const s = createViewStore({ axes: ["domain", "sender"] });
    s.getState().drill(node("domain", 1));
    s.getState().moveAxis(0, 1); // axes: sender, domain; the path is dropped
    expect(s.getState().path).toEqual([]);
    s.getState().drill(node("domain", 2)); // a tile of the old domain level
    expect(s.getState().path).toEqual([]);
    s.getState().drill(node("sender", 3));
    expect(s.getState().path.map((c) => c.axis)).toEqual(["sender"]);
    s.getState().addAxis("year");
    s.getState().drill(node("sender", 4)); // the level is now `domain`
    expect(s.getState().path).toHaveLength(1);
  });

  it("a random storm of drills, goTo and axis changes never leaves a path that disagrees with the axes", () => {
    let x = 12345;
    const rand = () => {
      x ^= x << 13;
      x >>>= 0;
      x ^= x >>> 17;
      x ^= x << 5;
      x >>>= 0;
      return x / 4294967296;
    };
    const axes = ["domain", "sender", "year", "label", "subdomain"] as const;
    const s = createViewStore({ axes: ["domain", "sender"] });
    for (let i = 0; i < 3000; i += 1) {
      const r = rand();
      const st = s.getState();
      if (r < 0.5) {
        // any node of any axis, as a stale tile could be
        st.drill(
          makeNode({
            key: 1 + Math.floor(rand() * 5),
            axis: [...axes, "message" as const][Math.floor(rand() * 6)] as "domain",
          }),
        );
      } else if (r < 0.65) st.goTo(Math.floor(rand() * 4));
      else if (r < 0.8) st.addAxis(axes[Math.floor(rand() * 5)] as "domain");
      else if (r < 0.9) st.removeAxis(Math.floor(rand() * 5));
      else st.moveAxis(Math.floor(rand() * 5), Math.floor(rand() * 5));
      const v = s.getState();
      v.path.forEach((c, k) => expect(c.axis).toBe(v.axes[k]));
      expect(v.path.length).toBeLessThanOrEqual(v.axes.length);
    }
  });
});

describe("S2-3: the search cap reaches the user", () => {
  it("the input is limited to 256 and a pasted/injected longer text still yields a query of at most 256 code points", () => {
    render(<Header />);
    const input = screen
      .getAllByRole("textbox")
      .find((e) => e.getAttribute("placeholder") !== null) as HTMLInputElement;
    expect(input.maxLength).toBe(256);
    vi.useFakeTimers();
    try {
      // jsdom does not enforce maxLength on a programmatic change: the query builder is the second line of defense
      fireEvent.change(input, { target: { value: "\u{1F600}".repeat(400) } });
      act(() => void vi.advanceTimersByTime(300));
      const q = buildQuery(viewStore.getState(), 200, null);
      expect(Array.from(q.search ?? "")).toHaveLength(256);
      fireEvent.change(input, { target: { value: "  x  " } });
      act(() => void vi.advanceTimersByTime(300));
      expect(buildQuery(viewStore.getState(), 200, null).search).toBe("x");
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("S2-1: more address-bearing surfaces keep `dir=ltr`", () => {
  const dirOf = (container: HTMLElement, text: string) =>
    [...container.querySelectorAll("bdi")].find((b) => b.textContent === text)?.getAttribute("dir");

  it("a message-axis row and tooltip (address title, date sublabel) and a subdomain row", () => {
    const message = makeNode({
      key: 7,
      axis: "message",
      label: RTL_ADDRESS,
      displayLabel: RTL_ADDRESS,
      sublabel: "2020-03-01",
      count: 1,
    });
    const sub = makeNode({
      key: 8,
      axis: "message",
      label: "x@\u05d0.example",
      displayLabel: "x@\u05d0.example",
      sublabel: "2020-03-02",
      count: 1,
    });
    levelStore.setState({ level: makeLevel([message, sub]), levelStatus: "ready" });
    const { container } = render(<ListView />);
    expect(dirOf(container, RTL_ADDRESS)).toBe("ltr");
    expect(dirOf(container, "x@\u05d0.example")).toBe("ltr");
    expect(dirOf(container, "2020-03-01")).toBe("ltr");
    act(() => hoverStore.getState().setHover(7, 5, 5));
    const tip = render(<Tooltip />);
    expect(dirOf(tip.container, RTL_ADDRESS)).toBe("ltr");
  });

  it("every other axis keeps `auto` for free text (a label starting with Hebrew is not forced left to right)", () => {
    const label = makeNode({
      key: 1,
      axis: "label",
      label: "\u05d0receipts",
      displayLabel: "\u05d0receipts",
    });
    levelStore.setState({ level: makeLevel([label]), levelStatus: "ready" });
    const { container } = render(<ListView />);
    expect(dirOf(container, "\u05d0receipts")).toBe("auto");
  });
});
