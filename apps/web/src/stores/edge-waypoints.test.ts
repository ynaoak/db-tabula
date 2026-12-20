/**
 * The reducer half of hand-routed edges: where a bend is stored, and what
 * happens when the last one is removed.
 *
 * The store itself pulls in the WASM worker and IndexedDB, so these exercise
 * the same branching against a plain state object — the part with the
 * decisions in it, without a browser.
 */

import type { EdgeAnchorMap, EdgeWaypoint, ManualEdge } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";

interface State {
  edgeAnchors: EdgeAnchorMap;
  manualEdges: ManualEdge[];
}

/** Mirrors `setEdgeWaypoints` in `use-schema-store.ts`. */
function setEdgeWaypoints(s: State, edgeId: string, waypoints: EdgeWaypoint[]): Partial<State> {
  const idx = s.manualEdges.findIndex((e) => e.id === edgeId);
  if (idx >= 0) {
    const manualEdges = s.manualEdges.slice();
    manualEdges[idx] = {
      ...manualEdges[idx],
      waypoints: waypoints.length > 0 ? waypoints : undefined,
    };
    return { manualEdges };
  }
  const existing = s.edgeAnchors[edgeId];
  const next = { ...existing, waypoints: waypoints.length > 0 ? waypoints : undefined };
  if (!next.from && !next.to && !next.waypoints) {
    const { [edgeId]: _dropped, ...rest } = s.edgeAnchors;
    return { edgeAnchors: rest };
  }
  return { edgeAnchors: { ...s.edgeAnchors, [edgeId]: next } };
}

const empty: State = { edgeAnchors: {}, manualEdges: [] };
const bend: EdgeWaypoint[] = [{ x: 10, y: 20 }];

describe("setEdgeWaypoints", () => {
  it("stores bends for an FK edge in the keyed override map", () => {
    const out = setEdgeWaypoints(empty, "users->teams", bend);
    expect(out.edgeAnchors?.["users->teams"]?.waypoints).toEqual(bend);
  });

  it("keeps an existing anchor override when bends are added", () => {
    const s: State = {
      ...empty,
      edgeAnchors: { e1: { from: { side: "right", offset: 0.5 } } },
    };
    const out = setEdgeWaypoints(s, "e1", bend);
    expect(out.edgeAnchors?.e1).toEqual({
      from: { side: "right", offset: 0.5 },
      waypoints: bend,
    });
  });

  /** A cleared edge must not leave a dead key behind in the saved session. */
  it("drops the override entirely when the last bend is removed", () => {
    const s: State = { ...empty, edgeAnchors: { e1: { waypoints: bend } } };
    const out = setEdgeWaypoints(s, "e1", []);
    expect(out.edgeAnchors).toEqual({});
  });

  it("keeps the override when an anchor survives the last bend", () => {
    const s: State = {
      ...empty,
      edgeAnchors: { e1: { to: { side: "left", offset: 0.25 }, waypoints: bend } },
    };
    const out = setEdgeWaypoints(s, "e1", []);
    expect(out.edgeAnchors?.e1).toEqual({ to: { side: "left", offset: 0.25 } });
  });

  it("stores bends inline on a hand-drawn edge, not in the map", () => {
    const s: State = {
      ...empty,
      manualEdges: [{ id: "m:1", from: "a", to: "b", enforced: false }],
    };
    const out = setEdgeWaypoints(s, "m:1", bend);
    expect(out.manualEdges?.[0].waypoints).toEqual(bend);
    expect(out.edgeAnchors).toBeUndefined();
  });

  it("clears a hand-drawn edge's bends to undefined rather than an empty list", () => {
    const s: State = {
      ...empty,
      manualEdges: [{ id: "m:1", from: "a", to: "b", enforced: false, waypoints: bend }],
    };
    const out = setEdgeWaypoints(s, "m:1", []);
    expect(out.manualEdges?.[0].waypoints).toBeUndefined();
  });

  it("leaves other edges untouched", () => {
    const s: State = {
      ...empty,
      edgeAnchors: { other: { waypoints: [{ x: 1, y: 1 }] } },
    };
    const out = setEdgeWaypoints(s, "e1", bend);
    expect(out.edgeAnchors?.other?.waypoints).toEqual([{ x: 1, y: 1 }]);
  });
});
