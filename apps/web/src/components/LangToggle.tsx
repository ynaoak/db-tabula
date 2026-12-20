import { type Lang, useI18n } from "../i18n";

interface Props {
  /** Visual style: compact (app header) or normal (marketing pages). */
  variant?: "app" | "site";
}

/** EN / 日本語 toggle. Persists the choice via the i18n provider. */
export function LangToggle({ variant = "site" }: Props) {
  const { lang, setLang, t } = useI18n();
  const base = variant === "app" ? "text-xs px-1.5 py-0.5" : "text-xs px-2 py-1";

  const btn = (value: Lang, label: string) => (
    <button
      type="button"
      key={value}
      onClick={() => setLang(value)}
      aria-pressed={lang === value}
      className={`${base} whitespace-nowrap rounded transition-colors ${
        lang === value ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
      }`}
    >
      {label}
    </button>
  );

  return (
    <div
      className="flex shrink-0 items-center gap-0.5 rounded-md border border-gray-700 bg-gray-900/60 p-0.5"
      title={t.lang.toggle}
    >
      {btn("en", "EN")}
      {btn("ja", "日本語")}
    </div>
  );
}
