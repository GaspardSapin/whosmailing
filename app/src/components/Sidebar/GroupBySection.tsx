// Group-by axes (spec 02-ui section 9.1): ordered rows with a drag handle, a move-up chevron and a remove
// cross, the dimmed Message leaf, and a select to add an axis. Native HTML5 drag and drop; the chevron is the
// keyboard path. The drop handler reads only the index set in `dragstart` (spec section 14, item 21).
import { useState, type DragEvent } from "react";
import { ChevronUpIcon, CloseIcon, GripIcon } from "@/components/icons";
import { t } from "@/locale";
import { USER_AXES } from "@/state/stores/prefs";
import { MAX_AXES, useView, viewStore, type UserAxis } from "@/state/stores/view";
import styles from "./GroupBySection.module.css";

export function GroupBySection() {
  const axes = useView((s) => s.axes);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  const unused = USER_AXES.filter((a) => !axes.includes(a));

  const onDragStart = (e: DragEvent<HTMLElement>, index: number): void => {
    setDragIndex(index);
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", "axis"); // required by Firefox; never read back
  };
  const onDragOver = (e: DragEvent<HTMLElement>, index: number): void => {
    if (dragIndex === null) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    setOver(index);
  };
  const onDrop = (e: DragEvent<HTMLElement>, index: number): void => {
    e.preventDefault();
    const from = dragIndex;
    setDragIndex(null);
    setOver(null);
    if (from !== null) viewStore.getState().moveAxis(from, index);
  };
  const onDragEnd = (): void => {
    setDragIndex(null);
    setOver(null);
  };

  return (
    <section className={styles.section} aria-labelledby="groupby-heading">
      <h2 id="groupby-heading" className={styles.heading}>
        {t("sidebar.groupBy")}
      </h2>
      <ol className={styles.list}>
        {axes.map((axis, i) => (
          <li
            key={axis}
            className={`${styles.row} ${over === i && dragIndex !== null && dragIndex !== i ? styles.over : ""}`}
            draggable
            onDragStart={(e) => onDragStart(e, i)}
            onDragOver={(e) => onDragOver(e, i)}
            onDragLeave={() => setOver((o) => (o === i ? null : o))}
            onDrop={(e) => onDrop(e, i)}
            onDragEnd={onDragEnd}
          >
            <span className={styles.grip} title={t("sidebar.axis.drag")}>
              <GripIcon size={14} />
            </span>
            <span className={styles.index}>{i + 1}</span>
            <span className={styles.axisName}>{t(`axis.${axis}`)}</span>
            <button
              type="button"
              className={styles.iconButton}
              disabled={i === 0}
              aria-label={t("sidebar.axis.moveUp")}
              title={t("sidebar.axis.moveUp")}
              onClick={() => viewStore.getState().moveAxis(i, i - 1)}
            >
              <ChevronUpIcon size={14} />
            </button>
            <button
              type="button"
              className={styles.iconButton}
              disabled={axes.length <= 1}
              aria-label={t("sidebar.axis.remove")}
              title={t("sidebar.axis.remove")}
              onClick={() => viewStore.getState().removeAxis(i)}
            >
              <CloseIcon size={14} />
            </button>
          </li>
        ))}
        <li className={`${styles.row} ${styles.leaf}`} title={t("sidebar.axis.leaf")}>
          <span className={styles.grip} />
          <span className={styles.index}>{axes.length + 1}</span>
          <span className={styles.axisName}>{t("axis.message")}</span>
        </li>
      </ol>
      <div className={styles.selectWrap}>
        <select
          className={styles.select}
          aria-label={t("sidebar.addAxis")}
          value=""
          disabled={unused.length === 0 || axes.length >= MAX_AXES}
          onChange={(e) => {
            const axis = e.target.value;
            if ((USER_AXES as readonly string[]).includes(axis)) {
              viewStore.getState().addAxis(axis as UserAxis);
            }
          }}
        >
          <option value="">{t("sidebar.addAxis")}</option>
          {unused.map((a) => (
            <option key={a} value={a}>
              {t(`axis.${a}`)}
            </option>
          ))}
        </select>
      </div>
    </section>
  );
}
