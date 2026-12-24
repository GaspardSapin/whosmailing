// The numbered help shown when a sign-in fails with `authNotConfigured` (spec docs/specs/08-polish-packaging.md section
// 7): create a client, save it as `oauth-client.json`, restart. It never shows the configuration folder (invariant
// I9: no path crosses the wire); it names the README and `whosmailing auth client` as the place to read it.
import { useId } from "react";
import { t } from "@/locale";
import { accountsStore, useAccounts } from "@/state/stores/accounts";
import styles from "./Welcome.module.css";

/** The three steps, in order, as an ordered list under a titled region. */
export function OAuthClientHelp() {
  const titleId = useId();
  const dialog = useAccounts((s) => s.dialog);
  const email = useAccounts((s) => s.email);
  // The simpler way, one click away: in the form it is the other tab, after a failed sign-in it is a fresh form.
  const usePassword = (): void => {
    const act = accountsStore.getState();
    if (dialog === "form") act.setTab("appPassword");
    else act.openForm(email, "appPassword");
  };
  return (
    <section className={styles.help} aria-labelledby={titleId} data-testid="oauth-help">
      <h3 id={titleId} className={styles.helpTitle}>
        {t("oauthHelp.title")}
      </h3>
      <p className={styles.line}>{t("oauthHelp.intro")}</p>
      <ol className={styles.steps}>
        <li>{t("oauthHelp.step1")}</li>
        <li>{t("oauthHelp.step2")}</li>
        <li>{t("oauthHelp.step3")}</li>
      </ol>
      <p className={styles.line}>{t("oauthHelp.orPassword")}</p>
      <button type="button" className={styles.add} onClick={usePassword}>
        {t("oauthHelp.usePassword")}
      </button>
    </section>
  );
}
