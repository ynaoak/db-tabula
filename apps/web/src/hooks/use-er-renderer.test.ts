/**
 * The diagram's colour handles used to do nothing: the renderer reported the
 * click, but the host never registered `onPickColor`, so the picker could not
 * open. These pin the handlers the host gives the renderer.
 */

import { describe, expect, it, vi } from "vitest";

vi.mock("../lib/persistence", async (importOriginal) => {
  const real = await importOriginal<typeof import("../lib/persistence")>();
  return { ...real, saveSession: vi.fn(async () => undefined) };
});
// The hook module imports the WebGL renderer; none of it runs here.
vi.mock("../render/er-renderer", () => ({ ErRenderer: class {} }));

const { connectorHandlers } = await import("./use-er-renderer");
const { useSchemaStore } = await import("../stores/use-schema-store");

describe("connector handlers", () => {
  it("opens the colour picker where the handle was clicked", () => {
    const open = vi.fn();
    const handlers = connectorHandlers(open);
    expect(handlers.onPickColor).toBeTypeOf("function");

    handlers.onPickColor?.({ kind: "table", id: "users" }, 120, 48);
    expect(open).toHaveBeenCalledWith({ kind: "table", id: "users", x: 120, y: 48 });

    handlers.onPickColor?.({ kind: "edge", id: "fk:orders->users" }, 5, 6);
    expect(open).toHaveBeenLastCalledWith({ kind: "edge", id: "fk:orders->users", x: 5, y: 6 });
  });

  it("sends connector edits to the store", () => {
    const handlers = connectorHandlers(vi.fn());
    const anchor = { side: "right", offset: 0.5 } as const;
    handlers.onCreateEdge?.("orders", "users", anchor, anchor);
    const [edge] = useSchemaStore.getState().manualEdges;
    expect(edge).toMatchObject({ from: "orders", to: "users", enforced: false });
    expect(edge.id).toMatch(/^m:/);

    handlers.onRemoveManualEdge?.(edge.id);
    expect(useSchemaStore.getState().manualEdges).toEqual([]);
  });
});
