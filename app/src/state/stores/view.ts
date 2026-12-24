// The view store (spec 02-ui section 8.1): filters, axes, path, selection, search, panels.
// zustand vanilla `createStore` plus a React hook; this file has no React import at module level logic.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { Axis, BoxFilter, ReadFilter, SortKey, Surface } from "@/backend/types";
import { USER_AXES, pickPrefs, type Prefs } from "./prefs";

export type UserAxis = Exclude<Axis, "message">;

/** One step of the drill-down path; `label` is the clicked node's `displayLabel`. */
export interface Crumb {
  axis: Axis;
  key: number;
  label: string;
}

export type Selection = { kind: "node"; key: number } | { kind: "others" } | null;

export interface ListSort {
  key: SortKey;
  descending: boolean;
}

export const SEARCH_DEBOUNCE_MS = 150;
export const MAX_AXES = 5;

export const DEFAULT_PREFS: Prefs = {
  surface: "size",
  box: "all",
  read: "all",
  axes: ["domain", "sender"],
  view: "treemap",
  listSort: { key: "surface", descending: true },
  sidebarOpen: true,
  detailOpen: true,
};

export interface ViewState extends Prefs {
  /** Mailbox ids, `null` = every account. */
  sources: number[] | null;
  path: Crumb[];
  search: string;
  /** `search` after the trailing debounce: what the query uses. */
  searchApplied: string;
  selected: Selection;
}

export interface ViewActions {
  setSurface(v: Surface): void;
  setBox(v: BoxFilter): void;
  setRead(v: ReadFilter): void;
  setSources(v: number[] | null): void;
  addAxis(a: UserAxis): void;
  removeAxis(index: number): void;
  moveAxis(from: number, to: number): void;
  /** Pushes a crumb for a drillable node; `label` is the node's `displayLabel`. */
  drill(node: { axis: Axis; key: number; displayLabel: string; drillable: boolean }): void;
  goTo(depth: number): void;
  setView(v: "treemap" | "list"): void;
  setListSort(key: SortKey): void;
  setSearch(text: string): void;
  select(sel: Selection): void;
  setSidebarOpen(open: boolean): void;
  setDetailOpen(open: boolean): void;
}

export type ViewStore = ViewState & ViewActions;

function commonPrefix(a: readonly string[], b: readonly string[]): number {
  let n = 0;
  while (n < a.length && n < b.length && a[n] === b[n]) n += 1;
  return n;
}

function sameAxes(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && commonPrefix(a, b) === a.length;
}

export interface ViewStoreOptions {
  debounceMs?: number;
}

/** A fresh view store (the app uses {@link viewStore}; tests create their own). */
export function createViewStore(
  initial: Partial<Prefs> = {},
  options: ViewStoreOptions = {},
): StoreApi<ViewStore> {
  const debounceMs = options.debounceMs ?? SEARCH_DEBOUNCE_MS;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const clearTimer = (): void => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };

  return createStore<ViewStore>()((set, get) => {
    /** Applies new axes: keeps the longest path prefix that still matches, resets search and selection. */
    const applyAxes = (axes: UserAxis[]): void => {
      const { axes: old, path } = get();
      if (sameAxes(old, axes)) return;
      const k = Math.min(path.length, commonPrefix(old, axes));
      clearTimer();
      set({ axes, path: path.slice(0, k), search: "", searchApplied: "", selected: null });
    };

    return {
      ...DEFAULT_PREFS,
      ...initial,
      axes: [...(initial.axes ?? DEFAULT_PREFS.axes)],
      sources: null,
      path: [],
      search: "",
      searchApplied: "",
      selected: null,

      setSurface: (surface) => set({ surface }),
      setBox: (box) => set({ box }),
      setRead: (read) => set({ read }),
      setSources: (sources) => set({ sources }),

      addAxis: (a) => {
        const { axes } = get();
        if (axes.includes(a) || axes.length >= MAX_AXES || !USER_AXES.includes(a)) return;
        applyAxes([...axes, a]);
      },
      removeAxis: (index) => {
        const { axes } = get();
        if (axes.length <= 1 || index < 0 || index >= axes.length) return;
        applyAxes(axes.filter((_, i) => i !== index));
      },
      moveAxis: (from, to) => {
        const { axes } = get();
        if (from === to || from < 0 || to < 0 || from >= axes.length || to >= axes.length) return;
        const next = [...axes];
        const [moved] = next.splice(from, 1);
        if (moved === undefined) return;
        next.splice(to, 0, moved);
        applyAxes(next);
      },

      drill: (node) => {
        const { path, axes } = get();
        // Only a node of the CURRENT level can be drilled: a stale tile (Enter twice, a double-click while the
        // next level loads) has the axis of an earlier level and would build a path that mismatches the axes.
        if (!node.drillable || path.length >= axes.length || node.axis !== axes[path.length])
          return;
        clearTimer();
        set({
          path: [...path, { axis: node.axis, key: node.key, label: node.displayLabel }],
          search: "",
          searchApplied: "",
          selected: null,
        });
      },
      goTo: (depth) => {
        const { path } = get();
        const d = Math.max(0, Math.min(depth, path.length));
        if (d === path.length) return;
        clearTimer();
        set({ path: path.slice(0, d), search: "", searchApplied: "", selected: null });
      },

      setView: (view) => set({ view }),
      setListSort: (key) => {
        const { listSort } = get();
        set({
          listSort:
            listSort.key === key
              ? { key, descending: !listSort.descending }
              : { key, descending: key !== "label" },
        });
      },

      setSearch: (text) => {
        set({ search: text });
        clearTimer();
        timer = setTimeout(() => {
          timer = null;
          set({ searchApplied: get().search });
        }, debounceMs);
      },

      select: (selected) => set({ selected }),
      setSidebarOpen: (sidebarOpen) => set({ sidebarOpen }),
      setDetailOpen: (detailOpen) => set({ detailOpen }),
    };
  });
}

/** The application's view store. */
export const viewStore = createViewStore();

/** React hook: `useView((s) => s.surface)`. */
export function useView<T>(selector: (s: ViewStore) => T): T {
  return useStore(viewStore, selector);
}

/** Writes the persisted subset of the store to storage on every change of those fields. */
export function persistPrefs(store: StoreApi<ViewStore>, save: (p: Prefs) => void): () => void {
  let last = JSON.stringify(pickPrefs(store.getState()));
  return store.subscribe((s) => {
    const next = pickPrefs(s);
    const text = JSON.stringify(next);
    if (text === last) return;
    last = text;
    save(next);
  });
}
