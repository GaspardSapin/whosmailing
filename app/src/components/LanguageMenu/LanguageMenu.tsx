// The language button and its menu (spec 12 section 2): a globe, the current language's own name and a chevron; the
// menu lists every registered language in its own name. It is in the header and on the screens shown instead of the
// shell. Disabled, with the reason as its tooltip, while a move to Trash runs or its dialog is open.
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { UiLanguage } from "@/backend/types";
import { CheckIcon, ChevronDownIcon, GlobeIcon } from "@/components/icons";
import { Menu } from "@/components/Menu/Menu";
import { LANGUAGE_CODES, LANGUAGES, t } from "@/locale";
import { languageStore, useLanguage } from "@/state/stores/language";
import { isRunningScan, useScan } from "@/state/stores/scan";
import { useTrash } from "@/state/stores/trash";
import styles from "./LanguageMenu.module.css";

export interface LanguageChoice {
  readonly code: string;
  readonly ownName: string;
}

export interface LanguageMenuProps {
  /** The languages offered, in order; the registry's by default (a test passes many fake ones). */
  entries?: readonly LanguageChoice[];
  className?: string;
}

export function LanguageMenu({ entries, className }: LanguageMenuProps) {
  const language = useLanguage((s) => s.language);
  const refocus = useLanguage((s) => s.refocus);
  const dialogOpen = useTrash((s) => s.step !== "closed");
  const moving = useScan((s) => s.status.kind === "trash" && isRunningScan(s.status.phase));
  const blocked = dialogOpen || moving;
  const [open, setOpen] = useState<"checked" | "last" | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const list =
    entries ?? LANGUAGE_CODES.map((code) => ({ code, ownName: LANGUAGES[code].ownName }));
  const shown = open !== null && !blocked;
  const name = LANGUAGES[language].ownName;

  // The choice remounted the whole tree: this new button takes the focus back.
  useEffect(() => {
    if (!refocus) return;
    buttonRef.current?.focus();
    languageStore.getState().clearRefocus();
  }, [refocus]);

  const onButtonKey = (event: KeyboardEvent<HTMLButtonElement>): void => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    setOpen(event.key === "ArrowDown" ? "checked" : "last");
  };

  const choose = (code: string): void => {
    setOpen(null);
    buttonRef.current?.focus();
    languageStore.getState().choose(code as UiLanguage);
  };

  return (
    <div ref={rootRef} className={`${styles.root} ${className ?? ""}`}>
      <button
        ref={buttonRef}
        type="button"
        className={styles.button}
        aria-label={t("language.button", { name })}
        aria-haspopup="menu"
        aria-expanded={shown}
        aria-controls={shown ? menuId : undefined}
        disabled={blocked}
        title={blocked ? t("language.blocked") : undefined}
        onClick={() => setOpen((v) => (v === null ? "checked" : null))}
        onKeyDown={onButtonKey}
      >
        <GlobeIcon size={16} />
        <span lang={language}>{name}</span>
        <ChevronDownIcon size={12} />
      </button>
      {shown ? (
        <Menu
          id={menuId}
          className={styles.menu}
          rootRef={rootRef}
          buttonRef={buttonRef}
          onClose={() => setOpen(null)}
          initialFocus={open}
          label={t("language.menu")}
        >
          {list.map((entry) => (
            <button
              key={entry.code}
              type="button"
              role="menuitemradio"
              aria-checked={entry.code === language}
              lang={entry.code}
              className={styles.item}
              onClick={() => choose(entry.code)}
            >
              <span className={styles.check}>
                {entry.code === language ? <CheckIcon size={13} /> : null}
              </span>
              {entry.ownName}
            </button>
          ))}
        </Menu>
      ) : null}
    </div>
  );
}
