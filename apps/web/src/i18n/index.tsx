import {
  type ReactNode,
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { type Messages, en, ja } from "./messages";

export type Lang = "en" | "ja";

const STORAGE_KEY = "db-tabula.lang";
const DICTS: Record<Lang, Messages> = { en, ja };

/**
 * Pick the initial language: a stored manual override wins, otherwise fall
 * back to the browser's language (anything starting with `ja` → Japanese).
 */
function detectLang(): Lang {
  if (typeof window === "undefined") return "en";
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === "en" || stored === "ja") return stored;
  } catch {
    /* localStorage may be unavailable (private mode) — fall through */
  }
  const nav =
    (typeof navigator !== "undefined" && (navigator.language || navigator.languages?.[0])) || "en";
  return nav.toLowerCase().startsWith("ja") ? "ja" : "en";
}

interface I18nContextValue {
  lang: Lang;
  setLang: (lang: Lang) => void;
  t: Messages;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [lang, setLangState] = useState<Lang>(detectLang);

  // Keep <html lang> in sync for accessibility and correct rendering.
  useEffect(() => {
    if (typeof document !== "undefined") document.documentElement.lang = lang;
  }, [lang]);

  const setLang = useCallback((next: Lang) => {
    setLangState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      /* ignore persistence failures */
    }
  }, []);

  const value = useMemo<I18nContextValue>(
    () => ({ lang, setLang, t: DICTS[lang] }),
    [lang, setLang],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useI18n must be used within an I18nProvider");
  return ctx;
}

/** Shorthand: the message dictionary for the current language. */
export function useT(): Messages {
  return useI18n().t;
}
