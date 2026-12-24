// Selection policy (spec 02-ui section 8.1): applied each time a level arrives.
import type { LevelResult } from "@/backend/types";
import type { Selection } from "../stores/view";

/** Keep `selected` when it is still in the level; otherwise the first node, or null when the level is empty. */
export function resolveSelection(selected: Selection, level: LevelResult): Selection {
  if (selected?.kind === "others" && level.others !== null) return selected;
  if (selected?.kind === "node" && level.nodes.some((n) => n.key === selected.key)) return selected;
  const first = level.nodes[0];
  return first ? { kind: "node", key: first.key } : null;
}

/** `true` when two selections designate the same thing. */
export function sameSelection(a: Selection, b: Selection): boolean {
  if (a === null || b === null) return a === b;
  if (a.kind !== b.kind) return false;
  return a.kind === "others" || (b.kind === "node" && a.key === b.key);
}
