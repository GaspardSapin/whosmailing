// The add-account dialog: every phase, the form, hostile text, the French text of every error code (spec 03 sec. 14).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountsBackend } from "@/backend/accounts";
import type {
  ConnectedAccount,
  FolderList as FolderListData,
  LoginPhase,
  LoginStatus,
} from "@/backend/types";
import { IDLE_LOGIN, accountsStore } from "@/state/stores/accounts";
import { IDLE_SCAN, scanStore } from "@/state/stores/scan";
import { AccountsDialogs } from "./AccountsDialogs";

const FOLDERS: FolderListData = {
  folders: [
    {
      name: "INBOX",
      wireName: "INBOX",
      delimiter: "/",
      specialUse: null,
      isInbox: true,
      selectable: true,
    },
    {
      name: "[Gmail]/Tous les messages",
      wireName: "[Gmail]/Tous les messages",
      delimiter: "/",
      specialUse: "all",
      isInbox: false,
      selectable: true,
    },
  ],
  missingSpecialUse: [],
  dropped: 0,
  capabilities: [],
};

const NEW_ACCOUNT: ConnectedAccount = {
  id: 1,
  email: "me@gmail.com",
  method: "oauth",
  credentials: "present",
  scan: null,
};

function status(phase: LoginPhase, over: Partial<LoginStatus> = {}): LoginStatus {
  return { ...IDLE_LOGIN, phase, timeoutSecs: 300, ...over };
}

function fakeBackend(): AccountsBackend {
  return {
    list: vi.fn().mockResolvedValue([]),
    loginStart: vi.fn().mockResolvedValue(status("waitingForBrowser")),
    loginStatus: vi.fn().mockResolvedValue(status("waitingForBrowser")),
    loginCancel: vi.fn().mockResolvedValue(status("cancelled")),
    folders: vi.fn().mockResolvedValue(FOLDERS),
    logout: vi.fn().mockResolvedValue({ revoked: true, credentialsDeleted: true, method: "oauth" }),
    loginAppPassword: vi.fn(),
    openAppPasswordPage: vi.fn(),
  };
}

function show(login: LoginStatus): void {
  act(() => accountsStore.setState({ dialog: "progress", login }));
}

let backend: AccountsBackend;

beforeEach(() => {
  backend = fakeBackend();
  accountsStore.setState({
    backend,
    connected: [],
    login: IDLE_LOGIN,
    dialog: "closed",
    email: "",
    formError: null,
    foldersView: null,
    disconnect: null,
  });
});
const SCAN_INITIAL = scanStore.getState();
afterEach(() => {
  vi.useRealTimers();
  scanStore.setState(SCAN_INITIAL, true);
});

describe("the form", () => {
  it("shows the intro, the field and the read-only line; Continue needs an address", () => {
    render(<AccountsDialogs />);
    expect(screen.queryByRole("dialog")).toBeNull();
    act(() => accountsStore.getState().openForm("", "google"));
    const dialog = screen.getByRole("dialog", { name: "Ajouter un compte Gmail" });
    expect(within(dialog).getByText(/ne voit jamais votre mot de passe/)).toBeInTheDocument();
    expect(
      within(dialog).getByText(/en lecture seule\. WhosMailing ne déplace/),
    ).toBeInTheDocument();
    const input = within(dialog).getByLabelText("Adresse Gmail");
    expect(input).toHaveAttribute("placeholder", "prenom.nom@gmail.com");
    expect(input).toHaveAttribute("maxlength", "320");
    expect(input).toHaveAttribute("dir", "ltr");
    const go = within(dialog).getByRole("button", { name: "Continuer dans le navigateur" });
    expect(go).toBeDisabled();
    fireEvent.change(input, { target: { value: "   " } });
    expect(go).toBeDisabled();
    fireEvent.change(input, { target: { value: " me@gmail.com " } });
    expect(go).toBeEnabled();
  });

  it("submits the trimmed address and moves to the progress", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    fireEvent.change(screen.getByLabelText("Adresse Gmail"), {
      target: { value: " me@gmail.com " },
    });
    await act(async () => {
      fireEvent.submit(screen.getByLabelText("Adresse Gmail").closest("form") as HTMLFormElement);
    });
    expect(backend.loginStart).toHaveBeenCalledWith("me@gmail.com");
    expect(
      screen.getByText("En attente de votre autorisation dans le navigateur…"),
    ).toBeInTheDocument();
    act(() => accountsStore.getState().closeDialog());
  });

  it("prefills the address of a reconnection", () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("me@gmail.com"));
    expect(screen.getByLabelText("Adresse Gmail")).toHaveValue("me@gmail.com");
  });

  it("shows the invalidEmail field error in French and marks the field", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "form",
        email: "nope",
        formError: { code: "invalidEmail", message: "ENGLISH-MESSAGE", details: null },
      }),
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Saisissez une adresse e-mail valide.");
    expect(screen.getByLabelText("Adresse Gmail")).toHaveAttribute("aria-invalid", "true");
    expect(document.body.textContent).not.toContain("ENGLISH-MESSAGE");
  });

  it("Annuler closes the form without calling the backend", () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(backend.loginCancel).not.toHaveBeenCalled();
  });

  it("Escape closes it", () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    expect(accountsStore.getState().dialog).toBe("closed");
  });
});

describe("the page behind", () => {
  it("does not receive the keys typed in the dialog (Escape goes up a level there)", () => {
    const seen = vi.fn();
    window.addEventListener("keydown", seen);
    render(<AccountsDialogs />);
    act(() => accountsStore.getState().openForm("", "google"));
    fireEvent.keyDown(screen.getByLabelText("Adresse Gmail"), { key: "/" });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(seen).not.toHaveBeenCalled();
    window.removeEventListener("keydown", seen);
  });
});

describe("the running phases", () => {
  const PHASES: [LoginPhase, string][] = [
    ["starting", "Préparation…"],
    ["waitingForBrowser", "En attente de votre autorisation dans le navigateur…"],
    ["exchangingCode", "Échange sécurisé avec Google…"],
    ["checkingMailbox", "Vérification de la boîte aux lettres…"],
  ];

  it.each(PHASES)("%s shows its text, the elapsed bar and Cancel", (phase, text) => {
    render(<AccountsDialogs />);
    show(status(phase, { elapsedSecs: 12 }));
    expect(screen.getByRole("status")).toHaveTextContent(text);
    const bar = screen.getByRole("progressbar");
    expect(bar).toHaveAttribute("aria-valuenow", "12");
    expect(bar).toHaveAttribute("aria-valuemax", "300");
    expect(screen.getByText("12 s écoulées sur 300 s")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Annuler" })).toBeEnabled();
    expect(screen.getByText(/en lecture seule\. WhosMailing ne déplace/)).toBeInTheDocument();
  });

  it("clamps an elapsed time beyond the timeout and hides the bar when the timeout is unknown", () => {
    render(<AccountsDialogs />);
    show(status("waitingForBrowser", { elapsedSecs: 999 }));
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "300");
    show(status("starting", { timeoutSecs: 0 }));
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("Annuler cancels and shows the cancelled state with Close and Retry", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.setState({ dialog: "progress", login: status("waitingForBrowser") }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    });
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status")).toHaveTextContent("Connexion annulée.");
    expect(screen.getByRole("button", { name: "Fermer" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
  });

  it("closing with Escape during the browser step cancels the login", async () => {
    render(<AccountsDialogs />);
    show(status("waitingForBrowser"));
    await act(async () => {
      fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    });
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(backend.loginCancel).toHaveBeenCalledTimes(1);
  });
});

describe("the end states", () => {
  it("done: the account, its folders and Close", () => {
    render(<AccountsDialogs />);
    show(
      status("done", {
        account: {
          id: 1,
          email: "me@gmail.com",
          method: "oauth",
          credentials: "present",
          scan: null,
        },
        folders: FOLDERS,
      }),
    );
    expect(screen.getByRole("status")).toHaveTextContent("Compte ajouté.");
    const email = screen.getByText("me@gmail.com");
    expect(email.tagName).toBe("BDI");
    expect(email).toHaveAttribute("dir", "ltr");
    expect(screen.getByText("Boîte de réception")).toBeInTheDocument();
    expect(screen.getByText("Tous les messages")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Plus tard" }));
    expect(accountsStore.getState().dialog).toBe("closed");
    expect(backend.loginCancel).not.toHaveBeenCalled(); // a finished login is not cancelled
  });

  it("done, never scanned: the scan is the primary next step, the folders are folded away, Plus tard closes", () => {
    const start = vi.fn().mockResolvedValue(undefined);
    scanStore.setState({ backend: {} as never, starting: false, status: IDLE_SCAN, start });
    render(<AccountsDialogs />);
    show(
      status("done", {
        account: { ...NEW_ACCOUNT, id: 8 },
        folders: FOLDERS,
      }),
    );
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Dossiers détectés").closest("details")).not.toHaveAttribute(
      "open",
    );
    expect(within(dialog).queryByRole("button", { name: "Fermer" })).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Analyser ma boîte" }));
    expect(start).toHaveBeenCalledWith(8);
    expect(accountsStore.getState().dialog).toBe("closed");
  });

  it("done, never scanned, a scan already running or no scan backend: Analyser ma boîte is disabled", () => {
    scanStore.setState({ backend: null, starting: false, status: IDLE_SCAN });
    render(<AccountsDialogs />);
    show(status("done", { account: NEW_ACCOUNT, folders: FOLDERS }));
    expect(screen.getByRole("button", { name: "Analyser ma boîte" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Plus tard" })).toBeEnabled();
  });

  it("done, an account that was already scanned: the folders stay in view and the button is Fermer", () => {
    render(<AccountsDialogs />);
    show(
      status("done", {
        account: {
          ...NEW_ACCOUNT,
          scan: {
            messages: 10,
            complete: true,
            lastScanAt: 1_800_000_000,
            lastSyncAt: null,
            attachmentsDoneAt: null,
            chunksPending: 0,
            chunksFailed: 0,
            trash: null,
          },
        },
        folders: FOLDERS,
      }),
    );
    expect(screen.queryByText("Dossiers détectés")).toBeNull();
    expect(screen.queryByRole("button", { name: "Analyser ma boîte" })).toBeNull();
    expect(screen.getByRole("button", { name: "Fermer" })).toBeInTheDocument();
  });

  it("done: a hostile address is text in a ltr isolate, never markup", () => {
    const hostile = "\u05d0<img src=x onerror=alert(1)>@evil.test";
    render(<AccountsDialogs />);
    show(
      status("done", {
        account: { id: 1, email: hostile, method: "oauth", credentials: "present", scan: null },
        folders: null,
      }),
    );
    const bdi = screen.getByText(hostile);
    expect(bdi.tagName).toBe("BDI");
    expect(bdi).toHaveAttribute("dir", "ltr");
    expect(document.querySelector("img")).toBeNull();
  });

  // The French text of every code of spec 03 section 8.3, written out here independently of fr.ts.
  const ERRORS: [string, Record<string, number> | null, string][] = [
    ["authNotConfigured", null, "Aucun client OAuth Google n’est configuré."],
    ["authBusy", null, "Une connexion de compte est déjà en cours."],
    ["authTimedOut", { secs: 300 }, "Aucune réponse du navigateur après 300 s. Réessayez."],
    ["authTimedOut", null, "Aucune réponse du navigateur. Réessayez."],
    ["authDenied", null, "Google n’a pas accordé l’accès. Le compte n’a pas été ajouté."],
    [
      "authFailed",
      null,
      "La connexion à Google a échoué. Réessayez\u00a0; si le problème persiste, vérifiez la configuration OAuth.",
    ],
    [
      "authRevoked",
      null,
      "L’autorisation a expiré ou a été retirée. Reconnectez ce compte\u00a0: tant que WhosMailing est en phase de test chez Google, la connexion doit être refaite tous les 7 jours.",
    ],
    [
      "keyringUnavailable",
      null,
      "Le coffre de mots de passe du système est inaccessible\u00a0: WhosMailing ne peut ni lire ni enregistrer vos informations de connexion. Sous Windows, le Gestionnaire d’identification ne répond pas\u00a0: redémarrez l’ordinateur, puis réessayez. Sous Linux, installez un coffre de mots de passe (par exemple GNOME Keyring) et déverrouillez-le, puis réessayez.",
    ],
    ["browserUnavailable", null, "Impossible d’ouvrir le navigateur par défaut."],
    [
      "imapAuthFailed",
      null,
      "Gmail a refusé l’identification. Vérifiez l’adresse saisie et que l’accès IMAP est autorisé, puis reconnectez le compte.",
    ],
    ["networkUnavailable", null, "Impossible de joindre Google. Vérifiez la connexion Internet."],
    [
      "tlsFailed",
      null,
      "La connexion sécurisée a été refusée\u00a0: le certificat du serveur n’est pas valide. Rien n’a été envoyé.",
    ],
    ["imapProtocol", null, "Réponse inattendue du serveur Gmail."],
    ["accountNotFound", null, "Ce compte est inconnu."],
    [
      "internal",
      null,
      "Erreur interne inattendue. Réessayez\u00a0; si elle persiste, redémarrez l’application.",
    ],
    ["somethingNew", null, "Une erreur inattendue est survenue."],
  ];

  it.each(ERRORS)(
    "failed with %s shows its French text, never the English message",
    (code, details, french) => {
      render(<AccountsDialogs />);
      show(status("failed", { error: { code, message: "ENGLISH-MESSAGE", details } }));
      // `textContent`, not `toHaveTextContent`: the matcher folds the no-break spaces the French text needs.
      expect(screen.getByRole("alert").textContent).toBe(french);
      expect(screen.getByText("La connexion a échoué.")).toBeInTheDocument();
      expect(document.body.textContent).not.toContain("ENGLISH-MESSAGE");
      expect(screen.getByRole("button", { name: "Fermer" })).toBeInTheDocument();
    },
  );

  it("Retry restarts the login with the same address; tlsFailed offers no Retry", async () => {
    render(<AccountsDialogs />);
    act(() => accountsStore.setState({ email: "me@gmail.com" }));
    show(status("failed", { error: { code: "networkUnavailable", message: "x", details: null } }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Réessayer" }));
    });
    expect(backend.loginStart).toHaveBeenCalledWith("me@gmail.com");
    show(status("failed", { error: { code: "tlsFailed", message: "x", details: null } }));
    expect(screen.queryByRole("button", { name: "Réessayer" })).toBeNull();
    act(() => accountsStore.getState().closeDialog());
  });

  it("an authCancelled failure reads as the cancelled state", () => {
    render(<AccountsDialogs />);
    show(status("failed", { error: { code: "authCancelled", message: "x", details: null } }));
    expect(screen.getByRole("status")).toHaveTextContent("Connexion annulée.");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a cancelled phase says cancelled, whatever the error", () => {
    render(<AccountsDialogs />);
    show(status("cancelled", { error: { code: "authCancelled", message: "x", details: null } }));
    expect(screen.getByRole("status")).toHaveTextContent("Connexion annulée.");
  });
});

describe("the folders view of a connected account", () => {
  const account: ConnectedAccount = {
    id: 3,
    email: "me@gmail.com",
    method: "oauth",
    credentials: "present" as const,
    scan: null,
  };

  it("loading, ready and error", () => {
    render(<AccountsDialogs />);
    act(() =>
      accountsStore.setState({
        dialog: "folders",
        foldersView: { account, status: "loading", list: null, error: null },
      }),
    );
    const dialog = screen.getByRole("dialog", { name: "Dossiers" });
    expect(within(dialog).getByRole("status")).toHaveTextContent("Chargement des dossiers…");
    act(() =>
      accountsStore.setState({
        foldersView: { account, status: "ready", list: FOLDERS, error: null },
      }),
    );
    expect(within(dialog).getByText("Tous les messages")).toBeInTheDocument();
    act(() =>
      accountsStore.setState({
        foldersView: {
          account,
          status: "error",
          list: null,
          error: { code: "authRevoked", message: "x", details: null },
        },
      }),
    );
    expect(within(dialog).getByRole("alert")).toHaveTextContent("L’autorisation a expiré");
    fireEvent.click(within(dialog).getByRole("button", { name: "Fermer" }));
    expect(accountsStore.getState().dialog).toBe("closed");
  });
});

describe("nothing leaks into the dialog", () => {
  it("has no link and shows no URL in any phase", () => {
    render(<AccountsDialogs />);
    const phases: LoginPhase[] = [
      "starting",
      "waitingForBrowser",
      "exchangingCode",
      "checkingMailbox",
      "done",
      "failed",
      "cancelled",
    ];
    for (const phase of phases) {
      show(status(phase));
      expect(document.querySelector("a, [href]"), phase).toBeNull();
      expect(document.body.textContent, phase).not.toMatch(/https?:|accounts\.google|client_id/);
    }
  });
});
