import { useOnlineStatus } from "../hooks/use-online-status";
import { useT } from "../i18n";

/**
 * Sticky banner shown at the top of the viewport when the browser goes
 * offline. WASM parsing and local edits continue to work; only features
 * that require a network (share links, AI, future sync) are affected.
 */
export function OfflineBanner() {
  const online = useOnlineStatus();
  const t = useT();
  if (online) return null;

  return (
    <output
      aria-live="polite"
      data-testid="offline-banner"
      className="fixed inset-x-0 top-0 z-50 flex items-center justify-center gap-2 bg-yellow-600 px-4 py-2 text-sm font-medium text-gray-950"
    >
      <svg
        aria-hidden="true"
        className="h-4 w-4 shrink-0"
        fill="none"
        viewBox="0 0 24 24"
        stroke="currentColor"
        strokeWidth={2}
      >
        <path
          strokeLinecap="round"
          strokeLinejoin="round"
          d="M18.364 5.636a9 9 0 010 12.728M5.636 5.636a9 9 0 000 12.728M12 12h.01M8.464 8.464A5 5 0 0112 7m0 0a5 5 0 013.536 1.464M12 7V3"
        />
      </svg>
      {t.offline.banner}
    </output>
  );
}
