// Column model of the list view (spec 02-ui section 9.3): which sort key each header sets, and how the
// default sort (`surface`) maps to a column.
import type { SortKey, Surface } from "@/backend/types";
import type { ListSort } from "@/state/stores/view";
import type { LocaleKey } from "@/locale/fr";

export type ColumnId = "name" | "messages" | "volume" | "share" | "last";

export interface Column {
  id: ColumnId;
  label: LocaleKey;
  /** The sort key a click on the header sets; `null` for a column that is not sortable. */
  sortKey: SortKey | null;
  /** Right-aligned numeric column. */
  numeric: boolean;
}

export const COLUMNS: readonly Column[] = [
  { id: "name", label: "list.col.name", sortKey: "label", numeric: false },
  { id: "messages", label: "list.col.messages", sortKey: "count", numeric: true },
  { id: "volume", label: "list.col.volume", sortKey: "bytes", numeric: true },
  { id: "share", label: "list.col.share", sortKey: null, numeric: true },
  { id: "last", label: "list.col.last", sortKey: "lastDate", numeric: true },
];

export const ROW_HEIGHT = 34;
export const HEADER_HEIGHT = 36;
export const OVERSCAN = 10;

/** The sort key actually applied: the default `surface` is the column of the displayed surface. */
export function effectiveSortKey(sort: ListSort, surface: Surface): Exclude<SortKey, "surface"> {
  if (sort.key !== "surface") return sort.key;
  return surface === "size" ? "bytes" : "count";
}

/** `aria-sort` of a column, or `undefined` when it is not the sorted one. */
export function ariaSortOf(
  column: Column,
  sort: ListSort,
  surface: Surface,
): "ascending" | "descending" | undefined {
  if (column.sortKey === null || column.sortKey !== effectiveSortKey(sort, surface))
    return undefined;
  return sort.descending ? "descending" : "ascending";
}
