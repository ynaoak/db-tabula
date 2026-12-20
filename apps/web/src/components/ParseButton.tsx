import { useT } from "../i18n";

/** Parse the editor's source — the header's primary action. */
export function ParseButton({ parsing, onClick }: { parsing: boolean; onClick: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      data-testid="parse-button"
      onClick={onClick}
      disabled={parsing}
      className="flex shrink-0 items-center gap-1.5 whitespace-nowrap px-3 py-1.5 text-sm font-medium rounded
        bg-brand-700 hover:bg-brand-600 disabled:opacity-50
        text-white transition-colors duration-150 focus:outline-none
        focus:ring-2 focus:ring-brand-500 focus:ring-offset-2
        focus:ring-offset-gray-900"
    >
      {parsing ? (
        <>
          <svg aria-hidden="true" className="animate-spin w-4 h-4" viewBox="0 0 24 24" fill="none">
            <circle
              className="opacity-25"
              cx="12"
              cy="12"
              r="10"
              stroke="currentColor"
              strokeWidth="4"
            />
            <path
              className="opacity-75"
              fill="currentColor"
              d="M4 12a8 8 0 018-8v4l3-3-3-3v4a8 8 0 00-8 8h4z"
            />
          </svg>
          {t.header.parsing}
        </>
      ) : (
        <>
          <svg aria-hidden="true" className="w-4 h-4" viewBox="0 0 20 20" fill="currentColor">
            <path
              fillRule="evenodd"
              d="M10 3a7 7 0 100 14A7 7 0 0010 3zm0 2a5 5 0 110 10A5 5 0 0110 5zm1 4V7a1 1 0 10-2 0v2H7a1 1 0 100 2h2v2a1 1 0 102 0v-2h2a1 1 0 100-2h-2z"
              clipRule="evenodd"
            />
          </svg>
          {t.header.parse}
        </>
      )}
    </button>
  );
}
