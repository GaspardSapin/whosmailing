// The component tree (spec 02-ui section 9): ErrorBoundary > BootGate > Shell, plus the floating layers.
import { AccountsDialogs } from "@/components/Accounts/AccountsDialogs";
import { TrashMoveDialog } from "@/components/Trash/TrashMoveDialog";
import { TrashMovePanel } from "@/components/Trash/TrashMovePanel";
import { ScanRefusedDialog } from "@/components/Scan/ScanRefusedDialog";
import { BootGate } from "@/components/Feedback/BootGate";
import { ErrorBoundary } from "@/components/Feedback/ErrorBoundary";
import { Shell } from "@/components/Shell/Shell";
import { Toasts } from "@/components/Feedback/Toasts";
import { Tooltip } from "@/components/Feedback/Tooltip";
import { DebugPanel } from "@/debug/DebugPanel";
import { useLanguage } from "@/state/stores/language";

export function App() {
  // Keyed by the language: a choice remounts the view tree, so no screen keeps a text of the previous one.
  const language = useLanguage((s) => s.language);
  return (
    <ErrorBoundary key={language}>
      <BootGate>
        <Shell />
        <Tooltip />
        <AccountsDialogs />
        <ScanRefusedDialog />
        <TrashMovePanel />
        <TrashMoveDialog />
      </BootGate>
      <Toasts />
      {import.meta.env.DEV ? <DebugPanel /> : null}
    </ErrorBoundary>
  );
}
