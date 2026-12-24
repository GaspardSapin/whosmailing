// The by-year histogram (spec 02-ui section 9.4): one SVG bar per year bucket, the bar under the pointer (by
// default the peak year) in the node color and the others dimmed; the caption names the selected bar.
import { useState } from "react";
import type { Surface, YearBucket } from "@/backend/types";
import { t, tp } from "@/locale/index";
import {
  HISTOGRAM_HEIGHT,
  HISTOGRAM_WIDTH,
  barHeight,
  bucketValue,
  layoutBars,
  peakIndex,
} from "./histogram";
import { Section } from "../Section";
import styles from "./YearHistogram.module.css";

export interface YearHistogramProps {
  buckets: readonly YearBucket[];
  surface: Surface;
  /** The node color. */
  color: string;
}

export function YearHistogram({ buckets, surface, color }: YearHistogramProps) {
  const [hovered, setHovered] = useState<number | null>(null);
  if (buckets.length === 0) return null;

  const { barWidth, pitch } = layoutBars(buckets.length);
  const max = buckets.reduce((m, b) => Math.max(m, bucketValue(b, surface)), 0);
  const peak = peakIndex(buckets, surface);
  const active = hovered !== null && hovered < buckets.length ? hovered : peak;
  const current = buckets[active];
  const first = buckets[0];
  const last = buckets[buckets.length - 1];
  const caption = current
    ? tp("detail.yearSummary", current.count, { year: String(current.year) })
    : "";

  return (
    <Section title={t("detail.byYear")} aside={<span className={styles.caption}>{caption}</span>}>
      <svg
        className={styles.chart}
        viewBox={`0 0 ${HISTOGRAM_WIDTH} ${HISTOGRAM_HEIGHT}`}
        role="img"
        aria-label={`${t("detail.byYear")}, ${caption}`}
        onPointerLeave={() => setHovered(null)}
      >
        {buckets.map((b, i) => {
          const h = barHeight(bucketValue(b, surface), max);
          const x = i * pitch;
          return (
            <g key={b.year} data-year={b.year}>
              <rect
                className={i === active ? styles.bar : `${styles.bar} ${styles.dim}`}
                data-active={i === active ? "true" : undefined}
                x={x}
                y={HISTOGRAM_HEIGHT - h}
                width={barWidth}
                height={h}
                rx={1.5}
                fill={i === active ? color : undefined}
              />
              <rect
                className={styles.hit}
                x={x - (pitch - barWidth) / 2}
                y={0}
                width={pitch}
                height={HISTOGRAM_HEIGHT}
                onPointerEnter={() => setHovered(i)}
              />
            </g>
          );
        })}
      </svg>
      <div className={styles.axis}>
        <span>{first ? String(first.year) : ""}</span>
        <span>{last && last !== first ? String(last.year) : ""}</span>
      </div>
    </Section>
  );
}
