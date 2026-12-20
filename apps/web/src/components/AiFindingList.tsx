import type { AiCategory, AiFinding } from "@db-tabula/shared-types";
import { useT } from "../i18n";

const SEVERITY_STYLES = {
  warning: { dot: "bg-amber-500", text: "text-amber-400" },
  info: { dot: "bg-sky-500", text: "text-sky-400" },
} as const;

/** The category encoded in an `ai/<category>` rule id. */
export function categoryOf(f: AiFinding): AiCategory {
  return f.rule.slice(3) as AiCategory;
}

function location(f: AiFinding): string | null {
  if (f.table && f.column) return `${f.table}.${f.column}`;
  return f.table ?? null;
}

/** Plain-text form of the findings, for the clipboard. */
export function findingsToText(findings: AiFinding[]): string {
  return findings
    .map((f) => {
      const loc = location(f);
      const head = `[${f.severity}] ${f.rule}${loc ? ` ${loc}` : ""}: ${f.message}`;
      return f.hint ? `${head}\n  -> ${f.hint}` : head;
    })
    .join("\n");
}

/**
 * The structured AI review: one row per finding, styled like the rule-based
 * review list (severity dot, mono location, muted hint) plus a category badge.
 */
export function AiFindingList({ findings }: { findings: AiFinding[] }) {
  const t = useT();
  if (findings.length === 0) {
    return (
      <div
        data-testid="ai-findings-empty"
        className="flex items-center justify-center py-8 px-4 text-center text-emerald-500 text-sm"
      >
        {t.aiPanel.reviewEmpty}
      </div>
    );
  }
  return (
    <ul data-testid="ai-findings" className="divide-y divide-gray-800/60">
      {findings.map((f) => {
        const style = SEVERITY_STYLES[f.severity];
        const loc = location(f);
        const cat = categoryOf(f);
        return (
          <li
            key={`${f.rule}|${loc ?? ""}|${f.message}`}
            data-testid="ai-finding"
            data-severity={f.severity}
            data-category={cat}
            className="flex gap-2 px-3 py-2 text-xs"
          >
            <span className={`mt-1 h-2 w-2 shrink-0 rounded-full ${style.dot}`} aria-hidden />
            <div className="min-w-0">
              <div className="text-gray-200">{f.message}</div>
              <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[10px]">
                <span
                  className={`rounded border border-gray-700 px-1 font-mono uppercase tracking-wider ${style.text}`}
                >
                  {t.aiPanel.reviewCategories[cat]}
                </span>
                {loc && <span className="font-mono text-gray-500">{loc}</span>}
              </div>
              {f.hint && <div className="mt-0.5 text-[11px] text-gray-500">💡 {f.hint}</div>}
            </div>
          </li>
        );
      })}
    </ul>
  );
}
