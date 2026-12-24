// Addresses and hosts are shown in a dir=ltr isolate everywhere (security review S2-1): a Hebrew or Arabic letter
// in the local part must not reorder `x@evil.net` into `evil.net@x`. Display names and labels keep `auto`.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { act, fireEvent, render } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { DetailHeader } from "@/components/Detail/DetailHeader";
import { TopSenders } from "@/components/Detail/sections/TopSenders";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { Header } from "@/components/Header/Header";
import { AccountsSection } from "@/components/Sidebar/AccountsSection";
import { ListView } from "@/list/ListView";
import { backendStore } from "@/state/stores/backend";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNode } from "@/test/fixtures";

const ADDRESS = "\u05d0paypal.com\u05d1@evil.net";

function dirOf(container: HTMLElement, text: string): string | null {
  const el = [...container.querySelectorAll("bdi")].find((b) => b.textContent === text);
  expect(el, `a bdi holding ${text}`).toBeDefined();
  return el?.getAttribute("dir") ?? null;
}

beforeEach(() => {
  act(() => {
    viewStore.setState({ ...DEFAULT_PREFS, path: [], selected: null, sources: null });
    levelStore.setState({ level: null, levelStatus: "idle" });
    hoverStore.getState().clearHover();
    backendStore.setState({ status: "ready", info: makeInfo() });
  });
});

describe("address and host call sites pass dir=ltr", () => {
  const sender = makeNode({
    key: 3,
    axis: "sender",
    label: ADDRESS,
    displayLabel: ADDRESS,
    sublabel: "Jane",
  });

  it("list rows (title ltr, a sender's display name auto)", () => {
    levelStore.setState({ level: makeLevel([sender]), levelStatus: "ready" });
    const { container } = render(<ListView />);
    expect(dirOf(container, ADDRESS)).toBe("ltr");
    expect(dirOf(container, "Jane")).toBe("auto");
  });

  it("detail title", () => {
    const { container } = render(<DetailHeader node={sender} />);
    expect(dirOf(container, ADDRESS)).toBe("ltr");
  });

  it("detail Punycode line (ltr) and impersonation display name (auto)", () => {
    const node = makeNode({
      axis: "sender",
      label: "x@xn--bcher-kva.de",
      displayLabel: "x@b\u00fccher.de",
      impersonates: true,
      sublabel: "\u05d0 boss@corp.test",
    });
    const { container } = render(<DetailHeader node={node} />);
    expect(dirOf(container, "x@xn--bcher-kva.de")).toBe("ltr");
    expect(dirOf(container, "\u05d0 boss@corp.test")).toBe("auto");
  });

  it("top senders and their tooltip", () => {
    const { container } = render(
      <>
        <TopSenders senders={[sender]} />
        <Tooltip />
      </>,
    );
    expect(dirOf(container, ADDRESS)).toBe("ltr");
    fireEvent.focus(container.querySelector("span[tabindex]") as HTMLElement);
    expect(dirOf(container, ADDRESS)).toBe("ltr"); // both the cell and the tooltip body
    expect(
      [...container.querySelectorAll("bdi")].filter((b) => b.getAttribute("dir") === "ltr"),
    ).toHaveLength(2);
  });

  it("node tooltip title", () => {
    levelStore.setState({ level: makeLevel([sender]) });
    act(() => hoverStore.getState().setHover(3, 10, 10));
    const { container } = render(<Tooltip />);
    expect(dirOf(container, ADDRESS)).toBe("ltr");
    expect(dirOf(container, "Jane")).toBe("auto");
  });

  it("breadcrumb crumbs of the address axes; year and label crumbs stay auto", () => {
    viewStore.setState({
      axes: ["sender", "year"],
      path: [{ axis: "sender", key: 3, label: ADDRESS }],
    });
    const { container } = render(<Header />);
    expect(dirOf(container, ADDRESS)).toBe("ltr");
    viewStore.setState({
      axes: ["label", "domain"],
      path: [{ axis: "label", key: 1, label: "\u05d0receipts" }],
    });
    const second = render(<Header />);
    expect(dirOf(second.container, "\u05d0receipts")).toBe("auto");
  });

  it("the account e-mail", () => {
    backendStore.setState({
      info: makeInfo({ accounts: [{ id: 0, email: ADDRESS, sources: [0] }] }),
    });
    const { container } = render(<AccountsSection />);
    expect(dirOf(container, ADDRESS)).toBe("ltr");
  });
});

describe("every <Text> call site chooses its direction explicitly", () => {
  const src = join(dirname(fileURLToPath(import.meta.url)), "..");
  function walk(dir: string, out: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) walk(full, out);
      else out.push(full);
    }
    return out;
  }

  it("has a dir attribute on every <Text ...> element outside tests", () => {
    const missing: string[] = [];
    for (const file of walk(src).filter((f) => f.endsWith(".tsx") && !/\.test\.tsx$/.test(f))) {
      if (file.endsWith(join("components", "Text.tsx"))) continue;
      // Comments mention <Text>; only code counts.
      const text = readFileSync(file, "utf-8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/(^|[^:])\/\/[^\n]*/g, "$1");
      for (const m of text.matchAll(/<Text(?=[\s>])([^>]*)>/g)) {
        if (!/\bdir=/.test(m[1] ?? "")) missing.push(`${relative(src, file)}: ${m[0]}`);
      }
    }
    expect(missing).toEqual([]);
  });
});
