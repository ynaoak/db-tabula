import { useT } from "../i18n";
import { useToastStore } from "../stores/use-toast-store";

const VARIANT_CLASSES: Record<string, string> = {
  error: "bg-red-900 border-red-700 text-red-100",
  warning: "bg-yellow-900 border-yellow-700 text-yellow-100",
  success: "bg-green-900 border-green-700 text-green-100",
  info: "bg-gray-800 border-gray-600 text-gray-100",
};

/**
 * Renders the active toast stack in the bottom-right corner.
 * Mount once near the root — typically alongside `<OfflineBanner />`.
 */
export function Toaster() {
  const { toasts, dismiss } = useToastStore();
  const t = useT();
  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      aria-label={t.toaster.notifications}
      data-testid="toaster"
      className="fixed bottom-4 right-4 z-50 flex flex-col gap-2"
    >
      {toasts.map((item) => (
        <output
          key={item.id}
          data-testid={`toast-${item.variant}`}
          className={`flex max-w-sm items-start gap-3 rounded-lg border px-4 py-3 text-sm shadow-lg ${VARIANT_CLASSES[item.variant] ?? VARIANT_CLASSES.info}`}
        >
          <span className="flex-1 leading-snug">{item.message}</span>
          <button
            type="button"
            onClick={() => dismiss(item.id)}
            aria-label={t.toaster.dismiss}
            className="mt-0.5 shrink-0 opacity-60 hover:opacity-100"
          >
            ✕
          </button>
        </output>
      ))}
    </div>
  );
}
