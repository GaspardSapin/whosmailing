import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { backendStore } from "@/state/stores/backend";
import { levelStore } from "@/state/stores/level";
import { trashStore } from "@/state/stores/trash";
import { DEFAULT_PREFS, viewStore } from "@/state/stores/view";
import { makeInfo, makeLevel, makeNodes } from "@/test/fixtures";
import { makeBatch } from "@/test/trashFixtures";
import { Header } from "./Header";

const TRASH_INITIAL = trashStore.getState();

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
  levelStore.setState({ level: makeLevel(makeNodes(3)), levelStatus: "ready" });
}

describe("Header", () => {
  beforeEach(reset);

  it("shows the root breadcrumb, the current axis and the subtitle", () => {
    render(<Header />);
    expect(screen.getByText("Tous les messages")).toBeInTheDocument();
    expect(screen.getByText("Domaine")).toBeInTheDocument();
    expect(screen.getByText(/Mo.*\d+.*messages$/)).toBeInTheDocument();
  });

  it("every crumb but the last is a button calling goTo", () => {
    viewStore.setState({
      path: [
        { axis: "domain", key: 1, label: "apple.com" },
        { axis: "sender", key: 2, label: "noreply@apple.com" },
      ],
    });
    render(<Header />);
    expect(screen.getByText("Message")).toBeInTheDocument(); // current level: the leaf
    fireEvent.click(screen.getByRole("button", { name: "apple.com" }));
    expect(viewStore.getState().path).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Tous les messages" }));
    expect(viewStore.getState().path).toHaveLength(0);
  });

  it("renders a hostile crumb label as text inside a bdi", () => {
    viewStore.setState({
      path: [{ axis: "domain", key: 1, label: "<img src=x onerror=alert(1)>" }],
    });
    const { container } = render(<Header />);
    expect(container.querySelector("img")).toBeNull();
    const crumb = [...container.querySelectorAll("bdi")].find((b) =>
      b.textContent?.startsWith("<img"),
    );
    expect(crumb?.textContent).toBe("<img src=x onerror=alert(1)>");
  });

  it("the view toggle switches between treemap and list", () => {
    render(<Header />);
    fireEvent.click(screen.getByRole("radio", { name: "Liste" }));
    expect(viewStore.getState().view).toBe("list");
    fireEvent.click(screen.getByRole("radio", { name: "Carte" }));
    expect(viewStore.getState().view).toBe("treemap");
  });

  it("the toggles open and close the panels", () => {
    render(<Header />);
    fireEvent.click(screen.getByRole("button", { name: "Afficher ou masquer les filtres" }));
    expect(viewStore.getState().sidebarOpen).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Afficher ou masquer le d\u00e9tail" }));
    expect(viewStore.getState().detailOpen).toBe(false);
  });

  it("the trash move card is present, aria-disabled and explains itself (browser mode here)", () => {
    render(<Header />);
    const card = screen.getByTestId("trash-card");
    expect(card).toHaveAttribute("aria-disabled", "true");
    expect(card).toHaveAttribute("title", t("trash.disabled.browser"));
    // No draft: the icon and the title only, no zero figures.
    expect(card.textContent).toBe(t("trash.title"));
    expect(card).toHaveAccessibleName(t("trash.title"));
  });

  it("the trash card shows no figure for a draft of zero messages", () => {
    act(() => {
      trashStore.setState({
        batches: {
          status: "ready",
          loadedAtMs: Date.now(),
          list: [makeBatch({ createdAt: Math.floor(Date.now() / 1000) - 60, count: 0, bytes: 0 })],
          error: null,
        },
      });
    });
    render(<Header />);
    expect(screen.getByTestId("trash-card").textContent).toBe(t("trash.title"));
    act(() => trashStore.setState(TRASH_INITIAL, true));
  });

  it("with a scanned account the card is a live button: it shows the staged draft and opens the panel", async () => {
    const openPanel = vi.fn().mockResolvedValue(undefined);
    const refreshBatches = vi.fn().mockResolvedValue(undefined);
    act(() => {
      backendStore.setState({
        status: "ready",
        info: makeInfo({
          source: { kind: "database", file: "whosmailing.db", schemaVersion: 1 },
          accounts: [{ id: 1, email: "me@gmail.com", sources: [0] }],
        }),
      });
      accountsStore.setState({
        connected: [
          {
            id: 1,
            email: "me@gmail.com",
            method: "oauth",
            credentials: "present",
            scan: {
              messages: 1,
              complete: true,
              lastScanAt: 1,
              lastSyncAt: null,
              attachmentsDoneAt: null,
              chunksPending: 0,
              chunksFailed: 0,
              trash: null,
            },
          },
        ],
      });
      trashStore.setState({
        backend: { plan: vi.fn(), batches: vi.fn(), apply: vi.fn() },
        openPanel,
        refreshBatches,
        batches: {
          status: "ready",
          loadedAtMs: Date.now(),
          list: [
            makeBatch({
              createdAt: Math.floor(Date.now() / 1000) - 60,
              count: 412,
              bytes: 25_000_000,
            }),
          ],
          error: null,
        },
      });
    });
    render(<Header />);
    const card = screen.getByTestId("trash-card");
    expect(card).toHaveAttribute("aria-disabled", "false");
    expect(card).toHaveAttribute("title", t("trash.header.open"));
    expect(card).toHaveTextContent("−412 msg");
    expect(card).toHaveAccessibleName(t("trash.title"));
    expect(refreshBatches).toHaveBeenCalledWith(1);
    fireEvent.click(card);
    expect(openPanel).toHaveBeenCalledWith(1);
    act(() => {
      trashStore.setState(TRASH_INITIAL, true);
      backendStore.setState({ info: makeInfo() });
      accountsStore.setState({ connected: [] });
    });
  });

  it("search: typing sets the search, Escape clears it, the clear button too", () => {
    vi.useFakeTimers();
    render(<Header />);
    const input = screen.getByRole("textbox", { name: "Rechercher" });
    fireEvent.change(input, { target: { value: "app" } });
    expect(viewStore.getState().search).toBe("app");
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(viewStore.getState().searchApplied).toBe("app");
    fireEvent.click(screen.getByRole("button", { name: "Effacer la recherche" }));
    expect(viewStore.getState().search).toBe("");
    fireEvent.change(input, { target: { value: "x" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(viewStore.getState().search).toBe("");
    vi.useRealTimers();
  });

  it("the search input is capped at 256 characters", () => {
    render(<Header />);
    expect(screen.getByRole("textbox", { name: "Rechercher" })).toHaveAttribute("maxlength", "256");
  });

  it("shows the multi-membership note on the label axis", () => {
    levelStore.setState({ level: makeLevel(makeNodes(2, "label"), { multiMembership: true }) });
    render(<Header />);
    expect(screen.getByText(/plusieurs libell/)).toBeInTheDocument();
  });
});

describe("Breadcrumb under pressure", () => {
  const LONG = "very-long-subdomain.outlook.example.com";

  beforeEach(() => {
    reset();
    viewStore.setState({
      path: [
        { axis: "domain", key: 1, label: LONG },
        { axis: "sender", key: 2, label: "oscar.robin@outlook.example.com" },
      ],
    });
  });

  it("never lets the current level shrink, and the earlier crumbs shrink first (root hardest)", () => {
    const css = readFileSync(
      join(dirname(fileURLToPath(import.meta.url)), "Breadcrumb.module.css"),
      "utf-8",
    );
    const rule = (name: string): string =>
      css.match(new RegExp(`\.${name} \{([^}]*)\}`))?.[1] ?? "";
    expect(rule("currentItem")).toMatch(/flex:\s*0 0 auto/);
    expect(rule("current")).toMatch(/flex:\s*none/);
    const shrink = (name: string): number => Number(/flex:\s*0 (\d+)/.exec(rule(name))?.[1] ?? "0");
    expect(shrink("root")).toBeGreaterThan(shrink("mid"));
    expect(shrink("mid")).toBeGreaterThan(0);
    expect(rule("crumbButton")).toMatch(/text-overflow:\s*ellipsis/);
    const { container } = render(<Header />);
    const items = [...container.querySelectorAll("ol > li")];
    expect(items).toHaveLength(4);
    expect(items[0]?.className).toMatch(/root/);
    expect(items[1]?.className).toMatch(/mid/);
    expect(items[3]?.className).toMatch(/currentItem/);
  });

  it("shows the full text of every crumb in the app tooltip, through <Text> with the right direction", () => {
    const { container } = render(
      <>
        <Header />
        <Tooltip />
      </>,
    );
    const tipText = (): string | undefined =>
      screen.queryByRole("tooltip")?.textContent ?? undefined;
    const tipDir = (): string | null | undefined =>
      screen.queryByRole("tooltip")?.querySelector("bdi")?.getAttribute("dir");

    fireEvent.focus(screen.getByRole("button", { name: "Tous les messages" }));
    expect(tipText()).toBe("Tous les messages");
    expect(tipDir()).toBe("auto");

    fireEvent.focus(screen.getByRole("button", { name: LONG }));
    expect(tipText()).toBe(LONG);
    expect(tipDir()).toBe("ltr");

    fireEvent.mouseEnter(screen.getByRole("button", { name: "oscar.robin@outlook.example.com" }), {
      clientX: 5,
      clientY: 5,
    });
    expect(tipText()).toBe("oscar.robin@outlook.example.com");
    expect(tipDir()).toBe("ltr");

    fireEvent.focus(screen.getByText("Message").closest("span[tabindex]") as HTMLElement);
    expect(tipText()).toBe("Message");

    fireEvent.mouseLeave(screen.getByRole("button", { name: LONG }));
    fireEvent.blur(screen.getByText("Message").closest("span[tabindex]") as HTMLElement);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(container.querySelector("[title]")?.getAttribute("title")).not.toContain(LONG); // no title attribute copy
  });

  it("a hostile crumb stays literal in the tooltip", () => {
    viewStore.setState({
      path: [{ axis: "domain", key: 1, label: "<img src=x onerror=alert(1)>" }],
    });
    const { container } = render(
      <>
        <Header />
        <Tooltip />
      </>,
    );
    fireEvent.focus(screen.getByRole("button", { name: "<img src=x onerror=alert(1)>" }));
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByRole("tooltip")).toHaveTextContent("<img src=x onerror=alert(1)>");
  });
});
