// The top of the detail panel: kind label, color square, title and the warnings of a node (spec 02-ui
// section 9.4 and 11). Every untrusted string goes through `<Text>`.
import type { ReactNode } from "react";
import type { Axis, NodeView } from "@/backend/types";
import { hoverTextProps } from "@/components/Feedback/hoverText";
import { Text } from "@/components/Text";
import { WarningIcon } from "@/components/icons";
import { t } from "@/locale";
import styles from "./DetailHeader.module.css";
import { textDir } from "@/format/text";
import { MARK, Templated } from "./Templated";
import { hasUnicodeHost, headline } from "./headline";

function Notice({ tone, children }: { tone: "warn" | "info"; children: ReactNode }) {
  return (
    <p className={tone === "warn" ? `${styles.notice} ${styles.warn}` : styles.notice}>
      {tone === "warn" ? <WarningIcon size={14} className={styles.noticeIcon} /> : null}
      <span>{children}</span>
    </p>
  );
}

interface FrameProps {
  axis: Axis;
  color?: string;
  title: ReactNode;
  /** The full title text, shown in the app Tooltip when the one-line title is truncated. */
  fullTitle?: { text: string; dir: "ltr" | "auto" };
  badge?: ReactNode;
  children?: ReactNode;
}

function Frame({ axis, color, title, fullTitle, badge, children }: FrameProps) {
  return (
    <header className={styles.header}>
      <div className={styles.kindRow}>
        <span className={styles.kind}>{t(`axis.${axis}`)}</span>
        {badge}
      </div>
      <div className={styles.titleRow}>
        <span
          className={styles.swatch}
          style={color === undefined ? undefined : { backgroundColor: color }}
          aria-hidden="true"
        />
        <h2
          className={styles.title}
          {...(fullTitle ? hoverTextProps(fullTitle.text, fullTitle.dir) : {})}
        >
          {title}
        </h2>
      </div>
      {children}
    </header>
  );
}

export function DetailHeader({ node }: { node: NodeView }) {
  const bareHost = node.axis === "domain" || node.axis === "subdomain";
  const title =
    node.hostKind === "ipv6" && bareHost ? (
      t("host.ipv6")
    ) : (
      <Text dir={textDir(node.axis)}>{headline(node)}</Text>
    );
  const name = node.impersonates && node.sublabel ? node.sublabel : null;

  return (
    <Frame
      axis={node.axis}
      color={node.color}
      title={title}
      fullTitle={
        node.hostKind === "ipv6" && bareHost
          ? undefined
          : { text: headline(node), dir: textDir(node.axis) }
      }
      badge={node.suspicious ? <span className={styles.badge}>{t("badge.suspicious")}</span> : null}
    >
      {node.suspicious ? <Notice tone="warn">{t("warn.suspiciousHost")}</Notice> : null}
      {node.impersonates ? (
        <Notice tone="warn">
          {t("warn.impersonation")}
          {name !== null ? (
            <>
              <br />
              <Templated
                template={t("warn.impersonation.name", { name: MARK })}
                value={name}
                dir="auto"
              />
            </>
          ) : null}
        </Notice>
      ) : null}
      {hasUnicodeHost(node) ? (
        <Notice tone="info">
          <Templated template={t("detail.idn", { ascii: MARK })} value={node.label} dir="ltr" />
        </Notice>
      ) : null}
      {node.hostKind === "ipv6" ? <Notice tone="info">{t("host.ipv6.hint")}</Notice> : null}
      {node.hostKind === "ipv4" ? <Notice tone="info">{t("host.ipv4")}</Notice> : null}
    </Frame>
  );
}

/** Header of the `others` bucket: the level's axis name, the localized title, the aggregate color. */
export function OthersHeader({ axis, color }: { axis: Axis; color?: string }) {
  return <Frame axis={axis} color={color} title={t("level.others")} />;
}
