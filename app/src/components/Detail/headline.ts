// The text shown as the title of a node in the detail panel.
import type { NodeView } from "@/backend/types";
import { nodeTitle } from "@/format/text";

/**
 * Title of a node: its `displayLabel` (placeholder for an empty label), except that a suspicious host is
 * always shown by its ASCII `label` (spec 02-ui section 11, point 3), whatever `displayLabel` holds.
 */
export function headline(node: NodeView): string {
  if (node.suspicious && node.label !== "") return node.label;
  return nodeTitle(node);
}

/** `true` for a Unicode host that is safe to show: its Punycode form is then shown on a second line. */
export function hasUnicodeHost(node: NodeView): boolean {
  return (
    node.hostKind === "dns" &&
    !node.suspicious &&
    node.label !== "" &&
    node.displayLabel !== "" &&
    node.displayLabel !== node.label
  );
}
