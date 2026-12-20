import type { LintFinding, Severity } from "@db-tabula/shared-types";
import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { DeclareReferences } from "./DeclareReferences";
import { RelationCandidates } from "./RelationCandidates";
import { RuleSettings } from "./RuleSettings";

const SEVERITY_STYLES: Record<Severity, { dot: string; text: string; row: string }> = {
  error: { dot: "bg-red-500", text: "text-red-400", row: "bg-red-950/20" },
  warning: { dot: "bg-amber-500", text: "text-amber-400", row: "" },
  info: { dot: "bg-sky-500", text: "text-sky-400", row: "" },
};

function countBy(findings: LintFinding[], severity: Severity): number {
  return findings.filter((f) => f.severity === severity).length;
}

function location(f: LintFinding): string | null {
  if (f.table && f.column) return `${f.table}.${f.column}`;
  if (f.table) return f.table;
  return null;
}

/**
 * Schema review panel: runs the configurable design-rule engine against the
 * current schema and lists findings (errors first), with a settings drawer for
 * turning rules on/off and tuning their options.
 */
export function ReviewPanel() {
  const schema = useSchemaStore((s) => s.schema);
  const findings = useSchemaStore((s) => s.lintFindings);
  const lintConfig = useSchemaStore((s) => s.lintConfig);
  const initLint = useSchemaStore((s) => s.initLint);
  const runLint = useSchemaStore((s) => s.runLint);
  const t = useT();
  const [showSettings, setShowSettings] = useState(false);

  // Lazily initialise the rule catalog + config the first time this panel is
  // used, then keep findings fresh as the schema changes. `schema` is not read
  // in the body — it is the trigger: a new schema must re-run the lint pass.
  // biome-ignore lint/correctness/useExhaustiveDependencies: schema is the trigger.
  useEffect(() => {
    if (!lintConfig) void initLint();
    else void runLint();
  }, [schema, lintConfig, initLint, runLint]);

  const errors = findings ? countBy(findings, "error") : 0;
  const warnings = findings ? countBy(findings, "warning") : 0;
  const infos = findings ? countBy(findings, "info") : 0;

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center gap-3 px-3 py-2 border-b border-gray-800 bg-gray-900">
        <span className="text-xs font-medium text-gray-400 uppercase tracking-wider">
          {t.reviewPanel.title}
        </span>
        {findings && findings.length > 0 && (
          <div className="flex items-center gap-3 text-xs font-mono">
            <span className="text-red-400">{t.reviewPanel.errors(errors)}</span>
            <span className="text-amber-400">{t.reviewPanel.warnings(warnings)}</span>
            <span className="text-sky-400">{t.reviewPanel.infos(infos)}</span>
          </div>
        )}
        <button
          type="button"
          data-testid="review-settings-toggle"
          onClick={() => setShowSettings((v) => !v)}
          className={`ml-auto text-xs px-2 py-1 rounded font-medium transition-colors ${
            showSettings ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
          }`}
        >
          {t.reviewPanel.rules}
        </button>
      </div>

      <div className="flex-1 overflow-auto">
        {showSettings ? (
          <RuleSettings />
        ) : !schema ? (
          <div className="flex items-center justify-center h-full text-gray-600 text-sm">
            {t.reviewPanel.parseFirst}
          </div>
        ) : !findings ? (
          <div className="flex items-center justify-center py-8 text-gray-600 text-sm">
            {t.reviewPanel.running}
          </div>
        ) : findings.length === 0 ? (
          <div className="flex items-center justify-center py-8 text-emerald-500 text-sm">
            {t.reviewPanel.clean}
          </div>
        ) : (
          <ul data-testid="review-findings" className="divide-y divide-gray-800/60">
            {findings.map((f) => {
              const style = SEVERITY_STYLES[f.severity];
              const loc = location(f);
              return (
                <li
                  key={`${f.rule}|${loc ?? ""}|${f.message}`}
                  data-testid="review-finding"
                  data-severity={f.severity}
                  className={`flex gap-2 px-3 py-2 text-xs ${style.row}`}
                >
                  <span className={`mt-1 h-2 w-2 shrink-0 rounded-full ${style.dot}`} aria-hidden />
                  <div className="min-w-0">
                    <div className="text-gray-200">{f.message}</div>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[10px]">
                      <span className={`font-mono uppercase tracking-wider ${style.text}`}>
                        {f.rule}
                      </span>
                      {loc && <span className="font-mono text-gray-500">{loc}</span>}
                    </div>
                    {f.hint && <div className="mt-0.5 text-[11px] text-gray-500">💡 {f.hint}</div>}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
        {!showSettings && <RelationCandidates />}
        {!showSettings && <DeclareReferences />}
      </div>
    </div>
  );
}
