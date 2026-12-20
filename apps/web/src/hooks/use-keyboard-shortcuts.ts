import { useEffect } from "react";

interface KeyboardShortcuts {
  onParse: () => void;
  onSave: () => void;
}

/** Tag names that count as a text-entry control for the shortcut guard. */
const EDITOR_INPUT_TAGS = new Set(["textarea", "input", "select"]);

/**
 * True when `target` is a text input, a `<select>`, a `contenteditable`
 * element, or lives inside Monaco — i.e. somewhere a global shortcut should
 * defer to normal typing / the editor's own key bindings instead of firing.
 */
function isEditorInput(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el) return false;
  const tag = el.tagName?.toLowerCase();
  if (tag && EDITOR_INPUT_TAGS.has(tag)) return true;
  if (el.isContentEditable) return true;
  return el.closest?.(".monaco-editor") !== null;
}

/**
 * Global keyboard shortcuts for the editor page.
 *
 *  ⌘/Ctrl + Enter  →  parse the current SQL
 *  ⌘/Ctrl + S      →  prompt to save a named snapshot
 *
 * Both shortcuts are guarded by `isEditorInput` so they don't fire while the
 * user is typing in any text field, `<select>`, contenteditable region, or
 * Monaco — e.g. Ctrl+S popping a save dialog over an open modal's input, or
 * hijacking Monaco's own Cmd+Enter/Ctrl+Z bindings. Monaco keeps handling
 * its own key bindings unaffected by this hook either way.
 */
export function useKeyboardShortcuts({ onParse, onSave }: KeyboardShortcuts): void {
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;
      if (isEditorInput(e.target)) return;

      if (e.key === "Enter") {
        e.preventDefault();
        onParse();
        return;
      }
      if (e.key === "s") {
        e.preventDefault();
        onSave();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [onParse, onSave]);
}
