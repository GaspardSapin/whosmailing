// Hover state shared by the treemap, the list and the detail panel (spec 02-ui section 8.1): which node the
// pointer is over (or which plain text, for a truncated string) and where (viewport CSS px), so the Tooltip
// can follow it.
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";

export type HoverKey = number | "others";

export interface HoverState {
  hoverKey: HoverKey | null;
  /** A full untrusted string to show in the tooltip (a truncated address); exclusive with `hoverKey`. */
  hoverText: string | null;
  /** Base direction of `hoverText`: `ltr` for an address or a host, `auto` for free text. */
  hoverDir: "ltr" | "auto";
  /** Pointer (or focused element) position in viewport CSS px. */
  x: number;
  y: number;
  setHover(key: HoverKey, x: number, y: number): void;
  setHoverText(text: string, x: number, y: number, dir?: "ltr" | "auto"): void;
  clearHover(): void;
}

export const hoverStore = createStore<HoverState>()((set, get) => ({
  hoverKey: null,
  hoverText: null,
  hoverDir: "ltr",
  x: 0,
  y: 0,
  setHover: (hoverKey, x, y) => {
    const s = get();
    if (s.hoverKey === hoverKey && s.hoverText === null && s.x === x && s.y === y) return;
    set({ hoverKey, hoverText: null, x, y });
  },
  setHoverText: (hoverText, x, y, hoverDir = "ltr") => {
    const s = get();
    if (
      s.hoverText === hoverText &&
      s.hoverDir === hoverDir &&
      s.hoverKey === null &&
      s.x === x &&
      s.y === y
    ) {
      return;
    }
    set({ hoverKey: null, hoverText, hoverDir, x, y });
  },
  clearHover: () => {
    const s = get();
    if (s.hoverKey !== null || s.hoverText !== null) set({ hoverKey: null, hoverText: null });
  },
}));

export function useHover<T>(selector: (s: HoverState) => T): T {
  return useStore(hoverStore, selector);
}
