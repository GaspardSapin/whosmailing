// Breadcrumb and subtitle (spec 02-ui section 9.1): `Tous les messages > crumb > ... > current axis`.
// Every crumb but the last is a button calling `goTo(depth)`.
import { hoverTextProps } from "@/components/Feedback/hoverText";
import { Text } from "@/components/Text";
import { formatBytes } from "@/format/bytes";
import { textDir } from "@/format/text";
import { t, tp } from "@/locale";
import { useLevel } from "@/state/stores/level";
import { useView, viewStore } from "@/state/stores/view";
import { ChevronRightIcon } from "@/components/icons";
import styles from "./Breadcrumb.module.css";

export function Breadcrumb() {
  const path = useView((s) => s.path);
  const axes = useView((s) => s.axes);
  const totals = useLevel((s) => s.level?.totals);
  const multi = useLevel((s) => s.level?.multiMembership ?? false);
  const currentAxis = axes[path.length] ?? "message";
  const rootText = t("header.allMessages");
  const currentText = t(`axis.${currentAxis}`);

  return (
    <div className={styles.block}>
      <nav aria-label={t("header.breadcrumb")} className={styles.crumbs}>
        <ol className={styles.list}>
          <li className={`${styles.item} ${styles.root}`}>
            {path.length === 0 ? (
              <span className={styles.parent} {...hoverTextProps(rootText, "auto")}>
                <Text dir="auto">{rootText}</Text>
              </span>
            ) : (
              <button
                type="button"
                className={styles.crumbButton}
                onClick={() => viewStore.getState().goTo(0)}
                {...hoverTextProps(rootText, "auto")}
              >
                <Text dir="auto">{rootText}</Text>
              </button>
            )}
          </li>
          {path.map((crumb, i) => {
            const text = crumb.label === "" ? t(`node.unknown.${crumb.axis}`) : crumb.label;
            const dir = textDir(crumb.axis);
            return (
              <li key={`${crumb.axis}-${crumb.key}`} className={`${styles.item} ${styles.mid}`}>
                <ChevronRightIcon size={13} className={styles.sep} />
                <button
                  type="button"
                  className={styles.crumbButton}
                  onClick={() => viewStore.getState().goTo(i + 1)}
                  {...hoverTextProps(text, dir)}
                >
                  <Text dir={dir}>{text}</Text>
                </button>
              </li>
            );
          })}
          <li className={`${styles.item} ${styles.currentItem}`} aria-current="location">
            <ChevronRightIcon size={13} className={styles.sep} />
            <span className={styles.current} {...hoverTextProps(currentText, "auto")}>
              <Text dir="auto">{currentText}</Text>
            </span>
          </li>
        </ol>
      </nav>
      <div className={styles.subtitle}>
        {totals ? (
          <>
            {t("header.subtitle", {
              size: formatBytes(totals.bytes),
              count: tp("unit.messages", totals.count),
            })}
            {multi ? <span className={styles.note}> {t("level.multiMembership")}</span> : null}
          </>
        ) : (
          "\u00a0"
        )}
      </div>
    </div>
  );
}
