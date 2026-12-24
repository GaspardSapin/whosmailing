// The treemap (spec 02-ui section 9.2): one canvas plus a visually hidden accessible mirror (one `option` per
// tile). It fills its parent, which is `position: relative` with a definite size. The layout runs on a new
// level and on resize, never on hover; painting is coalesced into one `requestAnimationFrame`.
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, MouseEvent, PointerEvent } from "react";
import type { LevelResult, Palette, Surface } from "@/backend/types";
import { Text } from "@/components/Text";
import { formatPercent, surfaceShare } from "@/format/number";
import { t } from "@/locale";
import { useBackend } from "@/state/stores/backend";
import { hoverStore } from "@/state/stores/hover";
import { levelStore, useLevel } from "@/state/stores/level";
import { useView, type Selection } from "@/state/stores/view";
import styles from "./TreemapView.module.css";
import { buildDisplayList, paint } from "./draw";
import {
  SECOND_FONT,
  TITLE_FONT,
  computeLabels,
  createMeasureCache,
  tileSecond,
  tileTitle,
  type TileLabels,
} from "./fit";
import { hitTest } from "./hit";
import { layoutTreemap, type Tile } from "./layout";
import { keySelection, moveSelection, selectionKey, type Direction } from "./nav";

// ---- module-level helpers -------------------------------------------------------------------------------

let currentTiles: readonly Tile[] = [];

/** The tiles of the last layout (read by the dev debug hook `window.__whosmailing.tiles()`). */
export function getCurrentTiles(): readonly Tile[] {
  return currentTiles;
}

let measureCtx: CanvasRenderingContext2D | null | undefined;

/** Text width from a canvas 2D context; a rough estimate where no canvas exists (tests). */
function canvasMeasure(font: string, text: string): number {
  if (measureCtx === undefined) {
    measureCtx =
      typeof document === "undefined" ? null : document.createElement("canvas").getContext("2d");
    if (measureCtx) measureCtx.direction = "ltr";
  }
  if (measureCtx === null) return text.length * 7;
  measureCtx.font = font;
  return measureCtx.measureText(text).width;
}

interface TimedLayout {
  tiles: Tile[];
  ms: number;
}

/** Runs the layout and times it (kept out of the component: `performance.now` is not a render-pure call). */
function timedLayout(
  level: LevelResult | null,
  surface: Surface,
  width: number,
  height: number,
): TimedLayout {
  const t0 = performance.now();
  const tiles =
    level === null ? [] : layoutTreemap(level.nodes, level.others, surface, width, height);
  return { tiles, ms: performance.now() - t0 };
}

const FONT_WAIT_MS = 2000;
const ARROWS: Readonly<Record<string, Direction>> = {
  ArrowLeft: "left",
  ArrowRight: "right",
  ArrowUp: "up",
  ArrowDown: "down",
};

/** Everything the paint callback reads, refreshed after each render. */
interface Latest {
  tiles: readonly Tile[];
  labels: readonly TileLabels[];
  palette: Palette | undefined;
  selected: Selection;
  width: number;
  height: number;
  dpr: number;
  fontsReady: boolean;
}

const EMPTY_LATEST: Latest = {
  tiles: [],
  labels: [],
  palette: undefined,
  selected: null,
  width: 0,
  height: 0,
  dpr: 1,
  fontsReady: false,
};

// ---- component ------------------------------------------------------------------------------------------

export function TreemapView() {
  const level = useLevel((s) => s.level);
  const levelSurface = useLevel((s) => s.levelQuery?.surface);
  const viewSurface = useView((s) => s.surface);
  const selected = useView((s) => s.selected);
  const select = useView((s) => s.select);
  const drill = useView((s) => s.drill);
  const palette = useBackend((s) => s.info?.palette);
  // The level's own surface: while a new surface is loading, the old level keeps its old figures.
  const surface = levelSurface ?? viewSurface;

  const idPrefix = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const [size, setSize] = useState({ w: 0, h: 0 });
  const [dpr, setDpr] = useState(() => window.devicePixelRatio || 1);
  const [fontsReady, setFontsReady] = useState(() => !(document.fonts as FontFaceSet | undefined));
  // Replaced (not just cleared) when a font finishes loading, so the labels are fitted again.
  const [cache, setCache] = useState(() => createMeasureCache(canvasMeasure));

  // Layout: new level or new size only (hover never reaches here).
  const timed = useMemo(
    () => timedLayout(level, surface, size.w, size.h),
    [level, surface, size.w, size.h],
  );
  const tiles = timed.tiles;
  const labels = useMemo(
    () => (fontsReady ? computeLabels(tiles, surface, cache.measure) : []),
    [tiles, surface, cache, fontsReady],
  );

  // ---- paint pipeline (all state read through refs, one rAF at a time) ----
  const latest = useRef<Latest>(EMPTY_LATEST);
  const paintRaf = useRef(0);
  const hoverRaf = useRef(0);
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const timedLevel = useRef<LevelResult | null>(null);
  const pendingLayoutMs = useRef<number | null>(null);

  const drawNow = useCallback(() => {
    const canvas = canvasRef.current;
    const state = latest.current;
    if (canvas === null || !state.fontsReady || !state.palette) return;
    if (!(state.width > 0) || !(state.height > 0)) return;
    const ctx = canvas.getContext("2d");
    if (ctx === null) return;
    const t0 = performance.now();
    const pw = Math.round(state.width * state.dpr);
    const ph = Math.round(state.height * state.dpr);
    if (canvas.width !== pw) canvas.width = pw;
    if (canvas.height !== ph) canvas.height = ph;
    const list = buildDisplayList({
      tiles: state.tiles,
      labels: state.labels,
      palette: state.palette,
      selected: state.selected,
      hoverKey: hoverStore.getState().hoverKey,
      width: state.width,
      height: state.height,
      dpr: state.dpr,
    });
    paint(ctx, list, state.dpr);
    if (pendingLayoutMs.current !== null) {
      // 0.01 ms floor: the store counts only a paint whose duration is still 0.
      levelStore
        .getState()
        .recordRender(pendingLayoutMs.current, Math.max(performance.now() - t0, 0.01));
      pendingLayoutMs.current = null;
    }
  }, []);

  const schedulePaint = useCallback(() => {
    if (paintRaf.current !== 0) return;
    paintRaf.current = requestAnimationFrame(() => {
      paintRaf.current = 0;
      drawNow();
    });
  }, [drawNow]);

  useEffect(() => {
    latest.current = {
      tiles,
      labels,
      palette,
      selected,
      width: size.w,
      height: size.h,
      dpr,
      fontsReady,
    };
    if (level !== null && level !== timedLevel.current) {
      timedLevel.current = level;
      pendingLayoutMs.current = timed.ms;
    }
    schedulePaint();
  }, [tiles, labels, palette, selected, size, dpr, fontsReady, level, timed, schedulePaint]);

  useEffect(() => {
    currentTiles = tiles;
  }, [tiles]);

  // Hover changes repaint (a pointer move inside one tile only moves the tooltip).
  useEffect(() => {
    let prev = hoverStore.getState().hoverKey;
    return hoverStore.subscribe((s) => {
      if (s.hoverKey === prev) return;
      prev = s.hoverKey;
      schedulePaint();
    });
  }, [schedulePaint]);

  // Size: the container's content box.
  useEffect(() => {
    const el = containerRef.current;
    if (el === null) return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[entries.length - 1]?.contentRect;
      if (!rect) return;
      setSize((old) =>
        old.w === rect.width && old.h === rect.height ? old : { w: rect.width, h: rect.height },
      );
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // Device pixel ratio: re-applied when the window moves to another screen or the zoom changes.
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const query = window.matchMedia(`(resolution: ${dpr}dppx)`);
    const onChange = (): void => setDpr(window.devicePixelRatio || 1);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, [dpr]);

  // Fonts: canvas does not trigger font loading, so load both faces before the first paint (spec 14.6) and
  // repaint (with fresh widths) when a face finishes loading later.
  useEffect(() => {
    const fonts = document.fonts as FontFaceSet | undefined;
    if (!fonts) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const wait = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, FONT_WAIT_MS);
    });
    void Promise.race([Promise.all([fonts.load(TITLE_FONT), fonts.load(SECOND_FONT)]), wait])
      .catch(() => undefined)
      .then(() => {
        clearTimeout(timer);
        if (!alive) return;
        setCache(createMeasureCache(canvasMeasure));
        setFontsReady(true);
      });
    const onDone = (): void => {
      setCache(createMeasureCache(canvasMeasure));
    };
    fonts.addEventListener("loadingdone", onDone);
    return () => {
      alive = false;
      clearTimeout(timer);
      fonts.removeEventListener("loadingdone", onDone);
    };
  }, []);

  useEffect(
    () => () => {
      cancelAnimationFrame(paintRaf.current);
      cancelAnimationFrame(hoverRaf.current);
      paintRaf.current = 0;
      hoverRaf.current = 0;
      currentTiles = [];
      hoverStore.getState().clearHover();
    },
    [],
  );

  // ---- pointer and keyboard ----
  const tileAt = useCallback((clientX: number, clientY: number): Tile | null => {
    const el = containerRef.current;
    if (el === null) return null;
    const rect = el.getBoundingClientRect();
    return hitTest(latest.current.tiles, clientX - rect.left, clientY - rect.top);
  }, []);

  const onPointerMove = (e: PointerEvent<HTMLDivElement>): void => {
    pointer.current = { x: e.clientX, y: e.clientY };
    if (hoverRaf.current !== 0) return;
    hoverRaf.current = requestAnimationFrame(() => {
      hoverRaf.current = 0;
      const p = pointer.current;
      if (p === null) return;
      const hit = tileAt(p.x, p.y);
      if (hit !== null) hoverStore.getState().setHover(hit.key, p.x, p.y);
      else hoverStore.getState().clearHover();
    });
  };

  const onPointerLeave = (): void => {
    pointer.current = null;
    cancelAnimationFrame(hoverRaf.current);
    hoverRaf.current = 0;
    hoverStore.getState().clearHover();
  };

  const onClick = (e: MouseEvent<HTMLDivElement>): void => {
    const hit = tileAt(e.clientX, e.clientY);
    if (hit !== null) select(keySelection(hit.key));
  };

  const onDoubleClick = (e: MouseEvent<HTMLDivElement>): void => {
    const hit = tileAt(e.clientX, e.clientY);
    if (hit?.node && hit.node.drillable) drill(hit.node);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const direction = ARROWS[e.key];
    if (direction !== undefined) {
      e.preventDefault();
      const next = moveSelection(tiles, selectionKey(selected), direction);
      if (next !== null) select(keySelection(next));
      return;
    }
    if (e.key === "Enter") {
      const key = selectionKey(selected);
      const tile = key === null ? undefined : tiles.find((x) => x.key === key);
      if (tile?.node && tile.node.drillable) {
        e.preventDefault();
        drill(tile.node);
      }
    }
    // Escape and Backspace (up one level) are handled globally by the shell.
  };

  // ---- accessible mirror ----
  const selKey = selectionKey(selected);
  const optionId = (key: Tile["key"]): string => `${idPrefix}-tile-${key}`;
  const options = useMemo(() => {
    if (level === null) return [];
    return tiles.map((tile) => {
      const item = tile.node ?? tile.others;
      const share = item === null ? 0 : surfaceShare(item, surface, level.totals);
      return {
        key: tile.key,
        text: t("treemap.option", {
          label: tileTitle(tile),
          size: tileSecond(tile, surface),
          share: formatPercent(share),
        }),
      };
    });
  }, [tiles, level, surface]);
  const activeId =
    selKey !== null && tiles.some((x) => x.key === selKey) ? optionId(selKey) : undefined;

  return (
    <div
      ref={containerRef}
      className={styles.container}
      role="listbox"
      tabIndex={0}
      aria-label={t("treemap.label", { count: tiles.length })}
      aria-activedescendant={activeId}
      onPointerMove={onPointerMove}
      onPointerLeave={onPointerLeave}
      onClick={onClick}
      onDoubleClick={onDoubleClick}
      onKeyDown={onKeyDown}
    >
      <canvas ref={canvasRef} className={styles.canvas} aria-hidden="true" />
      {options.map((o) => (
        <div
          key={o.key}
          id={optionId(o.key)}
          role="option"
          className="sr-only"
          aria-selected={o.key === selKey}
          aria-label={o.text}
        >
          <Text dir="auto">{o.text}</Text>
        </div>
      ))}
    </div>
  );
}
