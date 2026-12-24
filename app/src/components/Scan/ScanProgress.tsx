// The scan panel at the top of the sidebar (spec docs/specs/04-scan.md section 11): the phase, a bar, the percent
// (worded as an estimate while it runs), the counts, the rate, the time left, the connections, the bytes of today,
// the throttling banner, and the end states: done (with the failed chunks), stopped (the text of its reason, with
// the resume button) and failed (the `error.<code>` text, with the retry button). The address is untrusted text and goes
// through `<Text>`. Nothing here shows a path, a mailbox name or a string from the server.
//
// A run of kind `attachments` (spec docs/specs/06-attachments.md section 12.2 point 4) has its own title, the
// "{done} messages sur {total}" line, an exact percent, the counters (with attachments, unreadable) and its end texts
// (up to date, done, gaps, the three stop reasons, failed).
//
// A run of kind `sync` (spec docs/specs/05-sync.md section 11.2 point 4) has its own wording: the title, the stage
// line from `sync.stage`, the counters (new, updated, removed, recovered) in place of "X sur Y messages", and its end
// texts (up to date, done, gaps, stop reasons, the reset of Gmail's change log). While `scan_start` is in flight the
// kind is not known yet: an account whose scan is complete is going to be synchronized, so the panel says so at once.
import { useId, type ReactNode } from "react";
import type {
  AttachmentsStatus,
  ScanPhase,
  ScanStatus,
  SyncStage,
  SyncStatus,
} from "@/backend/types";
import { Text } from "@/components/Text";
import { formatBytes } from "@/format/bytes";
import { formatDuration } from "@/format/duration";
import { errorText, t, tp } from "@/locale";
import { useAccountMethod, useAccounts } from "@/state/stores/accounts";
import { isRunningScan, LOST_AFTER_FAILURES, scanStore, useScan } from "@/state/stores/scan";
import { useTrash } from "@/state/stores/trash";
import { ScanTrashMove } from "./ScanTrashMove";
import styles from "./Scan.module.css";
import type { LocaleKey } from "@/locale/fr";

/** A private-use character that cannot occur in the locale text: marks where the address goes. */
const SLOT = "\ue000";

/** What the panel words: a scan, a sync or an attachments pass. */
type RunKind = "scan" | "sync" | "attachments" | "trash";

function titleKey(kind: RunKind): LocaleKey {
  return kind === "attachments"
    ? "scan.attachments.title"
    : kind === "sync"
      ? "scan.sync.title"
      : kind === "trash"
        ? "trash.run.title"
        : "scan.title";
}

/** The title with the address isolated in `<Text>` (a Hebrew letter in it must not reorder the French). */
function title(email: string, kind: RunKind): ReactNode {
  const [before = "", after = ""] = t(titleKey(kind), { email: SLOT }).split(SLOT);
  return (
    <>
      {before}
      <Text dir="ltr">{email}</Text>
      {after}
    </>
  );
}

/** The French line of a phase (the stop reason has its own text, see `StopText`). */
export function scanPhaseText(phase: ScanPhase): string {
  switch (phase) {
    case "idle":
    case "connecting":
      return t("scan.phase.connecting");
    case "planning":
      return t("scan.phase.planning");
    case "scanning":
      return t("scan.phase.scanning");
    case "finishing":
      return t("scan.phase.finishing");
    case "done":
      return t("scan.phase.done");
    case "stopped":
      return t("scan.phase.stopped");
    case "failed":
      return t("scan.phase.failed");
  }
}

/** The stage line of a sync that works. */
function stageText(stage: SyncStage): string {
  switch (stage) {
    case "newMessages":
      return t("scan.sync.stage.newMessages");
    case "changes":
      return t("scan.sync.stage.changes");
    case "deletions":
      return t("scan.sync.stage.deletions");
  }
}

function syncStopText(status: ScanStatus): string {
  switch (status.stopReason) {
    case "cancelled":
      return t("scan.sync.stop.cancelled");
    case "dailyBudget":
      return t("scan.sync.stop.dailyBudget");
    case "throttled":
      return t("scan.sync.stop.throttled");
    case null:
      return t("scan.phase.stopped");
  }
}

function stopText(status: ScanStatus): string {
  switch (status.stopReason) {
    case "cancelled":
      return t("scan.stop.cancelled");
    case "dailyBudget":
      return t("scan.stop.dailyBudget");
    case "throttled":
      return t("scan.stop.throttled");
    case null:
      return t("scan.phase.stopped");
  }
}

function Bar({ status, label }: { status: ScanStatus; label: string }) {
  const percent = Math.min(100, Math.max(0, status.percent));
  return (
    <div
      className={styles.track}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent}
    >
      <div className={styles.fill} style={{ width: `${percent}%` }} />
    </div>
  );
}

/** The sync counters: new, updated, removed always, recovered only when there are some. */
function SyncCounters({ sync }: { sync: SyncStatus }) {
  return (
    <div data-testid="sync-counters">
      <p className={styles.line}>{tp("scan.sync.added", sync.newMessages)}</p>
      <p className={styles.line}>{tp("scan.sync.updated", sync.updated)}</p>
      <p className={styles.line}>{tp("scan.sync.removed", sync.removed)}</p>
      {sync.recovered > 0 ? (
        <p className={styles.line}>{tp("scan.sync.recovered", sync.recovered)}</p>
      ) : null}
    </div>
  );
}

/** The counters of an attachments pass: messages read, those with attachments, the unreadable ones. */
function AttachmentsCounters({
  attachments,
  withProgress,
}: {
  attachments: AttachmentsStatus;
  withProgress: boolean;
}) {
  return (
    <div data-testid="attachments-counters">
      {withProgress ? (
        <p className={styles.line}>
          {t("scan.attachments.progress", {
            done: attachments.rowsDone,
            total: attachments.rowsTotal,
          })}
        </p>
      ) : null}
      {attachments.withAttachments > 0 ? (
        <p className={styles.line}>{tp("scan.attachments.found", attachments.withAttachments)}</p>
      ) : null}
      {attachments.unreadable > 0 ? (
        <p className={styles.line}>{tp("scan.attachments.unreadable", attachments.unreadable)}</p>
      ) : null}
    </div>
  );
}

function Counts({ status }: { status: ScanStatus }) {
  if (status.messagesTotal === null) return null;
  return (
    <p className={styles.line}>
      {t("scan.counts", { done: status.messagesDone, total: status.messagesTotal })}
    </p>
  );
}

/** Rate, time left, connections, bytes of today: the figures of a scan that works. */
function Figures({ status, kind }: { status: ScanStatus; kind: RunKind }) {
  return (
    <>
      {kind === "attachments" ? (
        status.attachments === null ? null : (
          <AttachmentsCounters attachments={status.attachments} withProgress />
        )
      ) : kind === "sync" ? (
        status.sync === null ? null : (
          <SyncCounters sync={status.sync} />
        )
      ) : (
        <Counts status={status} />
      )}
      {status.messagesPerSec > 0 ? (
        <p className={styles.line}>{t("scan.rate", { rate: status.messagesPerSec })}</p>
      ) : null}
      {status.etaSecs !== null ? (
        <p className={styles.line}>{t("scan.eta", { eta: formatDuration(status.etaSecs) })}</p>
      ) : null}
      {status.connectionsActive > 0 ? (
        <p className={styles.line}>{tp("scan.connections", status.connectionsActive)}</p>
      ) : null}
      {status.dailyLimitBytes > 0 ? (
        <p className={styles.line}>
          {t("scan.bytesToday", {
            used: formatBytes(status.bytesToday),
            limit: formatBytes(status.dailyLimitBytes),
          })}
        </p>
      ) : null}
    </>
  );
}

function Notes({ status }: { status: ScanStatus }) {
  return (
    <>
      {status.restarted ? <p className={styles.line}>{t("scan.restarted")}</p> : null}
      {status.skippedMessages > 0 ? (
        <p className={styles.line}>{tp("scan.skipped", status.skippedMessages)}</p>
      ) : null}
    </>
  );
}

function Running({
  status,
  starting,
  lost,
  kind,
}: {
  status: ScanStatus;
  starting: boolean;
  lost: boolean;
  kind: RunKind;
}) {
  const act = scanStore.getState();
  const phase: ScanPhase = starting ? "connecting" : status.phase;
  const counting = phase === "scanning" || phase === "finishing";
  const text =
    kind === "sync" && phase === "scanning" && status.sync !== null
      ? stageText(status.sync.stage)
      : kind === "attachments" && phase === "scanning"
        ? t("scan.attachments.running")
        : scanPhaseText(phase);
  return (
    <>
      <div className={styles.phase}>
        <span className={styles.spinner} aria-hidden="true" />
        <span role="status">{text}</span>
      </div>
      {counting ? (
        <>
          <Bar status={status} label={text} />
          <p className={styles.percent}>
            {kind === "attachments"
              ? t("scan.attachments.percent", { percent: status.percent })
              : t("scan.percent", { percent: status.percent })}
          </p>
          {status.throttledForSecs !== null ? (
            <p role="status" className={styles.warn}>
              {t("scan.throttled", { secs: status.throttledForSecs })}
            </p>
          ) : null}
          <Figures status={status} kind={kind} />
        </>
      ) : null}
      <Notes status={status} />
      {lost ? (
        <p role="status" className={styles.line}>
          {t("scan.engineLost")}
        </p>
      ) : null}
      {starting ? null : (
        <div className={styles.buttons}>
          <button type="button" className={styles.secondary} onClick={() => void act.cancel()}>
            {t("scan.cancel")}
          </button>
        </div>
      )}
    </>
  );
}

function SyncEnded({ status }: { status: ScanStatus }) {
  const act = scanStore.getState();
  const method = useAccountMethod(status.accountId);
  const accountId = status.accountId;
  const sync = status.sync;
  const again = (label: string) =>
    accountId === null ? null : (
      <button type="button" className={styles.primary} onClick={() => void act.start(accountId)}>
        {label}
      </button>
    );
  const close = (
    <button type="button" className={styles.secondary} onClick={() => act.dismiss()}>
      {t("common.close")}
    </button>
  );
  if (status.phase === "done") {
    const upToDate = sync?.upToDate === true;
    const gaps = sync !== null && !sync.complete && !upToDate;
    const line = upToDate
      ? t("scan.sync.upToDate")
      : gaps
        ? tp("scan.sync.gaps", Math.max(1, sync.changesSkipped))
        : t("scan.sync.done");
    return (
      <>
        <p role="status" className={gaps ? styles.warn : styles.line}>
          {line}
        </p>
        {sync !== null && sync.modseqReset ? (
          <p className={styles.line}>{t("scan.sync.modseqReset")}</p>
        ) : null}
        {sync !== null && !upToDate ? <SyncCounters sync={sync} /> : null}
        <Notes status={status} />
        <div className={styles.buttons}>
          {gaps ? again(t("scan.sync")) : null}
          {close}
        </div>
      </>
    );
  }
  if (status.phase === "stopped") {
    return (
      <>
        <p role="status" className={styles.line}>
          {syncStopText(status)}
        </p>
        <Bar status={status} label={scanPhaseText("stopped")} />
        {sync === null ? null : <SyncCounters sync={sync} />}
        <Notes status={status} />
        <div className={styles.buttons}>
          {again(t("scan.sync"))}
          {close}
        </div>
      </>
    );
  }
  return (
    <>
      <p className={styles.line}>{t("scan.sync.failed")}</p>
      {status.error !== null ? (
        <p role="alert" className={styles.error}>
          {errorText(status.error.code, status.error.details, method)}
        </p>
      ) : null}
      <div className={styles.buttons}>
        {again(t("scan.retry"))}
        {close}
      </div>
    </>
  );
}

function attachmentsStopText(status: ScanStatus): string {
  switch (status.stopReason) {
    case "cancelled":
      return t("scan.attachments.stop.cancelled");
    case "dailyBudget":
      return t("scan.attachments.stop.dailyBudget");
    case "throttled":
      return t("scan.attachments.stop.throttled");
    case null:
      return t("scan.phase.stopped");
  }
}

/** The end of an attachments pass: up to date, done (with the counters), gaps, stopped or failed. */
function AttachmentsEnded({ status }: { status: ScanStatus }) {
  const act = scanStore.getState();
  const method = useAccountMethod(status.accountId);
  const accountId = status.accountId;
  const attachments = status.attachments;
  const again = (label: string) =>
    accountId === null ? null : (
      <button
        type="button"
        className={styles.primary}
        onClick={() => void act.start(accountId, "attachments")}
      >
        {label}
      </button>
    );
  const close = (
    <button type="button" className={styles.secondary} onClick={() => act.dismiss()}>
      {t("common.close")}
    </button>
  );
  if (status.phase === "done") {
    const upToDate = attachments?.upToDate === true;
    const gaps = attachments !== null && !attachments.complete && !upToDate;
    // Incomplete with no failed window: the completion check found local data that does not match the database.
    const mismatch = gaps && attachments.windowsFailed === 0;
    const line = upToDate
      ? t("scan.attachments.upToDate")
      : mismatch
        ? t("scan.attachments.mismatch")
        : gaps
          ? tp("scan.attachments.gaps", attachments.windowsFailed)
          : t("scan.attachments.done");
    return (
      <>
        <p role="status" className={gaps ? styles.warn : styles.line}>
          {line}
        </p>
        {attachments !== null && !upToDate ? (
          <AttachmentsCounters attachments={attachments} withProgress={false} />
        ) : null}
        <div className={styles.buttons}>
          {gaps ? again(t("accounts.attachments.update")) : null}
          {close}
        </div>
      </>
    );
  }
  if (status.phase === "stopped") {
    return (
      <>
        <p role="status" className={styles.line}>
          {attachmentsStopText(status)}
        </p>
        <Bar status={status} label={scanPhaseText("stopped")} />
        {attachments === null ? null : (
          <AttachmentsCounters attachments={attachments} withProgress />
        )}
        <div className={styles.buttons}>
          {again(t("accounts.attachments.update"))}
          {close}
        </div>
      </>
    );
  }
  return (
    <>
      <p className={styles.line}>{t("scan.attachments.failed")}</p>
      {status.error !== null ? (
        <p role="alert" className={styles.error}>
          {errorText(status.error.code, status.error.details, method)}
        </p>
      ) : null}
      <div className={styles.buttons}>
        {again(t("scan.retry"))}
        {close}
      </div>
    </>
  );
}

function Ended({ status }: { status: ScanStatus }) {
  const act = scanStore.getState();
  const method = useAccountMethod(status.accountId);
  const accountId = status.accountId;
  const again = (label: string) =>
    accountId === null ? null : (
      <button type="button" className={styles.primary} onClick={() => void act.start(accountId)}>
        {label}
      </button>
    );
  const close = (
    <button type="button" className={styles.secondary} onClick={() => act.dismiss()}>
      {t("common.close")}
    </button>
  );
  if (status.phase === "done") {
    const gaps = status.chunksFailed > 0;
    return (
      <>
        <p role="status" className={gaps ? styles.warn : styles.line}>
          {gaps ? tp("scan.gaps", status.chunksFailed) : t("scan.phase.done")}
        </p>
        <Notes status={status} />
        <div className={styles.buttons}>
          {gaps ? again(t("scan.rescan")) : null}
          {close}
        </div>
      </>
    );
  }
  if (status.phase === "stopped") {
    return (
      <>
        <p role="status" className={styles.line}>
          {stopText(status)}
        </p>
        <Bar status={status} label={scanPhaseText("stopped")} />
        <Counts status={status} />
        <Notes status={status} />
        <div className={styles.buttons}>
          {again(t("scan.resume"))}
          {close}
        </div>
      </>
    );
  }
  return (
    <>
      <p className={styles.line}>{t("scan.phase.failed")}</p>
      {status.error !== null ? (
        <p role="alert" className={styles.error}>
          {errorText(status.error.code, status.error.details, method)}
        </p>
      ) : null}
      <div className={styles.buttons}>
        {again(t("scan.retry"))}
        {close}
      </div>
    </>
  );
}

export function ScanProgress() {
  const status = useScan((s) => s.status);
  const starting = useScan((s) => s.starting);
  const startingId = useScan((s) => s.startingAccountId);
  const startingRun = useScan((s) => s.startingRun);
  const accountId = starting ? startingId : status.accountId;
  const account = useAccounts((s) => s.connected.find((a) => a.id === accountId));
  const email = account?.email;
  const lost = useScan((s) => s.pollFailures >= LOST_AFTER_FAILURES);
  const headingId = useId();
  const flowOpen = useTrash((s) => s.step !== "closed");
  if (!starting && status.phase === "idle") return null;
  // The dialog of the Trash move flow shows its own run while it is open.
  if (!starting && status.kind === "trash" && flowOpen) return null;
  const running = starting || isRunningScan(status.phase);
  // Before the first status the kind is unknown: a complete scan is about to be synchronized.
  const kind: RunKind = starting
    ? startingRun === "attachments"
      ? "attachments"
      : account?.scan?.complete === true
        ? "sync"
        : "scan"
    : status.kind;
  return (
    <section
      className={styles.panel}
      aria-labelledby={email === undefined ? undefined : headingId}
      aria-label={email === undefined ? scanPhaseText(status.phase) : undefined}
      data-testid="scan-progress"
    >
      {email === undefined ? null : (
        <h3 id={headingId} className={styles.title} title={t(titleKey(kind), { email })}>
          {title(email, kind)}
        </h3>
      )}
      {kind === "trash" ? (
        <ScanTrashMove status={status} />
      ) : running ? (
        <Running status={status} starting={starting} lost={lost} kind={kind} />
      ) : kind === "attachments" ? (
        <AttachmentsEnded status={status} />
      ) : kind === "sync" ? (
        <SyncEnded status={status} />
      ) : (
        <Ended status={status} />
      )}
    </section>
  );
}
