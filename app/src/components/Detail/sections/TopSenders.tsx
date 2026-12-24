// the top senders block: up to five senders of the node as a table, address truncated with an ellipsis
// (spec 02-ui section 9.4). Hidden when there is none.
import type { NodeView } from "@/backend/types";
import { hoverTextProps } from "@/components/Feedback/hoverText";
import { Text } from "@/components/Text";
import { formatBytes } from "@/format/bytes";
import { formatInt } from "@/format/number";
import { t } from "@/locale/index";
import { headline } from "../headline";
import styles from "./TopSenders.module.css";

export const MAX_SENDERS = 5;

/**
 * The address, truncated by CSS. The full text shows in the app's own Tooltip on hover and on focus (never a
 * `title` attribute, so the untrusted string always goes through <Text>).
 */
function FullAddress({ text }: { text: string }) {
  return (
    <span className={styles.addressText} {...hoverTextProps(text, "ltr")}>
      <Text dir="ltr">{text}</Text>
    </span>
  );
}

export function TopSenders({ senders }: { senders: readonly NodeView[] }) {
  const rows = senders.slice(0, MAX_SENDERS);
  if (rows.length === 0) return null;
  return (
    <section className={styles.section}>
      <table className={styles.table}>
        <colgroup>
          <col />
          <col className={styles.colCount} />
          <col className={styles.colBytes} />
        </colgroup>
        <thead>
          <tr>
            <th scope="col" className={styles.heading}>
              {t("detail.topSenders")}
            </th>
            <th scope="col" className={styles.numHead}>
              {t("detail.colMessages")}
            </th>
            <th scope="col" className={styles.numHead}>
              {t("detail.colVolume")}
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((s) => (
            <tr key={s.key}>
              <td className={styles.address}>
                <FullAddress text={headline(s)} />
              </td>
              <td className={styles.num}>{formatInt(s.count)}</td>
              <td className={styles.num}>{formatBytes(s.bytes)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
