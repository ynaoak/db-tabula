/**
 * Edge routing for the ER diagram: the polyline an edge is stroked as, given
 * its two endpoints and any hand-placed bends between them.
 *
 * Split out of the renderer because it is pure geometry — no PixiJS, no
 * scene graph — which is what makes it testable. The renderer only samples
 * what this returns.
 */

import type { EdgeLineStyle, EdgeWaypoint } from "@db-tabula/shared-types";

/** An edge endpoint: a point on a node's side plus that side's outward normal. */
export interface EdgeEnd {
  x: number;
  y: number;
  nx: number;
  ny: number;
}

/** How far a control point is pushed along an endpoint's normal. */
function endTension(distance: number): number {
  return Math.max(30, Math.min(distance * 0.4, 160));
}

/**
 * Sample the edge as a polyline of `[x, y]` pairs.
 *
 * With no waypoints this is the single cubic the diagram has always drawn:
 * control points pushed out along each endpoint's normal, so the line leaves
 * a table perpendicular to the side it attaches to.
 *
 * With waypoints it becomes a chain of cubics through every point, in order.
 * The interior tangents come from the neighbouring points (a Catmull-Rom
 * construction), which is what keeps the result a smooth curve that still
 * passes *exactly* through each bend rather than merely near it — a bend the
 * line only approached would be useless for routing around something. The
 * two end tangents stay the anchor normals, so an edge with bends still
 * leaves and meets its tables the same way an unbent one does.
 */
export function routeEdge(
  from: EdgeEnd,
  to: EdgeEnd,
  waypoints: readonly EdgeWaypoint[] = [],
  style: EdgeLineStyle = "curved",
  stepsPerSegment = 24,
): Array<[number, number]> {
  const points = [
    { x: from.x, y: from.y },
    ...waypoints.map((w) => ({ x: w.x, y: w.y })),
    { x: to.x, y: to.y },
  ];

  // Straight: the points themselves, joined. Nothing to sample — a curve
  // through hand-placed bends is still interpolating a path between them,
  // which is exactly what someone routing by hand is trying to stop it doing.
  if (style === "straight") {
    return points.map((p) => [p.x, p.y] as [number, number]);
  }

  const out: Array<[number, number]> = [];
  for (let i = 0; i + 1 < points.length; i++) {
    const a = points[i];
    const b = points[i + 1];
    const span = Math.hypot(b.x - a.x, b.y - a.y);
    const k = endTension(span);

    // Leaving `a`: the anchor normal on the first segment, otherwise the
    // direction through `a` from its neighbours.
    const c1 =
      i === 0
        ? { x: a.x + from.nx * k, y: a.y + from.ny * k }
        : tangentControl(points[i - 1], a, b, k, 1);
    // Arriving at `b`: the anchor normal on the last segment, otherwise the
    // direction through `b`.
    const c2 =
      i + 2 === points.length
        ? { x: b.x + to.nx * k, y: b.y + to.ny * k }
        : tangentControl(points[i + 2], b, a, k, 1);

    // The first sample of a segment repeats the previous segment's last.
    for (let s = i === 0 ? 0 : 1; s <= stepsPerSegment; s++) {
      const t = s / stepsPerSegment;
      out.push(cubicAt(a, c1, c2, b, t));
    }
  }
  return out;
}

/**
 * A control point that makes the curve pass through `p` heading away from
 * `toward`, with the incoming direction taken from `prev`. Degenerate input
 * (coincident points) falls back to aiming straight at the neighbour, which
 * keeps the segment a plain line rather than producing NaNs.
 */
function tangentControl(
  prev: { x: number; y: number },
  p: { x: number; y: number },
  toward: { x: number; y: number },
  k: number,
  sign: number,
): { x: number; y: number } {
  let dx = toward.x - prev.x;
  let dy = toward.y - prev.y;
  const len = Math.hypot(dx, dy);
  if (len < 1e-6) {
    dx = toward.x - p.x;
    dy = toward.y - p.y;
  }
  const n = Math.hypot(dx, dy) || 1;
  // Half the neighbour distance keeps the overshoot small; a full `k` here
  // makes tight bends loop back on themselves.
  const scale = (sign * Math.min(k, n)) / 2 / n;
  return { x: p.x + dx * scale, y: p.y + dy * scale };
}

function cubicAt(
  p0: { x: number; y: number },
  c1: { x: number; y: number },
  c2: { x: number; y: number },
  p3: { x: number; y: number },
  t: number,
): [number, number] {
  const u = 1 - t;
  const x = u * u * u * p0.x + 3 * u * u * t * c1.x + 3 * u * t * t * c2.x + t * t * t * p3.x;
  const y = u * u * u * p0.y + 3 * u * u * t * c1.y + 3 * u * t * t * c2.y + t * t * t * p3.y;
  return [x, y];
}

/**
 * The midpoints of each straight run between consecutive route points
 * (endpoints and bends). These are where the "insert a bend here" handles go,
 * so there is one per gap and a new bend always lands between its neighbours
 * — which is also the index the caller inserts at.
 */
export function segmentMidpoints(
  from: EdgeEnd,
  to: EdgeEnd,
  waypoints: readonly EdgeWaypoint[] = [],
): Array<{ x: number; y: number; index: number }> {
  const points = [
    { x: from.x, y: from.y },
    ...waypoints.map((w) => ({ x: w.x, y: w.y })),
    { x: to.x, y: to.y },
  ];
  const mids: Array<{ x: number; y: number; index: number }> = [];
  for (let i = 0; i + 1 < points.length; i++) {
    mids.push({
      x: (points[i].x + points[i + 1].x) / 2,
      y: (points[i].y + points[i + 1].y) / 2,
      // Inserting at `i` puts the new bend between points[i] and points[i+1].
      index: i,
    });
  }
  return mids;
}

/**
 * Which bends an edge is drawn through.
 *
 * Bends placed by hand always win — including an explicitly emptied list,
 * which means "straight, please". Otherwise the layout's route is used, but
 * only while neither endpoint has been dragged: the route threads a channel
 * the layout cleared for the tables *where it put them*, and once one moves
 * that channel no longer lines up with anything.
 */
export function effectiveBends(
  placed: readonly EdgeWaypoint[] | undefined,
  routed: readonly EdgeWaypoint[] | undefined,
  endpointMoved: boolean,
): readonly EdgeWaypoint[] | undefined {
  if (placed) return placed;
  if (endpointMoved || !routed?.length) return undefined;
  return routed;
}
