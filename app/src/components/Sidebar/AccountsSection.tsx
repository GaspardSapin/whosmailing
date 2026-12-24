// Accounts (spec 02-ui section 9.1 and 03-auth-imap section 10.2): one card per data account (a click toggles the
// `sources` filter), then the connected Gmail accounts, then "add an account". Adding is desktop only: in browser
// mode the button stays disabled and a visible line says why.
import { useId } from "react";
import { ConnectedAccountCard } from "@/components/Accounts/ConnectedAccountCard";
import { Text } from "@/components/Text";
import { FirstRun } from "@/components/Welcome/FirstRun";
import { DotsIcon, PlusIcon } from "@/components/icons";
import { t } from "@/locale";
import { accountsStore, useAccounts } from "@/state/stores/accounts";
import { useBackend } from "@/state/stores/backend";
import { useView, viewStore } from "@/state/stores/view";
import styles from "./AccountsSection.module.css";

function sameSources(a: readonly number[], b: readonly number[]): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

export function AccountsSection() {
  const info = useBackend((s) => s.info);
  const sources = useView((s) => s.sources);
  const connected = useAccounts((s) => s.connected);
  const canAdd = useAccounts((s) => s.backend !== null);
  const noteId = useId();
  if (info === null) return null;
  const isDemo = info.source.kind !== "database";
  // First run (spec 08 P3): the demo, no connected account, and a desktop that can add one.
  const firstRun = isDemo && canAdd && connected.length === 0;

  return (
    <section className={styles.section} aria-labelledby="accounts-heading">
      <h2 id="accounts-heading" className={styles.heading}>
        {t("sidebar.accounts")}
      </h2>
      {info.accounts.map((account) => {
        const filtered = sources !== null && sameSources(sources, account.sources);
        const active = sources === null || filtered;
        const name = isDemo ? t("account.demo") : account.email || t("account.local");
        const dot = info.palette.colors[(account.id * 4) % info.palette.colors.length];
        return (
          <div key={account.id} className={`${styles.card} ${active ? styles.active : ""}`}>
            <button
              type="button"
              className={styles.cardButton}
              aria-pressed={filtered}
              onClick={() =>
                viewStore.getState().setSources(filtered ? null : [...account.sources])
              }
            >
              <span className={styles.dot} style={{ background: dot }} aria-hidden="true" />
              <span className={styles.texts}>
                <span className={styles.name}>
                  <Text dir="auto">{name}</Text>
                </span>
                {account.email !== "" ? (
                  <span className={styles.email}>
                    <Text dir="ltr">{account.email}</Text>
                  </span>
                ) : null}
              </span>
            </button>
            <button
              type="button"
              className={styles.more}
              disabled
              aria-label={t("sidebar.accountOptions")}
              title={t("common.comingSoon")}
            >
              <DotsIcon />
            </button>
          </div>
        );
      })}
      {connected.map((account) => (
        <ConnectedAccountCard key={account.id} account={account} />
      ))}
      {firstRun ? (
        <FirstRun />
      ) : (
        <>
          <button
            type="button"
            className={styles.add}
            disabled={!canAdd}
            title={canAdd ? undefined : t("accounts.desktopOnly")}
            aria-describedby={canAdd ? undefined : noteId}
            onClick={() => accountsStore.getState().openForm()}
          >
            <PlusIcon />
            <span>{t("sidebar.addAccount")}</span>
          </button>
          {canAdd ? null : (
            <p id={noteId} className={styles.desktopOnly}>
              {t("accounts.desktopOnly")}
            </p>
          )}
        </>
      )}
    </section>
  );
}
