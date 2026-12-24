import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { hoverStore } from "@/state/stores/hover";
import { levelStore } from "@/state/stores/level";
import { makeNode } from "@/test/fixtures";
import { TopSenders } from "./TopSenders";

const LONG = `${"a".repeat(80)}@very-long-domain.example.com`;

function senders() {
  return [
    makeNode({ key: 1, axis: "sender", label: LONG, displayLabel: LONG }),
    makeNode({
      key: 2,
      axis: "sender",
      label: "<img src=x onerror=alert(1)>@evil.test",
      displayLabel: "<img src=x onerror=alert(1)>@evil.test",
    }),
  ];
}

describe("TopSenders full address tooltip", () => {
  beforeEach(() => {
    act(() => {
      hoverStore.getState().clearHover();
      levelStore.setState({ level: null });
    });
  });

  it("shows the full address in the app tooltip on hover, through <Text>, and hides it on leave", () => {
    render(
      <>
        <TopSenders senders={senders()} />
        <Tooltip />
      </>,
    );
    expect(screen.queryByRole("tooltip")).toBeNull();
    const cell = screen.getByText(LONG).closest("span[tabindex]") as HTMLElement;
    fireEvent.mouseEnter(cell, { clientX: 20, clientY: 30 });
    const tip = screen.getByRole("tooltip");
    expect(tip).toHaveTextContent(LONG);
    expect(tip.querySelector("bdi")).not.toBeNull();
    fireEvent.mouseLeave(cell);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("shows it on keyboard focus and hides it on blur", () => {
    render(
      <>
        <TopSenders senders={senders()} />
        <Tooltip />
      </>,
    );
    const cell = screen.getByText(LONG).closest("span[tabindex]") as HTMLElement;
    fireEvent.focus(cell);
    expect(screen.getByRole("tooltip")).toHaveTextContent(LONG);
    fireEvent.blur(cell);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("never uses a title attribute and renders hostile text literally", () => {
    const { container } = render(
      <>
        <TopSenders senders={senders()} />
        <Tooltip />
      </>,
    );
    expect(container.querySelector("[title]")).toBeNull();
    const hostile = screen.getByText(/onerror/).closest("span[tabindex]") as HTMLElement;
    fireEvent.focus(hostile);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByRole("tooltip")).toHaveTextContent("<img src=x onerror=alert(1)>@evil.test");
  });
});
