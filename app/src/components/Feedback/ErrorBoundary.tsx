// Last-resort error boundary: a render error shows a French message and a reload button instead of a blank window.
import { Component, type ErrorInfo, type ReactNode } from "react";
import { t } from "@/locale/index";
import styles from "./BootGate.module.css";

interface State {
  failed: boolean;
}

export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  override state: State = { failed: false };

  static getDerivedStateFromError(): State {
    return { failed: true };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    // Logged for the developer console only; nothing is sent anywhere.
    console.error(error, info.componentStack);
  }

  override render(): ReactNode {
    if (!this.state.failed) return this.props.children;
    return (
      <main className={styles.screen} role="alert">
        <h1 className={styles.title}>{t("boot.crash.title")}</h1>
        <button type="button" className={styles.retry} onClick={() => window.location.reload()}>
          {t("boot.crash.reload")}
        </button>
      </main>
    );
  }
}
