/**
 * Relationship notation at the ends of a connector.
 *
 * Pure geometry, like `edge-route`: what to draw at an endpoint given the
 * relationship's cardinality and the direction the line arrives from. The
 * renderer strokes what this returns; nothing here knows about PixiJS.
 *
 * The cardinality itself is derived in the Rust core from the schema
 * (`layout::LayoutEdge`), not guessed here — whether a foreign key is a many
 * side is a fact about its uniqueness, and whether the relationship is
 * optional is a fact about its nullability.
 */

import type { ErNotation } from "@db-tabula/shared-types";

/** One end's cardinality, in the two bits crow's foot actually draws. */
export interface EndCardinality {
  /** "Many" (crow's foot) rather than "one" (single bar). */
  many: boolean;
  /** Optional (`0..`, hollow circle) rather than mandatory (`1..`, bar). */
  optional: boolean;
}

/** A stroked polyline of the marker, in world coordinates. */
export interface MarkerShape {
  lines: Array<Array<[number, number]>>;
  /** Hollow circles (optionality), as centre + radius. */
  circles: Array<{ x: number; y: number; r: number }>;
  /** Multiplicity text for the UML notation, with where to put it. */
  label?: { text: string; x: number; y: number };
}

/** How far along the line the notation occupies, in world units. */
export const MARKER_LEN = 14;
const FOOT_HALF = 6;
const BAR_HALF = 5;
const CIRCLE_R = 3.5;

/**
 * Build the marker for one end.
 *
 * `x, y` is the point on the table's edge; `dx, dy` is the **inward** unit
 * direction — the way the line runs from that point back towards the other
 * table. Everything is laid out along that axis so a marker reads correctly
 * whichever side of a table the connector attaches to, and whatever the line
 * does after it.
 */
export function endMarker(
  notation: ErNotation,
  card: EndCardinality,
  x: number,
  y: number,
  dx: number,
  dy: number,
): MarkerShape {
  const len = Math.hypot(dx, dy) || 1;
  const ux = dx / len;
  const uy = dy / len;
  // Perpendicular, for the crossbars and the crow's foot spread.
  const px = -uy;
  const py = ux;

  const at = (along: number, across = 0) => ({
    x: x + ux * along + px * across,
    y: y + uy * along + py * across,
  });

  if (notation === "none") {
    return { lines: [], circles: [] };
  }

  if (notation === "uml") {
    // Multiplicity as text, set just off the line so it does not sit on it.
    const anchor = at(MARKER_LEN + 6, 10);
    return {
      lines: [],
      circles: [],
      label: { text: umlMultiplicity(card), x: anchor.x, y: anchor.y },
    };
  }

  // ── Crow's foot (IE) ──────────────────────────────────────────────────
  const lines: Array<Array<[number, number]>> = [];
  const circles: Array<{ x: number; y: number; r: number }> = [];

  // Optionality sits furthest from the table, cardinality nearest it — the
  // conventional order, so "zero or many" reads outward as ○—<.
  const cardinalityAt = card.optional ? MARKER_LEN : MARKER_LEN - 4;

  if (card.many) {
    // Three prongs meeting at a point on the line, opening towards the table.
    const apex = at(cardinalityAt);
    const spreadA = at(0, FOOT_HALF);
    const spreadB = at(0, -FOOT_HALF);
    const straight = at(0);
    lines.push([
      [apex.x, apex.y],
      [spreadA.x, spreadA.y],
    ]);
    lines.push([
      [apex.x, apex.y],
      [spreadB.x, spreadB.y],
    ]);
    lines.push([
      [apex.x, apex.y],
      [straight.x, straight.y],
    ]);
  } else {
    // "Exactly one": a bar across the line.
    const a = at(cardinalityAt, BAR_HALF);
    const b = at(cardinalityAt, -BAR_HALF);
    lines.push([
      [a.x, a.y],
      [b.x, b.y],
    ]);
  }

  if (card.optional) {
    const c = at(MARKER_LEN + CIRCLE_R + 1);
    circles.push({ x: c.x, y: c.y, r: CIRCLE_R });
  } else {
    // Mandatory: the second bar of the "one and only one" pair, outside the
    // cardinality mark.
    const a = at(MARKER_LEN + 2, BAR_HALF);
    const b = at(MARKER_LEN + 2, -BAR_HALF);
    lines.push([
      [a.x, a.y],
      [b.x, b.y],
    ]);
  }

  return { lines, circles };
}

/** `1`, `0..1`, `1..*`, `0..*` — the UML spelling of the same two bits. */
export function umlMultiplicity(card: EndCardinality): string {
  if (card.many) return card.optional ? "0..*" : "1..*";
  return card.optional ? "0..1" : "1";
}

/**
 * The two ends' cardinalities for a foreign key.
 *
 * The parent (referenced) end is always exactly one row — that is what a
 * foreign key means — and it is optional when the key is nullable, since the
 * child may then point at nothing. The child end is many unless the key is
 * unique, and is drawn optional because nothing in a schema says a parent must
 * have at least one child; that is a business rule, and inventing `1..*` from
 * a foreign key alone would state something the DDL never claimed.
 */
export function foreignKeyCardinality(edge: { fromMany: boolean; optional: boolean }): {
  from: EndCardinality;
  to: EndCardinality;
} {
  return {
    from: { many: edge.fromMany, optional: true },
    to: { many: false, optional: edge.optional },
  };
}
