// Boot gate (spec 02-ui sections 5 and 8.3): the loading state, the error screen with Retry, then the app. The
// screens shown instead of the app carry the language button (spec 12 section 2).
import type { ReactNode } from "react";
import { LanguageMenu } from "@/components/LanguageMenu/LanguageMenu";
import { errorText, t } from "@/locale/index";
import { backendStore, useBackend } from "@/state/stores/backend";
import styles from "./BootGate.module.css";

export function BootGate({ children }: { children: ReactNode }) {
  const status = useBackend((s) => s.status);
  const error = useBackend((s) => s.error);

  if (status === "ready") return <>{children}</>;

  if (status === "error" && error !== null) {
    const retry = (): void => {
      const { backend } = backendStore.getState();
      if (backend === null) window.location.reload();
      else void backendStore.getState().retry();
    };
    return (
      <main className={styles.screen} role="alert">
        <LanguageMenu className={styles.corner} />
        <h1 className={styles.title}>{t("boot.failed.title")}</h1>
        <p className={styles.message}>{errorText(error.code, error.details)}</p>
        <button type="button" className={styles.retry} onClick={retry}>
          {t("boot.retry")}
        </button>
      </main>
    );
  }

  return (
    <main className={styles.screen} aria-busy="true">
      <LanguageMenu className={styles.corner} />
      <div className={styles.spinner} aria-hidden="true" />
      <p className={styles.message} role="status">
        {t("boot.loading.demo")}
      </p>
    </main>
  );
}
