import { create } from "zustand";

export type ToastVariant = "error" | "warning" | "success" | "info";

interface ToastItem {
  id: string;
  message: string;
  variant: ToastVariant;
}

interface ToastStore {
  toasts: ToastItem[];
  push: (message: string, variant?: ToastVariant) => void;
  dismiss: (id: string) => void;
}

let _counter = 0;
const AUTO_DISMISS_MS = 5000;

export const useToastStore = create<ToastStore>((set) => ({
  toasts: [],

  push(message, variant = "info") {
    const id = String(++_counter);
    set((s) => ({ toasts: [...s.toasts, { id, message, variant }] }));
    setTimeout(
      () => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
      AUTO_DISMISS_MS,
    );
  },

  dismiss(id) {
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
  },
}));

/**
 * Imperative helpers — safe to call outside React components (e.g. from
 * worker-client or store actions).
 */
export const toast = {
  error: (msg: string) => useToastStore.getState().push(msg, "error"),
  warning: (msg: string) => useToastStore.getState().push(msg, "warning"),
  success: (msg: string) => useToastStore.getState().push(msg, "success"),
  info: (msg: string) => useToastStore.getState().push(msg, "info"),
};
