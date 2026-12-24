// The add-account dialog (spec docs/specs/03-auth-imap.md section 10.2): the form, the login progress and its end
// states, and the folder list of a connected account. The read-only line is always visible. State lives in
// `accountsStore`; closing while a login runs cancels it (the store does that).
import { useId, useState, type FormEvent, type KeyboardEvent } from "react";
import type { BackendError, LoginStatus } from "@/backend/types";
import { Text } from "@/components/Text";
import { errorText, t } from "@/locale";
import {
  accountsStore,
  useAccounts,
  type FoldersView,
  type FormTab,
} from "@/state/stores/accounts";
import { OAuthClientHelp } from "@/components/Welcome/OAuthClientHelp";
import { AppPasswordForm } from "./AppPassword/AppPasswordForm";
import { FolderList } from "./FolderList";
import { LoginProgress } from "./LoginProgress";
import { ModalDialog } from "./ModalDialog";
import styles from "./Dialog.module.css";

/** The longest address the engine accepts, in characters (spec 03 section 5: 320 like RFC 5321). */
export const MAX_EMAIL_LENGTH = 320;

interface GoogleFormProps {
  email: string;
  onEmail(email: string): void;
  error: BackendError | null;
}

/** The Google tab: the consent page in the browser (the original way of step 3). */
function GoogleForm({ email, onEmail, error }: GoogleFormProps) {
  const inputId = useId();
  const errorId = useId();
  const typed = email.trim();

  const submit = (event: FormEvent): void => {
    event.preventDefault();
    if (typed !== "") void accountsStore.getState().startLogin(typed);
  };

  return (
    <form onSubmit={submit}>
      <p className={styles.text}>{t("accounts.dialog.intro")}</p>
      <div className={styles.field}>
        <label htmlFor={inputId} className={styles.label}>
          {t("accounts.email.label")}
        </label>
        <input
          id={inputId}
          className={styles.input}
          type="text"
          inputMode="email"
          dir="ltr"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          autoFocus
          maxLength={MAX_EMAIL_LENGTH}
          placeholder={t("accounts.email.placeholder")}
          value={email}
          aria-invalid={error !== null}
          aria-describedby={error !== null ? errorId : undefined}
          onChange={(event) => onEmail(event.target.value)}
        />
        {error !== null ? (
          <p id={errorId} role="alert" className={styles.fieldError}>
            {errorText(error.code, error.details)}
          </p>
        ) : null}
      </div>
      {error?.code === "authNotConfigured" ? <OAuthClientHelp /> : null}
      <div className={`${styles.actions} ${styles.stickyActions}`}>
        <button
          type="button"
          className={styles.secondary}
          onClick={() => accountsStore.getState().closeDialog()}
        >
          {t("accounts.cancel")}
        </button>
        <button type="submit" className={styles.primary} disabled={typed === ""}>
          {t("accounts.start")}
        </button>
      </div>
    </form>
  );
}

const TABS: readonly FormTab[] = ["appPassword", "google"];

/** The form of both ways: the app password first, "Connexion avec Google" one click away. The address is shared. */
function AddForm({ initialEmail, error }: { initialEmail: string; error: BackendError | null }) {
  const [email, setEmail] = useState(initialEmail);
  const tab = useAccounts((s) => s.tab);
  const connected = useAccounts((s) => s.connected);
  const tabsId = useId();
  const label = (which: FormTab): string =>
    which === "appPassword" ? t("accounts.method.appPassword") : t("accounts.method.google");
  const move = (event: KeyboardEvent<HTMLButtonElement>): void => {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    accountsStore.getState().setTab(tab === "appPassword" ? "google" : "appPassword");
    document
      .getElementById(`${tabsId}-${tab === "appPassword" ? "google" : "appPassword"}`)
      ?.focus();
  };
  return (
    <>
      <div role="tablist" aria-label={t("accounts.tabs.label")} className={styles.tabs}>
        {TABS.map((which) => (
          <button
            key={which}
            id={`${tabsId}-${which}`}
            type="button"
            role="tab"
            aria-selected={tab === which}
            aria-controls={`${tabsId}-panel`}
            tabIndex={tab === which ? 0 : -1}
            className={`${styles.tab} ${tab === which ? styles.tabSelected : ""}`}
            onClick={() => accountsStore.getState().setTab(which)}
            onKeyDown={move}
          >
            {label(which)}
          </button>
        ))}
      </div>
      <div id={`${tabsId}-panel`} role="tabpanel" aria-labelledby={`${tabsId}-${tab}`}>
        {tab === "appPassword" ? (
          <AppPasswordForm email={email} onEmail={setEmail} error={error} connected={connected} />
        ) : (
          <GoogleForm email={email} onEmail={setEmail} error={error} />
        )}
      </div>
    </>
  );
}

function FoldersBody({ view }: { view: FoldersView }) {
  const close = (
    <div className={`${styles.actions} ${styles.stickyActions}`}>
      <button
        type="button"
        className={styles.primary}
        onClick={() => accountsStore.getState().closeDialog()}
      >
        {t("accounts.close")}
      </button>
    </div>
  );
  return (
    <>
      <p className={styles.subtitle}>
        <Text dir="ltr">{view.account.email}</Text>
      </p>
      {view.status === "loading" ? (
        <div className={styles.phase}>
          <span className={styles.spinner} aria-hidden="true" />
          <span role="status">{t("accounts.folders.loading")}</span>
        </div>
      ) : null}
      {view.status === "error" && view.error !== null ? (
        <p role="alert" className={styles.error}>
          {errorText(view.error.code, view.error.details, view.account.method)}
        </p>
      ) : null}
      {view.status === "ready" && view.list !== null ? <FolderList list={view.list} /> : null}
      {close}
    </>
  );
}

function Body({ login }: { login: LoginStatus }) {
  const dialog = useAccounts((s) => s.dialog);
  const email = useAccounts((s) => s.email);
  const formError = useAccounts((s) => s.formError);
  const foldersView = useAccounts((s) => s.foldersView);
  if (dialog === "form") return <AddForm initialEmail={email} error={formError} />;
  if (dialog === "folders" && foldersView !== null) return <FoldersBody view={foldersView} />;
  return <LoginProgress login={login} />;
}

export function AddAccountDialog() {
  const titleId = useId();
  const dialog = useAccounts((s) => s.dialog);
  const login = useAccounts((s) => s.login);
  const title = dialog === "folders" ? t("accounts.folders.title") : t("accounts.dialog.title");
  return (
    <ModalDialog labelledBy={titleId} onClose={() => accountsStore.getState().closeDialog()}>
      <h2 id={titleId} className={styles.title}>
        {title}
      </h2>
      <Body login={login} />
      <p className={styles.note}>{t("accounts.readOnlyNote")}</p>
    </ModalDialog>
  );
}
