import type {
  LintRuleConfig,
  LintRuleMeta,
  LintRuleOption,
  Severity,
} from "@db-tabula/shared-types";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";

const SEVERITIES: Severity[] = ["error", "warning", "info"];

/** The effective per-rule config: the saved entry, or the rule's defaults. */
function effective(meta: LintRuleMeta, saved?: LintRuleConfig): LintRuleConfig {
  return {
    enabled: saved?.enabled ?? meta.defaultEnabled,
    severity: saved?.severity ?? meta.defaultSeverity,
    options: saved?.options ?? defaultOptions(meta),
  };
}

function defaultOptions(meta: LintRuleMeta): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const o of meta.optionsSchema ?? []) out[o.name] = o.default;
  return out;
}

/**
 * Settings drawer for the design-rule engine: enable/disable each rule, pick a
 * severity, and tune rule-specific options. Edits persist and re-run the review
 * immediately via the store.
 */
export function RuleSettings() {
  const ruleCatalog = useSchemaStore((s) => s.ruleCatalog);
  const lintConfig = useSchemaStore((s) => s.lintConfig);
  const setRuleEnabled = useSchemaStore((s) => s.setRuleEnabled);
  const setRuleSeverity = useSchemaStore((s) => s.setRuleSeverity);
  const setRuleOption = useSchemaStore((s) => s.setRuleOption);
  const resetLintConfig = useSchemaStore((s) => s.resetLintConfig);
  const t = useT();

  return (
    <div className="p-3">
      <div className="flex items-center justify-between mb-3">
        <p className="text-[11px] text-gray-500">{t.reviewPanel.rulesIntro}</p>
        <button
          type="button"
          onClick={() => void resetLintConfig()}
          className="text-xs text-gray-500 hover:text-gray-300 transition-colors shrink-0"
        >
          {t.reviewPanel.reset}
        </button>
      </div>

      <ul className="space-y-2" data-testid="rule-list">
        {ruleCatalog.map((meta) => {
          const cfg = effective(meta, lintConfig?.rules[meta.id]);
          return (
            <li
              key={meta.id}
              className="rounded border border-gray-800 bg-gray-900/50 p-2.5"
              data-testid="rule-row"
              data-rule={meta.id}
            >
              <div className="flex items-start gap-2">
                <input
                  type="checkbox"
                  checked={cfg.enabled}
                  onChange={(e) => void setRuleEnabled(meta.id, e.target.checked)}
                  className="mt-0.5 accent-brand-500"
                  data-testid="rule-enabled"
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="text-xs font-medium text-gray-200">{meta.title}</span>
                    <span className="font-mono text-[10px] text-gray-600">{meta.id}</span>
                  </div>
                  <p className="mt-0.5 text-[11px] text-gray-500">{meta.description}</p>

                  <div className="mt-1.5 flex flex-wrap items-center gap-2">
                    {/* Severity */}
                    <select
                      value={cfg.severity}
                      onChange={(e) => void setRuleSeverity(meta.id, e.target.value as Severity)}
                      disabled={!cfg.enabled}
                      className="bg-gray-800 text-gray-200 text-[11px] rounded px-1.5 py-0.5
                                 border border-gray-700 focus:outline-none focus:border-brand-500
                                 disabled:opacity-40 cursor-pointer"
                      data-testid="rule-severity"
                    >
                      {SEVERITIES.map((sev) => (
                        <option key={sev} value={sev}>
                          {t.reviewPanel.severity[sev]}
                        </option>
                      ))}
                    </select>

                    {/* Rule-specific options */}
                    {(meta.optionsSchema ?? []).map((opt) => (
                      <OptionInput
                        key={opt.name}
                        opt={opt}
                        value={cfg.options?.[opt.name]}
                        disabled={!cfg.enabled}
                        onChange={(v) => void setRuleOption(meta.id, opt.name, v)}
                      />
                    ))}
                  </div>
                </div>
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function OptionInput({
  opt,
  value,
  disabled,
  onChange,
}: {
  opt: LintRuleOption;
  value: unknown;
  disabled: boolean;
  onChange: (value: unknown) => void;
}) {
  if (opt.type === "enum") {
    return (
      <select
        value={String(value ?? opt.default)}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
        className="bg-gray-800 text-gray-200 text-[11px] rounded px-1.5 py-0.5
                   border border-gray-700 focus:outline-none focus:border-brand-500
                   disabled:opacity-40 cursor-pointer"
        data-testid="rule-option-enum"
        title={opt.name}
      >
        {(opt.choices ?? []).map((c) => (
          <option key={c} value={c}>
            {c}
          </option>
        ))}
      </select>
    );
  }

  // stringList — comma-separated text.
  const list = Array.isArray(value) ? (value as unknown[]).map(String) : [];
  return (
    <input
      type="text"
      value={list.join(", ")}
      onChange={(e) =>
        onChange(
          e.target.value
            .split(",")
            .map((s) => s.trim())
            .filter(Boolean),
        )
      }
      disabled={disabled}
      placeholder={opt.name}
      title={opt.name}
      spellCheck={false}
      className="bg-gray-800 text-gray-200 text-[11px] font-mono rounded px-1.5 py-0.5 min-w-[10rem]
                 border border-gray-700 focus:outline-none focus:border-brand-500
                 disabled:opacity-40"
      data-testid="rule-option-list"
    />
  );
}
