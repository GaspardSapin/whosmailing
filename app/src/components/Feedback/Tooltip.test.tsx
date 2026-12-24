import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeLevel, makeNode } from "@/test/fixtures";
import { Tooltip } from "./Tooltip";

describe("Tooltip", () => {
  beforeEach(() => {
    act(() => {
      viewStore.setState({ ...DEFAULT_PREFS });
      hoverStore.setState({ hoverKey: null });
    });
  });

  it("renders nothing without a hover", () => {
    const { container } = render(<Tooltip />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows the label, sublabel and figures of the hovered node", () => {
    const node = makeNode({
      key: 4,
      label: "apple.com",
      sublabel: "Apple",
      count: 3733,
      bytes: 952_000_000,
      unread: 3,
    });
    act(() => {
      levelStore.setState({
        level: makeLevel([node, makeNode({ key: 5, label: "b.com", bytes: 3_000_000_000 })]),
      });
      hoverStore.getState().setHover(4, 100, 100);
    });
    render(<Tooltip />);
    const tip = screen.getByRole("tooltip");
    expect(tip).toHaveTextContent("apple.com");
    expect(tip).toHaveTextContent("Apple");
    expect(tip).toHaveTextContent(/3\s733/);
    expect(tip).toHaveTextContent("3 non lus");
    expect(tip.querySelectorAll("bdi").length).toBeGreaterThanOrEqual(2);
  });

  it("shows a suspicious host in ASCII with the badge and the warning", () => {
    const node = makeNode({
      key: 7,
      label: "xn--pple-43d.com",
      displayLabel: "\u0430pple.com",
      suspicious: true,
    });
    act(() => {
      levelStore.setState({ level: makeLevel([node]) });
      hoverStore.getState().setHover(7, 10, 10);
    });
    render(<Tooltip />);
    const tip = screen.getByRole("tooltip");
    expect(tip).toHaveTextContent("xn--pple-43d.com");
    expect(tip).not.toHaveTextContent("\u0430pple.com");
    expect(tip).toHaveTextContent("Suspect");
    expect(tip).toHaveTextContent(/imite d.autres lettres/);
  });

  it("shows the impersonation warning", () => {
    const node = makeNode({
      key: 8,
      axis: "sender",
      label: "a@b.com",
      impersonates: true,
      sublabel: "x@y.com",
    });
    act(() => {
      levelStore.setState({ level: makeLevel([node]) });
      hoverStore.getState().setHover(8, 10, 10);
    });
    render(<Tooltip />);
    expect(screen.getByRole("tooltip")).toHaveTextContent(/autre adresse e-mail/);
  });

  it("shows the others bucket", () => {
    act(() => {
      levelStore.setState({
        level: makeLevel([makeNode()], {
          others: { groups: 12, count: 40, bytes: 4000, unread: 0 },
        }),
      });
      hoverStore.getState().setHover("others", 10, 10);
    });
    render(<Tooltip />);
    expect(screen.getByRole("tooltip")).toHaveTextContent("Autres (12 groupes)");
  });

  it("renders hostile text as text", () => {
    const node = makeNode({
      key: 9,
      label: "<img src=x onerror=alert(1)>",
      displayLabel: "<img src=x onerror=alert(1)>",
    });
    act(() => {
      levelStore.setState({ level: makeLevel([node]) });
      hoverStore.getState().setHover(9, 10, 10);
    });
    const { container } = render(<Tooltip />);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByRole("tooltip")).toHaveTextContent("<img src=x onerror=alert(1)>");
  });
});
