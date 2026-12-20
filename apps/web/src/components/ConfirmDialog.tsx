import { useEffect, useRef } from "react";
import { useT } from "../i18n";

interface Props {
  title: string;
  body: string;
  /** Defaults to the generic "Confirm" label. */
  confirmLabel?: string;
  /** Defaults to the generic "Cancel" label. */
  cancelLabel?: string;
  /** Styles the confirm button as a destructive action (red). */
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

/**
 * App-styled replacement for `window.confirm`. Follows the same modal
 * pattern as `DbConnectionDialog` (dark backdrop, Escape-to-close), plus
 * Enter-to-confirm so the keyboard flow matches a native confirm dialog.
 */
export function ConfirmDialog({
  title,
  body,
  confirmLabel,
  cancelLabel,
  danger,
  onConfirm,
  onCancel,
}: Props) {
  const t = useT();
  const backdropRef = useRef<HTMLDivElement>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
      else if (e.key === "Enter") onConfirm();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onCancel, onConfirm]);

  useEffect(() => {
    confirmRef.current?.focus();
  }, []);

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: backdrop dismissal
    <div
      ref={backdropRef}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={(e) => {
        if (e.target === backdropRef.current) onCancel();
      }}
    >
      <div className="relative w-full max-w-sm bg-gray-900 border border-gray-700 rounded-xl shadow-2xl overflow-hidden">
        <div className="px-4 py-3 border-b border-gray-800">
          <span className="font-semibold text-sm text-gray-100">{title}</span>
        </div>
        <div className="p-4">
          <p className="text-sm text-gray-300">{body}</p>
        </div>
        <div className="flex items-center justify-end gap-2 border-t border-gray-800 px-4 py-3">
          <button
            type="button"
            onClick={onCancel}
            className="px-3 py-1.5 text-xs rounded bg-gray-800 hover:bg-gray-700 text-gray-300 border border-gray-700 transition-colors"
          >
            {cancelLabel ?? t.common.cancel}
          </button>
          <button
            ref={confirmRef}
            type="button"
            onClick={onConfirm}
            className={`px-3 py-1.5 text-xs font-medium rounded text-white transition-colors ${
              danger ? "bg-red-700 hover:bg-red-600" : "bg-brand-700 hover:bg-brand-600"
            }`}
          >
            {confirmLabel ?? t.common.confirm}
          </button>
        </div>
      </div>
    </div>
  );
}
