// The light "send to Trash" button at the bottom of the detail panel (spec docs/specs/07-trash.md section
// 11.2 point 1). Enabled for a concrete group of a real account whose scan is complete, on the desktop, while no run
// works; otherwise disabled with the reason as its tooltip. A click plans the selected node of the current view (local,
// instant) and opens the verification dialog; it never moves anything by itself.
import { TrashIcon } from "@/components/icons";
import { t } from "@/locale";
import { disabledReasonText } from "@/components/Trash/reasonText";
import { useTrashTarget } from "@/state/flow/trashTarget";
import { levelStore } from "@/state/stores/level";
import { trashStore } from "@/state/stores/trash";
import { useView, viewStore } from "@/state/stores/view";
import styles from "./TrashMoveButton.module.css";

/** Plans the node selected in the current view; does nothing when there is none (the button is disabled then). */
export function startTrashMoveFlow(accountId: number): void {
  const { level, levelQuery } = levelStore.getState();
  const selected = viewStore.getState().selected;
  if (level === null || levelQuery === null || selected === null || selected.kind !== "node") {
    return;
  }
  const key = selected.key;
  const node = level.nodes.find((n) => n.key === key);
  if (node === undefined) return;
  void trashStore
    .getState()
    .open(
      accountId,
      { ...levelQuery, generation: level.generation },
      { axis: node.axis, key: node.key },
    );
}

export function TrashMoveButton() {
  const target = useTrashTarget();
  const selected = useView((s) => s.selected);
  const concrete = selected !== null && selected.kind === "node";
  const reason: string | null = !target.ok
    ? disabledReasonText(target.reason)
    : concrete
      ? null
      : t("trash.disabled.others");
  return (
    <button
      type="button"
      className={styles.button}
      disabled={reason !== null}
      title={reason ?? undefined}
      onClick={() => {
        if (target.ok) startTrashMoveFlow(target.accountId);
      }}
    >
      <TrashIcon size={16} />
      <span>{t("trash.send")}</span>
    </button>
  );
}
