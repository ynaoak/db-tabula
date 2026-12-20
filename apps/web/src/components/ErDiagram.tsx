import { useCallback, useEffect, useRef, useState } from "react";
import { useErRenderer } from "../hooks/use-er-renderer";
import { useT } from "../i18n";
import { getCoreWorker } from "../lib/worker-client";
import type { ErRenderer } from "../render/er-renderer";
import { useSchemaStore } from "../stores/use-schema-store";
import {
  ColorPicker,
  type ColorPickerTarget,
  FkPopover,
  type FkPopoverTarget,
} from "./ErDiagramPopovers";
import { ErToolbar } from "./ErToolbar";
import { TableEditor } from "./TableEditor";

/**
 * WebGL ER diagram. Hosts a PixiJS canvas and, whenever the parsed schema
 * changes, asks the WASM layout engine for node positions + edges and hands
 * them to the renderer. A small toolbar re-runs the auto-layout (vertical /
 * horizontal) and fits the view; clicking a table selects it.
 */
export function ErDiagram() {
  const schema = useSchemaStore((s) => s.schema);
  const edgeAnchors = useSchemaStore((s) => s.edgeAnchors);
  const manualEdges = useSchemaStore((s) => s.manualEdges);
  const subjectAreas = useSchemaStore((s) => s.subjectAreas);
  const direction = useSchemaStore((s) => s.layoutDirection);
  const setLayoutDirection = useSchemaStore((s) => s.setLayoutDirection);
  const erNotation = useSchemaStore((s) => s.erNotation);
  const nodeColors = useSchemaStore((s) => s.nodeColors);
  const showComments = useSchemaStore((s) => s.showComments);
  const groupByArea = useSchemaStore((s) => s.groupByArea);
  const t = useT();
  const [selected, setSelected] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [connectMode, setConnectMode] = useState(false);
  const [fkPopover, setFkPopover] = useState<FkPopoverTarget | null>(null);
  const [colorPicker, setColorPicker] = useState<ColorPickerTarget | null>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const rendererRef = useRef<ErRenderer | null>(null);
  const ready = useErRenderer(hostRef, rendererRef, setSelected, setFkPopover, setColorPicker);

  // Auto-fit policy: fit the viewport once per *new* schema (identified by
  // its table names), and on explicit user actions (direction change,
  // re-arrange). Re-layouts of the same schema — e.g. a column edit — keep
  // the user's pan/zoom instead of fighting it.
  const fitNextRef = useRef(true);
  const schemaIdentityRef = useRef<string | null>(null);

  const applyLayout = useCallback(
    (dir: "vertical" | "horizontal", fit: boolean) => {
      const renderer = rendererRef.current;
      if (!renderer || !schema) return;
      const schemaWithAreas = { ...schema, subjectAreas: useSchemaStore.getState().subjectAreas };
      getCoreWorker()
        // Comments change node heights, so they are a layout input rather
        // than something the renderer can add afterwards — nodes packed for
        // the shorter boxes would overlap once comments appeared.
        .layoutOpts(schemaWithAreas, {
          direction: dir,
          showComments: useSchemaStore.getState().showComments,
          groupByArea: useSchemaStore.getState().groupByArea,
        })
        .then((layout) => {
          renderer.setLayout(layout, { fit });
          renderer.setAnnotations(
            useSchemaStore.getState().edgeAnchors,
            useSchemaStore.getState().manualEdges,
          );
          renderer.setSubjectAreas(useSchemaStore.getState().subjectAreas);
        })
        .catch((e) => console.error("layout failed", e));
    },
    [schema],
  );

  // Re-layout whenever the schema (or chosen direction) changes.
  useEffect(() => {
    if (!ready || !schema) return;
    const identity = schema.tables.map((t) => t.name).join("\u0000");
    const isNewSchema = identity !== schemaIdentityRef.current;
    schemaIdentityRef.current = identity;
    const fit = fitNextRef.current || isNewSchema;
    fitNextRef.current = false;
    applyLayout(direction, fit);
  }, [ready, schema, direction, applyLayout]);

  // Re-apply annotations when they change (no re-layout needed).
  useEffect(() => {
    if (!ready) return;
    rendererRef.current?.setAnnotations(edgeAnchors, manualEdges);
  }, [ready, edgeAnchors, manualEdges]);

  // Push subject area changes into the renderer.
  useEffect(() => {
    if (!ready) return;
    rendererRef.current?.setSubjectAreas(subjectAreas);
  }, [ready, subjectAreas]);

  // Push connect-mode toggle into the renderer.
  useEffect(() => {
    rendererRef.current?.setConnectMode(connectMode);
  }, [connectMode]);

  const onSetDirection = (dir: "vertical" | "horizontal") => {
    setSelected(null);
    setFkPopover(null);
    fitNextRef.current = true; // explicit re-layout → re-fit
    void setLayoutDirection(dir);
  };

  const onRearrange = () => {
    setSelected(null);
    setFkPopover(null);
    applyLayout(direction, true);
  };

  useEffect(() => {
    rendererRef.current?.setNotation(erNotation);
  }, [erNotation]);

  useEffect(() => {
    rendererRef.current?.setNodeColors(nodeColors);
  }, [nodeColors]);

  useEffect(() => {
    rendererRef.current?.setShowComments(showComments);
    // Re-pack at the new node heights, keeping the current viewport.
    applyLayout(useSchemaStore.getState().layoutDirection, false);
  }, [showComments, applyLayout]);

  // Grouping rearranges the whole drawing, so it re-fits.
  // biome-ignore lint/correctness/useExhaustiveDependencies: groupByArea is the trigger; applyLayout reads it from the store.
  useEffect(() => {
    applyLayout(useSchemaStore.getState().layoutDirection, true);
  }, [groupByArea, applyLayout]);

  // While grouping is on, area membership *is* the layout: moving a table
  // between areas has to move it on screen too. Without grouping, areas are
  // only outlines and the renderer redraws them on its own.
  // biome-ignore lint/correctness/useExhaustiveDependencies: subjectAreas is the trigger; applyLayout reads it from the store.
  useEffect(() => {
    if (!useSchemaStore.getState().groupByArea) return;
    applyLayout(useSchemaStore.getState().layoutDirection, false);
  }, [subjectAreas, applyLayout]);

  return (
    <div
      data-testid="er-diagram"
      className="relative h-full w-full overflow-hidden bg-surface-raised"
    >
      <div ref={hostRef} className="h-full w-full" />

      <ErToolbar
        enabled={!!schema}
        direction={direction}
        connectMode={connectMode}
        selected={selected}
        onFit={() => rendererRef.current?.fit()}
        onSetDirection={onSetDirection}
        onRearrange={onRearrange}
        onToggleConnect={() => {
          setConnectMode((v) => !v);
          setFkPopover(null);
        }}
        onEdit={setEditing}
      />

      {colorPicker && <ColorPicker target={colorPicker} onClose={() => setColorPicker(null)} />}
      {fkPopover && <FkPopover target={fkPopover} onClose={() => setFkPopover(null)} />}

      {editing && <TableEditor tableName={editing} onClose={() => setEditing(null)} />}

      {!schema && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center text-sm text-gray-600">
          {t.erDiagram.empty}
        </div>
      )}
      {/* Controls hint: a slim translucent bar pinned to the canvas bottom
          edge, so it never sits illegibly on top of diagram content. */}
      <div
        className="pointer-events-none absolute inset-x-0 bottom-0 truncate border-t
                   border-gray-800/60 bg-gray-950/70 px-3 py-1 text-right text-[11px]
                   font-mono text-gray-500 backdrop-blur-sm"
      >
        {connectMode ? t.erDiagram.connectHint : t.erDiagram.controls}
      </div>
    </div>
  );
}
