// The detail panel (spec 02-ui section 9.4): what the selected tile or row is, from the `detail` of the
// level store. It fills its parent column; the parent sets the width, border and background.
import type { ReactNode } from "react";
import type { LevelResult, NodeDetail, OthersBucket, Surface } from "@/backend/types";
import { formatBytes } from "@/format/bytes";
import { formatPeriod } from "@/format/date";
import { formatInt, formatPercent, surfaceShare } from "@/format/number";
import { t } from "@/locale";
import { useBackend } from "@/state/stores/backend";
import { useLevel } from "@/state/stores/level";
import { useScan } from "@/state/stores/scan";
import { useView } from "@/state/stores/view";
import { AttachmentsBar } from "./sections/AttachmentsBar";
import { DetailHeader, OthersHeader } from "./DetailHeader";
import styles from "./DetailPanel.module.css";
import { TrashMoveButton } from "./TrashMoveButton";
import { StatRows } from "./sections/StatRows";
import { TopSenders } from "./sections/TopSenders";
import { YearHistogram } from "./sections/YearHistogram";

function NodeContent({ detail, surface }: { detail: NodeDetail; surface: Surface }) {
  const { node } = detail;
  // The attachments pass is started from the accounts window, which exists on the desktop only.
  const canStart = useScan((s) => s.backend !== null);
  return (
    // Keyed by node: the histogram's hovered bar never leaks from one node to the next.
    <div key={node.key}>
      <DetailHeader node={node} />
      <StatRows
        rows={[
          { label: t("detail.volume"), value: formatBytes(node.bytes) },
          { label: t("detail.messages"), value: formatInt(node.count) },
          { label: t("detail.share"), value: formatPercent(detail.shareOfLevel) },
          { label: t("detail.period"), value: formatPeriod(detail.firstYear, detail.lastYear) },
        ]}
      />
      <YearHistogram buckets={detail.perYear} surface={surface} color={node.color} />
      <TopSenders senders={detail.topSenders} />
      <AttachmentsBar
        attachments={detail.attachments}
        surface={surface}
        color={node.color}
        total={node.count}
        canStart={canStart}
      />
    </div>
  );
}

function OthersContent({
  level,
  others,
  surface,
}: {
  level: LevelResult;
  others: OthersBucket;
  surface: Surface;
}) {
  const color = useBackend((s) => s.info?.palette.others);
  return (
    <div>
      <OthersHeader axis={level.axis} color={color} />
      <StatRows
        rows={[
          { label: t("detail.groups"), value: formatInt(others.groups) },
          { label: t("detail.messages"), value: formatInt(others.count) },
          { label: t("detail.volume"), value: formatBytes(others.bytes) },
          {
            label: t("detail.share"),
            // The share is on the displayed surface and uses the level totals, never the sum of the nodes.
            value: formatPercent(surfaceShare(others, surface, level.totals)),
          },
        ]}
      />
    </div>
  );
}

export function DetailPanel() {
  const level = useLevel((s) => s.level);
  const detail = useLevel((s) => s.detail);
  const detailStatus = useLevel((s) => s.detailStatus);
  const selected = useView((s) => s.selected);
  const surface = useView((s) => s.surface);
  const view = useView((s) => s.view);
  // The list view has rows, not rectangles.
  const emptyKey = view === "list" ? "detail.empty.list" : "detail.empty";

  let content: ReactNode;
  let showButton = true;
  let stale = false;

  if (selected === null) {
    content = <p className={styles.empty}>{t(emptyKey)}</p>;
    showButton = false;
  } else if (selected.kind === "others") {
    if (level !== null && level.others !== null) {
      content = <OthersContent level={level} others={level.others} surface={surface} />;
    } else {
      content = <p className={styles.empty}>{t(emptyKey)}</p>;
      showButton = false;
    }
  } else if (detail === null) {
    // Nothing to keep on screen yet.
    content = (
      <p className={styles.empty}>
        {detailStatus === "loading" ? t("detail.loading") : t(emptyKey)}
      </p>
    );
    showButton = false;
  } else {
    // The previous detail stays on screen, dimmed, until the one of the new selection arrives.
    stale = detailStatus === "loading" || detail.node.key !== selected.key;
    content = <NodeContent detail={detail} surface={surface} />;
  }

  return (
    <div className={styles.panel} aria-busy={stale}>
      <div className={styles.scroll}>
        <div className={stale ? `${styles.content} ${styles.stale}` : styles.content}>
          {content}
        </div>
      </div>
      {showButton ? (
        <div className={styles.footer}>
          <TrashMoveButton />
        </div>
      ) : null}
    </div>
  );
}
