// Display text of a node: placeholders for id 0, the surface figure of a tile (spec 02-ui sections 9.2 and 10).
import type { Axis, NodeView, Surface } from "@/backend/types";
import { t } from "@/locale";
import type { LocaleKey } from "@/locale/fr";
import { formatBytes } from "./bytes";
import { formatInt } from "./number";

/** The text to show for a node: its `displayLabel`, or a localized placeholder when the label is empty (id 0). */
export function nodeTitle(node: Pick<NodeView, "label" | "displayLabel" | "axis">): string {
  if (node.label === "" && node.displayLabel === "") return t(`node.unknown.${node.axis}`);
  return node.displayLabel === "" ? node.label : node.displayLabel;
}

const ADDRESS_AXES: ReadonlySet<Axis> = new Set<Axis>(["domain", "sender", "subdomain", "message"]);

/** Base direction for the title of a node: `ltr` for hosts and addresses, `auto` for year and label text. */
export function textDir(axis: Axis): "ltr" | "auto" {
  return ADDRESS_AXES.has(axis) ? "ltr" : "auto";
}

/** Base direction for the sublabel: a sender's display name is free text (`auto`); a host or a date is `ltr`. */
export function subTextDir(axis: Axis): "ltr" | "auto" {
  return axis === "sender" || axis === "year" || axis === "label" ? "auto" : "ltr";
}

/** The placeholder of an empty label on `axis`. */
export function unknownLabel(axis: Axis): string {
  return t(`node.unknown.${axis}` satisfies LocaleKey);
}

/** Figure shown on a tile's second line: a size on the `size` surface, `{n} msg` on the `count` surface. */
export function surfaceText(item: { count: number; bytes: number }, surface: Surface): string {
  return surface === "size"
    ? formatBytes(item.bytes)
    : `${formatInt(item.count)}\u00a0${t("unit.msgShort")}`;
}
