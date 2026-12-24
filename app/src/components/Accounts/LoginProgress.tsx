// The body of the add-account dialog once the login runs (spec docs/specs/03-auth-imap.md section 10.2): the phase
// text with an elapsed bar and Cancel while it runs, then one of three end states: added (the account and its
// folders), failed (the French text of `error.<code>` and Retry) or cancelled. The login status never holds a
// token, an authorization URL or a path, so there is nothing of the kind to show.
import type { AccountMethod, LoginPhase, LoginStatus } from "@/backend/types";
import { Text } from "@/components/Text";
import { errorText, t } from "@/locale";
import { accountsStore, isRunningPhase, useAccounts } from "@/state/stores/accounts";
import { isRunningScan, scanStore, useScan } from "@/state/stores/scan";
import { OAuthClientHelp } from "@/components/Welcome/OAuthClientHelp";
import { OpenGooglePage } from "./AppPassword/OpenGooglePage";
import { FolderList } from "./FolderList";
import styles from "./Dialog.module.css";

/**
 * The start of the keyring entry name of each method (`crates/auth/src/keyring_store.rs`); on Windows the entry is
 * `<user>.<service>`, so the old one reads `google:<address>.WhosMailing` or `apppassword:<address>.WhosMailing`.
 */
const OLD_ENTRY_PREFIX: Record<AccountMethod, string> = {
  oauth: "google:",
  appPassword: "apppassword:",
};

/** Codes after which retrying cannot help: the certificate of the server is refused, not a hiccup. */
const NO_RETRY_CODES: readonly string[] = ["tlsFailed"];

/** The French text of a phase. */
export function phaseText(phase: LoginPhase): string {
  switch (phase) {
    case "starting":
    case "idle":
      return t("accounts.phase.starting");
    case "waitingForBrowser":
      return t("accounts.phase.waitingForBrowser");
    case "exchangingCode":
      return t("accounts.phase.exchangingCode");
    case "checkingMailbox":
      return t("accounts.phase.checkingMailbox");
    case "done":
      return t("accounts.phase.done");
    case "cancelled":
      return t("accounts.phase.cancelled");
    case "failed":
      return t("accounts.phase.failed");
  }
}

function Running({ login }: { login: LoginStatus }) {
  const act = accountsStore.getState();
  const text = phaseText(login.phase);
  const max = login.timeoutSecs;
  const elapsed = Math.min(Math.max(login.elapsedSecs, 0), max);
  return (
    <>
      <div className={styles.phase}>
        <span className={styles.spinner} aria-hidden="true" />
        <span role="status">{text}</span>
      </div>
      {max > 0 ? (
        <>
          <div
            className={styles.track}
            role="progressbar"
            aria-label={text}
            aria-valuemin={0}
            aria-valuemax={max}
            aria-valuenow={elapsed}
          >
            <div className={styles.fill} style={{ width: `${(elapsed / max) * 100}%` }} />
          </div>
          <p className={styles.elapsed}>{t("accounts.elapsed", { secs: elapsed, max })}</p>
        </>
      ) : null}
      <div className={`${styles.actions} ${styles.stickyActions}`}>
        <button type="button" className={styles.secondary} onClick={() => void act.cancelLogin()}>
          {t("accounts.cancel")}
        </button>
      </div>
    </>
  );
}

function Added({ login }: { login: LoginStatus }) {
  const available = useScan((s) => s.backend !== null);
  const busy = useScan((s) => s.starting || isRunningScan(s.status.phase));
  // A new account was never scanned: the obvious next step is the scan, not a list of folder names.
  const account = login.account;
  const next = account !== null && account.scan === null;
  const byPassword = useAccounts((s) => s.loginMethod) === "appPassword";
  // After a switch of method, only what is known: whether the old Google access was revoked, and that an old app
  // password keeps working until it is deleted at Google (audit S9-2, S9-3).
  const replaced = login.replaced;
  const oldGoogleKept = replaced?.method === "oauth" && !replaced.revokedAtGoogle;
  const oldPasswordKept = replaced?.method === "appPassword";
  // `removedHere` is false only when the old credential could not be deleted from this computer.
  const oldKeptHere = replaced !== null && !replaced.removedHere;
  const scanNow = (): void => {
    if (account === null) return;
    void scanStore.getState().start(account.id);
    accountsStore.getState().closeDialog();
  };
  return (
    <>
      <p role="status" className={styles.text}>
        {t("accounts.phase.done")}
      </p>
      {login.account !== null ? (
        <p className={styles.subtitle}>
          <Text dir="ltr">{login.account.email}</Text>
        </p>
      ) : null}
      {oldGoogleKept ? (
        <p role="alert" className={styles.warn}>
          {t("accounts.disconnect.revokeOldFailed")}
        </p>
      ) : null}
      {oldKeptHere ? (
        <p role="alert" className={styles.warn}>
          {t("accounts.replaced.notRemovedHere", { prefix: OLD_ENTRY_PREFIX[replaced.method] })}
        </p>
      ) : null}
      {oldPasswordKept ? (
        <>
          <p role="alert" className={styles.warn}>
            {t("accounts.replaced.appPasswordStillWorks")}
          </p>
          <div className={styles.actions}>
            <OpenGooglePage />
          </div>
        </>
      ) : null}
      {byPassword ? <p className={styles.hint}>{t("accounts.appPassword.clipboardHint")}</p> : null}
      {login.folders !== null ? (
        next ? (
          <details className={styles.details}>
            <summary>{t("accounts.folders.detected")}</summary>
            <FolderList list={login.folders} />
          </details>
        ) : (
          <FolderList list={login.folders} />
        )
      ) : null}
      <div className={`${styles.actions} ${styles.stickyActions}`}>
        {next ? (
          <>
            <button
              type="button"
              className={styles.secondary}
              onClick={() => accountsStore.getState().closeDialog()}
            >
              {t("accounts.later")}
            </button>
            <button
              type="button"
              className={styles.primary}
              disabled={!available || busy}
              onClick={scanNow}
            >
              {t("accounts.scanNow")}
            </button>
          </>
        ) : (
          <button
            type="button"
            className={styles.primary}
            onClick={() => accountsStore.getState().closeDialog()}
          >
            {t("accounts.close")}
          </button>
        )}
      </div>
    </>
  );
}

function Ended({ login, cancelled }: { login: LoginStatus; cancelled: boolean }) {
  const act = accountsStore.getState();
  const byPassword = useAccounts((s) => s.loginMethod) === "appPassword";
  const error = cancelled ? null : login.error;
  const canRetry = error === null || !NO_RETRY_CODES.includes(error.code);
  return (
    <>
      <p role={cancelled ? "status" : undefined} className={styles.text}>
        {cancelled ? t("accounts.phase.cancelled") : t("accounts.phase.failed")}
      </p>
      {error !== null ? (
        <p role="alert" className={styles.error}>
          {errorText(error.code, error.details, byPassword ? "appPassword" : "oauth")}
        </p>
      ) : null}
      {error?.code === "authNotConfigured" ? <OAuthClientHelp /> : null}
      <div className={`${styles.actions} ${styles.stickyActions}`}>
        <button type="button" className={styles.secondary} onClick={() => act.closeDialog()}>
          {t("accounts.close")}
        </button>
        {canRetry ? (
          <button type="button" className={styles.primary} onClick={() => void act.retryLogin()}>
            {byPassword ? t("accounts.appPassword.retry") : t("accounts.retry")}
          </button>
        ) : null}
      </div>
    </>
  );
}

export function LoginProgress({ login }: { login: LoginStatus }) {
  if (isRunningPhase(login.phase) || login.phase === "idle") return <Running login={login} />;
  if (login.phase === "done") return <Added login={login} />;
  const cancelled = login.phase === "cancelled" || login.error?.code === "authCancelled";
  return <Ended login={login} cancelled={cancelled} />;
}
