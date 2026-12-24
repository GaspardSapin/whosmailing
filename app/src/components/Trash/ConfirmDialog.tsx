// Step 2 of the Trash move dialog (spec docs/specs/07-trash.md section 11.2 point 3): what will move, from the
// verification. It shows the selection (untrusted text, through `<Text>`), the verified count and size, the period,
// the ten largest messages, what was left out and what vanished, the sentence about Gmail's Trash, a staleness note,
// and above 1,000 messages a field where the user types the count. The typed count is a human-factor check in the
// page, not a security boundary (spec 07 I43). The button names the number it sends.
import { useId, useState } from "react";
import { Text } from "@/components/Text";
import dialog from "@/components/Accounts/Dialog.module.css";
import { formatBytes } from "@/format/bytes";
import { formatDay } from "@/format/date";
import { t, tp } from "@/locale";
import { STALE_AFTER_DAYS, typedCountMatches, type ConfirmModel } from "@/state/stores/trash";
import styles from "./Trash.module.css";

export interface ConfirmDialogProps {
  model: ConfirmModel;
  /** Direction of the label's isolate (`ltr` for an address or a host). */
  labelDir: "ltr" | "auto";
  /** The user confirmed (the button is enabled only when the typed count, if required, matches). */
  onConfirm(): void;
  /** The user gave up: the draft stays, it expires or is superseded. */
  onCancel(): void;
}

export function ConfirmDialog({ model, labelDir, onConfirm, onCancel }: ConfirmDialogProps) {
  const titleId = useId();
  const typedId = useId();
  const hintId = useId();
  const [typed, setTyped] = useState("");
  const earlier = model.sentEarlier ?? 0;
  const nothing = model.count === 0;
  // Nothing to move but messages sent earlier: the run only updates WhosMailing's list (no window, nothing moved).
  const updateOnly = nothing && earlier > 0;
  const typedOk = updateOnly || !model.needsTypedCount || typedCountMatches(typed, model.count);
  const mismatch = typed.trim() !== "" && !typedOk;
  const mismatchId = useId();
  const left = model.exclusions;
  const leftOut = left !== null && left.starred + left.drafts + left.sent > 0;
  const stale = model.staleDays !== null && model.staleDays > STALE_AFTER_DAYS;
  return (
    <section aria-labelledby={titleId} data-testid="trash-confirm">
      <h2 id={titleId} className={dialog.title}>
        {t("trash.confirm.title")}
      </h2>
      <dl className={styles.facts}>
        <dt>{t("trash.confirm.node")}</dt>
        <dd>
          <Text dir={labelDir}>{model.label}</Text>
        </dd>
      </dl>
      {updateOnly ? (
        <p role="status" className={dialog.warn}>
          {tp("trash.confirm.earlier", earlier, { n: earlier })}
        </p>
      ) : nothing ? (
        <p role="status" className={dialog.warn}>
          {t("trash.confirm.nothing")}
        </p>
      ) : (
        <p className={styles.summary}>
          {tp("trash.confirm.summary", model.count, { size: formatBytes(model.bytes) })}
        </p>
      )}
      {model.period === null ? null : (
        <p className={styles.line}>
          {t("trash.confirm.period", {
            first: formatDay(model.period.firstDay),
            last: formatDay(model.period.lastDay),
          })}
        </p>
      )}
      {model.sample.length === 0 ? null : (
        <>
          <h3 className={styles.sampleTitle}>{t("trash.confirm.sample")}</h3>
          <table className={styles.sample}>
            <thead>
              <tr>
                <th scope="col">{t("trash.confirm.col.size")}</th>
                <th scope="col">{t("trash.confirm.col.date")}</th>
                <th scope="col">{t("trash.confirm.col.party")}</th>
              </tr>
            </thead>
            <tbody>
              {model.sample.map((row, i) => (
                <tr key={i}>
                  <td className={styles.number}>{formatBytes(row.size)}</td>
                  <td>{formatDay(row.day)}</td>
                  <td>
                    <Text dir="ltr">{row.party}</Text>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
      {leftOut ? (
        <p className={styles.line}>
          {t("trash.confirm.leftOut", {
            starred: left.starred,
            drafts: left.drafts,
            sent: left.sent,
          })}
        </p>
      ) : null}
      {model.gone + model.protectedCount > 0 ? (
        <p className={styles.line}>
          {t("trash.confirm.vanished", { gone: model.gone, protected: model.protectedCount })}
        </p>
      ) : null}
      {nothing ? null : <p className={dialog.text}>{t("trash.confirm.where")}</p>}
      {!nothing && earlier > 0 ? (
        <p className={styles.line}>{tp("trash.confirm.earlierPlus", earlier, { n: earlier })}</p>
      ) : null}
      {model.nativeConfirm ? null : (
        <p role="status" className={dialog.warn}>
          {t("trash.disabled.platform")}
        </p>
      )}
      {stale && model.staleDays !== null ? (
        <p role="status" className={dialog.warn}>
          {t("trash.confirm.stale", { days: model.staleDays })}
        </p>
      ) : null}
      {model.needsTypedCount && !nothing ? (
        <div className={dialog.field}>
          <label htmlFor={typedId} className={dialog.label}>
            {t("trash.confirm.typeCount.label")}
          </label>
          <p id={hintId} className={styles.hint}>
            {t("trash.confirm.typeCount", { n: model.count })}
          </p>
          <input
            id={typedId}
            className={dialog.input}
            inputMode="numeric"
            autoComplete="off"
            spellCheck={false}
            maxLength={16}
            aria-describedby={mismatch ? `${hintId} ${mismatchId}` : hintId}
            aria-invalid={mismatch}
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
          />
          {mismatch ? (
            <p id={mismatchId} className={styles.hint} role="status">
              {t("trash.confirm.typeCount.mismatch")}
            </p>
          ) : null}
        </div>
      ) : null}
      <div className={dialog.actions}>
        <button type="button" className={dialog.secondary} onClick={onCancel}>
          {t("trash.confirm.cancel")}
        </button>
        {nothing && !updateOnly ? null : (
          <button
            type="button"
            className={dialog.primary}
            disabled={!typedOk || !model.nativeConfirm}
            onClick={onConfirm}
          >
            {updateOnly ? t("trash.confirm.update") : t("trash.confirm.continue")}
          </button>
        )}
      </div>
      {nothing || !model.nativeConfirm ? null : (
        <p className={dialog.note}>{t("trash.confirm.nativeNote")}</p>
      )}
    </section>
  );
}
