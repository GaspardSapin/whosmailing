import { t } from "@/locale";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { backendStore } from "@/state/stores/backend";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo } from "@/test/fixtures";
import { Sidebar } from "./Sidebar";

function reset(): void {
  viewStore.setState({
    ...DEFAULT_PREFS,
    axes: ["domain", "sender"],
    sources: null,
    path: [],
    search: "",
    searchApplied: "",
    selected: null,
  });
  backendStore.setState({ status: "ready", info: makeInfo(), error: null });
}

describe("Sidebar", () => {
  beforeEach(reset);

  it("renders the sections in the order of the mock-up", () => {
    render(<Sidebar />);
    const headings = ["Comptes", "Surface", "Bo\u00eete", "Lecture", "Regrouper par"].map((name) =>
      screen.getByText(name),
    );
    const positions = headings.map((h) => h.compareDocumentPosition(headings[0] as HTMLElement));
    expect(positions.slice(1).every((p) => (p & Node.DOCUMENT_POSITION_PRECEDING) !== 0)).toBe(
      true,
    );
  });

  it("segmented controls dispatch actions", () => {
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("radio", { name: "Nombre" }));
    expect(viewStore.getState().surface).toBe("count");
    fireEvent.click(screen.getByRole("radio", { name: "Envoy\u00e9s" }));
    expect(viewStore.getState().box).toBe("sent");
    fireEvent.click(screen.getByRole("radio", { name: "Non lus" }));
    expect(viewStore.getState().read).toBe("unread");
  });

  it("segmented controls follow the arrow keys and keep one tab stop", () => {
    render(<Sidebar />);
    const group = screen.getByRole("radiogroup", { name: "Surface" });
    const [size, count] = within(group).getAllByRole("radio");
    expect(size).toHaveAttribute("aria-checked", "true");
    expect(size).toHaveAttribute("tabindex", "0");
    expect(count).toHaveAttribute("tabindex", "-1");
    fireEvent.keyDown(group, { key: "ArrowRight" });
    expect(viewStore.getState().surface).toBe("count");
    fireEvent.keyDown(group, { key: "ArrowLeft" });
    expect(viewStore.getState().surface).toBe("size");
  });

  it("group-by: chevron moves up, cross removes, the leaf row has no controls", () => {
    render(<Sidebar />);
    const rows = screen.getAllByRole("listitem");
    expect(rows).toHaveLength(3); // domain, sender, the dimmed message leaf
    expect(within(rows[0] as HTMLElement).getByRole("button", { name: "Monter" })).toBeDisabled();
    fireEvent.click(within(rows[1] as HTMLElement).getByRole("button", { name: "Monter" }));
    expect(viewStore.getState().axes).toEqual(["sender", "domain"]);
    fireEvent.click(
      within(screen.getAllByRole("listitem")[0] as HTMLElement).getByRole("button", {
        name: "Retirer",
      }),
    );
    expect(viewStore.getState().axes).toEqual(["domain"]);
    // a single axis cannot be removed
    expect(
      within(screen.getAllByRole("listitem")[0] as HTMLElement).getByRole("button", {
        name: "Retirer",
      }),
    ).toBeDisabled();
    expect(within(rows[2] as HTMLElement).queryAllByRole("button")).toHaveLength(0);
  });

  it("group-by: the select adds an unused axis", () => {
    render(<Sidebar />);
    const select = screen.getByRole("combobox", { name: "Ajouter un axe" });
    const options = within(select)
      .getAllByRole("option")
      .map((o) => o.textContent);
    expect(options).toEqual(["Ajouter un axe", "Ann\u00e9e", "Libell\u00e9", "Sous-domaine"]);
    fireEvent.change(select, { target: { value: "year" } });
    expect(viewStore.getState().axes).toEqual(["domain", "sender", "year"]);
  });

  it("group-by: drag and drop reorders using only the index set at dragstart", () => {
    render(<Sidebar />);
    const rows = screen.getAllByRole("listitem");
    const data = { setData: () => {}, getData: () => "999", effectAllowed: "", dropEffect: "" };
    fireEvent.dragStart(rows[0] as HTMLElement, { dataTransfer: data });
    fireEvent.dragOver(rows[1] as HTMLElement, { dataTransfer: data });
    fireEvent.drop(rows[1] as HTMLElement, { dataTransfer: data });
    expect(viewStore.getState().axes).toEqual(["sender", "domain"]);
  });

  it("the account card toggles the sources filter; the other controls are disabled placeholders", () => {
    render(<Sidebar />);
    const card = screen.getByRole("button", { name: /D\u00e9mo/ });
    fireEvent.click(card);
    expect(viewStore.getState().sources).toEqual([0]);
    fireEvent.click(card);
    expect(viewStore.getState().sources).toBeNull();
    expect(screen.getByRole("button", { name: "Ajouter un compte" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Synchroniser" })).toBeDisabled();
    // No scan backend here, as in browser mode.
    expect(screen.getByRole("button", { name: "Synchroniser" })).toHaveAttribute(
      "title",
      t("accounts.desktopOnly"),
    );
  });

  it("shows the demo footer for a demo source and the file name for a database", () => {
    const { unmount } = render(<Sidebar />);
    expect(screen.getByText("Donn\u00e9es de d\u00e9monstration")).toBeInTheDocument();
    unmount();
    backendStore.setState({
      info: makeInfo({
        source: { kind: "database", file: "mail.db", schemaVersion: 1 },
        accounts: [{ id: 0, email: "", sources: [] }],
      }),
    });
    render(<Sidebar />);
    expect(screen.getByText("mail.db")).toBeInTheDocument();
    expect(screen.getByText("Base locale")).toBeInTheDocument();
  });
});
