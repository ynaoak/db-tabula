/**
 * DBML editor pane — a Monaco editor that stays in sync with the Schema IR.
 *
 * Direction 1 (schema → DBML):  when the schema changes (new parse from SQL
 *   editor or diagram edit), we re-emit DBML from the IR and update the editor.
 *
 * Direction 2 (DBML → schema):  user edits are debounced (400 ms), then parsed
 *   as `dbml` dialect and pushed back into the store exactly like the SQL editor
 *   does with `parse()`.  A change coming from direction 1 sets `lastEmitted`
 *   so it isn't round-tripped back unnecessarily.
 *
 * Race guard: direction 2's debounce + async round-trip means the schema can
 * update (and direction 1 fire) *while the user is still typing or the DBML
 * they already typed is still parsing*. `editingRef`/`editGenRef` track that
 * an edit is in flight so direction 1 skips overwriting the Monaco buffer
 * until the round-trip that included the latest keystroke has settled.
 */
import MonacoEditor from "@monaco-editor/react";
// Side-effect import: points @monaco-editor/react at the bundled Monaco
// (no CDN) — must run before the first <MonacoEditor> mounts.
import "../lib/monaco-setup";
import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { getCoreWorker } from "../lib/worker-client";
import { useSchemaStore } from "../stores/use-schema-store";
import { EditorLoading } from "./EditorLoading";

export function DbmlEditor() {
  const schema = useSchemaStore((s) => s.schema);
  const parse = useSchemaStore((s) => s.parse);
  const setInputSql = useSchemaStore((s) => s.setInputSql);
  const t = useT();

  const [dbml, setDbml] = useState<string>("");
  const [error, setError] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);

  // Track the last content we emitted so direction-2 edits can be distinguished
  // from direction-1 updates (avoids spurious re-parses).
  const lastEmitted = useRef<string>("");
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Race guard: while `true`, direction 1 must not overwrite the Monaco buffer
  // — the user's keystrokes are still being debounced and/or round-tripped
  // through direction 2. `editGenRef` disambiguates overlapping round-trips:
  // each real user edit bumps the generation, and a round-trip only clears
  // `editingRef` if no newer edit has superseded the one it was processing.
  const editingRef = useRef(false);
  const editGenRef = useRef(0);

  // Direction 1: when the schema IR changes, re-emit DBML.
  useEffect(() => {
    if (!schema) {
      setDbml("");
      return;
    }
    let cancelled = false;
    setSyncing(true);
    getCoreWorker()
      .emitSql(schema, "dbml")
      .then((text) => {
        if (cancelled) return;
        lastEmitted.current = text;
        setError(null);
        // Don't clobber the buffer while a user edit is still in flight (its
        // own round-trip will settle the buffer), and don't touch it at all
        // if there's nothing to change.
        if (editingRef.current) return;
        setDbml((prev) => (prev === text ? prev : text));
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(String(err));
      })
      .finally(() => {
        if (!cancelled) setSyncing(false);
      });
    return () => {
      cancelled = true;
    };
  }, [schema]);

  // Direction 2: debounced DBML → schema parse.
  const onDbmlChange = useCallback(
    (value: string | undefined) => {
      const text = value ?? "";
      setDbml(text);
      setError(null);

      // Suppress the parse if the content was emitted by direction 1.
      if (text === lastEmitted.current) return;

      // Mark the edit as in-flight so direction 1 skips overwriting the
      // buffer until this (or a newer) round-trip completes.
      editingRef.current = true;
      const gen = ++editGenRef.current;

      if (debounceRef.current) clearTimeout(debounceRef.current);
      debounceRef.current = setTimeout(async () => {
        if (!text.trim()) {
          if (editGenRef.current === gen) editingRef.current = false;
          return;
        }
        try {
          setSyncing(true);
          const worker = getCoreWorker();
          // Parse DBML → Schema, then re-emit as the current SQL dialect so the
          // SQL editor stays in sync (parse() reads inputSql, so we feed it DBML
          // and override the dialect temporarily via normalise_sql).
          const schema = await worker.parseSql(text, "dbml");
          // Re-emit as PostgreSQL DDL and place into the SQL editor's inputSql
          // so the user can see the round-trip result.  Using "postgres" as a
          // stable canonical target; the user's dialect selector is unchanged.
          const sql = await worker.emitSql(schema, "postgres");
          lastEmitted.current = text;
          setInputSql(sql);
          await parse();
          setError(null);
        } catch (err: unknown) {
          setError(err instanceof Error ? err.message : String(err));
        } finally {
          setSyncing(false);
          // Only release the guard if no newer edit has superseded this
          // round-trip — otherwise the newer edit's own round-trip owns it.
          if (editGenRef.current === gen) editingRef.current = false;
        }
      }, 400);
    },
    [parse, setInputSql],
  );

  return (
    <div data-testid="dbml-editor" className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center justify-between px-3 py-1.5 bg-gray-900 border-b border-gray-800">
        <span className="text-xs text-gray-500 font-mono uppercase tracking-wider">
          {t.dbmlEditor.title}
        </span>
        <span className="text-xs text-gray-600">
          {syncing ? t.dbmlEditor.syncing : t.dbmlEditor.hint}
        </span>
      </div>

      {error && (
        <div className="px-3 py-1.5 text-xs text-red-400 font-mono bg-red-950/20 border-b border-gray-800">
          {error}
        </div>
      )}

      {/* Monaco Editor */}
      <div className="flex-1 overflow-hidden">
        {!schema ? (
          <div className="flex items-center justify-center h-full text-gray-600 text-sm">
            {t.dbmlEditor.parseFirst}
          </div>
        ) : (
          <MonacoEditor
            height="100%"
            language="plaintext"
            theme="vs-dark"
            loading={<EditorLoading />}
            value={dbml}
            onChange={onDbmlChange}
            options={{
              fontSize: 13,
              fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
              fontLigatures: true,
              minimap: { enabled: false },
              scrollBeyondLastLine: false,
              padding: { top: 12, bottom: 12 },
              lineNumbers: "on",
              renderLineHighlight: "gutter",
              automaticLayout: true,
              wordWrap: "on",
              tabSize: 2,
            }}
          />
        )}
      </div>
    </div>
  );
}
