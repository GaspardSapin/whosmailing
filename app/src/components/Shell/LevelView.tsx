// The center area (spec 02-ui section 9): treemap or list, plus the loading line (only after 120 ms, no flash)
// and the empty state.
import { useEffect, useState } from "react";
import { ListView } from "@/list/ListView";
import { t } from "@/locale/index";
import { useLevel } from "@/state/stores/level";
import { useView } from "@/state/stores/view";
import { TreemapView } from "@/treemap/TreemapView";
import styles from "./LevelView.module.css";
import { Text } from "../Text";

const PROGRESS_DELAY_MS = 120;

/** The 2 px progress line; mounted only while loading and visible after a delay, so quick updates never flash. */
function DelayedProgress() {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setVisible(true), PROGRESS_DELAY_MS);
    return () => clearTimeout(timer);
  }, []);
  return visible ? (
    <div className={styles.progress} role="progressbar" aria-label={t("level.loading")} />
  ) : null;
}

export function LevelView() {
  const view = useView((s) => s.view);
  const searchApplied = useView((s) => s.searchApplied);
  const level = useLevel((s) => s.level);
  const status = useLevel((s) => s.levelStatus);
  const empty = level !== null && level.nodes.length === 0 && level.others === null;
  const query = searchApplied.trim();

  return (
    <div className={styles.area} data-testid="treemap-area" data-view={view}>
      {view === "treemap" ? <TreemapView /> : <ListView />}
      {status === "loading" ? <DelayedProgress /> : null}
      {empty ? (
        <div className={styles.empty}>
          {query === "" ? t("level.empty") : <EmptySearch query={query} />}
        </div>
      ) : null}
    </div>
  );
}

/** `level.emptySearch` with the (untrusted) query rendered through <Text>. */
function EmptySearch({ query }: { query: string }) {
  const [before = "", after = ""] = t("level.emptySearch", { query: "\u0000" }).split("\u0000");
  return (
    <>
      {before}
      <Text dir="auto">{query}</Text>
      {after}
    </>
  );
}
