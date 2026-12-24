// The text shown as the name of a node in the list.
import type { NodeView } from "@/backend/types";
import { nodeTitle } from "@/format/text";

/**
 * Name of a node: its `displayLabel` (placeholder for an empty label), except that a suspicious host is
 * always shown by its ASCII `label` (spec 02-ui section 11, point 3), whatever `displayLabel` holds.
 */
export function rowTitle(node: NodeView): string {
  if (node.suspicious && node.label !== "") return node.label;
  return nodeTitle(node);
}
