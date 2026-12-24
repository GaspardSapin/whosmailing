// The one component that renders untrusted strings (spec 02-ui sections 9 and 11): a `<bdi>` with
// `unicode-bidi: isolate`, always as a text node, never as HTML.
import styles from "./Text.module.css";

export interface TextProps {
  children: string;
  className?: string;
  /**
   * Base direction of the isolate. `ltr` for an address or a host (its logical order must survive a Hebrew or
   * Arabic local part: `x@evil.net` never reads `evil.net@x`); `auto` for display names and labels.
   */
  dir?: "ltr" | "auto";
}

export function Text({ children, className, dir = "auto" }: TextProps) {
  return (
    <bdi dir={dir} className={className ? `${styles.text} ${className}` : styles.text}>
      {children}
    </bdi>
  );
}
