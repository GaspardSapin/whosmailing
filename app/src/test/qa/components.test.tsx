// QA of step 2, components (spec docs/specs/02-ui.md sections 8.1, 9.3 and 11): the keyboard path that reaches
// the S2-Q2 defect through the real ListView and the real view store.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { levelStore } from "@/state/stores/level";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeLevel, makeNodes } from "@/test/fixtures";
import { ListView } from "@/list/ListView";

beforeEach(() => {
  levelStore.setState({ level: null, levelStatus: "idle" });
  viewStore.setState({
    surface: "size",
    selected: null,
    path: [],
    axes: [...DEFAULT_PREFS.axes],
    listSort: { ...DEFAULT_PREFS.listSort },
  });
});

describe("list view keyboard", () => {
  // S2-Q2 Enter twice on the list drills the stale level a second time. The first Enter pushes
  // {domain, 1}; the level of depth 1 is still loading, so the same depth-0 row is still active and the second
  // Enter pushes {domain, 1} again at index 1 (axes[1] is `sender`): the next query is pathAxisMismatch.
  it("Enter pressed twice before the next level arrives drills once", () => {
    levelStore.setState({ level: makeLevel(makeNodes(5)), levelStatus: "ready" });
    render(<ListView />);
    const grid = screen.getByRole("grid");
    act(() => grid.focus());
    fireEvent.keyDown(grid, { key: "Enter" });
    fireEvent.keyDown(grid, { key: "Enter" });
    const { path, axes } = viewStore.getState();
    path.forEach((c, i) => expect(c.axis, `path[${i}]`).toBe(axes[i]));
  });

  it("Enter then a new level: the path grows by one crumb with the displayLabel", () => {
    levelStore.setState({ level: makeLevel(makeNodes(5)), levelStatus: "ready" });
    render(<ListView />);
    const grid = screen.getByRole("grid");
    act(() => grid.focus());
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(viewStore.getState().path).toEqual([{ axis: "domain", key: 1, label: "d1.com" }]);
  });
});
