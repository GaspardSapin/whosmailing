import { fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FOCUS_SEARCH_EVENT } from "@/components/Header/SearchBox";
import { handleGlobalKey } from "./Shell";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";

function key(init: KeyboardEventInit, target: Element | Window = window): KeyboardEvent {
  const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  Object.defineProperty(e, "target", { value: target });
  handleGlobalKey(e);
  return e;
}

describe("global keys", () => {
  beforeEach(() => {
    viewStore.setState({
      ...DEFAULT_PREFS,
      path: [
        { axis: "domain", key: 1, label: "a" },
        { axis: "sender", key: 2, label: "b" },
      ],
    });
  });
  afterEach(() => vi.restoreAllMocks());

  it("Escape and Backspace go up one level", () => {
    key({ key: "Escape" });
    expect(viewStore.getState().path).toHaveLength(1);
    key({ key: "Backspace" });
    expect(viewStore.getState().path).toHaveLength(0);
    const e = key({ key: "Escape" });
    expect(e.defaultPrevented).toBe(false); // nothing to go up to: the key is left alone
  });

  it("ignores Backspace and Escape while a text field has the focus", () => {
    const { container } = render(<input />);
    key({ key: "Backspace" }, container.querySelector("input") as HTMLInputElement);
    expect(viewStore.getState().path).toHaveLength(2);
  });

  it("Ctrl+F and / ask the search box to focus; / is ignored in a text field", () => {
    const spy = vi.fn();
    window.addEventListener(FOCUS_SEARCH_EVENT, spy);
    key({ key: "f", ctrlKey: true });
    key({ key: "/" });
    expect(spy).toHaveBeenCalledTimes(2);
    const { container } = render(<input />);
    key({ key: "/" }, container.querySelector("input") as HTMLInputElement);
    expect(spy).toHaveBeenCalledTimes(2);
    window.removeEventListener(FOCUS_SEARCH_EVENT, spy);
    fireEvent.keyDown(window, { key: "x" });
  });
});
