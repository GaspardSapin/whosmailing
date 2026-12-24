// The body of the scan panel for a run of kind `trash` (spec docs/specs/07-trash.md section 11.2 point 4): the
// stage line, a bar, the Stop button, and the end texts (moved, partial, stopped, failed). The dialog of the flow shows
// the same run while it is open, so the panel only appears when the dialog is not there (a run adopted after a reload,
// or one whose dialog was closed). Nothing here is an address or a path.
import type { ScanStatus } from "@/backend/types";
import { errorText, t, tp } from "@/locale";
import { useAccountMethod } from "@/state/stores/accounts";
import { isRunningScan, scanStore } from "@/state/stores/scan";
import { untreated } from "@/components/Trash/remaining";
import styles from "./Scan.module.css";

function Bar({ percent, label }: { percent: number; label: string }) {
  const value = Math.min(100, Math.max(0, percent));
  return (
    <div
      className={styles.track}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value}
    >
      <div className={styles.fill} style={{ width: `${value}%` }} />
    </div>
  );
}

function stageText(status: ScanStatus): string {
  const run = status.trash;
  if (run === null || run.stage === "verifying") return t("trash.run.verifying");
  if (run.stage === "awaitingConfirmation") return t("trash.run.awaiting");
  if (run.stage === "observing") return t("trash.run.observing");
  return t("trash.run.moving", { done: run.moved, total: run.verified });
}

/** The panel of a Trash move run: working, or one of its end states. */
export function ScanTrashMove({ status }: { status: ScanStatus }) {
  const act = scanStore.getState();
  const run = status.trash;
  const method = useAccountMethod(status.accountId);
  const close = (
    <button type="button" className={styles.secondary} onClick={() => act.dismiss()}>
      {t("common.close")}
    </button>
  );
  if (isRunningScan(status.phase)) {
    const text = stageText(status);
    const awaiting = run?.stage === "awaitingConfirmation";
    return (
      <>
        <div className={styles.phase}>
          <span className={styles.spinner} aria-hidden="true" />
          <span role="status">{text}</span>
        </div>
        {awaiting ? null : <Bar percent={status.percent} label={text} />}
        <div className={styles.buttons}>
          <button
            type="button"
            className={styles.secondary}
            disabled={awaiting}
            onClick={() => void act.cancel()}
          >
            {t("trash.run.stop")}
          </button>
        </div>
      </>
    );
  }
  if (status.phase === "failed") {
    return (
      <>
        <p className={styles.line}>{t("trash.error.title")}</p>
        {status.error !== null ? (
          <p role="alert" className={styles.error}>
            {errorText(status.error.code, status.error.details, method)}
          </p>
        ) : null}
        <div className={styles.buttons}>{close}</div>
      </>
    );
  }
  const outcome = run?.outcome ?? null;
  const summary = outcome !== null && "state" in outcome ? outcome : null;
  if (summary?.state === "declined") {
    // The native window was declined: nothing was moved, which is neither a success nor an error.
    return (
      <>
        <p role="status" className={styles.line}>
          {t("trash.result.declined")}
        </p>
        <div className={styles.buttons}>{close}</div>
      </>
    );
  }
  const moved = summary?.moved ?? run?.moved ?? 0;
  const failed = summary?.failed ?? run?.failed ?? 0;
  const rest = untreated(run?.itemsTotal ?? null, summary);
  return (
    <>
      {moved > 0 || failed === 0 ? (
        <p role="status" className={styles.line}>
          {moved > 0 ? tp("trash.result.done", moved, { moved }) : t("trash.result.nothing")}
        </p>
      ) : null}
      {moved > 0 ? <p className={styles.line}>{t("trash.result.undo")}</p> : null}
      {failed > 0 ? (
        <p role="status" className={styles.warn}>
          {tp("trash.result.partial", failed, { failed })}
        </p>
      ) : null}
      {rest !== null ? (
        <p role="status" className={styles.warn}>
          {tp("trash.result.rest", rest, { n: rest })}
        </p>
      ) : null}
      {status.phase === "stopped" ? (
        <p role="status" className={styles.line}>
          {t("trash.result.stopped")}
        </p>
      ) : null}
      <div className={styles.buttons}>{close}</div>
    </>
  );
}
