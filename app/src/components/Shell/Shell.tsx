// The application shell (spec 02-ui sections 7 and 9): sidebar | main (header + level) | detail panel, plus the
// global keys. Below 900 px both side panels are overlays (CSS); below 1100 px the detail panel starts closed
// (see main.tsx).
import { useEffect } from "react";
import { DetailPanel } from "@/components/Detail/DetailPanel";
import { Header } from "@/components/Header/Header";
import { FOCUS_SEARCH_EVENT } from "@/components/Header/SearchBox";
import { LevelView } from "@/components/Shell/LevelView";
import { Sidebar } from "@/components/Sidebar/Sidebar";
import { useView, viewStore } from "@/state/stores/view";
import styles from "./Shell.module.css";

function isTextTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

/** Escape or Backspace goes up one level; Ctrl+F or `/` focuses the search box. */
export function handleGlobalKey(e: KeyboardEvent): void {
  if (e.defaultPrevented) return;
  const typing = isTextTarget(e.target);
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
    e.preventDefault();
    window.dispatchEvent(new Event(FOCUS_SEARCH_EVENT));
    return;
  }
  if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === "/") {
    e.preventDefault();
    window.dispatchEvent(new Event(FOCUS_SEARCH_EVENT));
  } else if (e.key === "Escape" || e.key === "Backspace") {
    const { path, goTo } = viewStore.getState();
    if (path.length > 0) {
      e.preventDefault();
      goTo(path.length - 1);
    }
  }
}

export function Shell() {
  const sidebarOpen = useView((s) => s.sidebarOpen);
  const detailOpen = useView((s) => s.detailOpen);

  useEffect(() => {
    window.addEventListener("keydown", handleGlobalKey);
    return () => window.removeEventListener("keydown", handleGlobalKey);
  }, []);

  return (
    <div className={styles.shell}>
      {sidebarOpen ? (
        <aside className={styles.sidebar}>
          <Sidebar />
        </aside>
      ) : null}
      <main className={styles.main}>
        <Header />
        <div className={styles.level}>
          <LevelView />
        </div>
      </main>
      {detailOpen ? (
        <aside className={styles.detail} data-testid="detail-panel">
          <DetailPanel />
        </aside>
      ) : null}
    </div>
  );
}
