// The button that has Rust open Google's app-passwords page (the page never names a URL, spec 09 D8, I71): the one
// place where the user removes an app password, shown after a disconnect and after a switch to Google.
import { t } from "@/locale";
import { accountsStore } from "@/state/stores/accounts";
import styles from "../Dialog.module.css";

/** A secondary button "Ouvrir la page Google"; a failure to open it is a toast of the store. */
export function OpenGooglePage() {
  return (
    <button
      type="button"
      className={styles.secondary}
      onClick={() => void accountsStore.getState().openAppPasswordPage()}
    >
      {t("accounts.disconnect.openPage")}
    </button>
  );
}
