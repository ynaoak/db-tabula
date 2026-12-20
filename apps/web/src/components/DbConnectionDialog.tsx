import type { Dialect } from "@db-tabula/shared-types";
import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { IntrospectQueries } from "./IntrospectQueries";

interface Props {
  onClose: () => void;
}

type Mode = "url" | "introspect";

const DIALECTS: { value: Dialect; label: string }[] = [
  { value: "postgres", label: "PostgreSQL" },
  { value: "mysql", label: "MySQL" },
  { value: "sqlite", label: "SQLite" },
  { value: "mssql", label: "SQL Server" },
];

/**
 * Dialog for connecting to a database:
 * - URL mode: fetch DDL from a remote HTTP endpoint (user-provided proxy)
 * - Introspect mode: copy-ready queries for each dialect to run locally
 */
export function DbConnectionDialog({ onClose }: Props) {
  const { setDialect, setInputSql, parse } = useSchemaStore();
  const t = useT();

  const [mode, setMode] = useState<Mode>("url");
  const [url, setUrl] = useState("");
  const [urlDialect, setUrlDialect] = useState<Dialect>("postgres");
  const [authHeader, setAuthHeader] = useState("");
  const [fetching, setFetching] = useState(false);
  const [fetchError, setFetchError] = useState<string | null>(null);
  const backdropRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  const handleFetch = async () => {
    if (!url.trim()) return;
    setFetching(true);
    setFetchError(null);
    try {
      const headers: HeadersInit = { Accept: "text/plain, text/sql, application/sql, */*" };
      if (authHeader.trim()) headers.Authorization = authHeader.trim();
      const res = await fetch(url.trim(), { headers });
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${res.statusText}`);
      const text = await res.text();
      if (!text.trim()) throw new Error("Response was empty.");
      setDialect(urlDialect);
      setInputSql(text);
      await parse();
      const { status, error } = useSchemaStore.getState();
      if (status === "error" || error) {
        setFetchError(t.dbConnect.parseError(error ?? "unknown error"));
        return;
      }
      onClose();
    } catch (err) {
      setFetchError(err instanceof Error ? err.message : String(err));
    } finally {
      setFetching(false);
    }
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: backdrop dismissal
    <div
      ref={backdropRef}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={(e) => {
        if (e.target === backdropRef.current) onClose();
      }}
    >
      <div className="relative w-full max-w-lg bg-gray-900 border border-gray-700 rounded-xl shadow-2xl overflow-hidden">
        {/* Header */}
        <div className="flex items-center justify-between px-4 py-3 border-b border-gray-800">
          <span className="font-semibold text-sm text-gray-100">{t.dbConnect.title}</span>
          <button
            type="button"
            onClick={onClose}
            className="text-gray-500 hover:text-gray-200 text-sm"
            title={t.dbConnect.close}
          >
            ✕
          </button>
        </div>

        {/* Mode tabs */}
        <div className="flex border-b border-gray-800">
          {(["url", "introspect"] as Mode[]).map((m) => (
            <button
              key={m}
              type="button"
              onClick={() => setMode(m)}
              className={`flex-1 px-4 py-2 text-xs font-medium transition-colors ${
                mode === m
                  ? "text-brand-400 border-b-2 border-brand-400 -mb-px bg-gray-900"
                  : "text-gray-500 hover:text-gray-300"
              }`}
            >
              {m === "url" ? t.dbConnect.tabUrl : t.dbConnect.tabIntrospect}
            </button>
          ))}
        </div>

        <div className="p-4 space-y-4">
          {mode === "url" ? (
            <>
              <p className="text-xs text-gray-400">{t.dbConnect.urlHint}</p>
              <label className="block">
                <span className="text-[10px] uppercase tracking-wider text-gray-500">
                  {t.dbConnect.urlLabel}
                </span>
                <input
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                  placeholder="https://my-proxy.example.com/schema"
                  className="mt-0.5 w-full bg-gray-800 text-gray-100 text-sm rounded px-2 py-1.5 border border-gray-700 focus:outline-none focus:border-brand-500 font-mono"
                />
              </label>
              <div className="grid grid-cols-2 gap-3">
                <label className="block">
                  <span className="text-[10px] uppercase tracking-wider text-gray-500">
                    {t.dbConnect.dialectLabel}
                  </span>
                  <select
                    value={urlDialect}
                    onChange={(e) => setUrlDialect(e.target.value as Dialect)}
                    className="mt-0.5 w-full bg-gray-800 text-gray-200 text-xs rounded px-2 py-1.5 border border-gray-700 focus:outline-none focus:border-brand-500"
                  >
                    {DIALECTS.map((d) => (
                      <option key={d.value} value={d.value}>
                        {d.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="block">
                  <span className="text-[10px] uppercase tracking-wider text-gray-500">
                    {t.dbConnect.authLabel}
                  </span>
                  <input
                    value={authHeader}
                    onChange={(e) => setAuthHeader(e.target.value)}
                    placeholder="Bearer <token>"
                    className="mt-0.5 w-full bg-gray-800 text-gray-400 text-xs rounded px-2 py-1.5 border border-gray-700 focus:outline-none focus:border-brand-500 font-mono"
                  />
                </label>
              </div>
              {fetchError && <p className="text-xs text-red-400 font-mono">{fetchError}</p>}
              <div className="flex items-center gap-2 pt-1">
                <button
                  type="button"
                  onClick={() => void handleFetch()}
                  disabled={fetching || !url.trim()}
                  className="px-3 py-1.5 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600 disabled:opacity-40 text-white transition-colors"
                >
                  {fetching ? t.dbConnect.fetching : t.dbConnect.fetchButton}
                </button>
                <button
                  type="button"
                  onClick={onClose}
                  className="px-3 py-1.5 text-xs rounded bg-gray-800 hover:bg-gray-700 text-gray-300 border border-gray-700"
                >
                  {t.dbConnect.cancel}
                </button>
              </div>
              <p className="text-[10px] text-gray-600">{t.dbConnect.proxyNote}</p>
            </>
          ) : (
            <IntrospectQueries onClose={onClose} />
          )}
        </div>
      </div>
    </div>
  );
}
