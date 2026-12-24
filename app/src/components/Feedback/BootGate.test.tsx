import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backendStore } from "@/state/stores/backend";
import { makeInfo } from "@/test/fixtures";
import { BootGate } from "./BootGate";

function setBackend(state: Partial<ReturnType<typeof backendStore.getState>>): void {
  act(() =>
    backendStore.setState({ status: "idle", info: null, error: null, backend: null, ...state }),
  );
}

describe("BootGate", () => {
  beforeEach(() => setBackend({}));

  it("shows the loading state, then the app", () => {
    setBackend({ status: "loading" });
    render(
      <BootGate>
        <p>app</p>
      </BootGate>,
    );
    expect(screen.getByText(/Chargement des donn/)).toBeInTheDocument();
    expect(screen.queryByText("app")).toBeNull();
    setBackend({ status: "ready", info: makeInfo() });
    expect(screen.getByText("app")).toBeInTheDocument();
  });

  it("shows a timeout as a slow disk, never as a damaged database", () => {
    setBackend({
      status: "error",
      error: { code: "timeout", message: "x", details: { secs: 12 } },
    });
    render(
      <BootGate>
        <p>app</p>
      </BootGate>,
    );
    const text = screen.getByRole("alert").textContent ?? "";
    expect(text).toContain("12");
    expect(text).toMatch(/pas le signe/);
    expect(screen.getByRole("button", { name: "R\u00e9essayer" })).toBeInTheDocument();
  });

  it("shows corrupt as a damaged database, with Retry calling the store", () => {
    const retry = vi.fn(() => Promise.resolve());
    setBackend({
      status: "error",
      error: { code: "corrupt", message: "x", details: null },
      backend: { mode: "mock" } as never,
      retry,
    });
    render(
      <BootGate>
        <p>app</p>
      </BootGate>,
    );
    expect(screen.getByRole("alert").textContent).toMatch(/endommag/);
    fireEvent.click(screen.getByRole("button", { name: "R\u00e9essayer" }));
    expect(retry).toHaveBeenCalledTimes(1);
  });

  it("falls back to a generic message for an unknown code", () => {
    setBackend({ status: "error", error: { code: "weird", message: "<b>x</b>", details: null } });
    render(
      <BootGate>
        <p>app</p>
      </BootGate>,
    );
    const text = screen.getByRole("alert").textContent ?? "";
    expect(text).toContain("Une erreur inattendue");
    expect(text).not.toContain("<b>"); // the English backend message is never shown
  });
});
