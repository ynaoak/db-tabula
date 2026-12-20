import { useT } from "../i18n";
import { AI_PROVIDER_KINDS, type AiProviderKind, LOCAL_MODEL_PRESETS } from "../lib/ai";
import { useSchemaStore } from "../stores/use-schema-store";
import { BrowserModelSettings } from "./BrowserModelSettings";

const PROVIDER_LABEL: Record<AiProviderKind, string> = {
  claude: "Claude API (key)",
  local: "Local model",
  browser: "In-browser model (WebGPU)",
};

/**
 * AI provider settings: pick a backend and fill in its credentials/endpoint.
 * Everything persists locally; the API key never leaves the browser except in
 * requests to the chosen provider.
 */
export function AiSettings() {
  const settings = useSchemaStore((s) => s.aiSettings);
  const update = useSchemaStore((s) => s.updateAiSettings);
  const t = useT();
  if (!settings) return null;

  return (
    <div className="p-3 space-y-3" data-testid="ai-settings">
      <p className="text-[11px] text-gray-500">{t.aiPanel.settingsIntro}</p>

      <label className="block">
        <span className="text-[11px] text-gray-400 uppercase tracking-wider">
          {t.aiPanel.provider}
        </span>
        <select
          data-testid="ai-provider"
          value={settings.provider}
          onChange={(e) => void update({ provider: e.target.value as AiProviderKind })}
          className="mt-1 w-full bg-gray-800 text-gray-200 text-xs rounded px-2 py-1
                     border border-gray-700 focus:outline-none focus:border-brand-500 cursor-pointer"
        >
          {AI_PROVIDER_KINDS.map((k) => (
            <option key={k} value={k}>
              {PROVIDER_LABEL[k]}
            </option>
          ))}
        </select>
      </label>

      {settings.provider === "claude" ? (
        <>
          <Field
            label={t.aiPanel.apiKey}
            type="password"
            placeholder="sk-ant-…"
            value={settings.claudeApiKey}
            onChange={(v) => void update({ claudeApiKey: v })}
            testId="ai-claude-key"
          />
          {settings.claudeApiKey && (
            <button
              type="button"
              data-testid="ai-claude-key-clear"
              onClick={() => void update({ claudeApiKey: "" })}
              title={t.aiPanel.clearKeyTitle}
              className="text-[11px] text-gray-500 hover:text-red-400 transition-colors -mt-2"
            >
              {t.aiPanel.clearKey}
            </button>
          )}
          <Field
            label={t.aiPanel.model}
            value={settings.claudeModel}
            onChange={(v) => void update({ claudeModel: v })}
            testId="ai-claude-model"
          />
          <p className="text-[10px] text-gray-600">{t.aiPanel.keyNote}</p>
        </>
      ) : settings.provider === "browser" ? (
        <BrowserModelSettings
          modelId={settings.browserModel}
          onModelChange={(id) => void update({ browserModel: id })}
        />
      ) : (
        <>
          <Field
            label={t.aiPanel.baseUrl}
            placeholder="http://localhost:11434/v1"
            value={settings.localBaseUrl}
            onChange={(v) => void update({ localBaseUrl: v })}
            testId="ai-local-url"
          />
          <Field
            label={t.aiPanel.model}
            value={settings.localModel}
            onChange={(v) => void update({ localModel: v })}
            testId="ai-local-model"
          />
          <div className="space-y-1" data-testid="ai-local-presets">
            <span className="text-[11px] text-gray-400 uppercase tracking-wider">
              {t.aiPanel.localPresetsLabel}
            </span>
            <div className="flex flex-wrap gap-1">
              {LOCAL_MODEL_PRESETS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  title={p.note}
                  data-testid={`ai-local-preset-${p.id}`}
                  aria-pressed={settings.localModel === p.id}
                  onClick={() => void update({ localModel: p.id })}
                  className={`text-[11px] font-mono rounded px-2 py-0.5 border transition-colors ${
                    settings.localModel === p.id
                      ? "border-brand-500 text-brand-500"
                      : "border-gray-700 text-gray-400 hover:text-gray-200"
                  }`}
                >
                  {p.id}
                </button>
              ))}
            </div>
            <p className="text-[10px] text-gray-500">
              {LOCAL_MODEL_PRESETS.find((p) => p.id === settings.localModel)?.note}
            </p>
          </div>
          <p className="text-[10px] text-gray-600 font-mono">
            {t.aiPanel.localPullHint(settings.localModel || LOCAL_MODEL_PRESETS[1].id)}
          </p>
          <p className="text-[10px] text-gray-600">{t.aiPanel.localNote}</p>
        </>
      )}
    </div>
  );
}

function Field({
  label,
  value,
  onChange,
  type = "text",
  placeholder,
  testId,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  type?: string;
  placeholder?: string;
  testId?: string;
}) {
  return (
    <label className="block">
      <span className="text-[11px] text-gray-400 uppercase tracking-wider">{label}</span>
      <input
        type={type}
        data-testid={testId}
        value={value}
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        onChange={(e) => onChange(e.target.value)}
        className="mt-1 w-full bg-gray-800 text-gray-200 text-xs font-mono rounded px-2 py-1
                   border border-gray-700 focus:outline-none focus:border-brand-500"
      />
    </label>
  );
}
