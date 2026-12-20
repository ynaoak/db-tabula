import type { AiFinding, AiReviewParseResult, ReviewChunk, Schema } from "@db-tabula/shared-types";
import { describe, expect, it, vi } from "vitest";
import { REVIEW_CHUNK_MAX_TOKENS, type ReviewCore, runStructuredReview } from "./review-structured";
import type { AiCompletionOptions, AiProvider } from "./types";

const SCHEMA = { name: "s", tables: [], enums: [], references: [], warnings: [] } as Schema;

function chunk(index: number): ReviewChunk {
  return { index, system: "SYS", prompt: `digest ${index}`, tables: [], estTokens: 1 };
}

function finding(table: string): AiFinding {
  return { rule: "ai/type", severity: "info", message: "m", table, source: "ai" };
}

function fakeCore(chunks: ReviewChunk[], parse: (raw: string) => AiReviewParseResult): ReviewCore {
  return {
    aiReviewChunks: vi.fn(async () => chunks),
    aiReviewParse: vi.fn(async (raw: string) => parse(raw)),
    aiReviewMerge: vi.fn(async (rs: AiReviewParseResult[]) => ({
      findings: rs.flatMap((r) => r.findings),
      dropped: 0,
      rawFallback: rs.length > 0 && rs.every((r) => r.rawFallback),
    })),
  };
}

function fakeProvider(answers: string[]): { provider: AiProvider; calls: AiCompletionOptions[] } {
  const calls: AiCompletionOptions[] = [];
  const provider: AiProvider = {
    kind: "browser",
    label: "fake",
    isConfigured: () => true,
    async complete(o) {
      calls.push(o);
      return answers[calls.length - 1] ?? "";
    },
  };
  return { provider, calls };
}

describe("runStructuredReview", () => {
  it("calls the provider once per chunk, sequentially, with the chunk's prompts", async () => {
    const core = fakeCore([chunk(0), chunk(1)], (raw) => ({
      findings: [finding(raw)],
      dropped: 0,
      rawFallback: false,
    }));
    const { provider, calls } = fakeProvider(["a", "b"]);
    const out = await runStructuredReview(core, provider, SCHEMA, [], "ja");
    expect(core.aiReviewChunks).toHaveBeenCalledWith(SCHEMA, [], { locale: "ja" });
    expect(calls.map((c) => c.messages[0].content)).toEqual(["digest 0", "digest 1"]);
    expect(calls.every((c) => c.system === "SYS" && c.maxTokens === REVIEW_CHUNK_MAX_TOKENS)).toBe(
      true,
    );
    expect(out.findings.map((f) => f.table)).toEqual(["a", "b"]);
    expect(out.raw).toBe("a\n\nb");
    expect(out.rawFallback).toBe(false);
  });

  it("announces each chunk (1-based) before its model call", async () => {
    const core = fakeCore([chunk(0), chunk(1)], () => ({
      findings: [],
      dropped: 0,
      rawFallback: false,
    }));
    const { provider, calls } = fakeProvider(["a", "b"]);
    const seen: Array<[number, number, number]> = [];
    await runStructuredReview(core, provider, SCHEMA, [], "en", undefined, (i, n) =>
      seen.push([i, n, calls.length]),
    );
    expect(seen).toEqual([
      [1, 2, 0],
      [2, 2, 1],
    ]);
  });

  it("reports rawFallback when no chunk parsed", async () => {
    const core = fakeCore([chunk(0)], () => ({ findings: [], dropped: 0, rawFallback: true }));
    const { provider } = fakeProvider(["free text"]);
    const out = await runStructuredReview(core, provider, SCHEMA, [], "en");
    expect(out).toEqual({ findings: [], raw: "free text", rawFallback: true });
  });

  it("stops between chunks when aborted", async () => {
    const controller = new AbortController();
    const core = fakeCore([chunk(0), chunk(1)], () => ({
      findings: [],
      dropped: 0,
      rawFallback: false,
    }));
    const { provider, calls } = fakeProvider(["x", "y"]);
    const complete = provider.complete.bind(provider);
    provider.complete = async (o) => {
      const r = await complete(o);
      controller.abort();
      return r;
    };
    await expect(
      runStructuredReview(core, provider, SCHEMA, [], "en", controller.signal),
    ).rejects.toMatchObject({ name: "AbortError" });
    expect(calls).toHaveLength(1);
    expect(core.aiReviewMerge).not.toHaveBeenCalled();
  });
});
