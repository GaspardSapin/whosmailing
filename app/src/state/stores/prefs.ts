// Persisted preferences (spec 02-ui section 8.1): localStorage key `whosmailing.ui.v1`, every access in
// try/catch, every value checked against a whitelist and discarded when invalid. The app renders
// correctly with storage unavailable.
import type { Axis, BoxFilter, ReadFilter, SortKey, Surface, UiLanguage } from "@/backend/types";
import { isUiLanguage } from "@/locale/registry";
import type { ListSort, UserAxis } from "./view";

export const PREFS_KEY = "whosmailing.ui.v1";

export interface Prefs {
  surface: Surface;
  box: BoxFilter;
  read: ReadFilter;
  axes: UserAxis[];
  view: "treemap" | "list";
  listSort: ListSort;
  sidebarOpen: boolean;
  detailOpen: boolean;
  /** The language the user chose; absent means "follow the system" (spec 12 D4). */
  language?: UiLanguage;
}

export const USER_AXES: readonly UserAxis[] = ["domain", "sender", "year", "label", "subdomain"];
const SORT_KEYS: readonly SortKey[] = ["surface", "count", "bytes", "lastDate", "label"];

export function isUserAxis(v: unknown): v is UserAxis {
  return typeof v === "string" && (USER_AXES as readonly string[]).includes(v);
}

export function isAxis(v: unknown): v is Axis {
  return v === "message" || isUserAxis(v);
}

function oneOf<T extends string>(v: unknown, allowed: readonly T[]): T | undefined {
  return typeof v === "string" && (allowed as readonly string[]).includes(v) ? (v as T) : undefined;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Keeps only the valid fields of an untrusted value. Axes: 1 to 5, no duplicate, never `message`. */
export function validatePrefs(raw: unknown): Partial<Prefs> {
  if (!isRecord(raw)) return {};
  const out: Partial<Prefs> = {};
  const surface = oneOf(raw["surface"], ["size", "count"] as const);
  if (surface) out.surface = surface;
  const box = oneOf(raw["box"], ["all", "received", "sent"] as const);
  if (box) out.box = box;
  const read = oneOf(raw["read"], ["all", "unread", "read"] as const);
  if (read) out.read = read;
  const view = oneOf(raw["view"], ["treemap", "list"] as const);
  if (view) out.view = view;
  const axes = raw["axes"];
  if (
    Array.isArray(axes) &&
    axes.length >= 1 &&
    axes.length <= 5 &&
    axes.every(isUserAxis) &&
    new Set(axes).size === axes.length
  ) {
    out.axes = [...axes];
  }
  const sort = raw["listSort"];
  if (isRecord(sort)) {
    const key = oneOf(sort["key"], SORT_KEYS);
    if (key && typeof sort["descending"] === "boolean") {
      out.listSort = { key, descending: sort["descending"] };
    }
  }
  if (typeof raw["sidebarOpen"] === "boolean") out.sidebarOpen = raw["sidebarOpen"];
  if (typeof raw["detailOpen"] === "boolean") out.detailOpen = raw["detailOpen"];
  if (isUiLanguage(raw["language"])) out.language = raw["language"];
  return out;
}

function defaultStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/** Reads and validates the stored preferences; `{}` on any failure. */
export function loadPrefs(storage: Storage | null = defaultStorage()): Partial<Prefs> {
  if (storage === null) return {};
  try {
    const text = storage.getItem(PREFS_KEY);
    return text === null ? {} : validatePrefs(JSON.parse(text));
  } catch {
    return {};
  }
}

function write(value: Partial<Prefs>, storage: Storage): void {
  try {
    storage.setItem(PREFS_KEY, JSON.stringify(value));
  } catch {
    // Storage unavailable: the app keeps working without persistence.
  }
}

/**
 * Writes the preferences; failures are ignored (private window, quota, blocked storage). The view store does not
 * hold the language, so a `prefs` without one keeps the stored choice.
 */
export function savePrefs(prefs: Prefs, storage: Storage | null = defaultStorage()): void {
  if (storage === null) return;
  const language = prefs.language ?? loadPrefs(storage).language;
  write(language === undefined ? prefs : { ...prefs, language }, storage);
}

/** Records the language the user chose, keeping the other preferences. */
export function saveLanguage(
  language: UiLanguage,
  storage: Storage | null = defaultStorage(),
): void {
  if (storage === null) return;
  write({ ...loadPrefs(storage), language }, storage);
}

export function pickPrefs(s: Prefs): Prefs {
  return {
    surface: s.surface,
    box: s.box,
    read: s.read,
    axes: s.axes,
    view: s.view,
    listSort: s.listSort,
    sidebarOpen: s.sidebarOpen,
    detailOpen: s.detailOpen,
  };
}
