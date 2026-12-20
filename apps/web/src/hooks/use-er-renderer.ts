import {
  type Dispatch,
  type MutableRefObject,
  type RefObject,
  type SetStateAction,
  useEffect,
  useState,
} from "react";
import type { ColorPickerTarget, FkPopoverTarget } from "../components/ErDiagramPopovers";
import { ErRenderer } from "../render/er-renderer";
import { useSchemaStore } from "../stores/use-schema-store";

/** A short unique id for a hand-drawn edge. */
function newEdgeId(): string {
  return `m:${
    typeof crypto !== "undefined" && "randomUUID" in crypto
      ? crypto.randomUUID()
      : `${Date.now()}-${Math.random().toString(36).slice(2)}`
  }`;
}

/**
 * What the renderer reports about connectors and colour handles. Edits go
 * straight to the store; a colour handle asks the host to open its picker at
 * the pointer (`gx`/`gy`, the same canvas coordinates the FK popover uses).
 */
export function connectorHandlers(
  openColorPicker: (target: ColorPickerTarget) => void,
): Parameters<ErRenderer["setOnEdgeChange"]>[0] {
  const store = () => useSchemaStore.getState();
  return {
    onAnchorChange: (edgeId, end, anchor) => store().setEdgeAnchor(edgeId, end, anchor),
    onWaypointsChange: (edgeId, waypoints) => store().setEdgeWaypoints(edgeId, waypoints),
    onStyleChange: (edgeId, style) => store().setEdgeStyle(edgeId, style),
    onPickColor: (target, gx, gy) => openColorPicker({ ...target, x: gx, y: gy }),
    onCreateEdge: (from, to, fromAnchor, toAnchor) =>
      store().addManualEdge({ id: newEdgeId(), from, to, enforced: false, fromAnchor, toAnchor }),
    onRemoveManualEdge: (id) => store().removeManualEdge(id),
  };
}

/**
 * Mount the WebGL ER renderer into `hostRef` once (publishing it through
 * `rendererRef`), wiring its interactions: selecting a table, clicking a
 * connector (toggling its details), a table's or connector's colour handle
 * (opening the picker), and edits to connectors, which go straight to the
 * store. Returns true once the renderer can take a layout.
 */
export function useErRenderer(
  hostRef: RefObject<HTMLDivElement | null>,
  rendererRef: MutableRefObject<ErRenderer | null>,
  setSelected: (table: string | null) => void,
  setFkPopover: Dispatch<SetStateAction<FkPopoverTarget | null>>,
  setColorPicker: (target: ColorPickerTarget) => void,
): boolean {
  const [ready, setReady] = useState(false);

  // Mount-once: the refs and state setters are stable, and the store's
  // setters are read via getState() rather than captured.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const renderer = new ErRenderer();
    rendererRef.current = renderer;
    let cancelled = false;
    renderer
      .init(host)
      .then(() => {
        // Unmounted while initialising (StrictMode) — tear the renderer down.
        if (cancelled) {
          renderer.destroy();
          return;
        }
        renderer.setOnSelect(setSelected);
        renderer.setOnEdgeChange(
          connectorHandlers((target) => {
            setFkPopover(null);
            setColorPicker(target);
          }),
        );
        renderer.setNotation(useSchemaStore.getState().erNotation);
        renderer.setOnEdgeClick((from, to, fromCols, toCols, gx, gy) => {
          setFkPopover((prev) =>
            prev?.from === from && prev?.to === to
              ? null
              : { from, to, fromCols, toCols, x: gx, y: gy },
          );
        });
        setReady(true);
      })
      .catch((e) => console.error("ER renderer init failed", e));
    return () => {
      cancelled = true;
      setReady(false);
      renderer.destroy();
      rendererRef.current = null;
    };
  }, []);

  return ready;
}
