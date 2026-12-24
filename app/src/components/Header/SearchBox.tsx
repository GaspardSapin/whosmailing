// Search (spec 02-ui section 9.1): an icon button that expands to a 160 px input on focus or when non-empty.
// `Ctrl+F` or `/` focuses it (see Shell), `Escape` clears it.
import { useEffect, useRef, type KeyboardEvent } from "react";
import { CloseIcon, SearchIcon } from "@/components/icons";
import { t } from "@/locale";
import { MAX_SEARCH_LENGTH } from "@/state/flow/query";
import { useView, viewStore } from "@/state/stores/view";
import styles from "./SearchBox.module.css";

/** Event name the Shell dispatches to focus the search box. */
export const FOCUS_SEARCH_EVENT = "whosmailing:focus-search";

export function SearchBox() {
  const search = useView((s) => s.search);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const focus = (): void => input.current?.focus();
    window.addEventListener(FOCUS_SEARCH_EVENT, focus);
    return () => window.removeEventListener(FOCUS_SEARCH_EVENT, focus);
  }, []);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>): void => {
    if (e.key === "Escape") {
      e.stopPropagation();
      viewStore.getState().setSearch("");
      input.current?.blur();
    }
  };

  return (
    <div className={`${styles.box} ${search !== "" ? styles.filled : ""}`}>
      <button
        type="button"
        className={styles.icon}
        aria-label={t("header.search")}
        title={t("header.search")}
        onClick={() => input.current?.focus()}
      >
        <SearchIcon />
      </button>
      <input
        ref={input}
        type="text"
        className={styles.input}
        value={search}
        placeholder={t("header.search")}
        aria-label={t("header.search")}
        maxLength={MAX_SEARCH_LENGTH}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => viewStore.getState().setSearch(e.target.value)}
        onKeyDown={onKeyDown}
      />
      {search !== "" ? (
        <button
          type="button"
          className={styles.clear}
          aria-label={t("header.search.clear")}
          title={t("header.search.clear")}
          onClick={() => viewStore.getState().setSearch("")}
        >
          <CloseIcon size={12} />
        </button>
      ) : null}
    </div>
  );
}
