// The disconnect confirmation (spec docs/specs/03-auth-imap.md section 10.2): says what will happen, asks, then
// reports the result. When Google could not be reached to revoke the grant (`revoked: false`) it says so and points
// at the manual way. The address is untrusted text: it is cut out of the French sentence and put in `<Text>`.
import { useId, type ReactNode } from "react";
import { Text } from "@/components/Text";
import { errorText, t } from "@/locale";
import { accountsStore, useAccounts, type DisconnectState } from "@/state/stores/accounts";
import { OpenGooglePage } from "./AppPassword/OpenGooglePage";
import { ModalDialog } from "./ModalDialog";
import styles from "./Dialog.module.css";

/** A private-use character that cannot occur in the locale text: marks where the address goes. */
const SLOT = "\ue000";

/** The confirmation sentence with the address isolated in `<Text>` (a Hebrew letter in it must not reorder the French). */
function sentence(email: string): ReactNode {
  const [before = "", after = ""] = t("accounts.disconnect.confirm", { email: SLOT }).split(SLOT);
  return (
    <>
      {before}
      <Text dir="ltr">{email}</Text>
      {after}
    </>
  );
}

function Body({ state }: { state: DisconnectState }) {
  const act = accountsStore.getState();
  const byPassword = state.account.method === "appPassword";
  const close = (
    <div className={styles.actions}>
      <button type="button" className={styles.primary} onClick={() => act.dismissDisconnect()}>
        {t("accounts.close")}
      </button>
    </div>
  );
  switch (state.step) {
    case "confirm":
      return (
        <>
          {byPassword ? (
            <>
              <p className={styles.subtitle}>
                <Text dir="ltr">{state.account.email}</Text>
              </p>
              <p className={styles.text}>{t("accounts.disconnect.confirmAppPassword")}</p>
            </>
          ) : (
            <p className={styles.text}>{sentence(state.account.email)}</p>
          )}
          <div className={styles.actions}>
            {byPassword ? <OpenGooglePage /> : null}
            <button
              type="button"
              className={styles.secondary}
              onClick={() => act.dismissDisconnect()}
            >
              {t("accounts.cancel")}
            </button>
            <button
              type="button"
              className={styles.primary}
              onClick={() => void act.confirmDisconnect()}
            >
              {t("accounts.menu.disconnect")}
            </button>
          </div>
        </>
      );
    case "working":
      return (
        <div className={styles.phase}>
          <span className={styles.spinner} aria-hidden="true" />
          <span role="status">{t("accounts.disconnect.working")}</span>
        </div>
      );
    case "done":
      return (
        <>
          <p role="status" className={styles.text}>
            {byPassword || state.result?.method === "appPassword"
              ? t("accounts.disconnect.doneAppPassword")
              : t("accounts.disconnect.done")}
          </p>
          {state.result?.method === "appPassword" ? (
            <div className={styles.actions}>
              <OpenGooglePage />
            </div>
          ) : null}
          {state.result?.method !== "appPassword" && state.result?.revoked === false ? (
            <p role="alert" className={styles.warn}>
              {t("accounts.disconnect.revokeFailed")}
            </p>
          ) : null}
          {state.result?.credentialsDeleted === false ? (
            <p role="alert" className={styles.error}>
              {errorText("keyringUnavailable", null)}
            </p>
          ) : null}
          {close}
        </>
      );
    case "failed":
      return (
        <>
          {state.error !== null ? (
            <p role="alert" className={styles.error}>
              {errorText(state.error.code, state.error.details, state.account.method)}
            </p>
          ) : null}
          {close}
        </>
      );
  }
}

export function DisconnectConfirm() {
  const titleId = useId();
  const state = useAccounts((s) => s.disconnect);
  if (state === null) return null;
  return (
    <ModalDialog labelledBy={titleId} onClose={() => accountsStore.getState().dismissDisconnect()}>
      <h2 id={titleId} className={styles.title}>
        {t("accounts.menu.disconnect")}
      </h2>
      <Body state={state} />
    </ModalDialog>
  );
}
