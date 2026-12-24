// The panel of batches (spec docs/specs/07-trash.md section 11.2 point 6), opened by the header card: what is staged
// (a draft that has not expired, or a confirmed batch a stop or a crash left unfinished, each with "Reprendre", which
// verifies it again before the confirmation) and the history (finished or superseded batches with their counts and
// dates). Labels are untrusted text (`<Text>`); a failure to read the list is shown by its `error.<code>` text.
import { useId } from "react";
import type { TrashBatchView } from "@/backend/types";
import { ModalDialog } from "@/components/Accounts/ModalDialog";
import dialog from "@/components/Accounts/Dialog.module.css";
import { Text } from "@/components/Text";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { errorText, t, tp } from "@/locale";
import { useTrashTarget } from "@/state/flow/trashTarget";
import { useAccountMethod } from "@/state/stores/accounts";
import { DRAFT_LIFETIME_SECS, trashStore, useTrash } from "@/state/stores/trash";
import styles from "./Trash.module.css";

const SECS_PER_DAY = 86_400;

/** `true` for a batch the user can continue: a draft that has not expired, or a confirmed one left unfinished. */
export function isResumable(batch: TrashBatchView, nowSecs: number): boolean {
  if (batch.state === "draft") return batch.createdAt + DRAFT_LIFETIME_SECS > nowSecs;
  if (batch.state === "done") return false;
  return batch.confirmedAt !== null;
}

function stateText(state: TrashBatchView["state"]): string {
  switch (state) {
    case "draft":
      return t("trash.state.draft");
    case "confirmed":
      return t("trash.state.confirmed");
    case "running":
      return t("trash.state.running");
    case "done":
      return t("trash.state.done");
    case "aborted":
      return t("trash.state.aborted");
  }
}

function Row({
  batch,
  canResume,
  onResume,
}: {
  batch: TrashBatchView;
  canResume: boolean;
  onResume: (() => void) | null;
}) {
  return (
    <li className={styles.item}>
      <div className={styles.itemHead}>
        <span className={styles.itemLabel}>
          <Text dir="ltr">{batch.label}</Text>
        </span>
        <span className={styles.itemState}>{stateText(batch.state)}</span>
      </div>
      <span className={styles.itemDetail}>
        {t("trash.panel.detail", {
          count: tp("unit.messages", batch.count),
          size: formatBytes(batch.bytes),
          date: formatDay(Math.floor(batch.createdAt / SECS_PER_DAY)),
        })}
      </span>
      {batch.moved > 0 ? (
        <span className={styles.itemDetail}>{tp("trash.panel.moved", batch.moved)}</span>
      ) : null}
      {onResume === null ? null : (
        <div className={dialog.actions}>
          <button type="button" className={dialog.primary} disabled={!canResume} onClick={onResume}>
            {t("trash.panel.resume")}
          </button>
        </div>
      )}
    </li>
  );
}

export function TrashMovePanel() {
  const open = useTrash((s) => s.panelOpen);
  const flowStep = useTrash((s) => s.step);
  const batches = useTrash((s) => s.batches);
  const target = useTrashTarget();
  const titleId = useId();
  const method = useAccountMethod(
    target.ok || target.reason === "running" ? target.accountId : null,
  );
  if (!open || flowStep !== "closed") return null;
  const act = trashStore.getState();
  const nowSecs = Math.floor(batches.loadedAtMs / 1_000);
  const staged = batches.list.filter((b) => isResumable(b, nowSecs));
  const history = batches.list.filter((b) => !isResumable(b, nowSecs));
  const accountId = target.ok || target.reason === "running" ? target.accountId : null;
  return (
    <ModalDialog labelledBy={titleId} onClose={() => act.closePanel()}>
      <h2 id={titleId} className={dialog.title}>
        {t("trash.panel.title")}
      </h2>
      <p className={dialog.text}>{t("trash.panel.subtitle")}</p>
      {batches.status === "loading" && batches.list.length === 0 ? (
        <p role="status" className={dialog.text}>
          {t("trash.panel.loading")}
        </p>
      ) : null}
      {batches.status === "error" && batches.error !== null ? (
        <p role="alert" className={dialog.error}>
          {errorText(batches.error.code, batches.error.details, method)}
        </p>
      ) : null}
      {batches.status === "ready" && batches.list.length === 0 ? (
        <p className={dialog.text}>{t("trash.panel.empty")}</p>
      ) : null}
      {staged.length > 0 ? (
        <>
          <h3 className={styles.sectionTitle}>{t("trash.panel.staged")}</h3>
          <ul className={styles.list}>
            {staged.map((b) => (
              <Row
                key={b.id}
                batch={b}
                canResume={target.ok && accountId !== null}
                onResume={() => {
                  if (accountId !== null) void act.resume(accountId, b);
                }}
              />
            ))}
          </ul>
        </>
      ) : null}
      {history.length > 0 ? (
        <>
          <h3 className={styles.sectionTitle}>{t("trash.panel.history")}</h3>
          <ul className={styles.list}>
            {history.map((b) => (
              <Row key={b.id} batch={b} canResume={false} onResume={null} />
            ))}
          </ul>
        </>
      ) : null}
      <div className={dialog.actions}>
        <button type="button" className={dialog.secondary} onClick={() => act.closePanel()}>
          {t("common.close")}
        </button>
      </div>
    </ModalDialog>
  );
}
