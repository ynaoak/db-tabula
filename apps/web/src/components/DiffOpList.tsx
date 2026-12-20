import { useT } from "../i18n";
import { describeOp, isDestructive } from "../lib/diff-utils";
import { useSchemaStore } from "../stores/use-schema-store";

/**
 * The diff's result: each op with destructive ones flagged in red, then the
 * migration SQL — or why there is nothing to show yet.
 */
export function DiffOpList() {
  const diffResult = useSchemaStore((s) => s.diffResult);
  const migrationSql = useSchemaStore((s) => s.migrationSql);
  const t = useT();
  return (
    <div className="flex-1 overflow-auto">
      {!diffResult ? (
        <div className="flex items-center justify-center h-full text-gray-600 text-sm">
          {t.diffPanel.empty}
        </div>
      ) : diffResult.ops.length === 0 ? (
        <div className="flex items-center justify-center h-full text-emerald-500 text-sm">
          {t.diffPanel.identical}
        </div>
      ) : (
        <div>
          <ul data-testid="diff-ops" className="divide-y divide-gray-800/60">
            {diffResult.ops.map((op) => {
              const { verb, target } = describeOp(op);
              const danger = isDestructive(op);
              return (
                <li
                  // The op itself is the identity: a diff never contains
                  // two structurally identical ops.
                  key={JSON.stringify(op)}
                  data-testid="diff-op"
                  data-destructive={danger ? "true" : "false"}
                  className={`flex items-center gap-2 px-3 py-1.5 text-xs font-mono ${
                    danger ? "bg-red-950/30" : ""
                  }`}
                >
                  <span className={`font-semibold ${danger ? "text-red-400" : "text-brand-400"}`}>
                    {verb}
                  </span>
                  <span className="text-gray-300">{target}</span>
                  {danger && (
                    <span className="ml-auto text-[10px] text-red-500 uppercase tracking-wider">
                      {t.diffPanel.destructiveLabel}
                    </span>
                  )}
                </li>
              );
            })}
          </ul>
          {migrationSql && (
            <pre
              data-testid="migration-sql"
              className="p-4 text-xs font-mono text-gray-300 whitespace-pre-wrap leading-relaxed border-t border-gray-800"
            >
              {migrationSql}
            </pre>
          )}
        </div>
      )}
    </div>
  );
}
