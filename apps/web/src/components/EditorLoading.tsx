import { useT } from "../i18n";

/**
 * Skeleton shown while Monaco boots — a dark pane with a subtle pulse,
 * matching the editor background so the swap-in is seamless.
 * Passed to `<Editor loading={…}>` in both editor panes.
 */
export function EditorLoading() {
  const t = useT();
  return (
    <div className="flex h-full w-full items-center justify-center bg-[#1e1e1e]">
      <div className="flex animate-pulse items-center gap-2 text-xs text-gray-500">
        <span className="h-2 w-2 rounded-full bg-gray-600" aria-hidden="true" />
        <span>{t.common.editorLoading}</span>
      </div>
    </div>
  );
}
