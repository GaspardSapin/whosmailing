// The left panel (spec 02-ui section 9): brand, accounts, filters, group-by, footer.
import { AboutPanel } from "@/components/About/AboutPanel";
import { LogoIcon } from "@/components/icons";
import { ScanNotes } from "@/components/Scan/ScanNotes";
import { ScanProgress } from "@/components/Scan/ScanProgress";
import { Text } from "@/components/Text";
import { t } from "@/locale";
import { useBackend } from "@/state/stores/backend";
import { useView, viewStore } from "@/state/stores/view";
import { AccountsSection } from "./AccountsSection";
import { GroupBySection } from "./GroupBySection";
import { Segmented } from "./Segmented";
import { SyncButton } from "./SyncButton";
import styles from "./Sidebar.module.css";

export function Sidebar() {
  const surface = useView((s) => s.surface);
  const box = useView((s) => s.box);
  const read = useView((s) => s.read);
  const source = useBackend((s) => s.info?.source);
  const act = viewStore.getState();

  return (
    <nav className={styles.sidebar} data-testid="sidebar" aria-label={t("app.name")}>
      <div className={styles.brand}>
        <LogoIcon />
        <span>{t("app.name")}</span>
      </div>
      <div className={styles.body}>
        <ScanProgress />
        <AccountsSection />
        <ScanNotes />
        <Segmented
          label={t("sidebar.surface")}
          value={surface}
          options={[
            { value: "size", label: t("sidebar.surface.size") },
            { value: "count", label: t("sidebar.surface.count") },
          ]}
          onChange={act.setSurface}
        />
        <Segmented
          label={t("sidebar.box")}
          value={box}
          options={[
            { value: "all", label: t("sidebar.box.all") },
            { value: "received", label: t("sidebar.box.received") },
            { value: "sent", label: t("sidebar.box.sent") },
          ]}
          onChange={act.setBox}
        />
        <Segmented
          label={t("sidebar.read")}
          value={read}
          options={[
            { value: "all", label: t("sidebar.read.all") },
            { value: "unread", label: t("sidebar.read.unread") },
            { value: "read", label: t("sidebar.read.read") },
          ]}
          onChange={act.setRead}
        />
        <GroupBySection />
      </div>
      <footer className={styles.footer}>
        <div className={styles.source}>
          {source?.kind === "database" ? (
            <Text dir="auto">{source.file}</Text>
          ) : (
            t("sidebar.demoData")
          )}
        </div>
        <SyncButton />
        <AboutPanel />
      </footer>
    </nav>
  );
}
