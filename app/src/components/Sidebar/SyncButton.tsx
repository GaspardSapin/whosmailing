// The "Synchroniser" button of the sidebar footer: the same sync as the button of the account card, for the account
// on screen. Disabled, with the reason as its tooltip, when there is nothing it could honestly start.
import { t } from "@/locale";
import { useSyncTarget } from "@/state/flow/syncTarget";
import { scanStore } from "@/state/stores/scan";
import styles from "./Sidebar.module.css";

export function SyncButton() {
  const target = useSyncTarget();
  return (
    <button
      type="button"
      className={styles.sync}
      disabled={!target.ok}
      title={target.ok ? undefined : t(target.reason)}
      onClick={target.ok ? () => void scanStore.getState().start(target.accountId) : undefined}
    >
      {t("sidebar.sync")}
    </button>
  );
}
