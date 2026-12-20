import type { RelationCandidate, RelationEvidence } from "@db-tabula/shared-types";
import { useEffect, useState } from "react";
import { useT } from "../i18n";
import type { Messages } from "../i18n/messages";
import { acceptInto, relationSnippet } from "../lib/relation-snippet";
import { getCoreWorker } from "../lib/worker-client";
import { useSchemaStore } from "../stores/use-schema-store";

const BADGE: Record<RelationCandidate["confidence"], string> = {
  high: "bg-emerald-900/60 text-emerald-300 border-emerald-700",
  medium: "bg-amber-900/50 text-amber-300 border-amber-700",
  low: "bg-gray-800 text-gray-400 border-gray-700",
};

function describe(e: RelationEvidence, m: Messages["relations"]["evidence"]): string {
  switch (e.kind) {
    case "namesTable":
      return m.namesTable(e.stem);
    case "namesTableWithRole":
      return m.namesTableWithRole(e.role, e.stem);
    case "namesTablePrefix":
      return m.namesTablePrefix(e.stem);
    case "matchesConvention":
      return m.matchesConvention(e.examples);
    case "breaksConvention":
      return m.breaksConvention(e.examples);
    case "ambiguous":
      return m.ambiguous(e.tables);
    case "valuesContained":
      return m.valuesContained(e.distinct);
    case "fewValues":
      return m.fewValues(e.distinct);
    default:
      return m[e.kind];
  }
}

const key = (c: RelationCandidate) => `${c.fromTable}.${c.fromColumn}->${c.toTable}.${c.toColumn}`;

/**
 * Relationships the schema implies but never declares, with a way to accept
 * each one into the source (see `lib/relation-snippet` for how it is written).
 * Candidates come from the core's `analyze::relate`, the same inference the
 * CLI's `relations` command runs.
 */
export function RelationCandidates() {
  const schema = useSchemaStore((s) => s.schema);
  const dialect = useSchemaStore((s) => s.dialect);
  const t = useT();
  const [candidates, setCandidates] = useState<RelationCandidate[] | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  useEffect(() => {
    if (!schema) return;
    let live = true;
    setCandidates(null);
    getCoreWorker()
      .inferRelations(schema)
      .then((found) => live && setCandidates(found))
      .catch((e) => console.error("relation inference failed", e));
    return () => {
      live = false;
    };
  }, [schema]);

  const copy = async (c: RelationCandidate) => {
    await navigator.clipboard?.writeText(relationSnippet(c, dialect).text).catch(() => undefined);
    setCopied(key(c));
  };

  const accept = async (c: RelationCandidate) => {
    const { inputSql, setInputSql, parse } = useSchemaStore.getState();
    const next = acceptInto(inputSql, c, dialect);
    if (next === null) {
      await copy(c);
      return;
    }
    setInputSql(next);
    await parse();
    // A safety net under the edit: if the source no longer parses, put it
    // back exactly as it was and offer the line to place by hand.
    if (useSchemaStore.getState().error) {
      setInputSql(inputSql);
      await parse();
      await copy(c);
    }
  };

  if (!schema) return null;
  return (
    <section data-testid="relation-candidates" className="border-t border-gray-800">
      <div className="px-3 pt-3 pb-1">
        <h3 className="text-xs font-medium text-gray-300">
          {t.relations.title}
          {candidates && candidates.length > 0 && (
            <span className="ml-2 font-mono text-gray-500">{candidates.length}</span>
          )}
        </h3>
        <p className="mt-0.5 text-[11px] text-gray-500">{t.relations.intro}</p>
      </div>
      {!candidates ? (
        <p className="px-3 py-2 text-xs text-gray-600">{t.relations.running}</p>
      ) : candidates.length === 0 ? (
        <p className="px-3 py-2 text-xs text-emerald-500">{t.relations.none}</p>
      ) : (
        <ul className="divide-y divide-gray-800/60">
          {candidates.map((c) => {
            const snippet = relationSnippet(c, dialect);
            return (
              <li key={key(c)} data-testid="relation-candidate" className="flex gap-2 px-3 py-2">
                <span
                  className={`mt-0.5 h-fit shrink-0 rounded border px-1.5 text-[10px] ${BADGE[c.confidence]}`}
                >
                  {t.relations.confidence[c.confidence]}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="font-mono text-xs text-gray-200">
                    {c.fromTable}.{c.fromColumn} → {c.toTable}.{c.toColumn}
                  </div>
                  <div className="mt-0.5 text-[11px] text-gray-500">
                    {c.evidence.map((e) => describe(e, t.relations.evidence)).join(" · ")}
                  </div>
                  <code className="mt-1 block truncate text-[10px] text-gray-600">
                    {snippet.text}
                  </code>
                </div>
                <button
                  type="button"
                  data-testid="relation-accept"
                  onClick={() => void accept(c)}
                  title={snippet.mode !== "copy" ? t.relations.addTitle : t.relations.copyTitle}
                  className="h-fit shrink-0 rounded border border-gray-700 bg-gray-800 px-2 py-0.5 text-[11px] text-gray-200 hover:bg-gray-700"
                >
                  {snippet.mode !== "copy"
                    ? t.relations.add
                    : copied === key(c)
                      ? t.relations.copied
                      : t.relations.copy}
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
