import { type AiSettings, BROWSER_MODEL_PRESETS, DEFAULT_AI_SETTINGS } from "./types";

/**
 * Merge persisted settings over the defaults and drop values that no longer
 * exist: a saved in-browser model id that is not one of the current presets
 * (e.g. the retired Qwen3.5 2B / 0.8B) falls back to the default model.
 */
export function normalizeAiSettings(saved: Partial<AiSettings> | null | undefined): AiSettings {
  const merged: AiSettings = { ...DEFAULT_AI_SETTINGS, ...(saved ?? {}) };
  if (!BROWSER_MODEL_PRESETS.some((p) => p.id === merged.browserModel)) {
    merged.browserModel = DEFAULT_AI_SETTINGS.browserModel;
  }
  return merged;
}
