// The label and value rows of the detail panel (volume, messages, share of the level, period): pitch 37 px
// with a hairline divider under each row (spec 02-ui section 7).
import styles from "./StatRows.module.css";

export interface StatRow {
  label: string;
  value: string;
}

export function StatRows({ rows }: { rows: readonly StatRow[] }) {
  return (
    <dl className={styles.rows}>
      {rows.map((row) => (
        <div key={row.label} className={styles.row}>
          <dt className={styles.label}>{row.label}</dt>
          <dd className={styles.value}>{row.value}</dd>
        </div>
      ))}
    </dl>
  );
}
