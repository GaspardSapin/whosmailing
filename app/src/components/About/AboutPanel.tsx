// The About panel (spec docs/specs/08-polish-packaging.md P2, D10): name, version (`BackendInfo.version`, no new
// command), license, the source offer and the notices file name. The panel never shows a URL (spec 08 D10, I55): it
// names `SOURCE.txt`. A button in the sidebar footer opens a modal
// dialog; closing returns the focus to the button.
import { useId, useRef, useState } from "react";
import dialog from "@/components/Accounts/Dialog.module.css";
import { ModalDialog } from "@/components/Accounts/ModalDialog";
import { t } from "@/locale";
import { useBackend } from "@/state/stores/backend";
import styles from "./About.module.css";

function AboutDialog({ onClose }: { onClose(): void }) {
  const titleId = useId();
  const version = useBackend((s) => s.info?.version ?? null);
  return (
    <ModalDialog labelledBy={titleId} onClose={onClose}>
      <h2 id={titleId} className={dialog.title}>
        {t("about.title")}
      </h2>
      {version === null ? null : <p className={dialog.text}>{t("about.version", { version })}</p>}
      <p className={dialog.text}>{t("about.license")}</p>
      <p className={dialog.text}>{t("about.sourceUnknown")}</p>
      <p className={dialog.text}>{t("about.notices")}</p>
      <p className={dialog.note}>{t("about.local")}</p>
      <div className={dialog.actions}>
        <button type="button" className={dialog.primary} onClick={onClose}>
          {t("common.close")}
        </button>
      </div>
    </ModalDialog>
  );
}

export function AboutPanel() {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const close = (): void => {
    setOpen(false);
    trigger.current?.focus();
  };
  return (
    <>
      <button type="button" ref={trigger} className={styles.open} onClick={() => setOpen(true)}>
        {t("about.open")}
      </button>
      {open ? <AboutDialog onClose={close} /> : null}
    </>
  );
}
