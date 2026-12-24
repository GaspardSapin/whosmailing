// The folders of one account (spec docs/specs/03-auth-imap.md section 10.2): the inbox and the SPECIAL-USE folders
// first, each with its French role name and the server's name in muted mono, then a count of the other labels for the
// plain labels. When Gmail hides a SPECIAL-USE folder from IMAP (`missingSpecialUse`), a warning says the scan would
// be incomplete. Every folder name comes from the server: it is rendered through `<Text>` only.
import type { FolderList as FolderListData, FolderView, SpecialUse } from "@/backend/types";
import { Text } from "@/components/Text";
import { t, tp } from "@/locale";
import styles from "./FolderList.module.css";

/** The order of the role rows: "all" first (the scan source), then the usual mailbox order. */
const ROLE_ORDER: readonly SpecialUse[] = [
  "all",
  "sent",
  "trash",
  "junk",
  "drafts",
  "important",
  "flagged",
  "archive",
];

/** The French name of a role; `null` for a value this build does not know (it is then shown as a plain label). */
export function roleLabel(role: SpecialUse): string | null {
  switch (role) {
    case "all":
      return t("accounts.use.all");
    case "sent":
      return t("accounts.use.sent");
    case "trash":
      return t("accounts.use.trash");
    case "junk":
      return t("accounts.use.junk");
    case "drafts":
      return t("accounts.use.drafts");
    case "important":
      return t("accounts.use.important");
    case "flagged":
      return t("accounts.use.flagged");
    case "archive":
      return t("accounts.use.archive");
    default:
      return null;
  }
}

interface RoleRow {
  folder: FolderView;
  label: string;
  /** Position in `ROLE_ORDER`; the inbox is 0 and sorts before every role through the order of the arrays. */
  rank: number;
}

function roleRank(role: SpecialUse): number {
  const index = ROLE_ORDER.indexOf(role);
  return index < 0 ? ROLE_ORDER.length : index;
}

/** The rows to show first (inbox, then the roles in `ROLE_ORDER`) and how many plain, selectable labels remain. */
function split(list: FolderListData): { rows: RoleRow[]; others: number } {
  const inbox: RoleRow[] = [];
  const roles: RoleRow[] = [];
  let others = 0;
  for (const folder of list.folders) {
    const label = folder.specialUse === null ? null : roleLabel(folder.specialUse);
    if (folder.isInbox) inbox.push({ folder, label: t("accounts.use.inbox"), rank: 0 });
    else if (folder.specialUse !== null && label !== null) {
      roles.push({ folder, label, rank: roleRank(folder.specialUse) });
    }
    // A `\Noselect` container such as "[Gmail]" is not a label: it cannot be scanned.
    else if (folder.selectable) others += 1;
  }
  roles.sort((a, b) => a.rank - b.rank);
  return { rows: [...inbox, ...roles], others };
}

export interface FolderListProps {
  list: FolderListData;
}

export function FolderList({ list }: FolderListProps) {
  const { rows, others } = split(list);
  const missing = ROLE_ORDER.filter((role) => list.missingSpecialUse.includes(role))
    .map(roleLabel)
    .filter((label): label is string => label !== null);

  return (
    <div className={styles.folders}>
      <ul className={styles.list} aria-label={t("accounts.folders.title")}>
        {rows.map(({ folder, label }, index) => (
          <li key={`${index}:${folder.wireName}`} className={styles.row}>
            <span className={styles.role}>{label}</span>
            <span className={styles.name}>
              <Text dir="auto">{folder.name}</Text>
            </span>
          </li>
        ))}
      </ul>
      {others > 0 ? <p className={styles.others}>{tp("accounts.folders.others", others)}</p> : null}
      {missing.length > 0 ? (
        <p role="alert" className={styles.missing}>
          {t("accounts.folders.missing", { names: missing.join(", ") })}
        </p>
      ) : null}
    </div>
  );
}
