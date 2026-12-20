import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";

/** An open colour picker: what it will recolour, and where to draw it. */
export interface ColorPickerTarget {
  kind: "edge" | "table";
  id: string;
  x: number;
  y: number;
}

/** A clicked foreign-key connector, and where to show its details. */
export interface FkPopoverTarget {
  from: string;
  to: string;
  fromCols: string[];
  toCols: string[];
  x: number;
  y: number;
}

/**
 * The colours offered for a table or a connector.
 *
 * A fixed set rather than a free picker: these are the diagram's own accent
 * hues, so anything chosen here still reads against the dark canvas and beside
 * the subject-area colours. "Default" clears the override.
 */
const PALETTE = [
  "#38bdf8",
  "#34d399",
  "#fbbf24",
  "#f87171",
  "#c084fc",
  "#f472b6",
  "#94a3b8",
] as const;

/** Colour picker for the clicked table or connector. */
export function ColorPicker({
  target,
  onClose,
}: {
  target: ColorPickerTarget;
  onClose: () => void;
}) {
  const t = useT();
  const pick = (color: string | null) => {
    if (target.kind === "table") useSchemaStore.getState().setNodeColor(target.id, color);
    else useSchemaStore.getState().setEdgeColor(target.id, color);
    onClose();
  };
  return (
    <div
      data-testid="color-picker"
      className="absolute z-30 bg-gray-900 border border-gray-700 rounded-lg shadow-xl p-2"
      style={{
        left: Math.min(target.x + 12, window.innerWidth - 200),
        top: Math.min(target.y + 12, window.innerHeight - 100),
      }}
    >
      <div className="flex items-center gap-1">
        {PALETTE.map((c) => (
          <button
            key={c}
            type="button"
            aria-label={c}
            onClick={() => pick(c)}
            className="w-4 h-4 rounded-sm border border-gray-600"
            style={{ backgroundColor: c }}
          />
        ))}
        <button
          type="button"
          data-testid="color-clear"
          onClick={() => pick(null)}
          className="ml-1 px-1.5 py-0.5 text-[10px] rounded bg-gray-800 hover:bg-gray-700
                     text-gray-300 border border-gray-700"
        >
          {t.erDiagram.colorClear}
        </button>
      </div>
    </div>
  );
}

/** The two ends of a clicked foreign-key connector. */
export function FkPopover({ target, onClose }: { target: FkPopoverTarget; onClose: () => void }) {
  const t = useT();
  return (
    <div
      className="absolute z-30 bg-gray-900 border border-gray-700 rounded-lg shadow-xl p-3 text-xs font-mono min-w-[160px]"
      style={{
        left: Math.min(target.x + 12, window.innerWidth - 200),
        top: Math.min(target.y + 12, window.innerHeight - 150),
      }}
    >
      <div className="flex items-center justify-between mb-2">
        <span className="text-brand-400 font-semibold text-[10px] uppercase tracking-wider">
          FK
        </span>
        <button
          type="button"
          onClick={onClose}
          className="text-gray-500 hover:text-gray-200 transition-colors leading-none"
        >
          {t.erDiagram.fkClose}
        </button>
      </div>
      <div className="space-y-1 text-gray-300">
        <div>
          <span className="text-gray-500">{t.erDiagram.fkFrom}: </span>
          <span>{target.from}</span>
          {target.fromCols.length > 0 && (
            <span className="text-fk"> ({target.fromCols.join(", ")})</span>
          )}
        </div>
        <div>
          <span className="text-gray-500">{t.erDiagram.fkTo}: </span>
          <span>{target.to}</span>
          {target.toCols.length > 0 && (
            <span className="text-fk"> ({target.toCols.join(", ")})</span>
          )}
        </div>
      </div>
    </div>
  );
}
