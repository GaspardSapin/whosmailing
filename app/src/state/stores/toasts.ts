// Error toasts (spec 02-ui section 5.1): the UI shows the locale text of `error.<code>`, never `message`.
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { BackendError } from "@/backend/types";

export interface Toast {
  id: number;
  code: string;
  details: BackendError["details"];
}

export interface ToastState {
  toasts: Toast[];
  push(error: Pick<BackendError, "code" | "details">): void;
  dismiss(id: number): void;
}

const MAX_TOASTS = 3;
let nextId = 1;

export const toastStore = createStore<ToastState>()((set) => ({
  toasts: [],
  push: (error) =>
    set((s) => ({
      toasts: [...s.toasts, { id: nextId++, code: error.code, details: error.details }].slice(
        -MAX_TOASTS,
      ),
    })),
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((x) => x.id !== id) })),
}));

export function useToasts<T>(selector: (s: ToastState) => T): T {
  return useStore(toastStore, selector);
}
