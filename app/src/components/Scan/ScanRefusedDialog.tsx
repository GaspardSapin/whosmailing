// The dialog of a refused scan (`scanRefused`, spec docs/specs/04-scan.md sections 8.2 and 11.1): the text of the
// reason (`error.scanRefused.<details.reason>`, else the generic `error.scanRefused`) and one button. Mounted once
// by `App` next to the account dialogs.
import { useId } from "react";
import { ModalDialog } from "@/components/Accounts/ModalDialog";
import dialog from "@/components/Accounts/Dialog.module.css";
import { errorText, t } from "@/locale";
import { scanStore, useScan } from "@/state/stores/scan";

export function ScanRefusedDialog() {
  const refusal = useScan((s) => s.refusal);
  const titleId = useId();
  if (refusal === null) return null;
  const close = (): void => scanStore.getState().dismissRefusal();
  return (
    <ModalDialog labelledBy={titleId} onClose={close}>
      <h2 id={titleId} className={dialog.title}>
        {t("scan.refused.title")}
      </h2>
      <p role="alert" className={dialog.error}>
        {errorText(refusal.code, refusal.details)}
      </p>
      <div className={dialog.actions}>
        <button type="button" className={dialog.primary} onClick={close}>
          {t("common.close")}
        </button>
      </div>
    </ModalDialog>
  );
}
