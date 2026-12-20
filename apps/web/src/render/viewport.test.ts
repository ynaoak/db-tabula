import type { LayoutNode } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";
import { type ViewBox, boxesIntersect, edgeBounds, nodeBounds } from "./viewport";

const vp: ViewBox = { minX: 0, minY: 0, maxX: 100, maxY: 100 };

function node(x: number, y: number, width = 20, height = 20): LayoutNode {
  return { table: "t", x, y, width, height } as LayoutNode;
}

describe("boxesIntersect", () => {
  it("true when boxes overlap", () => {
    expect(boxesIntersect({ minX: 50, minY: 50, maxX: 60, maxY: 60 }, vp)).toBe(true);
  });
  it("true when touching at an edge (inclusive)", () => {
    expect(boxesIntersect({ minX: 100, minY: 0, maxX: 120, maxY: 10 }, vp)).toBe(true);
  });
  it("false when fully to the right / below / above / left", () => {
    expect(boxesIntersect({ minX: 101, minY: 0, maxX: 120, maxY: 10 }, vp)).toBe(false);
    expect(boxesIntersect({ minX: 0, minY: 101, maxX: 10, maxY: 110 }, vp)).toBe(false);
    expect(boxesIntersect({ minX: 0, minY: -20, maxX: 10, maxY: -1 }, vp)).toBe(false);
    expect(boxesIntersect({ minX: -20, minY: 0, maxX: -1, maxY: 10 }, vp)).toBe(false);
  });
});

describe("nodeBounds", () => {
  it("derives a box from position + size", () => {
    expect(nodeBounds(node(10, 20, 30, 40))).toEqual({ minX: 10, minY: 20, maxX: 40, maxY: 60 });
  });
});

describe("edgeBounds", () => {
  it("spans both endpoint nodes", () => {
    const b = edgeBounds(node(0, 0, 20, 20), node(200, 100, 20, 20));
    expect(b).toEqual({ minX: 0, minY: 0, maxX: 220, maxY: 120 });
  });

  it("an edge between two off-screen-but-opposite nodes still crosses the viewport", () => {
    // One node far left, one far right: the span overlaps the viewport even
    // though neither node is inside it — so the edge must not be culled.
    const b = edgeBounds(node(-200, 40), node(300, 40));
    expect(boxesIntersect(b, vp)).toBe(true);
  });

  it("an edge fully below the viewport is culled", () => {
    const b = edgeBounds(node(10, 200), node(40, 260));
    expect(boxesIntersect(b, vp)).toBe(false);
  });
});

describe("edgeBounds with waypoints", () => {
  const a: LayoutNode = { x: 0, y: 0, width: 100, height: 50 } as LayoutNode;
  const b: LayoutNode = { x: 200, y: 0, width: 100, height: 50 } as LayoutNode;

  it("spans just the nodes when there are no bends", () => {
    expect(edgeBounds(a, b)).toEqual({ minX: 0, minY: 0, maxX: 300, maxY: 50 });
  });

  /** Without this, an edge routed away from its tables is culled while visible. */
  it("grows to contain a bend placed outside both nodes", () => {
    expect(edgeBounds(a, b, [{ x: 150, y: -400 }])).toEqual({
      minX: 0,
      minY: -400,
      maxX: 300,
      maxY: 50,
    });
  });

  it("contains every bend", () => {
    expect(
      edgeBounds(a, b, [
        { x: -80, y: 20 },
        { x: 150, y: 300 },
      ]),
    ).toEqual({ minX: -80, minY: 0, maxX: 300, maxY: 300 });
  });
});
