// The modal of the Trash move flow (spec docs/specs/07-trash.md section 11.2 points 2 to 5), mounted once by `App`.
// It follows the store's step: the plan (instant, local), the verification (a dry run: read only, with its progress and
// a way to stop it), the confirmation (`ConfirmDialog`), the move (progress and Stop, fed by `scan_status`), the result
// card and the failures. Every failure is shown by its `error.<code>` text (`error.trashRefused.<reason>`), never
// by the English message. The node label is untrusted text and goes through `<Text>`.
import { useId, type ReactNode } from "react";
import type { TrashRunStatus, ScanStatus } from "@/backend/types";
import { ModalDialog } from "@/components/Accounts/ModalDialog";
import dialog from "@/components/Accounts/Dialog.module.css";
import { Text } from "@/components/Text";
import { errorText, t, tp } from "@/locale";
import { useTrashTarget } from "@/state/flow/trashTarget";
import { useAccountMethod } from "@/state/stores/accounts";
import { useTrash, trashStore } from "@/state/stores/trash";
import { useScan } from "@/state/stores/scan";
import { ConfirmDialog } from "./ConfirmDialog";
import { untreated } from "./remaining";
import styles from "./Trash.module.css";

/** The run counters of the trash move run in the scan slot, `null` when the slot holds something else. */
function runOf(status: ScanStatus, batchId: number | null): TrashRunStatus | null {
  const run = status.kind === "trash" ? status.trash : null;
  return run !== null && run.batchId === batchId ? run : null;
}

function Bar({ percent, label }: { percent: number; label: string }) {
  const value = Math.min(100, Math.max(0, percent));
  return (
    <div
      className={dialog.track}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value}
    >
      <div className={dialog.fill} style={{ width: `${value}%` }} />
    </div>
  );
}

function share(done: number, total: number): number {
  return total <= 0 ? 0 : Math.floor((done * 100) / total);
}

function Working({ title, children }: { title: string; children: ReactNode }) {
  const titleId = useId();
  return (
    <section aria-labelledby={titleId}>
      <h2 id={titleId} className={dialog.title}>
        {title}
      </h2>
      {children}
    </section>
  );
}

function Planning() {
  return (
    <Working title={t("trash.verify.title")}>
      <div className={dialog.phase}>
        <span className={dialog.spinner} aria-hidden="true" />
        <span role="status">{t("trash.planning")}</span>
      </div>
      <div className={dialog.actions}>
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().close()}
        >
          {t("trash.confirm.cancel")}
        </button>
      </div>
    </Working>
  );
}

function Verifying({ run }: { run: TrashRunStatus | null }) {
  const checked = run === null ? 0 : run.verified + run.gone + run.protected;
  const total = run?.itemsTotal ?? 0;
  const label = t("trash.run.verifying");
  return (
    <Working title={t("trash.verify.title")}>
      <div className={dialog.phase}>
        <span className={dialog.spinner} aria-hidden="true" />
        <span role="status">{label}</span>
      </div>
      <Bar percent={share(checked, total)} label={label} />
      {run === null ? null : (
        <p className={styles.line}>
          {t("trash.verify.progress", { done: checked, total: run.itemsTotal })}
        </p>
      )}
      <p className={dialog.note}>{t("trash.verify.readOnly")}</p>
      <div className={dialog.actions}>
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().stop()}
        >
          {t("trash.confirm.cancel")}
        </button>
      </div>
    </Working>
  );
}

function Moving({ run }: { run: TrashRunStatus | null }) {
  if (run?.stage === "awaitingConfirmation") return <Awaiting />;
  const total = run?.verified ?? 0;
  const done = run?.moved ?? 0;
  const text =
    run?.stage === "observing" ? t("trash.run.observing") : t("trash.run.moving", { done, total });
  return (
    <Working title={t("trash.confirm.title")}>
      <div className={dialog.phase}>
        <span className={dialog.spinner} aria-hidden="true" />
        <span role="status">{text}</span>
      </div>
      <Bar percent={share(done, total)} label={text} />
      <div className={dialog.actions}>
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().stop()}
        >
          {t("trash.run.stop")}
        </button>
      </div>
    </Working>
  );
}

/**
 * The desktop's own confirmation window is open (spec 07 D20, section 11.5). Nothing is moved until it is answered;
 * Stop only takes effect once the window is closed, so it is disabled here.
 */
function Awaiting() {
  return (
    <Working title={t("trash.confirm.title")}>
      <div className={dialog.phase}>
        <span className={dialog.spinner} aria-hidden="true" />
        <span role="status">{t("trash.run.awaiting")}</span>
      </div>
      <div className={dialog.actions}>
        <button type="button" className={dialog.secondary} disabled>
          {t("trash.run.stop")}
        </button>
      </div>
    </Working>
  );
}

/**
 * The user answered "Annuler" in the native window. Neither a success nor an error: nothing was moved and the batch is
 * still staged, so the user may go back to the confirmation or close.
 */
function Declined() {
  const canResume = useTrash((s) => s.confirm !== null);
  return (
    <Working title={t("trash.confirm.title")}>
      <p role="status" className={styles.summary}>
        {t("trash.result.declined")}
      </p>
      <div className={dialog.actions}>
        {canResume ? (
          <button
            type="button"
            className={dialog.primary}
            onClick={() => trashStore.getState().backToConfirm()}
          >
            {t("trash.result.resume")}
          </button>
        ) : null}
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().close()}
        >
          {t("common.close")}
        </button>
      </div>
    </Working>
  );
}

function Result() {
  const summary = useTrash((s) => s.summary);
  const stopped = useTrash((s) => s.stopped);
  const canRetry = useTrash((s) => s.confirm !== null);
  const batchTotal = useTrash((s) => s.batchTotal);
  const rest = untreated(batchTotal, summary);
  const moved = summary?.moved ?? 0;
  const failed = summary?.failed ?? 0;
  const resumable = stopped || failed > 0 || rest !== null;
  return (
    <Working title={t("trash.confirm.title")}>
      {moved > 0 ? (
        <p role="status" className={styles.summary}>
          {tp("trash.result.done", moved, { moved })}
        </p>
      ) : failed > 0 ? null : (
        // With failed items the outcome is unknown, not "nothing moved": the warning below says what is known.
        <p role="status" className={styles.summary}>
          {t("trash.result.nothing")}
        </p>
      )}
      {moved > 0 ? <p className={dialog.text}>{t("trash.result.undo")}</p> : null}
      {summary !== null && summary.gone + summary.protected > 0 ? (
        <p className={styles.line}>
          {t("trash.confirm.vanished", { gone: summary.gone, protected: summary.protected })}
        </p>
      ) : null}
      {failed > 0 ? (
        <p role="status" className={dialog.warn}>
          {tp("trash.result.partial", failed, { failed })}
        </p>
      ) : null}
      {rest !== null ? (
        <p role="status" className={dialog.warn}>
          {tp("trash.result.rest", rest, { n: rest })}
        </p>
      ) : null}
      {stopped ? (
        <p role="status" className={dialog.warn}>
          {t("trash.result.stopped")}
        </p>
      ) : null}
      <div className={dialog.actions}>
        {resumable && canRetry ? (
          <button
            type="button"
            className={dialog.primary}
            onClick={() => void trashStore.getState().retryMove()}
          >
            {t("trash.result.retry")}
          </button>
        ) : null}
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().close()}
        >
          {t("common.close")}
        </button>
      </div>
    </Working>
  );
}

function Failure() {
  const error = useTrash((s) => s.error);
  const canRetry = useTrash((s) => s.confirm !== null);
  const target = useTrashTarget();
  const method = useAccountMethod(
    target.ok || target.reason === "running" ? target.accountId : null,
  );
  return (
    <Working title={t("trash.error.title")}>
      <p role="alert" className={dialog.error}>
        {error === null ? t("error.unknown") : errorText(error.code, error.details, method)}
      </p>
      {canRetry ? <p className={dialog.text}>{t("trash.error.rerun")}</p> : null}
      <div className={dialog.actions}>
        {canRetry ? (
          <button
            type="button"
            className={dialog.primary}
            onClick={() => void trashStore.getState().retryMove()}
          >
            {t("trash.result.retry")}
          </button>
        ) : null}
        <button
          type="button"
          className={dialog.secondary}
          onClick={() => void trashStore.getState().close()}
        >
          {t("common.close")}
        </button>
      </div>
    </Working>
  );
}

export function TrashMoveDialog() {
  const step = useTrash((s) => s.step);
  const batchId = useTrash((s) => s.batchId);
  const confirm = useTrash((s) => s.confirm);
  const labelDir = useTrash((s) => s.labelDir);
  const run = useScan((s) => runOf(s.status, batchId));
  const nameId = useId();
  if (step === "closed") return null;
  const act = trashStore.getState();
  // Escape: a verification is stopped, a move is only stopped with its button, the other steps just close.
  const onClose = (): void => {
    if (step === "moving") return;
    if (step === "verifying") void act.stop();
    else void act.close();
  };
  let body: ReactNode;
  switch (step) {
    case "planning":
      body = <Planning />;
      break;
    case "verifying":
      body = <Verifying run={run} />;
      break;
    case "confirm":
      body =
        confirm === null ? null : (
          <ConfirmDialog
            model={confirm}
            labelDir={labelDir}
            onConfirm={() => void act.confirmMove()}
            onCancel={() => void act.close()}
          />
        );
      break;
    case "moving":
      body = <Moving run={run} />;
      break;
    case "declined":
      body = <Declined />;
      break;
    case "result":
      body = <Result />;
      break;
    case "error":
      body = <Failure />;
      break;
  }
  return (
    <ModalDialog labelledBy={nameId} onClose={onClose}>
      <TrashLabel id={nameId} />
      {body}
    </ModalDialog>
  );
}

/** The accessible name of the dialog: the node label, isolated (it is untrusted text), on a hidden line. */
function TrashLabel({ id }: { id: string }) {
  const label = useTrash((s) => s.label);
  const labelDir = useTrash((s) => s.labelDir);
  return (
    <p id={id} className={styles.srOnly}>
      {t("trash.title")}
      {label === "" ? null : (
        <>
          {" "}
          <Text dir={labelDir}>{label}</Text>
        </>
      )}
    </p>
  );
}
