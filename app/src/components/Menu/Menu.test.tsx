// The extracted menu (spec 12 section 2): focus on open, the keys, and how it asks to be closed.
import { fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { Menu, type MenuProps } from "./Menu";

function Harness(props: Pick<MenuProps, "onClose" | "initialFocus"> & { count: number }) {
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  return (
    <div ref={rootRef}>
      <button ref={buttonRef} type="button">
        button
      </button>
      <Menu
        id="m"
        className={undefined}
        rootRef={rootRef}
        buttonRef={buttonRef}
        onClose={props.onClose}
        initialFocus={props.initialFocus}
      >
        {Array.from({ length: props.count }, (_, i) => (
          <button key={i} type="button" role="menuitemradio" aria-checked={i === 3}>
            {`item ${i}`}
          </button>
        ))}
      </Menu>
    </div>
  );
}

const item = (i: number): HTMLElement => screen.getByRole("menuitemradio", { name: `item ${i}` });

describe("Menu", () => {
  it("focuses the first, the last or the checked entry", () => {
    const { unmount } = render(<Harness count={40} onClose={() => {}} />);
    expect(item(0)).toHaveFocus();
    unmount();
    const last = render(<Harness count={40} onClose={() => {}} initialFocus="last" />);
    expect(item(39)).toHaveFocus();
    last.unmount();
    render(<Harness count={40} onClose={() => {}} initialFocus="checked" />);
    expect(item(3)).toHaveFocus();
  });

  it("wraps with the arrows, jumps with Home and End, and scrolls the focused entry into view", () => {
    const scroll = vi.spyOn(window.HTMLElement.prototype, "scrollIntoView");
    render(<Harness count={40} onClose={() => {}} />);
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(item(39)).toHaveFocus();
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(item(0)).toHaveFocus();
    fireEvent.keyDown(menu, { key: "End" });
    expect(item(39)).toHaveFocus();
    expect(scroll.mock.contexts.at(-1)).toBe(item(39));
    fireEvent.keyDown(menu, { key: "Home" });
    expect(item(0)).toHaveFocus();
    scroll.mockRestore();
  });

  it("Escape and Tab give the button the focus back and close; only Escape is consumed", () => {
    const onClose = vi.fn();
    render(<Harness count={2} onClose={onClose} />);
    const menu = screen.getByRole("menu");
    expect(fireEvent.keyDown(menu, { key: "Escape" })).toBe(false); // default prevented
    expect(screen.getByRole("button", { name: "button" })).toHaveFocus();
    expect(fireEvent.keyDown(menu, { key: "Tab" })).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("closes on a pointer press outside only", () => {
    const onClose = vi.fn();
    render(<Harness count={2} onClose={onClose} />);
    fireEvent.pointerDown(item(1));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.pointerDown(document.body);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
