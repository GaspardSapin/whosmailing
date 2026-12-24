import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toastStore } from "@/state/stores/toasts";
import { Toasts } from "./Toasts";

describe("Toasts", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    act(() => toastStore.setState({ toasts: [] }));
  });
  afterEach(() => vi.useRealTimers());

  it("shows the French text of the error code, not the backend message", () => {
    render(<Toasts />);
    act(() => toastStore.getState().push({ code: "badRequest", details: null }));
    expect(screen.getByRole("status")).toHaveTextContent("Requ\u00eate invalide.");
  });

  it("dismisses on click and by itself after a delay, and keeps at most three", () => {
    render(<Toasts />);
    act(() => {
      for (let i = 0; i < 5; i += 1)
        toastStore.getState().push({ code: "internal", details: null });
    });
    expect(screen.getAllByRole("status")).toHaveLength(3);
    fireEvent.click(screen.getAllByRole("button", { name: "Fermer" })[0] as HTMLElement);
    expect(screen.getAllByRole("status")).toHaveLength(2);
    act(() => {
      vi.advanceTimersByTime(7000);
    });
    expect(screen.queryAllByRole("status")).toHaveLength(0);
  });
});
