// Entry point (spec 02-ui sections 8.3 and 12.3): fonts and styles, the store wiring, the backend boot, React.
import "@fontsource-variable/inter";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { createAccountsBackend } from "./backend/accounts";
import { createTrashBackend } from "./backend/trash";
import { createScanBackend } from "./backend/scan";
import { createBackend } from "./backend";
import { installDebugHook } from "./debug/hook";
import { accountsStore } from "./state/stores/accounts";
import { backendStore } from "./state/stores/backend";
import { toastStore } from "./state/stores/toasts";
import { toBackendError } from "./backend/backend";
import { trashStore } from "./state/stores/trash";
import { scanStore } from "./state/stores/scan";
import { languageStore } from "./state/stores/language";
import { levelStore } from "./state/stores/level";
import { startDataLoop } from "./state/flow/loop";
import { loadPrefs, savePrefs } from "./state/stores/prefs";
import { createViewStore, persistPrefs, viewStore } from "./state/stores/view";
import "./styles/tokens.css";
import "./styles/global.css";

/** Below 1100 px the detail panel starts closed unless a stored preference says otherwise (spec 7). */
const NARROW_PX = 1100;

/**
 * Connects the accounts store to this build's accounts backend (`null` in browser mode). Done before the data
 * loads, so the sidebar never flashes the "desktop only" line on the desktop.
 */
async function attachAccounts(): Promise<void> {
  try {
    accountsStore.getState().attach(await createAccountsBackend());
  } catch (e) {
    // Without the accounts backend the rest of the app works; "add an account" stays disabled.
    accountsStore.getState().attach(null);
    toastStore.getState().push({ code: toBackendError(e).code, details: null });
  }
}

/** Connects the scan store to this build's scan backend (`null` in browser mode); a failure leaves it unavailable. */
async function attachScan(): Promise<void> {
  try {
    scanStore.getState().attach(await createScanBackend());
  } catch (e) {
    scanStore.getState().attach(null);
    toastStore.getState().push({ code: toBackendError(e).code, details: null });
  }
}

/** Connects the Trash move store to this build's Trash move backend (`null` in browser mode). */
async function attachTrash(): Promise<void> {
  try {
    trashStore.getState().attach(await createTrashBackend());
  } catch (e) {
    trashStore.getState().attach(null);
    toastStore.getState().push({ code: toBackendError(e).code, details: null });
  }
}

async function boot(): Promise<void> {
  const stored = loadPrefs();
  delete stored.language; // held by the language store, started before the first render
  const seed = createViewStore({
    ...stored,
    detailOpen: stored.detailOpen ?? window.innerWidth >= NARROW_PX,
    sidebarOpen: stored.sidebarOpen ?? true,
  }).getState();
  // Apply the persisted preferences to the application store, then keep it persisted.
  viewStore.setState({
    surface: seed.surface,
    box: seed.box,
    read: seed.read,
    axes: seed.axes,
    view: seed.view,
    listSort: seed.listSort,
    sidebarOpen: seed.sidebarOpen,
    detailOpen: seed.detailOpen,
  });
  persistPrefs(viewStore, savePrefs);
  if (import.meta.env.DEV) installDebugHook();

  try {
    const backend = await createBackend();
    await attachAccounts();
    await attachScan();
    await attachTrash();
    startDataLoop({ backend, view: viewStore, level: levelStore, backendState: backendStore });
    // Browser-mode URL options (?count=, ?seed=, ?source=contract in dev) are applied by the backend itself.
    await backendStore
      .getState()
      .init(backend, { source: "auto", demoCount: null, demoSeed: null });
    void accountsStore.getState().refresh();
    void scanStore.getState().adopt();
  } catch (e) {
    backendStore.getState().fail({
      code: "backendUnavailable",
      message: e instanceof Error ? e.message : "backend failed to start",
      details: null,
    });
  }
}

const root = document.getElementById("root");
if (root) {
  // The language and `<html lang dir>` are set before the first render (spec 12 section 3).
  languageStore.getState().start(loadPrefs().language, navigator.languages ?? []);
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
  void boot();
}
