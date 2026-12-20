import { useEffect, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n";
import {
  browserModelState,
  isWebGpuAvailable,
  loadBrowserModel,
  subscribeBrowserModel,
} from "../lib/ai/browser-llm";
import { progressFraction } from "../lib/ai/browser-llm-utils";
import { BROWSER_MODEL_PRESETS } from "../lib/ai/types";

const MB = 1024 * 1024;

/**
 * Settings section for the in-browser (WebGPU) model: preset picker, WebGPU
 * status and the explicit download button — clicking it is the user's consent
 * to fetch the weights; nothing downloads before that.
 */
export function BrowserModelSettings({
  modelId,
  onModelChange,
}: {
  modelId: string;
  onModelChange: (id: string) => void;
}) {
  const t = useT();
  const state = useSyncExternalStore(subscribeBrowserModel, browserModelState);
  const [gpu, setGpu] = useState<boolean | null>(null);

  useEffect(() => {
    let alive = true;
    void isWebGpuAvailable().then((ok) => alive && setGpu(ok));
    return () => {
      alive = false;
    };
  }, []);

  const preset = BROWSER_MODEL_PRESETS.find((p) => p.id === modelId);
  const loading = state.status === "loading";
  const ready = state.status === "ready" && state.modelId === modelId;
  const failed = state.status === "error" && state.modelId === modelId;
  const pct = state.progress ? Math.round(progressFraction(state.progress) * 100) : 0;

  return (
    <div className="space-y-3" data-testid="ai-browser-settings">
      <label className="block">
        <span className="text-[11px] text-gray-400 uppercase tracking-wider">
          {t.aiPanel.browserModel}
        </span>
        <select
          data-testid="ai-browser-model"
          value={modelId}
          disabled={loading}
          onChange={(e) => onModelChange(e.target.value)}
          className="mt-1 w-full bg-gray-800 text-gray-200 text-xs rounded px-2 py-1
                     border border-gray-700 focus:outline-none focus:border-brand-500 cursor-pointer
                     disabled:opacity-50"
        >
          {BROWSER_MODEL_PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
        </select>
      </label>

      <p
        data-testid="ai-browser-gpu"
        className={`text-[11px] ${gpu === false ? "text-red-400" : "text-gray-500"}`}
      >
        {gpu === null
          ? t.aiPanel.browserChecking
          : gpu
            ? t.aiPanel.browserWebGpuOk
            : t.aiPanel.browserNoWebGpu}
      </p>

      {preset && (
        <p className="text-[11px] text-gray-500">
          {t.aiPanel.browserSize(preset.approxDownloadMB)}
        </p>
      )}

      {ready ? (
        <p
          data-testid="ai-browser-ready"
          className="flex items-center gap-1 text-[11px] text-brand-500"
        >
          <svg viewBox="0 -960 960 960" className="w-4 h-4 fill-current" aria-hidden="true">
            <path d="M382-240 154-468l57-57 171 171 367-367 57 57-424 424Z" />
          </svg>
          {t.aiPanel.browserReady}
        </p>
      ) : (
        <button
          type="button"
          data-testid="ai-browser-download"
          disabled={!gpu || loading}
          onClick={() => void loadBrowserModel(modelId).catch(() => undefined)}
          className="w-full text-xs rounded px-2 py-1.5 bg-brand-500 text-white
                     hover:opacity-90 transition-opacity disabled:opacity-40 disabled:cursor-not-allowed"
        >
          {loading
            ? t.aiPanel.browserDownloading
            : failed
              ? t.aiPanel.browserReload
              : t.aiPanel.browserDownload}
        </button>
      )}

      {loading && (
        <div data-testid="ai-browser-progress" className="space-y-1">
          <div className="h-1.5 w-full rounded bg-gray-800 overflow-hidden">
            <div className="h-full bg-brand-500 transition-[width]" style={{ width: `${pct}%` }} />
          </div>
          <p className="text-[10px] text-gray-500 font-mono">
            {pct}%
            {state.progress &&
              ` · ${Math.round(state.progress.loadedBytes / MB)} / ${Math.round(state.progress.totalBytes / MB)} MB`}
          </p>
        </div>
      )}

      {failed && state.error && (
        <p data-testid="ai-browser-error" className="text-[11px] text-red-400 break-words">
          {t.aiPanel.browserError(state.error)}
        </p>
      )}

      <p className="text-[10px] text-gray-600">{t.aiPanel.browserPrivacy}</p>
    </div>
  );
}
