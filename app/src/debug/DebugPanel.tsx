// Development overlay (spec 02-ui section 13.4): `Ctrl+Shift+D` toggles the last timings. Dev builds only.
import { useEffect, useState } from "react";
import { t } from "@/locale";
import { useLevel } from "@/state/stores/level";
import styles from "./DebugPanel.module.css";

export function DebugPanel() {
  const [open, setOpen] = useState(false);
  const timings = useLevel((s) => s.lastTimings);

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "d") {
        e.preventDefault();
        setOpen((o) => !o);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!open) return null;
  const last = timings.slice(-8).reverse();
  return (
    <aside className={styles.panel} aria-label={t("debug.title")}>
      <strong>{t("debug.title")}</strong>
      <table>
        <tbody>
          {last.map((x, i) => (
            <tr key={i}>
              <td>{x.kind}</td>
              <td>{x.queryMs.toFixed(1)}</td>
              <td>{x.layoutMs.toFixed(1)}</td>
              <td>{x.paintMs.toFixed(1)}</td>
              <td>{x.totalMs.toFixed(1)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </aside>
  );
}
