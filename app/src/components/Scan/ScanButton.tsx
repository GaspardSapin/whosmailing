// The scan buttons of one connected account (spec docs/specs/04-scan.md section 11.1 point 1): "scan.start" (never
// scanned), "scan.resume" (an incomplete scan is saved), "scan.view" and "scan.sync" (a complete one; spec
// docs/specs/05-sync.md D18: one button that brings the data up to date, it replaces "scan.rescan"). Only one scan
// runs per process, so every button is disabled while any scan is starting or running; in browser mode (no scan backend) they are disabled and say why. An account whose credentials are missing has
// none: the card asks to reconnect first. A complete scan also offers the opt-in attachments pass (spec
// docs/specs/06-attachments.md section 12.2): "accounts.attachments.start" or, once one ran, "accounts.attachments.update".
import type { ConnectedAccount } from "@/backend/types";
import { t } from "@/locale";
import { scanStore, useScan, isRunningScan } from "@/state/stores/scan";
import styles from "./Scan.module.css";

export interface ScanButtonProps {
  account: ConnectedAccount;
}

export function ScanButton({ account }: ScanButtonProps) {
  const available = useScan((s) => s.backend !== null);
  const busy = useScan((s) => s.starting || isRunningScan(s.status.phase));
  if (account.credentials === "missing") return null;
  // A refused app password cannot read the mailbox: only the results already stored stay viewable (spec 09 D15).
  const rejected = account.credentials === "rejected";
  const disabled = !available || busy;
  const title = available ? undefined : t("accounts.desktopOnly");
  const act = scanStore.getState();
  const summary = account.scan;

  const button = (label: string, onClick: () => void, primary: boolean, needsMail = true) => (
    <button
      type="button"
      className={primary ? styles.primary : styles.secondary}
      disabled={disabled || (rejected && needsMail)}
      title={rejected && needsMail ? t("accounts.rejectedHint") : title}
      onClick={onClick}
    >
      {label}
    </button>
  );

  return (
    <div className={styles.buttons}>
      {summary === null ? (
        button(t("scan.start"), () => void act.start(account.id), true)
      ) : summary.complete ? (
        <>
          {button(t("scan.view"), () => void act.viewResults(account.id), true, false)}
          {button(t("scan.sync"), () => void act.start(account.id), false)}
          {button(
            t(
              summary.attachmentsDoneAt === null
                ? "accounts.attachments.start"
                : "accounts.attachments.update",
            ),
            () => void act.start(account.id, "attachments"),
            false,
          )}
        </>
      ) : (
        button(t("scan.resume"), () => void act.start(account.id), true)
      )}
    </div>
  );
}
