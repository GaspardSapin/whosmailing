// A native modal `<dialog>` (spec docs/specs/03-auth-imap.md section 10.2): `showModal()` gives the focus trap, the
// inert page behind it and `Escape` for free. The dialog is open for as long as the component is mounted. `Escape`
// asks the owner to close (`onClose`); a click on the backdrop does nothing, so a stray click never cancels a
// login. The caller names the dialog with `labelledBy` (the id of its title).
import { useEffect, useRef, type ReactNode } from "react";
import styles from "./Dialog.module.css";

export interface ModalDialogProps {
  /** Id of the element that titles the dialog. */
  labelledBy: string;
  /** The user asked to close (`Escape`). */
  onClose(): void;
  children: ReactNode;
}

export function ModalDialog({ labelledBy, onClose, children }: ModalDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (dialog === null) return;
    if (!dialog.open) dialog.showModal();
    return () => {
      if (dialog.open) dialog.close();
    };
  }, []);

  return (
    <dialog
      ref={ref}
      className={styles.dialog}
      aria-labelledby={labelledBy}
      // The page behind is inert, so its global shortcuts (Escape goes up a level, "/" focuses the search) must not
      // fire from here. Stopping the propagation does not stop the browser's own close request on Escape.
      onKeyDown={(event) => event.stopPropagation()}
      onCancel={(event) => {
        // The browser would close the dialog itself; the owner decides (a login may need cancelling first).
        event.preventDefault();
        onClose();
      }}
    >
      {children}
    </dialog>
  );
}
