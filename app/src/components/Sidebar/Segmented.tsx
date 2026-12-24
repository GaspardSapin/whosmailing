// A segmented control (spec 02-ui section 9.1): `role="radiogroup"`, arrow-key navigation, roving tabindex.
import { useId, useRef, type KeyboardEvent } from "react";
import styles from "./Segmented.module.css";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

export interface SegmentedProps<T extends string> {
  label: string;
  value: T;
  options: readonly SegmentedOption<T>[];
  onChange(value: T): void;
  /** Visual style: `section` (sidebar, full width) or `compact` (header, icon buttons). */
  variant?: "section" | "compact";
  /** Hide the label visually (it stays the accessible name). */
  hideLabel?: boolean;
  /** Render an icon (or anything) instead of the text of an option. */
  renderOption?(option: SegmentedOption<T>): React.ReactNode;
}

export function Segmented<T extends string>(props: SegmentedProps<T>) {
  const { label, value, options, onChange, variant = "section", hideLabel, renderOption } = props;
  const labelId = useId();
  const refs = useRef<(HTMLButtonElement | null)[]>([]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    const forward = e.key === "ArrowRight" || e.key === "ArrowDown";
    const backward = e.key === "ArrowLeft" || e.key === "ArrowUp";
    if (!forward && !backward) return;
    e.preventDefault();
    const current = Math.max(
      0,
      options.findIndex((o) => o.value === value),
    );
    const next = (current + (forward ? 1 : options.length - 1)) % options.length;
    const option = options[next];
    if (!option) return;
    onChange(option.value);
    refs.current[next]?.focus();
  };

  return (
    <div className={variant === "section" ? styles.section : styles.compactWrap}>
      <div id={labelId} className={hideLabel ? "sr-only" : styles.label}>
        {label}
      </div>
      <div
        role="radiogroup"
        aria-labelledby={labelId}
        className={variant === "section" ? styles.track : styles.compactTrack}
        onKeyDown={onKeyDown}
      >
        {options.map((o, i) => {
          const checked = o.value === value;
          return (
            <button
              key={o.value}
              type="button"
              role="radio"
              aria-checked={checked}
              aria-label={renderOption ? o.label : undefined}
              title={renderOption ? o.label : undefined}
              tabIndex={checked ? 0 : -1}
              ref={(el) => {
                refs.current[i] = el;
              }}
              className={`${variant === "section" ? styles.segment : styles.compactSegment} ${checked ? styles.active : ""}`}
              onClick={() => onChange(o.value)}
            >
              {renderOption ? renderOption(o) : o.label}
            </button>
          );
        })}
      </div>
    </div>
  );
}
