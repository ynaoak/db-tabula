import { describe, expect, it } from "vitest";
import { normalizeAiSettings } from "./settings";
import { BROWSER_MODEL_PRESETS, DEFAULT_AI_SETTINGS, LOCAL_MODEL_PRESETS } from "./types";

describe("normalizeAiSettings", () => {
  it("returns defaults when nothing was saved", () => {
    expect(normalizeAiSettings(null)).toEqual(DEFAULT_AI_SETTINGS);
  });

  it("replaces retired browser model ids with the default", () => {
    for (const id of ["onnx-community/Qwen3.5-2B-ONNX", "onnx-community/Qwen3.5-0.8B-ONNX", ""]) {
      const out = normalizeAiSettings({ provider: "browser", browserModel: id });
      expect(out.browserModel).toBe(DEFAULT_AI_SETTINGS.browserModel);
      expect(out.provider).toBe("browser");
    }
  });

  it("keeps a valid preset and other saved fields", () => {
    const gemma = BROWSER_MODEL_PRESETS[1].id;
    const out = normalizeAiSettings({
      browserModel: gemma,
      localModel: "my-model",
      claudeApiKey: "k",
    });
    expect(out.browserModel).toBe(gemma);
    expect(out.localModel).toBe("my-model");
    expect(out.claudeApiKey).toBe("k");
  });
});

describe("presets", () => {
  it("defaults point at presets", () => {
    expect(BROWSER_MODEL_PRESETS.map((p) => p.family)).toEqual(["qwen3_5", "gemma4"]);
    expect(DEFAULT_AI_SETTINGS.browserModel).toBe(BROWSER_MODEL_PRESETS[0].id);
    expect(DEFAULT_AI_SETTINGS.localModel).toBe("qwen3.5:9b");
    expect(LOCAL_MODEL_PRESETS.map((p) => p.id)).toContain(DEFAULT_AI_SETTINGS.localModel);
  });
});
