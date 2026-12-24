// The hover tooltip (spec 02-ui section 9.2): full label, sublabel, size, count, share, warnings. It follows
// the pointer (viewport CSS px from `hoverStore`) and never takes pointer events. All untrusted text goes
// through <Text>.
import { useLayoutEffect, useRef, useState } from "react";
import { formatBytes } from "@/format/bytes";
import { formatInt, formatPercent, surfaceShare } from "@/format/number";
import { nodeTitle, subTextDir, textDir } from "@/format/text";
import { t, tp } from "@/locale/index";
import { useHover } from "@/state/stores/hover";
import { useLevel } from "@/state/stores/level";
import { useView } from "@/state/stores/view";
import { Text } from "../Text";
import styles from "./Tooltip.module.css";

const OFFSET = 14;
const MARGIN = 8;

export function Tooltip() {
  const hoverKey = useHover((s) => s.hoverKey);
  const hoverText = useHover((s) => s.hoverText);
  const hoverDir = useHover((s) => s.hoverDir);
  const x = useHover((s) => s.x);
  const y = useHover((s) => s.y);
  const level = useLevel((s) => s.level);
  const surface = useView((s) => s.surface);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: 0, top: 0 });

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    const left = x + OFFSET + w + MARGIN > window.innerWidth ? x - OFFSET - w : x + OFFSET;
    const top = y + OFFSET + h + MARGIN > window.innerHeight ? y - OFFSET - h : y + OFFSET;
    setPos({ left: Math.max(MARGIN, left), top: Math.max(MARGIN, top) });
  }, [x, y, hoverKey, hoverText, level]);

  let body: React.ReactNode;
  if (hoverText !== null) {
    // A full untrusted string (for example a truncated address): sanitized by the backend, shown through <Text>.
    body = (
      <div className={styles.title}>
        <Text dir={hoverDir}>{hoverText}</Text>
      </div>
    );
  } else if (hoverKey === null || level === null) {
    return null;
  } else if (hoverKey === "others") {
    const o = level.others;
    if (o === null) return null;
    body = (
      <>
        <div className={styles.title}>{tp("level.othersGroups", o.groups)}</div>
        <Figures
          bytes={o.bytes}
          count={o.count}
          share={surfaceShare(o, surface, level.totals)}
          unread={o.unread}
        />
      </>
    );
  } else {
    const node = level.nodes.find((n) => n.key === hoverKey);
    if (!node) return null;
    // A suspicious host is always shown in its ASCII form (spec 11 point 3).
    const title = node.suspicious ? node.label : nodeTitle(node);
    body = (
      <>
        <div className={styles.title}>
          <Text dir={textDir(node.axis)}>{title}</Text>
          {node.suspicious ? <span className={styles.badge}>{t("badge.suspicious")}</span> : null}
        </div>
        {node.sublabel !== null && node.sublabel !== "" ? (
          <div className={styles.sub}>
            <Text dir={subTextDir(node.axis)}>{node.sublabel}</Text>
          </div>
        ) : null}
        <Figures
          bytes={node.bytes}
          count={node.count}
          share={surfaceShare(node, surface, level.totals)}
          unread={node.unread}
        />
        {node.suspicious ? <div className={styles.warn}>{t("warn.suspiciousHost")}</div> : null}
        {node.impersonates ? <div className={styles.warn}>{t("warn.impersonation")}</div> : null}
      </>
    );
  }

  return (
    <div
      ref={ref}
      role="tooltip"
      className={styles.tooltip}
      style={{ left: pos.left, top: pos.top }}
    >
      {body}
    </div>
  );
}

function Figures(props: { bytes: number; count: number; share: number; unread: number }) {
  return (
    <dl className={styles.figures}>
      <dt>{t("detail.volume")}</dt>
      <dd>{formatBytes(props.bytes)}</dd>
      <dt>{t("detail.messages")}</dt>
      <dd>{formatInt(props.count)}</dd>
      <dt>{t("detail.share")}</dt>
      <dd>{formatPercent(props.share)}</dd>
      {props.unread > 0 ? (
        <>
          <dt />
          <dd>{t("tooltip.unread", { n: props.unread })}</dd>
        </>
      ) : null}
    </dl>
  );
}
