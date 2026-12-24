// A duration in seconds as French text (spec docs/specs/04-scan.md section 11): `45 s`, `4 min 12 s`, `2 h 05 min`.
// Used for the estimated time left of a scan. Seconds are floored, a negative or non-finite value is 0.
import { t } from "@/locale";

const SECS_PER_MIN = 60;
const MINS_PER_HOUR = 60;
const SECS_PER_HOUR = SECS_PER_MIN * MINS_PER_HOUR;

/** `formatDuration(45)` gives `45 s`, `252` gives `4 min 12 s`, `7500` gives `2 h 05 min` (seconds dropped from 1 h). */
export function formatDuration(secs: number): string {
  const total = Number.isFinite(secs) && secs > 0 ? Math.floor(secs) : 0;
  if (total < SECS_PER_MIN) return t("duration.seconds", { s: total });
  if (total < SECS_PER_HOUR) {
    return t("duration.minutes", {
      m: Math.floor(total / SECS_PER_MIN),
      s: total % SECS_PER_MIN,
    });
  }
  const minutes = Math.floor((total % SECS_PER_HOUR) / SECS_PER_MIN);
  return t("duration.hours", {
    h: Math.floor(total / SECS_PER_HOUR),
    m: String(minutes).padStart(2, "0"),
  });
}
