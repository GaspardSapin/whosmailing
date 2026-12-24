// The attachments block (spec 02-ui section 9.4): a stacked four-segment bar (PDF in the node color, then
// three greys) and one row per kind. Values follow the surface: bytes on `size`, message counts on `count`.
// The pass is opt-in and may be partial (spec 06-attachments section 12.2 point 5), so the block compares `scanned`
// with `total` (the messages of the node) and never extrapolates: nothing scanned (a note, and where to start it on
// the desktop), some scanned (the split of those rows, a coverage line with a thin meter), all scanned (the split and
// the fine print that sizes are estimated), none of the scanned ones has an attachment (a plain statement).
import type { AttachmentSplit, Surface } from "@/backend/types";
import { formatBytes } from "@/format/bytes";
import { formatInt } from "@/format/number";
import { t } from "@/locale/index";
import type { LocaleKey } from "@/locale/fr";
import styles from "./AttachmentsBar.module.css";
import { Section } from "../Section";

export interface AttachmentsBarProps {
  attachments: AttachmentSplit;
  surface: Surface;
  /** The node color: the PDF segment. */
  color: string;
  /** The messages of the node (`detail.node.count`): what `attachments.scanned` is compared with. */
  total: number;
  /** The desktop app can start the pass: the "not analysed" note then says where. */
  canStart?: boolean;
}

interface Kind {
  id: "pdf" | "images" | "archives" | "other";
  label: LocaleKey;
  segment: string;
}

const KINDS: readonly Kind[] = [
  { id: "pdf", label: "attach.pdf", segment: "" },
  { id: "images", label: "attach.images", segment: styles.seg2 ?? "" },
  { id: "archives", label: "attach.archives", segment: styles.seg3 ?? "" },
  { id: "other", label: "attach.other", segment: styles.seg4 ?? "" },
];

/** The coverage line and its thin meter, shown when only some messages of the node were analysed. */
function Coverage({ scanned, total }: { scanned: number; total: number }) {
  const percent = total > 0 ? Math.min(100, Math.floor((scanned / total) * 100)) : 0;
  return (
    <div data-testid="attachments-coverage">
      <p className={styles.note}>{t("detail.attachments.partial", { scanned, total })}</p>
      <div
        className={styles.meter}
        role="meter"
        aria-label={t("detail.attachments")}
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={scanned}
      >
        <div className={styles.meterFill} style={{ width: `${percent}%` }} />
      </div>
    </div>
  );
}

export function AttachmentsBar({
  attachments,
  surface,
  color,
  total,
  canStart = false,
}: AttachmentsBarProps) {
  const title = t("detail.attachments");
  if (attachments.scanned === 0) {
    return (
      <Section title={title}>
        <p className={styles.note}>{t("detail.attachments.notScanned")}</p>
        {canStart ? <p className={styles.note}>{t("detail.attachments.howTo")}</p> : null}
      </Section>
    );
  }
  const partial = attachments.scanned < total;
  if (attachments.withAttachments === 0) {
    return (
      <Section title={title}>
        {partial ? <Coverage scanned={attachments.scanned} total={total} /> : null}
        <p className={styles.note}>
          {partial
            ? t("detail.attachments.noneOfScanned", { scanned: attachments.scanned })
            : t("detail.attachments.none")}
        </p>
      </Section>
    );
  }

  const valueOf = (k: Kind): number => {
    const stat = attachments[k.id];
    return surface === "size" ? stat.bytes : stat.count;
  };
  // "Autres" is shown only when it holds something.
  const kinds = KINDS.filter((k) => k.id !== "other" || attachments.other.count > 0);

  return (
    <Section title={title}>
      {partial ? <Coverage scanned={attachments.scanned} total={total} /> : null}
      <div className={styles.bar} aria-hidden="true">
        {kinds.map((k) => {
          const v = valueOf(k);
          if (!(v > 0)) return null;
          return (
            <span
              key={k.id}
              className={`${styles.segment} ${k.segment}`}
              data-kind={k.id}
              style={{ flexGrow: v, backgroundColor: k.id === "pdf" ? color : undefined }}
            />
          );
        })}
      </div>
      <dl className={styles.rows}>
        {kinds.map((k) => (
          <div key={k.id} className={styles.row}>
            <dt className={styles.label}>{t(k.label)}</dt>
            <dd className={styles.value}>
              {surface === "size" ? formatBytes(valueOf(k)) : formatInt(valueOf(k))}
            </dd>
          </div>
        ))}
      </dl>
      {partial ? null : <p className={styles.fine}>{t("detail.attachments.estimated")}</p>}
    </Section>
  );
}
