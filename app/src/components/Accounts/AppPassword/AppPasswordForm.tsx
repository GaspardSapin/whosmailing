// The app-password tab of the add-account dialog (spec docs/specs/09-app-password.md sections 9.1 and 11, I63, I70):
// three numbered steps, the button that has Rust open Google's page (the page never names an address), the address,
// and ONE password field.
//
// The field is uncontrolled and read through a ref when the form is sent; it is emptied in the same breath, before
// anything else happens, so no store, state, closure, history or DOM keeps it, whatever the answer. The only copy that
// outlives the click is the argument of the one call to the backend. Nothing here may log, format or store it.
// A local format check gives an instant answer; Rust remains the judge (the engine checks again).
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import type { BackendError, ConnectedAccount } from "@/backend/types";
import { errorText, t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import styles from "../Dialog.module.css";

/**
 * The longest text the field takes, in characters (the input's `maxLength`): a pasted code with spaces and invisible
 * characters, for example 16 letters each followed by two U+200B and a space (64 characters), must arrive whole.
 * The engine refuses over `MAX_PASSWORD_BYTES` of UTF-8, and so does the local check.
 */
export const MAX_PASSWORD_INPUT = 256;
/** The engine's cap on a typed app password, in UTF-8 bytes, before the ignored characters are removed. */
export const MAX_PASSWORD_BYTES = 256;
const UTF8 = new TextEncoder();

/**
 * What the engine ignores in a pasted code (spec 09 D2, audit): every Unicode white space (the class below is
 * `White_Space` plus the ones JavaScript's `\s` adds, and U+0085), and the invisible characters
 * U+200B-200F, U+2060, U+FEFF, U+00AD, U+202A-202E and U+2066-2069. The local check accepts exactly what the engine does.
 */
const IGNORED =
  /[\t-\r \u0085\u00a0\u00ad\u1680\u2000-\u200f\u2028-\u202f\u205f\u2060\u2066-\u2069\u3000\ufeff]/g;
const SHAPE = /^[a-z]{16}$/;

/** `true` when `text` is 16 letters `a` to `z` once the ignored characters are removed: the same rule as the engine, for a fast answer. */
export function looksLikeAppPassword(text: string): boolean {
  if (UTF8.encode(text).length > MAX_PASSWORD_BYTES) return false;
  return SHAPE.test(text.replace(IGNORED, ""));
}

/** How long the "open Google's page" button rests after a click: the shell refuses a second call within 2 s. */
const OPEN_PAGE_REST_MS = 2_100;

const LOCAL_FORMAT_ERROR: BackendError = {
  code: "appPasswordFormat",
  message: "malformed app password",
  details: null,
};

interface Props {
  email: string;
  onEmail(email: string): void;
  /** The error of the last attempt that came back to the form (an invalid address, a refusal of the format by Rust). */
  error: BackendError | null;
  connected: readonly ConnectedAccount[];
}

export function AppPasswordForm({ email, onEmail, error, connected }: Props) {
  const emailId = useId();
  const fieldId = useId();
  const hintId = useId();
  const errorId = useId();
  const field = useRef<HTMLInputElement>(null);
  const [localError, setLocalError] = useState<BackendError | null>(null);
  const [cleared, setCleared] = useState(false);
  const [resting, setResting] = useState(false);
  const typed = email.trim();
  // An invalid address belongs under the address field; anything else about the password under its own field.
  const emailError = error?.code === "invalidEmail" ? error : null;
  const passwordError = localError ?? (error !== null && emailError === null ? error : null);
  const emailErrorId = useId();

  useEffect(() => {
    if (!resting) return;
    const timer = setTimeout(() => setResting(false), OPEN_PAGE_REST_MS);
    return () => clearTimeout(timer);
  }, [resting]);

  const known = connected.find((a) => a.email === typed.toLowerCase());
  const note =
    known === undefined
      ? null
      : known.method === "oauth"
        ? t("accounts.appPassword.switchNote")
        : t("accounts.appPassword.replaceNote");

  const submit = (event: FormEvent): void => {
    event.preventDefault();
    if (typed === "") return;
    const input = field.current;
    const value = input?.value ?? "";
    if (input !== null) input.value = "";
    setCleared(true);
    if (!looksLikeAppPassword(value)) {
      setLocalError(LOCAL_FORMAT_ERROR);
      return;
    }
    setLocalError(null);
    void accountsStore.getState().startAppPasswordLogin(typed, value);
  };

  const openPage = (): void => {
    setResting(true);
    void accountsStore.getState().openAppPasswordPage();
  };

  return (
    <form onSubmit={submit} autoComplete="off">
      <p className={styles.text}>{t("accounts.appPassword.intro")}</p>
      <ol className={styles.steps} aria-label={t("accounts.appPassword.steps.label")}>
        <li>{t("accounts.appPassword.step1")}</li>
        <li>
          {t("accounts.appPassword.step2")}
          <button type="button" className={styles.stepButton} disabled={resting} onClick={openPage}>
            {t("accounts.appPassword.openPage")}
          </button>
          <span className={styles.stepNote}>{t("accounts.appPassword.noPage")}</span>
        </li>
        <li>{t("accounts.appPassword.step3")}</li>
      </ol>
      <div className={styles.field}>
        <label htmlFor={emailId} className={styles.label}>
          {t("accounts.email.label")}
        </label>
        <input
          id={emailId}
          className={styles.input}
          type="text"
          inputMode="email"
          dir="ltr"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          autoFocus
          maxLength={320}
          placeholder={t("accounts.email.placeholder")}
          value={email}
          aria-invalid={emailError !== null}
          aria-describedby={emailError !== null ? emailErrorId : undefined}
          onChange={(event) => onEmail(event.target.value)}
        />
        {emailError !== null ? (
          <p id={emailErrorId} role="alert" className={styles.fieldError}>
            {errorText(emailError.code, emailError.details)}
          </p>
        ) : null}
      </div>
      <div className={styles.field}>
        <label htmlFor={fieldId} className={styles.label}>
          {t("accounts.appPassword.field.label")}
        </label>
        <input
          ref={field}
          id={fieldId}
          className={styles.input}
          type="password"
          dir="ltr"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          maxLength={MAX_PASSWORD_INPUT}
          aria-invalid={passwordError !== null}
          aria-describedby={passwordError !== null ? `${hintId} ${errorId}` : hintId}
        />
        <p id={hintId} className={styles.hint}>
          {t("accounts.appPassword.field.hint")}
        </p>
        {passwordError !== null ? (
          <p id={errorId} role="alert" className={styles.fieldError}>
            {errorText(passwordError.code, passwordError.details)}
            {cleared || error !== null ? ` ${t("accounts.appPassword.clearedOnError")}` : ""}
          </p>
        ) : null}
      </div>
      <p className={styles.warn}>{t("accounts.appPassword.neverReal")}</p>
      <p className={styles.text}>{t("accounts.appPassword.stored")}</p>
      {note !== null ? (
        <p role="status" className={styles.warn}>
          {note}
        </p>
      ) : null}
      <details className={styles.details}>
        <summary>{t("accounts.appPassword.know.title")}</summary>
        <p className={styles.text}>{t("accounts.appPassword.know")}</p>
      </details>
      <details className={styles.details}>
        <summary>{t("accounts.appPassword.unavailable.title")}</summary>
        <p className={styles.text}>{t("accounts.appPassword.unavailable")}</p>
      </details>
      <div className={`${styles.actions} ${styles.stickyActions}`}>
        <button
          type="button"
          className={styles.secondary}
          onClick={() => accountsStore.getState().closeDialog()}
        >
          {t("accounts.cancel")}
        </button>
        <button type="submit" className={styles.primary} disabled={typed === ""}>
          {t("accounts.appPassword.submit")}
        </button>
      </div>
    </form>
  );
}
