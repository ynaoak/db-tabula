import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";

interface Props {
  title: string;
  label: string;
  defaultValue?: string;
  placeholder?: string;
  /** Defaults to the generic "Confirm" label. */
  confirmLabel?: string;
  /** Defaults to the generic "Cancel" label. */
  cancelLabel?: string;
  onConfirm: (value: string) => void;
  onCancel: () => void;
}

/**
 * App-styled replacement for `window.prompt`. Follows the same modal pattern
 * as `DbConnectionDialog` (dark backdrop, Escape-to-close). Enter in the text
 * field confirms, mirroring the native prompt's keyboard flow.
 */
export function PromptDialog({
  title,
  label,
  defaultValue,
  placeholder,
  confirmLabel,
  cancelLabel,
  onConfirm,
  onCancel,
}: Props) {
  const t = useT();
  const [value, setValue] = useState(defaultValue ?? "");
  const backdropRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onCancel]);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  const confirm = () => onConfirm(value);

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
          <label className="block">
            <span className="text-[10px] uppercase tracking-wider text-gray-500">{label}</span>
            <input
              ref={inputRef}
              data-testid="prompt-dialog-input"
              value={value}
              onChange={(e) => setValue(e.target.value)}
              placeholder={placeholder}
              onKeyDown={(e) => {
                if (e.key === "Enter") confirm();
              }}
              className="mt-0.5 w-full bg-gray-800 text-gray-100 text-sm rounded px-2 py-1.5 border border-gray-700 focus:outline-none focus:border-brand-500"
            />
          </label>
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
            type="button"
            data-testid="prompt-dialog-confirm"
            onClick={confirm}
            className="px-3 py-1.5 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600 text-white transition-colors"
          >
            {confirmLabel ?? t.common.confirm}
          </button>
        </div>
      </div>
    </div>
  );
}
