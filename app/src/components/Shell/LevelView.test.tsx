import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeLevel, makeNodes } from "@/test/fixtures";
import { LevelView } from "./LevelView";

describe("LevelView", () => {
  beforeEach(() => {
    act(() => {
      viewStore.setState({
        ...DEFAULT_PREFS,
        searchApplied: "",
        search: "",
        path: [],
        selected: null,
      });
      levelStore.setState({ level: null, levelStatus: "idle" });
    });
  });
  afterEach(() => vi.useRealTimers());

  it("shows the empty state for an empty level", () => {
    act(() => levelStore.setState({ level: makeLevel([]), levelStatus: "ready" }));
    render(<LevelView />);
    expect(screen.getByText("Aucun message ne correspond \u00e0 ces filtres.")).toBeInTheDocument();
  });

  it("shows the empty search state with the query isolated in a bdi", () => {
    act(() => {
      viewStore.setState({ searchApplied: "<img src=x>" });
      levelStore.setState({ level: makeLevel([]), levelStatus: "ready" });
    });
    const { container } = render(<LevelView />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("bdi")?.textContent).toBe("<img src=x>");
    expect(container).toHaveTextContent(/Aucun r\u00e9sultat pour/);
  });

  it("shows no empty state when there are nodes", () => {
    act(() => levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" }));
    render(<LevelView />);
    expect(screen.queryByText(/Aucun/)).toBeNull();
  });

  it("shows the progress line only after 120 ms of loading (no flash)", () => {
    vi.useFakeTimers();
    act(() => levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "loading" }));
    render(<LevelView />);
    expect(screen.queryByRole("progressbar")).toBeNull();
    act(() => {
      vi.advanceTimersByTime(130);
    });
    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    act(() => levelStore.setState({ levelStatus: "ready" }));
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("a quick update never shows the progress line", () => {
    vi.useFakeTimers();
    act(() => levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "loading" }));
    render(<LevelView />);
    act(() => {
      vi.advanceTimersByTime(60);
    });
    act(() => levelStore.setState({ levelStatus: "ready" }));
    act(() => {
      vi.advanceTimersByTime(300);
    });
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("switches between the treemap and the list", () => {
    act(() => levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" }));
    const { container } = render(<LevelView />);
    expect(container.querySelector('[data-view="treemap"]')).not.toBeNull();
    act(() => viewStore.setState({ view: "list" }));
    expect(container.querySelector('[data-view="list"]')).not.toBeNull();
    expect(screen.getByRole("grid")).toBeInTheDocument();
  });
});
