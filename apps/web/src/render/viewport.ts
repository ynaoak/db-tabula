/**
 * Pure viewport-culling geometry for the ER renderer. Kept Pixi-free so it can
 * be unit-tested in isolation (and reused by node + edge culling).
 */
import type { LayoutNode } from "@db-tabula/shared-types";

/** An axis-aligned box in world coordinates. */
export interface ViewBox {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

/** Do two axis-aligned boxes overlap (inclusive)? */
export function boxesIntersect(a: ViewBox, b: ViewBox): boolean {
  return a.minX <= b.maxX && a.maxX >= b.minX && a.minY <= b.maxY && a.maxY >= b.minY;
}

/** The box covering a single layout node. */
export function nodeBounds(node: LayoutNode): ViewBox {
  return {
    minX: node.x,
    minY: node.y,
    maxX: node.x + node.width,
    maxY: node.y + node.height,
  };
}

/**
 * The bounding box spanning an edge: its two nodes, plus any hand-placed
 * bends.
 *
 * The bends matter for correctness, not just tightness. A bend can sit well
 * outside both tables, and culling against the nodes alone would hide an edge
 * that is plainly on screen the moment the tables themselves scroll out of
 * view.
 */
export function edgeBounds(
  from: LayoutNode,
  to: LayoutNode,
  waypoints: readonly { x: number; y: number }[] = [],
): ViewBox {
  const box = {
    minX: Math.min(from.x, to.x),
    minY: Math.min(from.y, to.y),
    maxX: Math.max(from.x + from.width, to.x + to.width),
    maxY: Math.max(from.y + from.height, to.y + to.height),
  };
  for (const w of waypoints) {
    box.minX = Math.min(box.minX, w.x);
    box.minY = Math.min(box.minY, w.y);
    box.maxX = Math.max(box.maxX, w.x);
    box.maxY = Math.max(box.maxY, w.y);
  }
  return box;
}
