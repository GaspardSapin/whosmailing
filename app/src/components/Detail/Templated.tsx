// Renders a localized sentence that holds one untrusted value. `t()` returns a plain string, so the
// untrusted part is never interpolated into it: the sentence is built with `MARK` in its place, then split,
// and the value is rendered as its own `<Text>` node (spec 02-ui section 11).
import { Text } from "@/components/Text";

/** A private-use character that stands for the untrusted value while the sentence is built. */
export const MARK = "\uE000";

export interface TemplatedProps {
  /** The result of `t(key, { name: MARK })`. */
  template: string;
  /** The untrusted text to put where `MARK` is. */
  value: string;
  /** Direction of the value: `ltr` for a host, `auto` for a display name. */
  dir: "ltr" | "auto";
}

export function Templated({ template, value, dir }: TemplatedProps) {
  const at = template.indexOf(MARK);
  if (at < 0) return <>{template}</>;
  return (
    <>
      {template.slice(0, at)}
      <Text dir={dir}>{value}</Text>
      {template.slice(at + MARK.length)}
    </>
  );
}
