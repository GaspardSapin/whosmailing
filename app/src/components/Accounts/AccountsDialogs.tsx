// The mount point of the account dialogs (spec docs/specs/03-auth-imap.md section 10.2), rendered once by `App`
// next to the other floating layers so that toggling the sidebar never unmounts an open dialog.
import { useAccounts } from "@/state/stores/accounts";
import { AddAccountDialog } from "./AddAccountDialog";
import { DisconnectConfirm } from "./DisconnectConfirm";

export function AccountsDialogs() {
  const dialog = useAccounts((s) => s.dialog);
  const disconnecting = useAccounts((s) => s.disconnect !== null);
  return (
    <>
      {dialog !== "closed" ? <AddAccountDialog /> : null}
      {disconnecting ? <DisconnectConfirm /> : null}
    </>
  );
}
