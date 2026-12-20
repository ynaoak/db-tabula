import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";

type Direction = "vertical" | "horizontal";

const PLAIN = "bg-gray-800/90 hover:bg-gray-700 text-gray-200";
const PRESSED = "bg-brand-700 text-white";
const toggle = (on: boolean) => (on ? PRESSED : PLAIN);

/**
 * The ER diagram's toolbar. Layout actions are the diagram's (they move the
 * view), so they come in as callbacks; the display settings — notation,
 * comments, grouping — are store state and are read and set here directly.
 */
export function ErToolbar({
  enabled,
  direction,
  connectMode,
  selected,
  onFit,
  onSetDirection,
  onRearrange,
  onToggleConnect,
  onEdit,
}: {
  enabled: boolean;
  direction: Direction;
  connectMode: boolean;
  selected: string | null;
  onFit: () => void;
  onSetDirection: (dir: Direction) => void;
  onRearrange: () => void;
  onToggleConnect: () => void;
  onEdit: (table: string) => void;
}) {
  const t = useT();
  const erNotation = useSchemaStore((s) => s.erNotation);
  const setErNotation = useSchemaStore((s) => s.setErNotation);
  const showComments = useSchemaStore((s) => s.showComments);
  const setShowComments = useSchemaStore((s) => s.setShowComments);
  const groupByArea = useSchemaStore((s) => s.groupByArea);
  const setGroupByArea = useSchemaStore((s) => s.setGroupByArea);
  const areaCount = useSchemaStore((s) => s.subjectAreas.length);

  return (
    <div className="absolute top-2 left-2 flex items-center gap-1.5">
      <button
        type="button"
        onClick={onFit}
        disabled={!enabled}
        className={`px-2 py-0.5 text-[11px] font-medium rounded ${PLAIN}
                   border border-gray-700 disabled:opacity-40 transition-colors`}
        title={t.erDiagram.fitTitle}
      >
        {t.erDiagram.fit}
      </button>

      {/* Layout direction: two explicit buttons (V / H) */}
      <div className="flex rounded overflow-hidden border border-gray-700">
        {(["vertical", "horizontal"] as const).map((dir) => (
          <button
            key={dir}
            type="button"
            data-testid={`layout-${dir}`}
            onClick={() => onSetDirection(dir)}
            disabled={!enabled}
            aria-pressed={direction === dir}
            className={`px-2 py-0.5 text-[11px] font-medium transition-colors disabled:opacity-40 ${
              dir === "horizontal" ? "border-l border-gray-700" : ""
            } ${toggle(direction === dir)}`}
            title={
              dir === "vertical"
                ? t.erDiagram.layoutVerticalTitle
                : t.erDiagram.layoutHorizontalTitle
            }
          >
            {dir === "vertical" ? t.erDiagram.layoutV : t.erDiagram.layoutH}
          </button>
        ))}
      </div>

      {/* Relationship notation drawn at the connector ends */}
      <div className="flex rounded overflow-hidden border border-gray-700">
        {(["crowsfoot", "uml", "none"] as const).map((n) => (
          <button
            key={n}
            type="button"
            data-testid={`notation-${n}`}
            onClick={() => setErNotation(n)}
            disabled={!enabled}
            aria-pressed={erNotation === n}
            className={`px-2 py-0.5 text-[11px] font-medium transition-colors disabled:opacity-40 ${
              n === "crowsfoot" ? "" : "border-l border-gray-700"
            } ${toggle(erNotation === n)}`}
            title={t.erDiagram.notationTitle}
          >
            {t.erDiagram.notation[n]}
          </button>
        ))}
      </div>

      {/* Comments: draw table/column comments inside the nodes */}
      <button
        type="button"
        data-testid="toggle-comments"
        onClick={() => setShowComments(!showComments)}
        disabled={!enabled}
        aria-pressed={showComments}
        className={`px-2 py-0.5 text-[11px] font-medium rounded border border-gray-700
                    transition-colors disabled:opacity-40 ${toggle(showComments)}`}
        title={t.erDiagram.commentsTitle}
      >
        {t.erDiagram.comments}
      </button>

      {/* Areas: lay each subject area out as its own block */}
      <button
        type="button"
        data-testid="toggle-group-by-area"
        onClick={() => setGroupByArea(!groupByArea)}
        disabled={!enabled || areaCount === 0}
        aria-pressed={groupByArea}
        className={`px-2 py-0.5 text-[11px] font-medium rounded border border-gray-700
                    transition-colors disabled:opacity-40 ${toggle(groupByArea)}`}
        title={areaCount === 0 ? t.erDiagram.groupByAreaNone : t.erDiagram.groupByAreaTitle}
      >
        {t.erDiagram.groupByArea}
      </button>

      {/* Re-arrange: re-run auto-layout with the current direction */}
      <button
        type="button"
        data-testid="layout-rearrange"
        onClick={onRearrange}
        disabled={!enabled}
        className={`px-2 py-0.5 text-[11px] font-medium rounded ${PLAIN}
                   border border-gray-700 disabled:opacity-40 transition-colors`}
        title={t.erDiagram.rearrangeTitle}
      >
        {t.erDiagram.rearrange}
      </button>

      <button
        type="button"
        onClick={onToggleConnect}
        disabled={!enabled}
        aria-pressed={connectMode}
        className={`px-2 py-0.5 text-[11px] font-medium rounded border transition-colors disabled:opacity-40 ${
          connectMode ? `${PRESSED} border-brand-500` : `${PLAIN} border-gray-700`
        }`}
        title={t.erDiagram.connectTitle}
      >
        {connectMode ? t.erDiagram.connectOn : t.erDiagram.connect}
      </button>
      {selected && (
        <>
          <span className="px-2 py-0.5 text-[11px] font-mono rounded bg-brand-900/70 text-brand-200 border border-brand-700">
            {selected}
          </span>
          <button
            type="button"
            onClick={() => onEdit(selected)}
            className={`px-2 py-0.5 text-[11px] font-medium rounded ${PLAIN}
                       border border-gray-700 transition-colors`}
            title={t.erDiagram.editTitle}
          >
            {t.erDiagram.edit}
          </button>
        </>
      )}
    </div>
  );
}
