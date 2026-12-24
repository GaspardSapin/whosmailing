// `buildQuery` (spec 02-ui section 8.2): the pure function from view state to a backend Query.
import type { Axis, Query, SortKey, Surface, BoxFilter, ReadFilter } from "@/backend/types";
import type { Crumb, ListSort } from "../stores/view";

export const TREEMAP_LIMIT = 200;
export const LIST_LIMIT = 500;

/** The bridge rejects a longer needle with `badRequest`: the query never carries more (code points). */
export const MAX_SEARCH_LENGTH = 256;

function clipSearch(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  const points = Array.from(trimmed);
  return points.length > MAX_SEARCH_LENGTH ? points.slice(0, MAX_SEARCH_LENGTH).join("") : trimmed;
}

/** The fields of the view state a level query depends on. */
export interface QueryInput {
  surface: Surface;
  box: BoxFilter;
  read: ReadFilter;
  sources: number[] | null;
  axes: readonly Axis[];
  path: readonly (Pick<Crumb, "axis" | "key"> & { label?: string })[];
  searchApplied: string;
  view: "treemap" | "list";
  listSort: ListSort;
}

export function limitFor(view: "treemap" | "list"): number {
  return view === "list" ? LIST_LIMIT : TREEMAP_LIMIT;
}

export function buildQuery(v: QueryInput, limit: number, generation: number | null): Query {
  const sort: SortKey = v.view === "list" ? v.listSort.key : "surface";
  return {
    surface: v.surface,
    box: v.box,
    read: v.read,
    sources: v.sources ?? [],
    groupBy: [...v.axes, "message"],
    path: v.path.map(({ axis, key }) => ({ axis, key })),
    search: clipSearch(v.searchApplied),
    limit,
    sort,
    descending: v.view === "list" ? v.listSort.descending : true,
    generation,
  };
}
