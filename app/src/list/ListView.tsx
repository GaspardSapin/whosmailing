// The list view (spec 02-ui section 9.3): the groups of the current level as a sortable, virtualized grid.
// Same store actions as the treemap for selection, hover and drill. Every untrusted string is a `<Text>`.
import {
  observeElementRect,
  useVirtualizer,
  type Rect,
  type Virtualizer,
} from "@tanstack/react-virtual";
import { useEffect, useId, useMemo, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { NodeView, OthersBucket } from "@/backend/types";
import { Text } from "@/components/Text";
import { ChevronDownIcon, ChevronUpIcon, WarningIcon } from "@/components/icons";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { formatInt, formatPercent, surfaceShare } from "@/format/number";
import { subTextDir, textDir } from "@/format/text";
import { t, tp } from "@/locale";
import { useBackend } from "@/state/stores/backend";
import { hoverStore } from "@/state/stores/hover";
import { useLevel } from "@/state/stores/level";
import { useView } from "@/state/stores/view";
import { COLUMNS, HEADER_HEIGHT, OVERSCAN, ROW_HEIGHT, ariaSortOf } from "./columns";
import styles from "./ListView.module.css";
import { rowTitle } from "./title";

type Row = { kind: "node"; node: NodeView } | { kind: "others"; others: OthersBucket };

/** Size assumed for the scroll container before it is measured, and when it measures zero (jsdom, hidden). */
const FALLBACK_RECT: Rect = { width: 800, height: 600 };

const rowId = (row: Row): string => (row.kind === "others" ? "others" : `n${row.node.key}`);

/** The default measurement, except that a zero-sized container counts as `FALLBACK_RECT`. */
function observeRectWithFallback(
  instance: Virtualizer<HTMLDivElement, Element>,
  cb: (rect: Rect) => void,
): void | (() => void) {
  return observeElementRect(instance, (rect) => {
    cb(rect.height > 0 ? rect : FALLBACK_RECT);
  });
}

export function ListView() {
  const uid = useId();
  const level = useLevel((s) => s.level);
  const surface = useView((s) => s.surface);
  const selected = useView((s) => s.selected);
  const select = useView((s) => s.select);
  const drill = useView((s) => s.drill);
  const listSort = useView((s) => s.listSort);
  const setListSort = useView((s) => s.setListSort);
  const othersColor = useBackend((s) => s.info?.palette.others);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);

  const rows = useMemo<Row[]>(() => {
    if (level === null) return [];
    const list: Row[] = level.nodes.map((node) => ({ kind: "node", node }));
    if (level.others !== null) list.push({ kind: "others", others: level.others });
    return list;
  }, [level]);

  // react-hooks/incompatible-library warns here: useVirtualizer returns functions React Compiler cannot memoize.
  // Accepted: the component works as written (nothing is passed to memoized children) and the rule stays on.
  const virtualizer = useVirtualizer<HTMLDivElement, Element>({
    count: rows.length,
    getScrollElement: () => scrollEl,
    estimateSize: () => ROW_HEIGHT,
    overscan: OVERSCAN,
    scrollMargin: HEADER_HEIGHT,
    scrollPaddingStart: HEADER_HEIGHT,
    initialRect: FALLBACK_RECT,
    observeElementRect: observeRectWithFallback,
    getItemKey: (index) => {
      const row = rows[index];
      return row ? rowId(row) : index;
    },
  });

  // The pointer leaving the list (or the list unmounting) must not leave a stale tooltip.
  useEffect(() => () => hoverStore.getState().clearHover(), []);

  if (level === null) return null;

  const selectedId =
    selected === null ? null : selected.kind === "others" ? "others" : `n${selected.key}`;
  const activeIndex = (() => {
    for (const id of [activeId, selectedId]) {
      if (id === null) continue;
      const found = rows.findIndex((r) => rowId(r) === id);
      if (found >= 0) return found;
    }
    return rows.length > 0 ? 0 : -1;
  })();
  const activeRow = activeIndex >= 0 ? rows[activeIndex] : undefined;

  const choose = (row: Row): void => {
    setActiveId(rowId(row));
    select(row.kind === "others" ? { kind: "others" } : { kind: "node", key: row.node.key });
  };

  const moveTo = (index: number): void => {
    const clamped = Math.max(0, Math.min(rows.length - 1, index));
    const row = rows[clamped];
    if (!row) return;
    setActiveId(rowId(row));
    virtualizer.scrollToIndex(clamped);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    // Keys pressed on a header button belong to that button.
    if (e.target !== e.currentTarget || rows.length === 0) return;
    const viewport = virtualizer.scrollRect?.height ?? FALLBACK_RECT.height;
    const page = Math.max(1, Math.floor((viewport - HEADER_HEIGHT) / ROW_HEIGHT) - 1);
    switch (e.key) {
      case "ArrowDown":
        moveTo(activeIndex + 1);
        break;
      case "ArrowUp":
        moveTo(activeIndex - 1);
        break;
      case "PageDown":
        moveTo(activeIndex + page);
        break;
      case "PageUp":
        moveTo(activeIndex - page);
        break;
      case "Home":
        moveTo(0);
        break;
      case "End":
        moveTo(rows.length - 1);
        break;
      case "Enter":
        if (activeRow?.kind === "node") drill(activeRow.node);
        break;
      case " ":
        if (activeRow) choose(activeRow);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  const onHover = (row: Row, e: MouseEvent): void => {
    hoverStore
      .getState()
      .setHover(row.kind === "others" ? "others" : row.node.key, e.clientX, e.clientY);
  };

  const truncated = level.groupCount > level.nodes.length;

  return (
    <div className={styles.root}>
      <div
        ref={setScrollEl}
        className={styles.grid}
        role="grid"
        tabIndex={0}
        aria-label={t("list.label")}
        aria-rowcount={rows.length + 1}
        aria-colcount={COLUMNS.length}
        aria-activedescendant={activeIndex >= 0 ? `${uid}-r${activeIndex}` : undefined}
        onKeyDown={onKeyDown}
      >
        <div role="row" aria-rowindex={1} className={styles.header}>
          {COLUMNS.map((col, c) => {
            const sort = ariaSortOf(col, listSort, surface);
            return (
              <div
                key={col.id}
                role="columnheader"
                aria-colindex={c + 1}
                aria-sort={sort}
                className={col.numeric ? `${styles.headCell} ${styles.num}` : styles.headCell}
              >
                {col.sortKey === null ? (
                  <span className={styles.headLabel}>{t(col.label)}</span>
                ) : (
                  <button
                    type="button"
                    className={sort ? `${styles.sortButton} ${styles.sorted}` : styles.sortButton}
                    onClick={() => {
                      if (col.sortKey !== null) setListSort(col.sortKey);
                    }}
                  >
                    {t(col.label)}
                    {sort === "descending" ? <ChevronDownIcon size={12} /> : null}
                    {sort === "ascending" ? <ChevronUpIcon size={12} /> : null}
                  </button>
                )}
              </div>
            );
          })}
        </div>
        <div role="rowgroup" className={styles.body} style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((item) => {
            const row = rows[item.index];
            if (!row) return null;
            const id = rowId(row);
            const isSelected = id === selectedId;
            const isActive = item.index === activeIndex;
            const classes = [
              styles.row,
              isSelected ? styles.selected : "",
              isActive ? styles.active : "",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <div
                key={item.key}
                id={`${uid}-r${item.index}`}
                role="row"
                aria-rowindex={item.index + 2}
                aria-selected={isSelected}
                className={classes}
                style={{
                  height: ROW_HEIGHT,
                  transform: `translateY(${item.start - HEADER_HEIGHT}px)`,
                }}
                onClick={() => choose(row)}
                onDoubleClick={() => {
                  if (row.kind === "node") drill(row.node);
                }}
                onMouseMove={(e) => onHover(row, e)}
                onMouseLeave={() => hoverStore.getState().clearHover()}
              >
                {row.kind === "node" ? (
                  <NodeCells node={row.node} surface={surface} totals={level.totals} />
                ) : (
                  <OthersCells
                    others={row.others}
                    surface={surface}
                    totals={level.totals}
                    color={othersColor}
                  />
                )}
              </div>
            );
          })}
        </div>
      </div>
      {truncated || level.multiMembership ? (
        <div className={styles.footer}>
          {truncated ? (
            <span>
              {t("level.truncated", { shown: level.nodes.length, total: level.groupCount })}
            </span>
          ) : null}
          {level.multiMembership ? <span>{t("level.multiMembership")}</span> : null}
        </div>
      ) : null}
    </div>
  );
}

type Totals = { count: number; bytes: number; unread: number };

function NodeCells({
  node,
  surface,
  totals,
}: {
  node: NodeView;
  surface: "size" | "count";
  totals: Totals;
}) {
  return (
    <>
      <div role="gridcell" className={styles.nameCell}>
        <span className={styles.dot} style={{ backgroundColor: node.color }} aria-hidden="true" />
        <span className={styles.name}>
          <Text dir={textDir(node.axis)}>{rowTitle(node)}</Text>
        </span>
        {node.sublabel ? (
          <span className={styles.sub}>
            <Text dir={subTextDir(node.axis)}>{node.sublabel}</Text>
          </span>
        ) : null}
        {node.suspicious ? <span className={styles.badge}>{t("badge.suspicious")}</span> : null}
        {node.impersonates ? (
          <span
            className={styles.mark}
            role="img"
            aria-label={t("warn.impersonation")}
            title={t("warn.impersonation")}
          >
            <WarningIcon size={13} />
          </span>
        ) : null}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatInt(node.count)}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatBytes(node.bytes)}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatPercent(surfaceShare(node, surface, totals))}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatDay(node.lastDay)}
      </div>
    </>
  );
}

function OthersCells({
  others,
  surface,
  totals,
  color,
}: {
  others: OthersBucket;
  surface: "size" | "count";
  totals: Totals;
  color: string | undefined;
}) {
  return (
    <>
      <div role="gridcell" className={styles.nameCell}>
        <span
          className={`${styles.dot} ${styles.othersDot}`}
          style={color === undefined ? undefined : { backgroundColor: color }}
          aria-hidden="true"
        />
        <span className={styles.name}>{tp("level.othersGroups", others.groups)}</span>
      </div>
      <div role="gridcell" className={styles.num}>
        {formatInt(others.count)}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatBytes(others.bytes)}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatPercent(surfaceShare(others, surface, totals))}
      </div>
      <div role="gridcell" className={styles.num}>
        {formatDay(0)}
      </div>
    </>
  );
}
