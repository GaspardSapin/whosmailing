// Development-only measurement hook (spec 02-ui section 13.4): `window.__whosmailing`, used by the orchestrator
// to check the layout against the mock-up and to record timings. Installed only when `import.meta.env.DEV`.
import type { BackendInfo } from "@/backend/types";
import { backendStore } from "@/state/stores/backend";
import { levelStore, type Timing } from "@/state/stores/level";
import { viewStore } from "@/state/stores/view";
import { getCurrentTiles } from "@/treemap/TreemapView";

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface WhosMailingDebug {
  readonly ready: boolean;
  readonly mode: string;
  readonly info: BackendInfo | null;
  state(): { view: unknown; level: unknown };
  layout(): Record<string, Rect | null>;
  tiles(): unknown[];
  readonly timings: readonly Timing[];
  exportTimings(): string;
}

declare global {
  interface Window {
    __whosmailing?: WhosMailingDebug;
  }
}

function rectOf(testId: string): Rect | null {
  const el = document.querySelector(`[data-testid="${testId}"]`);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { x: r.x, y: r.y, w: r.width, h: r.height };
}

export function installDebugHook(): void {
  const hook: WhosMailingDebug = {
    get ready() {
      const b = backendStore.getState();
      const l = levelStore.getState();
      return b.status === "ready" && l.level !== null && l.levelStatus === "ready";
    },
    get mode() {
      return backendStore.getState().backend?.mode ?? "";
    },
    get info() {
      return backendStore.getState().info;
    },
    state: () => {
      const { level, levelStatus, levelError, detailStatus } = levelStore.getState();
      const v = viewStore.getState();
      return {
        view: {
          surface: v.surface,
          box: v.box,
          read: v.read,
          axes: v.axes,
          path: v.path,
          view: v.view,
          selected: v.selected,
          search: v.searchApplied,
        },
        level: {
          status: levelStatus,
          error: levelError,
          detailStatus,
          axis: level?.axis ?? null,
          nodes: level?.nodes.length ?? 0,
          totals: level?.totals ?? null,
        },
      };
    },
    layout: () => ({
      sidebar: rectOf("sidebar"),
      header: rectOf("header"),
      treemapArea: rectOf("treemap-area"),
      detailPanel: rectOf("detail-panel"),
      trashCard: rectOf("trash-card"),
    }),
    tiles: () => getCurrentTiles().map((t) => ({ ...t, node: t.node?.label ?? null })),
    get timings() {
      return levelStore.getState().lastTimings;
    },
    exportTimings: () => {
      const info = backendStore.getState().info;
      return JSON.stringify({
        mode: info?.mode ?? "",
        count: info?.stats.rows ?? 0,
        samples: levelStore.getState().lastTimings.map((t) => ({
          kind: t.kind,
          queryMs: t.queryMs,
          layoutMs: t.layoutMs,
          paintMs: t.paintMs,
          totalMs: t.totalMs,
          elapsedUs: t.elapsedUs,
        })),
      });
    },
  };
  window.__whosmailing = hook;
}
