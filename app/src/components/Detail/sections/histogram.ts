// Pure geometry of the by-year histogram (spec 02-ui sections 7 and 9.4).
import type { Surface, YearBucket } from "@/backend/types";

export const HISTOGRAM_WIDTH = 248;
export const HISTOGRAM_HEIGHT = 80;
export const BAR_WIDTH = 14;
const MIN_GAP = 1.6;
const MIN_BAR_HEIGHT = 2;

export interface BarLayout {
  /** Width of one bar. */
  barWidth: number;
  /** Distance between the left edges of two neighbouring bars. */
  pitch: number;
}

/**
 * 14 px bars spread over the width (16 bars give the 15.6 px pitch of the mock-up); with so many buckets
 * that 14 px bars would touch, the bars shrink to keep a 1.6 px gap; a single bucket is one 14 px bar.
 */
export function layoutBars(count: number, width: number = HISTOGRAM_WIDTH): BarLayout {
  if (count <= 1) return { barWidth: BAR_WIDTH, pitch: BAR_WIDTH + MIN_GAP };
  const natural = BAR_WIDTH * count + MIN_GAP * (count - 1);
  if (natural <= width) return { barWidth: BAR_WIDTH, pitch: (width - BAR_WIDTH) / (count - 1) };
  const barWidth = Math.max(1, (width - MIN_GAP * (count - 1)) / count);
  // With hundreds of buckets even 1 px bars with a gap overflow: the gap then gives way.
  return { barWidth, pitch: Math.min(barWidth + MIN_GAP, (width - barWidth) / (count - 1)) };
}

/** The value a bucket shows on `surface`. */
export function bucketValue(bucket: YearBucket, surface: Surface): number {
  return surface === "size" ? bucket.bytes : bucket.count;
}

/** Index of the first highest bucket on `surface`; the last bucket when every value is zero; -1 when empty. */
export function peakIndex(buckets: readonly YearBucket[], surface: Surface): number {
  let best = -1;
  let max = 0;
  buckets.forEach((b, i) => {
    const v = bucketValue(b, surface);
    if (v > max) {
      max = v;
      best = i;
    }
  });
  return best >= 0 ? best : buckets.length - 1;
}

/** Bar height in px: proportional to the peak, at least 2 px for a non-zero bucket, 0 for zero. */
export function barHeight(value: number, max: number, height: number = HISTOGRAM_HEIGHT): number {
  if (!(value > 0) || !(max > 0)) return 0;
  return Math.max(MIN_BAR_HEIGHT, (value / max) * height);
}
