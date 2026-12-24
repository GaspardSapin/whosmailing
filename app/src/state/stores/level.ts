// The level store (spec 02-ui section 8.1): the current level, its detail and the timings. Written by the
// data loop only (`state/flow/loop/`); the UI reads it.
import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { BackendError, LevelResult, NodeDetail, Query } from "@/backend/types";

export type LoadStatus = "idle" | "loading" | "ready" | "error";

/** One measured step (spec 13.4). `layoutMs` and `paintMs` are filled by the treemap after the paint. */
export interface Timing {
  kind: "level" | "detail";
  queryMs: number;
  layoutMs: number;
  paintMs: number;
  totalMs: number;
  elapsedUs: number;
}

export const MAX_TIMINGS = 200;

export interface LevelState {
  level: LevelResult | null;
  /** The query that produced `level` (its `generation` is null; pass `level.generation` for a detail). */
  levelQuery: Query | null;
  levelStatus: LoadStatus;
  levelError: BackendError | null;
  detail: NodeDetail | null;
  detailStatus: LoadStatus;
  detailError: BackendError | null;
  lastTimings: Timing[];
  /** Adds the layout and paint durations to the newest level timing and refreshes its total. */
  recordRender(layoutMs: number, paintMs: number): void;
  pushTiming(t: Timing): void;
}

export function createLevelStore(): StoreApi<LevelState> {
  return createStore<LevelState>()((set, get) => ({
    level: null,
    levelQuery: null,
    levelStatus: "idle",
    levelError: null,
    detail: null,
    detailStatus: "idle",
    detailError: null,
    lastTimings: [],
    pushTiming: (timing) =>
      set((s) => ({ lastTimings: [...s.lastTimings, timing].slice(-MAX_TIMINGS) })),
    recordRender: (layoutMs, paintMs) => {
      const timings = get().lastTimings;
      const idx = timings.findLastIndex((x) => x.kind === "level");
      const last = timings[idx];
      if (!last || last.paintMs !== 0) return; // only the first paint after a level counts
      const updated: Timing = {
        ...last,
        layoutMs,
        paintMs,
        totalMs: last.totalMs + layoutMs + paintMs,
      };
      set({ lastTimings: timings.map((x, i) => (i === idx ? updated : x)) });
    },
  }));
}

export const levelStore = createLevelStore();

export function useLevel<T>(selector: (s: LevelState) => T): T {
  return useStore(levelStore, selector);
}
