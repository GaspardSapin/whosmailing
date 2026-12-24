// The header (spec 02-ui section 9.1): sidebar toggle, breadcrumb and subtitle, view toggle, search,
// trash move card, language button, detail toggle. The arrangement depends on the header's own width (CSS). The trash
// move card (spec 07 section 11.2 point 6) is a button: icon and title, plus two tracks (`-{size}` and `-{count} msg`)
// only when a staged draft holds messages. A click opens the panel of batches; it stays `aria-disabled` (and says why)
// when the Trash move is unavailable here.
import { useEffect } from "react";
import { DetailPanelIcon, ListIcon, SidebarIcon, TrashIcon, TreemapIcon } from "@/components/icons";
import { LanguageMenu } from "@/components/LanguageMenu/LanguageMenu";
import { disabledReasonText } from "@/components/Trash/reasonText";
import { Segmented } from "@/components/Sidebar/Segmented";
import { formatBytes } from "@/format/bytes";
import { t } from "@/locale";
import { useTrashTarget } from "@/state/flow/trashTarget";
import { trashStore, stagedDraft, useTrash } from "@/state/stores/trash";
import { useView, viewStore } from "@/state/stores/view";
import { Breadcrumb } from "./Breadcrumb";
import styles from "./Header.module.css";
import { SearchBox } from "./SearchBox";

export function Header() {
  const view = useView((s) => s.view);
  const sidebarOpen = useView((s) => s.sidebarOpen);
  const detailOpen = useView((s) => s.detailOpen);
  const target = useTrashTarget();
  const draft = useTrash((s) => stagedDraft(s.batches.list, Date.now()));
  const hasBackend = useTrash((s) => s.backend !== null);
  const accountId = target.ok || target.reason === "running" ? target.accountId : null;
  const staged = draft && draft.count > 0 ? draft : null;
  const usable = accountId !== null;
  const title = usable
    ? t("trash.header.open")
    : target.ok
      ? ""
      : disabledReasonText(target.reason);

  useEffect(() => {
    if (hasBackend && accountId !== null) void trashStore.getState().refreshBatches(accountId);
  }, [hasBackend, accountId]);

  return (
    <header className={styles.header} data-testid="header">
      <div className={styles.row}>
        <button
          type="button"
          className={`${styles.toggle} ${styles.start}`}
          aria-label={t("header.toggleSidebar")}
          title={t("header.toggleSidebar")}
          aria-pressed={sidebarOpen}
          onClick={() => viewStore.getState().setSidebarOpen(!sidebarOpen)}
        >
          <SidebarIcon size={18} />
        </button>
        <Breadcrumb />
        <Segmented
          variant="compact"
          hideLabel
          label={t("header.view")}
          value={view}
          options={[
            { value: "treemap", label: t("header.view.treemap") },
            { value: "list", label: t("header.view.list") },
          ]}
          renderOption={(o) => (o.value === "treemap" ? <TreemapIcon /> : <ListIcon />)}
          onChange={(v) => viewStore.getState().setView(v)}
        />
        <SearchBox />
        <button
          type="button"
          className={styles.trash}
          aria-disabled={!usable}
          title={title}
          data-testid="trash-card"
          onClick={() => {
            if (accountId !== null) void trashStore.getState().openPanel(accountId);
          }}
        >
          <TrashIcon size={16} />
          <span className={styles.trashTitle}>{t("trash.title")}</span>
          {staged && (
            <span className={styles.tracks} aria-hidden="true">
              <span className={styles.track}>
                <span className={`${styles.trackDot} ${styles.blue}`} />
                <span className={styles.bar} />
                <span className={styles.figure}>{`\u2212${formatBytes(staged.bytes)}`}</span>
              </span>
              <span className={styles.track}>
                <span className={`${styles.trackDot} ${styles.orange}`} />
                <span className={styles.bar} />
                <span
                  className={styles.figure}
                >{`\u2212${staged.count}\u00a0${t("unit.msgShort")}`}</span>
              </span>
            </span>
          )}
        </button>
        <LanguageMenu />
        <button
          type="button"
          className={`${styles.toggle} ${styles.end}`}
          aria-label={t("header.toggleDetail")}
          title={t("header.toggleDetail")}
          aria-pressed={detailOpen}
          onClick={() => viewStore.getState().setDetailOpen(!detailOpen)}
        >
          <DetailPanelIcon size={18} />
        </button>
      </div>
    </header>
  );
}
