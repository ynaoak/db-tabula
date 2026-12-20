import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../browser-llm", () => ({
  browserModelState: vi.fn(),
  generateInBrowser: vi.fn(),
  setGenerationChunk: vi.fn(),
}));

import { browserModelState, generateInBrowser } from "../browser-llm";
import { AI_PROVIDER_KINDS, getProvider } from "../index";
import { AiError, DEFAULT_AI_SETTINGS } from "../types";
import { createBrowserProvider } from "./browser";

const settings = { ...DEFAULT_AI_SETTINGS, provider: "browser" as const };
const idle = { status: "idle", modelId: null, progress: null, error: null } as const;
const ready = { ...idle, status: "ready", modelId: settings.browserModel } as const;

beforeEach(() => vi.resetAllMocks());

describe("browser provider", () => {
  it("is registered", () => {
    expect(AI_PROVIDER_KINDS).toContain("browser");
    expect(getProvider(settings).kind).toBe("browser");
  });

  it("isConfigured requires a model id", () => {
    const p = createBrowserProvider(settings);
    expect(p.isConfigured(settings)).toBe(true);
    expect(p.isConfigured({ ...settings, browserModel: "  " })).toBe(false);
  });

  it("throws AiError when the model is not loaded", async () => {
    vi.mocked(browserModelState).mockReturnValue({ ...idle });
    const p = createBrowserProvider(settings);
    await expect(p.complete({ system: "s", messages: [] })).rejects.toBeInstanceOf(AiError);
    expect(generateInBrowser).not.toHaveBeenCalled();
  });

  it("returns text and caps maxTokens when loaded", async () => {
    vi.mocked(browserModelState).mockReturnValue({ ...ready });
    vi.mocked(generateInBrowser).mockResolvedValue("  CREATE TABLE t (id int);  ");
    const p = createBrowserProvider(settings);
    const out = await p.complete({
      system: "sys",
      messages: [{ role: "user", content: "hi", id: "1" }],
      maxTokens: 4096,
    });
    expect(out).toBe("CREATE TABLE t (id int);");
    expect(generateInBrowser).toHaveBeenCalledWith(
      { system: "sys", messages: [{ role: "user", content: "hi" }], maxTokens: 1024 },
      undefined,
    );
  });

  it("rethrows AbortError untouched and wraps other failures", async () => {
    vi.mocked(browserModelState).mockReturnValue({ ...ready });
    const p = createBrowserProvider(settings);
    vi.mocked(generateInBrowser).mockRejectedValueOnce(new DOMException("x", "AbortError"));
    await expect(p.complete({ system: "s", messages: [] })).rejects.toMatchObject({
      name: "AbortError",
    });
    vi.mocked(generateInBrowser).mockRejectedValueOnce(new Error("gpu lost"));
    await expect(p.complete({ system: "s", messages: [] })).rejects.toBeInstanceOf(AiError);
  });
});
