import type { DeclaredReferences } from "@db-tabula/shared-types";
import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { getCoreWorker } from "../lib/worker-client";
import { DIFF_DIALECTS, type DiffDialect, useSchemaStore } from "../stores/use-schema-store";

const isDiffDialect = (d: string): d is DiffDialect => DIFF_DIALECTS.some((x) => x.value === d);

/**
 * The step after accepting relation candidates: a migration that turns the
 * schema's unenforced references into real foreign-key constraints. The DDL
 * comes from the core's `analyze::declare` — the same the CLI's
 * `relations --emit-migration` and the desktop Relations tool write.
 */
export function DeclareReferences() {
  const schema = useSchemaStore((s) => s.schema);
  const inputDialect = useSchemaStore((s) => s.dialect);
  const diffDialect = useSchemaStore((s) => s.diffDialect);
  const t = useT().declareRefs;
  const [target, setTarget] = useState<DiffDialect>(
    isDiffDialect(inputDialect) ? inputDialect : diffDialect,
  );
  const [result, setResult] = useState<DeclaredReferences | null>(null);
  const [shown, setShown] = useState(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!schema) return;
    let live = true;
    setCopied(false);
    getCoreWorker()
      .declareReferences(schema, target)
      .then((r) => live && setResult(r))
      .catch((e) => console.error("declaring references failed", e));
    return () => {
      live = false;
    };
  }, [schema, target]);

  if (!schema || !result || result.references.length === 0) return null;

  const copy = async () => {
    if (!result.sql) return;
    await navigator.clipboard?.writeText(result.sql).catch(() => undefined);
    setCopied(true);
  };

  return (
    <section data-testid="declare-references" className="border-t border-gray-800 px-3 py-3">
      <h3 className="text-xs font-medium text-gray-300">{t.title}</h3>
      <p className="mt-0.5 text-[11px] text-gray-500">{t.intro(result.references.length)}</p>
      <div className="mt-2 flex items-center gap-2">
        <label className="flex items-center gap-1 text-[11px] text-gray-400">
          {t.dialect}
          <select
            data-testid="declare-dialect"
            value={target}
            onChange={(e) => setTarget(e.target.value as DiffDialect)}
            className="rounded border border-gray-700 bg-gray-800 px-1.5 py-0.5 text-[11px] text-gray-200"
          >
            {DIFF_DIALECTS.map((d) => (
              <option key={d.value} value={d.value}>
                {d.label}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          data-testid="declare-generate"
          onClick={() => setShown(true)}
          className="rounded border border-gray-700 bg-gray-800 px-2 py-0.5 text-[11px] text-gray-200 hover:bg-gray-700"
        >
          {t.generate}
        </button>
        {shown && result.sql && (
          <button
            type="button"
            data-testid="declare-copy"
            onClick={() => void copy()}
            className="rounded border border-gray-700 bg-gray-800 px-2 py-0.5 text-[11px] text-gray-200 hover:bg-gray-700"
          >
            {copied ? t.copied : t.copy}
          </button>
        )}
      </div>
      {shown &&
        (result.sql ? (
          <pre
            data-testid="declare-sql"
            className="mt-2 overflow-x-auto rounded bg-gray-950 p-2 font-mono text-[11px] text-gray-300"
          >
            {result.sql.trim()}
          </pre>
        ) : (
          <p data-testid="declare-sqlite" className="mt-2 text-[11px] text-amber-400">
            {t.sqlite}
          </p>
        ))}
    </section>
  );
}
