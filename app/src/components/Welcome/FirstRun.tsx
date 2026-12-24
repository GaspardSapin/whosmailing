// The welcome card of the first run (spec docs/specs/08-polish-packaging.md section 7, P3): shown by the accounts
// section instead of an empty account list, on the demo data, when no account is connected. The button
// "Ajouter un compte" first, then three lines (what WhosMailing does, that the demo is generated, how to connect). It replaces the
// plain add button so the page never holds two of them.
import { useId } from "react";
import { PlusIcon } from "@/components/icons";
import { t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import styles from "./Welcome.module.css";

export function FirstRun() {
  const titleId = useId();
  return (
    <section className={styles.card} aria-labelledby={titleId} data-testid="welcome-card">
      <h3 id={titleId} className={styles.title}>
        {t("welcome.title")}
      </h3>
      {/* The button comes before the text: a newcomer sees it without scrolling, even at 900x600. */}
      <button
        type="button"
        className={styles.add}
        onClick={() => accountsStore.getState().openForm()}
      >
        <PlusIcon />
        <span>{t("sidebar.addAccount")}</span>
      </button>
      <p className={styles.line}>{t("welcome.what")}</p>
      <p className={styles.line}>{t("welcome.demo")}</p>
      <p className={styles.line}>{t("welcome.connect")}</p>
    </section>
  );
}
