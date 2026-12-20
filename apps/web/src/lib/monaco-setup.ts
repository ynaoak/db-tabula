/**
 * Bundled Monaco configuration — keeps the editor fully offline.
 *
 * `@monaco-editor/react` defaults to lazy-loading Monaco from the jsdelivr
 * CDN, which breaks the app's offline promise (the editor pane hangs on
 * "Loading…" without internet). Pointing the loader at the `monaco-editor`
 * package makes Vite bundle it with the app instead.
 *
 * This module must be imported (for its side effects) before any
 * `<Editor>` component mounts — both editor components import it.
 *
 * Workers: we only register plain-text and Monarch-highlighted languages
 * (SQL, DBML), which have no dedicated language workers — the core editor
 * worker is all Monaco needs here.
 */
import { loader } from "@monaco-editor/react";
import * as monaco from "monaco-editor";
// @ts-ignore — Vite injects the correct worker constructor type
import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import { registerSqlCompletions } from "./sql-completions";

self.MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

loader.config({ monaco });

/**
 * Monaco cancels its own in-flight work — word highlighting, hovers, link
 * detection — whenever the model changes underneath it, and signals that by
 * rejecting with an error named `Canceled`. Monaco treats that as benign, but
 * a cancelled promise nobody awaited still reaches the page as an unhandled
 * rejection: console noise for users, and an intermittent page error wherever
 * the app replaces the editor's text itself (accepting a relationship
 * candidate does). Exactly that error is silenced; anything else still
 * surfaces.
 */
export function isMonacoCancellation(reason: unknown): boolean {
  return reason instanceof Error && reason.name === "Canceled" && reason.message === "Canceled";
}

if (typeof window !== "undefined") {
  window.addEventListener("unhandledrejection", (event) => {
    if (isMonacoCancellation(event.reason)) event.preventDefault();
  });
}

// Schema-aware completions for the SQL editor pane (tables, columns,
// keywords). Registered once here — this module is imported for its side
// effects before any editor mounts. The DBML editor is out of scope.
registerSqlCompletions();
