// The open list of a menu button (spec 12 section 2), rendered only while open: it focuses an entry, moves with the
// arrows (wrapping), Home and End, and asks to be closed on Escape, Tab or a pointer press outside `rootRef`.
// Entries are the elements with a `menuitem*` role that are not disabled. Choosing an entry is the caller's job.
import { useEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject } from "react";

const ITEMS = '[role^="menuitem"]:not(:disabled)';

export interface MenuProps {
  id: string;
  className: string | undefined;
  /** The element holding the button and the menu: a pointer press outside it closes. */
  rootRef: RefObject<HTMLElement | null>;
  /** The menu button, which takes the focus back on Escape and Tab. */
  buttonRef: RefObject<HTMLElement | null>;
  onClose: () => void;
  /** Which entry takes the focus on open: the first, the last or the checked one. */
  initialFocus?: "first" | "last" | "checked";
  label?: string;
  children: ReactNode;
}

function focusItem(item: HTMLElement | undefined): void {
  if (item === undefined) return;
  item.focus();
  item.scrollIntoView?.({ block: "nearest" });
}

export function Menu({
  id,
  className,
  rootRef,
  buttonRef,
  onClose,
  initialFocus = "first",
  label,
  children,
}: MenuProps) {
  const listRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  const initialRef = useRef(initialFocus);

  useEffect(() => {
    closeRef.current = onClose;
  });

  useEffect(() => {
    const onPointerDown = (event: PointerEvent): void => {
      if (event.target instanceof Node && !rootRef.current?.contains(event.target)) {
        closeRef.current();
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    const items = [...(listRef.current?.querySelectorAll<HTMLElement>(ITEMS) ?? [])];
    const checked = items.find((i) => i.getAttribute("aria-checked") === "true");
    focusItem(
      initialRef.current === "last"
        ? items[items.length - 1]
        : initialRef.current === "checked"
          ? (checked ?? items[0])
          : items[0],
    );
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [rootRef]);

  const onKeyDown = (event: KeyboardEvent<HTMLElement>): void => {
    if (event.key === "Escape") {
      // Handled here: the global key must not also go up a level.
      event.preventDefault();
      event.stopPropagation();
      buttonRef.current?.focus();
      onClose();
      return;
    }
    if (event.key === "Tab") {
      // The focus goes back to the button first, so the browser moves on from there.
      buttonRef.current?.focus();
      onClose();
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>(ITEMS)];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const last = items.length - 1;
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? last
          : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    focusItem(items[next]);
  };

  return (
    <div
      ref={listRef}
      id={id}
      role="menu"
      aria-label={label}
      className={className}
      onKeyDown={onKeyDown}
    >
      {children}
    </div>
  );
}
