// Error toasts (spec 02-ui section 5.1): the locale text of `error.<code>`, never the backend message.
import { useEffect } from "react";
import { CloseIcon } from "@/components/icons/index";
import { errorText, t } from "@/locale/index";
import { toastStore, useToasts, type Toast } from "@/state/stores/toasts";
import styles from "./Toasts.module.css";

const AUTO_DISMISS_MS = 6000;

function ToastItem({ toast }: { toast: Toast }) {
  useEffect(() => {
    const timer = setTimeout(() => toastStore.getState().dismiss(toast.id), AUTO_DISMISS_MS);
    return () => clearTimeout(timer);
  }, [toast.id]);
  return (
    <div role="status" className={styles.toast}>
      <span className={styles.text}>{errorText(toast.code, toast.details)}</span>
      <button
        type="button"
        className={styles.close}
        aria-label={t("common.close")}
        onClick={() => toastStore.getState().dismiss(toast.id)}
      >
        <CloseIcon size={14} />
      </button>
    </div>
  );
}

export function Toasts() {
  const toasts = useToasts((s) => s.toasts);
  if (toasts.length === 0) return null;
  return (
    <div className={styles.stack}>
      {toasts.map((toast) => (
        <ToastItem key={toast.id} toast={toast} />
      ))}
    </div>
  );
}
