// The folder list: roles first with their French names, the other-label count, the missing special-use warning,
// hostile folder names (spec 03 section 14).
import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { FolderList as FolderListData, FolderView, SpecialUse } from "@/backend/types";
import { FolderList, roleLabel } from "./FolderList";

function folder(name: string, over: Partial<FolderView> = {}): FolderView {
  return {
    name,
    wireName: name,
    delimiter: "/",
    specialUse: null,
    isInbox: false,
    selectable: true,
    ...over,
  };
}

function list(folders: FolderView[], missing: SpecialUse[] = []): FolderListData {
  return { folders, missingSpecialUse: missing, dropped: 0, capabilities: [] };
}

function rows(): string[] {
  return within(screen.getByRole("list", { name: "Dossiers" }))
    .getAllByRole("listitem")
    .map((li) => li.textContent ?? "");
}

describe("FolderList", () => {
  it("shows the inbox first, then the roles in a fixed order, each with the server name", () => {
    render(
      <FolderList
        list={list([
          folder("[Gmail]/Corbeille", { specialUse: "trash" }),
          folder("[Gmail]/Tous les messages", { specialUse: "all" }),
          folder("INBOX", { isInbox: true }),
          folder("[Gmail]/Messages envoy\u00e9s", { specialUse: "sent" }),
          folder("[Gmail]/Suivis", { specialUse: "flagged" }),
          folder("[Gmail]/Spam", { specialUse: "junk" }),
          folder("[Gmail]/Brouillons", { specialUse: "drafts" }),
          folder("[Gmail]/Important", { specialUse: "important" }),
          folder("Archive", { specialUse: "archive" }),
        ])}
      />,
    );
    expect(rows()).toEqual([
      "Bo\u00eete de r\u00e9ceptionINBOX",
      "Tous les messages[Gmail]/Tous les messages",
      "Envoy\u00e9s[Gmail]/Messages envoy\u00e9s",
      "Corbeille[Gmail]/Corbeille",
      "Spam[Gmail]/Spam",
      "Brouillons[Gmail]/Brouillons",
      "Important[Gmail]/Important",
      "Suivis[Gmail]/Suivis",
      "ArchivesArchive",
    ]);
  });

  it("counts the other labels with the French plural; a no-select container is not a label", () => {
    const { rerender } = render(
      <FolderList
        list={list([
          folder("INBOX", { isInbox: true }),
          folder("[Gmail]", { selectable: false }),
          folder("Work"),
        ])}
      />,
    );
    expect(screen.getByText("1 autre libell\u00e9")).toBeInTheDocument();
    rerender(
      <FolderList
        list={list([folder("INBOX", { isInbox: true }), folder("A"), folder("B"), folder("C")])}
      />,
    );
    expect(screen.getByText("3 autres libell\u00e9s")).toBeInTheDocument();
    rerender(<FolderList list={list([folder("INBOX", { isInbox: true })])} />);
    expect(screen.queryByText(/libell\u00e9/)).toBeNull();
  });

  it("does not list plain labels as rows", () => {
    render(
      <FolderList list={list([folder("INBOX", { isInbox: true }), folder("Secret label")])} />,
    );
    expect(screen.queryByText("Secret label")).toBeNull();
  });

  it("warns, with the French role names, when Gmail hides special-use folders", () => {
    render(<FolderList list={list([folder("INBOX", { isInbox: true })], ["junk", "all"])} />);
    const warning = screen.getByRole("alert");
    expect(warning.textContent).toBe(
      "Dossiers masqu\u00e9s dans les r\u00e9glages IMAP de Gmail\u00a0: Tous les messages, Spam. L\u2019analyse serait incompl\u00e8te.",
    );
  });

  it("shows no warning when nothing is missing", () => {
    render(<FolderList list={list([folder("INBOX", { isInbox: true })])} />);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders hostile folder names as text in an isolate, never as markup", () => {
    const html = "<img src=x onerror=alert(1)>";
    const rtl = "\u05d0\u05d1\u05d2/\u202e\u05d3";
    const long = "x".repeat(256);
    render(
      <FolderList
        list={list([
          folder(html, { specialUse: "sent" }),
          folder(rtl, { specialUse: "trash" }),
          folder(long, { specialUse: "junk" }),
        ])}
      />,
    );
    for (const name of [html, rtl, long]) {
      const bdi = screen.getByText(name);
      expect(bdi.tagName).toBe("BDI");
      expect(bdi).toHaveAttribute("dir", "auto");
    }
    expect(document.querySelector("img")).toBeNull();
  });

  it("treats a role this build does not know as a plain label, not a crash", () => {
    const odd = folder("Odd", { specialUse: "memos" as unknown as SpecialUse });
    render(<FolderList list={list([folder("INBOX", { isInbox: true }), odd])} />);
    expect(rows()).toHaveLength(1);
    expect(screen.getByText("1 autre libell\u00e9")).toBeInTheDocument();
    expect(roleLabel("memos" as unknown as SpecialUse)).toBeNull();
  });
});
