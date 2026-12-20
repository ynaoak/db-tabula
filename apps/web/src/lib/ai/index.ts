/**
 * AI assistant — public entry point.
 *
 * Resolves the active {@link AiProvider} from settings and exposes the two
 * high-level features the UI calls: natural-language → DDL generation and
 * schema review. Feature code never touches a provider directly; it goes
 * through {@link getProvider}, so adding a backend is a registry change only.
 */
import type { AiFinding, Dialect, LintFinding, Schema } from "@db-tabula/shared-types";
import { getCoreWorker } from "../worker-client";
import { setGenerationChunk } from "./browser-llm";
import { createBrowserProvider } from "./providers/browser";
import { createClaudeProvider } from "./providers/claude";
import { createLocalProvider } from "./providers/local";
import { type StructuredReview, runStructuredReview } from "./review-structured";
import {
  AiError,
  type AiMessage,
  type AiProvider,
  type AiProviderKind,
  type AiSettings,
} from "./types";

export * from "./types";
export { normalizeAiSettings } from "./settings";
export type { StructuredReview } from "./review-structured";

/** Build the provider for the configured kind. */
export function getProvider(settings: AiSettings): AiProvider {
  switch (settings.provider) {
    case "claude":
      return createClaudeProvider(settings);
    case "local":
      return createLocalProvider(settings);
    case "browser":
      return createBrowserProvider(settings);
    default:
      throw new AiError(`Unknown AI provider: ${settings.provider as string}`);
  }
}

/** Provider kinds that ship today, for the settings dropdown. */
export const AI_PROVIDER_KINDS: AiProviderKind[] = ["claude", "local", "browser"];

const DIALECT_LABEL: Record<string, string> = {
  postgres: "PostgreSQL",
  mysql: "MySQL",
  sqlite: "SQLite",
  mssql: "SQL Server",
  dbml: "DBML",
  tabula: "Tabula DSL",
};

/**
 * Generate DDL/schema text for `dialect` from a natural-language description.
 * Returns code only (the system prompt forbids prose/fences), ready to drop
 * into the editor.
 */
export async function generateDdl(
  settings: AiSettings,
  description: string,
  dialect: Dialect,
  signal?: AbortSignal,
): Promise<string> {
  const label = DIALECT_LABEL[dialect] ?? dialect;
  const system = `You are a database schema expert for db-tabula. Convert the user's request into ${label} DDL. Output ONLY the schema code — no explanations, no markdown fences, no commentary. Use sensible primary keys, foreign keys, indexes on foreign-key columns, NOT NULL where appropriate, and snake_case names. Prefer standard ${label} types.`;
  const raw = await getProvider(settings).complete({
    system,
    messages: [{ role: "user", content: description }],
    maxTokens: 4096,
    signal,
  });
  return stripCodeFences(raw);
}

/**
 * Ask the model to review a schema and (optionally) the deterministic lint
 * findings, returning natural-language improvement suggestions in Markdown.
 */
export async function reviewSchema(
  settings: AiSettings,
  schema: Schema,
  findings: LintFinding[],
  signal?: AbortSignal,
): Promise<string> {
  const system =
    "You are a senior database reviewer. Given a schema (as JSON IR) and the findings from a " +
    "deterministic lint pass, give concise, actionable design feedback in Markdown: naming, " +
    "normalization, indexing, data types, and relationships. Reference tables/columns by name. " +
    "Do not repeat the lint findings verbatim — build on them and add what a rule engine can't " +
    "catch. Keep it focused; use short bullet points grouped by table.";
  const findingsText =
    findings.length > 0
      ? findings.map((f) => `- [${f.severity}] ${f.rule}: ${f.message}`).join("\n")
      : "(no rule violations)";
  const user = `Lint findings:\n${findingsText}\n\nSchema IR:\n${JSON.stringify({ tables: schema.tables, enums: schema.enums }, null, 2)}`;
  return getProvider(settings).complete({
    system,
    messages: [{ role: "user", content: user }],
    maxTokens: 2048,
    signal,
  });
}

/**
 * Structured schema review: the core builds a compact digest per chunk, the
 * model answers in JSON, and the core validates and merges the answers. Meant
 * for small models (the in-browser provider); `locale` is the language of the
 * findings' text.
 */
export async function reviewSchemaStructured(
  settings: AiSettings,
  schema: Schema,
  findings: LintFinding[],
  locale: "en" | "ja",
  signal?: AbortSignal,
): Promise<{ findings: AiFinding[]; raw: string; rawFallback: boolean }> {
  try {
    const result: StructuredReview = await runStructuredReview(
      getCoreWorker(),
      getProvider(settings),
      schema,
      findings,
      locale,
      signal,
      (index, total) => setGenerationChunk({ index, total }),
    );
    return result;
  } finally {
    setGenerationChunk(undefined);
  }
}

/**
 * Answer a free-form question about the current schema. The schema IR is given
 * as system context; `history` is the running conversation (user/assistant
 * turns). Returns the assistant's reply as Markdown.
 */
export async function chatWithSchema(
  settings: AiSettings,
  history: AiMessage[],
  schema: Schema | null,
  dialect: Dialect,
  signal?: AbortSignal,
): Promise<string> {
  const label = DIALECT_LABEL[dialect] ?? dialect;
  const schemaContext = schema
    ? `Current schema (${label} IR):\n${JSON.stringify({ tables: schema.tables, enums: schema.enums })}`
    : "No schema is loaded yet.";
  const system = `You are a database design assistant inside db-tabula, answering questions about the user's schema. Be concise and concrete; reference tables and columns by name. When asked for SQL, give ${label} syntax. ${schemaContext}`;
  return getProvider(settings).complete({
    system,
    messages: history,
    maxTokens: 2048,
    signal,
  });
}

/** Strip a leading/trailing ``` fence the model may add despite instructions. */
function stripCodeFences(text: string): string {
  const trimmed = text.trim();
  const fence = /^```[a-zA-Z]*\n([\s\S]*?)\n```$/;
  const m = trimmed.match(fence);
  return (m ? m[1] : trimmed).trim();
}
