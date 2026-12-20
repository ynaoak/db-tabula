import { describe, expect, it } from "vitest";
import { type EdgeEnd, effectiveBends, routeEdge, segmentMidpoints } from "./edge-route";

const from: EdgeEnd = { x: 0, y: 0, nx: 1, ny: 0 };
const to: EdgeEnd = { x: 200, y: 0, nx: -1, ny: 0 };

/** Distance from `p` to the nearest sample on the route. */
function distanceToRoute(route: Array<[number, number]>, p: { x: number; y: number }): number {
  return Math.min(...route.map(([x, y]) => Math.hypot(x - p.x, y - p.y)));
}

describe("routeEdge", () => {
  it("starts and ends exactly on the endpoints", () => {
    const r = routeEdge(from, to);
    expect(r[0]).toEqual([0, 0]);
    expect(r[r.length - 1]).toEqual([200, 0]);
  });

  it("still draws a single smooth curve when there are no waypoints", () => {
    const r = routeEdge(from, to);
    // One segment's worth of samples, endpoints inclusive.
    expect(r).toHaveLength(25);
  });

  /** The property the feature exists for: the line goes *through* the bend. */
  it("passes through each waypoint, not merely near it", () => {
    const bend = { x: 100, y: 80 };
    const r = routeEdge(from, to, [bend]);
    expect(distanceToRoute(r, bend)).toBeLessThan(0.001);
  });

  it("passes through every waypoint of a multi-bend route, in order", () => {
    const bends = [
      { x: 60, y: 60 },
      { x: 120, y: -40 },
      { x: 170, y: 30 },
    ];
    const r = routeEdge(from, to, bends);
    for (const b of bends) expect(distanceToRoute(r, b)).toBeLessThan(0.001);

    // In order: each bend's nearest sample index increases along the route.
    const indices = bends.map((b) => {
      let best = 0;
      let bestD = Number.POSITIVE_INFINITY;
      r.forEach(([x, y], i) => {
        const d = Math.hypot(x - b.x, y - b.y);
        if (d < bestD) {
          bestD = d;
          best = i;
        }
      });
      return best;
    });
    expect(indices[0]).toBeLessThan(indices[1]);
    expect(indices[1]).toBeLessThan(indices[2]);
  });

  it("leaves the endpoints along their normals", () => {
    const r = routeEdge(from, to, [{ x: 100, y: 80 }]);
    // The first step moves in +x (the `from` normal), not straight at the bend.
    expect(r[1][0]).toBeGreaterThan(0);
    expect(Math.abs(r[1][1])).toBeLessThan(r[1][0]);
  });

  it("produces no NaN for coincident points", () => {
    const r = routeEdge(from, { x: 0, y: 0, nx: -1, ny: 0 }, [{ x: 0, y: 0 }]);
    for (const [x, y] of r) {
      expect(Number.isFinite(x)).toBe(true);
      expect(Number.isFinite(y)).toBe(true);
    }
  });

  it("adds a segment's samples per waypoint", () => {
    expect(routeEdge(from, to, [{ x: 100, y: 50 }])).toHaveLength(49);
    expect(
      routeEdge(from, to, [
        { x: 70, y: 50 },
        { x: 140, y: -50 },
      ]),
    ).toHaveLength(73);
  });
});

describe("segmentMidpoints", () => {
  it("offers one insertion point on a straight edge", () => {
    expect(segmentMidpoints(from, to)).toEqual([{ x: 100, y: 0, index: 0 }]);
  });

  it("offers one per gap, so a new bend lands between its neighbours", () => {
    const mids = segmentMidpoints(from, to, [{ x: 100, y: 80 }]);
    expect(mids).toEqual([
      { x: 50, y: 40, index: 0 },
      { x: 150, y: 40, index: 1 },
    ]);
  });

  it("indexes match splice positions", () => {
    const bends = [
      { x: 60, y: 60 },
      { x: 140, y: -60 },
    ];
    const mids = segmentMidpoints(from, to, bends);
    expect(mids.map((m) => m.index)).toEqual([0, 1, 2]);

    // Inserting at the middle handle's index puts it between the two bends.
    const next = bends.slice();
    next.splice(mids[1].index, 0, { x: 100, y: 0 });
    expect(next).toEqual([bends[0], { x: 100, y: 0 }, bends[1]]);
  });
});

describe("routeEdge — straight style", () => {
  it("joins the endpoints directly when there are no bends", () => {
    expect(routeEdge(from, to, [], "straight")).toEqual([
      [0, 0],
      [200, 0],
    ]);
  });

  it("is exactly the bends, in order, with no interpolation", () => {
    const bends = [
      { x: 60, y: 60 },
      { x: 140, y: -60 },
    ];
    expect(routeEdge(from, to, bends, "straight")).toEqual([
      [0, 0],
      [60, 60],
      [140, -60],
      [200, 0],
    ]);
  });

  it("still passes through every bend", () => {
    const bend = { x: 100, y: 80 };
    expect(distanceToRoute(routeEdge(from, to, [bend], "straight"), bend)).toBe(0);
  });

  it("leaves the curved default untouched", () => {
    expect(routeEdge(from, to, [{ x: 100, y: 80 }])).toEqual(
      routeEdge(from, to, [{ x: 100, y: 80 }], "curved"),
    );
  });
});

describe("effectiveBends", () => {
  const route = [{ x: 10, y: 20 }];
  const hand = [{ x: 99, y: 99 }];

  it("uses the layout's route while nothing has moved", () => {
    expect(effectiveBends(undefined, route, false)).toBe(route);
  });

  it("drops the route once an endpoint is dragged", () => {
    expect(effectiveBends(undefined, route, true)).toBeUndefined();
  });

  it("lets hand-placed bends win, even over a fresh route", () => {
    expect(effectiveBends(hand, route, false)).toBe(hand);
  });

  it("keeps hand-placed bends after a drag — they belong to the user, not the layout", () => {
    expect(effectiveBends(hand, route, true)).toBe(hand);
  });

  it("treats an explicitly emptied list as a choice, not as 'nothing placed'", () => {
    expect(effectiveBends([], route, false)).toEqual([]);
  });

  it("has nothing to offer for an edge the layout did not route", () => {
    expect(effectiveBends(undefined, undefined, false)).toBeUndefined();
    expect(effectiveBends(undefined, [], false)).toBeUndefined();
  });
});
