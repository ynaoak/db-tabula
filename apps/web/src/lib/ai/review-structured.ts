/**
 * Structured (JSON) schema review.
 *
 * The Rust core builds the compact digest + prompts per chunk and validates the
 * model's answers; this module only sequences the model calls. Kept free of the
 * Worker import so it can be unit-tested with a fake core and provider.
 */
import type {
  AiFinding,
  AiReviewOptions,
  AiReviewParseResult,
  LintFinding,
  ReviewChunk,
  Schema,
} from "@db-tabula/shared-types";
import type { AiProvider } from "./types";

/** Output cap per chunk: a small model's findings JSON fits comfortably. */
export const REVIEW_CHUNK_MAX_TOKENS = 768;

/** Result of a structured review. */
export interface StructuredReview {
  findings: AiFinding[];
  /** The model's raw outputs, joined — shown when `rawFallback` is set. */
  raw: string;
  /** Nothing parseable came back; show `raw` instead of `findings`. */
  rawFallback: boolean;
}

/** The slice of the core worker this module needs. */
export interface ReviewCore {
  aiReviewChunks(
    schema: Schema,
    findings: LintFinding[],
    options: AiReviewOptions,
  ): Promise<ReviewChunk[]>;
  aiReviewParse(raw: string, schema: Schema, findings: LintFinding[]): Promise<AiReviewParseResult>;
  aiReviewMerge(results: AiReviewParseResult[]): Promise<AiReviewParseResult>;
}

function abortError(): DOMException {
  return new DOMException("The review was cancelled.", "AbortError");
}

/**
 * Run the review chunk by chunk (sequentially — the in-browser model is a
 * single GPU session), parse each answer, and merge. Honours `signal` between
 * chunks and passes it to the provider within one. `onChunk(index, total)`
 * (1-based) fires before each chunk's model call, for progress display.
 */
export async function runStructuredReview(
  core: ReviewCore,
  provider: AiProvider,
  schema: Schema,
  findings: LintFinding[],
  locale: "en" | "ja",
  signal?: AbortSignal,
  onChunk?: (index: number, total: number) => void,
): Promise<StructuredReview> {
  const chunks = await core.aiReviewChunks(schema, findings, { locale });
  const results: AiReviewParseResult[] = [];
  const raws: string[] = [];
  for (const [i, chunk] of chunks.entries()) {
    if (signal?.aborted) throw abortError();
    onChunk?.(i + 1, chunks.length);
    const raw = await provider.complete({
      system: chunk.system,
      messages: [{ role: "user", content: chunk.prompt }],
      maxTokens: REVIEW_CHUNK_MAX_TOKENS,
      signal,
    });
    raws.push(raw);
    results.push(await core.aiReviewParse(raw, schema, findings));
  }
  if (signal?.aborted) throw abortError();
  const merged = await core.aiReviewMerge(results);
  return { findings: merged.findings, raw: raws.join("\n\n"), rawFallback: merged.rawFallback };
}
