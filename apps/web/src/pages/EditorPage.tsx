import { useCallback, useEffect, useState } from "react";
import { AiPanel } from "../components/AiPanel";
import { DiffPanel } from "../components/DiffPanel";
import { ErDiagram } from "../components/ErDiagram";
import { ExportPanel } from "../components/ExportPanel";
import { Header } from "../components/Header";
import { PromptDialog } from "../components/PromptDialog";
import { ReviewPanel } from "../components/ReviewPanel";
import { SchemaViewer } from "../components/SchemaViewer";
import { SqlEditor } from "../components/SqlEditor";
import { SubjectAreaPanel } from "../components/SubjectAreaPanel";
import { useKeyboardShortcuts } from "../hooks/use-keyboard-shortcuts";
import { useT } from "../i18n";
import { ShareLinkError, readShareFromHash } from "../lib/share";
import { warmUpWorker } from "../lib/worker-client";
import { useSchemaStore } from "../stores/use-schema-store";
import { toast } from "../stores/use-toast-store";

type View = "diagram" | "list" | "diff" | "review" | "ai" | "areas";

/** The interactive ER / schema editor (the `/app` route). */
export default function EditorPage() {
  const parse = useSchemaStore((s) => s.parse);
  const dialect = useSchemaStore((s) => s.dialect);
  const inputSql = useSchemaStore((s) => s.inputSql);
  const restoreSession = useSchemaStore((s) => s.restoreSession);
  const persistSession = useSchemaStore((s) => s.persistSession);
  const refreshSnapshots = useSchemaStore((s) => s.refreshSnapshots);
  const loadSharedState = useSchemaStore((s) => s.loadSharedState);
  const saveSnapshotAs = useSchemaStore((s) => s.saveSnapshotAs);
  const t = useT();
  const [view, setView] = useState<View>("diagram");

  // On mount: warm the worker, list snapshots, then load a shared link if the
  // URL carries one (it wins over the saved session); otherwise restore + parse.
  // A share link is attacker-controlled input — `readShareFromHash` rejects
  // payloads that fail the decompression-size cap by throwing ShareLinkError,
  // which we surface as a toast instead of letting the load silently fail.
  // biome-ignore lint/correctness/useExhaustiveDependencies: run-once mount effect; deps are intentionally excluded
  useEffect(() => {
    warmUpWorker();
    refreshSnapshots();
    (async () => {
      try {
        const shared = await readShareFromHash(window.location.hash);
        if (shared) {
          // Drop the fragment so later edits/reloads use the session, not the link.
          history.replaceState(null, "", window.location.pathname + window.location.search);
          await loadSharedState(shared);
          return;
        }
      } catch (err) {
        toast.error(err instanceof ShareLinkError ? err.message : t.share.linkTooLarge);
      }
      await restoreSession();
      await parse();
    })();
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: inputSql/dialect are triggers, not closure deps
  useEffect(() => {
    const id = setTimeout(() => {
      persistSession();
    }, 600);
    return () => clearTimeout(id);
  }, [inputSql, dialect, persistSession]);

  const [showSavePrompt, setShowSavePrompt] = useState(false);

  const onSave = useCallback(() => setShowSavePrompt(true), []);

  const onConfirmSave = useCallback(
    (name: string) => {
      setShowSavePrompt(false);
      if (name.trim()) saveSnapshotAs(name.trim());
    },
    [saveSnapshotAs],
  );

  useKeyboardShortcuts({ onParse: parse, onSave });

  return (
    <div className="flex flex-col h-screen bg-gray-950 text-gray-100">
      <Header />

      {/* Two columns on a desktop, stacked on a phone.
          A hard 50/50 split gives each pane ~195px at 390px wide, which is too
          narrow to read SQL or a diagram in — the panes were technically on
          screen and practically unusable. Stacking gives each the full width
          and lets the page scroll between them; `min-h` stops flex from
          collapsing a pane to nothing. */}
      <div className="flex flex-1 flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
        {/* SQL editor */}
        <div className="flex min-h-[60vh] w-full flex-col overflow-hidden border-b border-gray-800 lg:min-h-0 lg:w-1/2 lg:border-b-0 lg:border-r">
          <SqlEditor />
        </div>

        {/* ER diagram / schema list (top) + Export (bottom) */}
        <div className="flex min-h-[60vh] w-full flex-col overflow-hidden lg:min-h-0 lg:w-1/2">
          {/* Scrolls rather than clips: at 390px the four tabs do not fit, and
              clipping them puts Review out of reach entirely. */}
          <div className="flex items-center gap-1 overflow-x-auto px-3 py-1.5 bg-gray-900 border-b border-gray-800">
            <button
              type="button"
              data-testid="view-diagram"
              onClick={() => setView("diagram")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "diagram" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.editor.erDiagram}
            </button>
            <button
              type="button"
              data-testid="view-list"
              onClick={() => setView("list")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "list" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.editor.list}
            </button>
            <button
              type="button"
              data-testid="view-diff"
              onClick={() => setView("diff")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "diff" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.editor.diff}
            </button>
            <button
              type="button"
              data-testid="view-review"
              onClick={() => setView("review")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "review" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.editor.review}
            </button>
            <button
              type="button"
              data-testid="view-ai"
              onClick={() => setView("ai")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "ai" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.editor.ai}
            </button>
            <button
              type="button"
              data-testid="view-areas"
              onClick={() => setView("areas")}
              className={`shrink-0 whitespace-nowrap text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                view === "areas" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
              }`}
            >
              {t.subjectArea.title}
            </button>
          </div>
          <div className="flex-1 overflow-hidden border-b border-gray-800">
            {/* Keep both mounted; toggle visibility so the WebGL canvas isn't
                torn down on every switch. */}
            <div className={view === "diagram" ? "h-full" : "hidden"}>
              <ErDiagram />
            </div>
            <div className={view === "list" ? "h-full overflow-hidden" : "hidden"}>
              <SchemaViewer />
            </div>
            <div className={view === "diff" ? "h-full overflow-hidden" : "hidden"}>
              <DiffPanel />
            </div>
            <div className={view === "review" ? "h-full overflow-hidden" : "hidden"}>
              <ReviewPanel />
            </div>
            <div className={view === "ai" ? "h-full overflow-hidden" : "hidden"}>
              <AiPanel />
            </div>
            <div className={view === "areas" ? "h-full overflow-hidden" : "hidden"}>
              <SubjectAreaPanel />
            </div>
          </div>
          <div className="h-64 flex flex-col overflow-hidden">
            <ExportPanel />
          </div>
        </div>
      </div>

      {/* Status bar */}
      <div className="flex items-center gap-4 px-4 py-1 bg-gray-900 border-t border-gray-800 text-xs text-gray-600 font-mono">
        <span>db-tabula</span>
        <span className="capitalize">{dialect}</span>
        <span className="text-gray-700 ml-auto text-[10px]">⌘↵ parse · ⌘S save</span>
        <span>{t.editor.core}</span>
      </div>

      {showSavePrompt && (
        <PromptDialog
          title={t.header.saveTitle}
          label={t.header.savePrompt}
          onConfirm={onConfirmSave}
          onCancel={() => setShowSavePrompt(false)}
        />
      )}
    </div>
  );
}
