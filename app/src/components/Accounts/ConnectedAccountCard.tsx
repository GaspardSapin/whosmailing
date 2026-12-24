// One connected Gmail account in the sidebar (spec docs/specs/03-auth-imap.md section 10.2): a dot, the address, a
// state line (connected, or reconnection needed) and a "..." menu: folders, reconnect, disconnect. The address is
// untrusted text (`<Text dir="ltr">`). The menu is `components/Menu`.
import { useId, useRef, useState } from "react";
import type { ConnectedAccount } from "@/backend/types";
import { DotsIcon } from "@/components/icons";
import { Menu } from "@/components/Menu/Menu";
import { attachmentsState } from "@/components/Scan/attachmentsState";
import { ScanButton } from "@/components/Scan/ScanButton";
import { Text } from "@/components/Text";
import { formatDay } from "@/format/date";
import { t, tp } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import { isRunningScan, useScan } from "@/state/stores/scan";
import styles from "./ConnectedAccountCard.module.css";

const SECS_PER_DAY = 86_400;

export interface ConnectedAccountCardProps {
  account: ConnectedAccount;
}

export function ConnectedAccountCard({ account }: ConnectedAccountCardProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const rejected = account.credentials === "rejected";
  // A card that needs the user (no credential, or a password Gmail refused) shows no scan line and no folder list.
  const missing = account.credentials === "missing" || rejected;
  const byPassword = account.method === "appPassword";
  // An app-password account with no password to use (refused by Gmail, or gone from this PC) is fixed by typing one.
  const needsPassword = byPassword && missing;
  // Signing out of an account while its scan runs would pull the credentials from under it (the engine refuses too).
  const scanning = useScan(
    (s) =>
      (s.starting && s.startingAccountId === account.id) ||
      (isRunningScan(s.status.phase) && s.status.accountId === account.id),
  );
  const summary = account.scan;
  const scanLine =
    summary === null
      ? t("accounts.scan.never")
      : summary.complete
        ? tp("accounts.scan.summary", summary.messages)
        : t("accounts.scan.incomplete");
  // The "synced on" line shows the later of the last full scan and the last sync (spec 05 section 11.2 point 1).
  const lastAt =
    summary === null || !summary.complete
      ? null
      : Math.max(summary.lastScanAt ?? 0, summary.lastSyncAt ?? 0);
  const syncedLine =
    lastAt === null || lastAt <= 0
      ? null
      : t("accounts.scan.syncedAt", { date: formatDay(Math.floor(lastAt / SECS_PER_DAY)) });

  // The attachments pass (spec 06 section 12.2 point 1): only on a complete scan; the cost note while it is due.
  const attachments = summary === null || !summary.complete ? null : attachmentsState(summary);
  const attachmentsLine =
    attachments === null
      ? null
      : attachments === "never"
        ? t("accounts.attachments.never")
        : attachments === "stale"
          ? t("accounts.attachments.stale")
          : t("accounts.attachments.doneAt", {
              date: formatDay(Math.floor((summary?.attachmentsDoneAt ?? 0) / SECS_PER_DAY)),
            });

  const run = (action: () => void): void => {
    setOpen(false);
    action();
  };

  return (
    <div ref={rootRef} className={styles.card} data-testid="connected-account">
      <span className={`${styles.dot} ${missing ? styles.dotMissing : ""}`} aria-hidden="true" />
      <span className={styles.texts}>
        <span className={styles.email}>
          <Text dir="ltr">{account.email}</Text>
        </span>
        <span className={`${styles.state} ${missing ? styles.stateMissing : ""}`}>
          {rejected
            ? t("accounts.credentialsRejected")
            : missing
              ? t(
                  byPassword
                    ? "accounts.credentialsMissing.appPassword"
                    : "accounts.credentialsMissing",
                )
              : t("accounts.connected")}
        </span>
        <span className={styles.badge} data-testid="method-badge">
          {byPassword ? t("accounts.method.badge.appPassword") : t("accounts.method.badge.google")}
        </span>
        {needsPassword ? (
          <button
            type="button"
            className={styles.fix}
            onClick={() => accountsStore.getState().openForm(account.email, "appPassword")}
          >
            {t("accounts.menu.newPassword")}
          </button>
        ) : null}
        {missing ? null : <span className={styles.state}>{scanLine}</span>}
        {missing || syncedLine === null ? null : <span className={styles.state}>{syncedLine}</span>}
        {missing || attachmentsLine === null ? null : (
          <span className={styles.state} data-testid="attachments-line">
            {attachmentsLine}
          </span>
        )}
        {missing || attachments === null || attachments === "current" ? null : (
          <span className={styles.state}>{t("accounts.attachments.cost")}</span>
        )}
      </span>
      <button
        ref={buttonRef}
        type="button"
        className={styles.more}
        aria-label={t("sidebar.accountOptions")}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => setOpen((v) => !v)}
      >
        <DotsIcon />
      </button>
      {open ? (
        <Menu
          id={menuId}
          className={styles.menu}
          rootRef={rootRef}
          buttonRef={buttonRef}
          onClose={() => setOpen(false)}
        >
          {missing ? null : (
            <button
              type="button"
              role="menuitem"
              className={styles.item}
              onClick={() => run(() => void accountsStore.getState().showFolders(account.id))}
            >
              {t("accounts.menu.folders")}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            className={styles.item}
            onClick={() =>
              run(() =>
                accountsStore
                  .getState()
                  .openForm(account.email, byPassword ? "appPassword" : "google"),
              )
            }
          >
            {needsPassword ? t("accounts.menu.newPassword") : t("accounts.menu.reconnect")}
          </button>
          <button
            type="button"
            role="menuitem"
            className={styles.item}
            disabled={scanning}
            title={scanning ? t("error.scanBusy") : undefined}
            onClick={() => run(() => accountsStore.getState().askDisconnect(account))}
          >
            {t("accounts.menu.disconnect")}
          </button>
        </Menu>
      ) : null}
      <div className={styles.scan}>
        <ScanButton account={account} />
      </div>
    </div>
  );
}
