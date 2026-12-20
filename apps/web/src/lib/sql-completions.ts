/**
 * Schema-aware completions for the SQL Monaco editor.
 *
 * Registers ONE `monaco.languages.registerCompletionItemProvider` for the
 * `sql` language id (the built-in Monarch language shipped with
 * `monaco-editor`, used by `<SqlEditor>` — see `SqlEditor.tsx`'s
 * `language="sql"`). This module is a thin adapter over the pure,
 * unit-tested decision logic in `sql-completion-logic.ts` — it only deals
 * with translating Monaco's model/position into that logic's plain inputs
 * and translating the plain `CompletionCandidate[]` result back into
 * Monaco's `CompletionItem[]`. See that module's tests for the actual
 * behaviour coverage (dot-context resolution, alias scanning, keyword
 * list).
 *
 * The schema is read lazily from `useSchemaStore.getState().schema` inside
 * `provideCompletionItems` on every keystroke — we deliberately never
 * `subscribe()` to the store here, since a Monaco completion provider is
 * registered once for the lifetime of the app and must always see the
 * *current* schema, not the one at registration time.
 */
import * as monaco from "monaco-editor";
import { useSchemaStore } from "../stores/use-schema-store";
import { type CompletionCandidate, getCompletionCandidates } from "./sql-completion-logic";

const KIND_MAP: Record<CompletionCandidate["kind"], monaco.languages.CompletionItemKind> = {
  keyword: monaco.languages.CompletionItemKind.Keyword,
  table: monaco.languages.CompletionItemKind.Class,
  column: monaco.languages.CompletionItemKind.Field,
};

/** Language ids this module has already registered a provider for. */
const registeredLanguages = new Set<string>();

/**
 * Registers the schema-aware completion provider for `languageId` (default:
 * `"sql"`, the language `<SqlEditor>` uses). Safe to call multiple times —
 * guarded so HMR re-imports of this module don't stack duplicate providers,
 * which would otherwise show every suggestion twice in the widget.
 *
 * Trigger characters: `.` (for `table.column`/`alias.column`) plus Monaco's
 * default word-based quick-suggestions triggering for everything else.
 */
export function registerSqlCompletions(languageId = "sql"): void {
  if (registeredLanguages.has(languageId)) return;
  registeredLanguages.add(languageId);

  monaco.languages.registerCompletionItemProvider(languageId, {
    triggerCharacters: ["."],
    provideCompletionItems(model, position) {
      const schema = useSchemaStore.getState().schema;
      const textUntilPosition = model.getValueInRange({
        startLineNumber: 1,
        startColumn: 1,
        endLineNumber: position.lineNumber,
        endColumn: position.column,
      });
      const wordInfo = model.getWordUntilPosition(position);
      const range = new monaco.Range(
        position.lineNumber,
        wordInfo.startColumn,
        position.lineNumber,
        wordInfo.endColumn,
      );

      const candidates = getCompletionCandidates(schema, textUntilPosition, wordInfo.word);
      return {
        suggestions: candidates.map((c) => ({
          label: c.label,
          kind: KIND_MAP[c.kind],
          detail: c.detail,
          insertText: c.insertText,
          sortText: c.sortText,
          range,
        })),
      };
    },
  });
}
