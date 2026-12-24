// The two permanent lines under the scan panel (spec docs/specs/04-scan.md section 11.1 point 6): the scan is read
// only, and Spam and Trash are not scanned. Shown once a Gmail account is connected and a scan is possible.
import { t } from "@/locale";
import { useAccounts } from "@/state/stores/accounts";
import { useScan } from "@/state/stores/scan";
import styles from "./Scan.module.css";

export function ScanNotes() {
  const available = useScan((s) => s.backend !== null);
  const hasAccount = useAccounts((s) => s.connected.length > 0);
  if (!available || !hasAccount) return null;
  return (
    <div className={styles.notes} data-testid="scan-notes">
      <p>{t("scan.readOnlyNote")}</p>
      <p>{t("scan.notScanned")}</p>
    </div>
  );
}
