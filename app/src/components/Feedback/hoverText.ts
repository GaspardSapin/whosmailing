// Event props that show a full string in the app's own Tooltip (through <Text>) on hover and on keyboard focus,
// for a string the layout truncates with an ellipsis. Never a `title` attribute: the untrusted text always goes
// through <Text> (spec 02-ui section 11).
import type { FocusEvent, MouseEvent } from "react";
import { hoverStore } from "@/state/stores/hover";

export interface HoverTextProps {
  tabIndex: 0;
  onMouseEnter(e: MouseEvent<HTMLElement>): void;
  onMouseMove(e: MouseEvent<HTMLElement>): void;
  onMouseLeave(): void;
  onFocus(e: FocusEvent<HTMLElement>): void;
  onBlur(): void;
}

/** `text` is shown in the tooltip with the base direction `dir` (`ltr` for an address or a host). */
export function hoverTextProps(text: string, dir: "ltr" | "auto"): HoverTextProps {
  const show = (x: number, y: number): void => hoverStore.getState().setHoverText(text, x, y, dir);
  const clear = (): void => hoverStore.getState().clearHover();
  return {
    tabIndex: 0,
    onMouseEnter: (e) => show(e.clientX, e.clientY),
    onMouseMove: (e) => show(e.clientX, e.clientY),
    onMouseLeave: clear,
    onFocus: (e) => {
      const r = e.currentTarget.getBoundingClientRect();
      show(r.left, r.bottom);
    },
    onBlur: clear,
  };
}
