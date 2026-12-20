import { describe, expect, it } from "vitest";
import {
  type EndCardinality,
  MARKER_LEN,
  endMarker,
  foreignKeyCardinality,
  umlMultiplicity,
} from "./edge-markers";

/** An end on the right side of a table, with the line running left (inward). */
const right = { x: 100, y: 50, dx: 1, dy: 0 };

const many: EndCardinality = { many: true, optional: false };
const one: EndCardinality = { many: false, optional: false };
const optionalOne: EndCardinality = { many: false, optional: true };
const optionalMany: EndCardinality = { many: true, optional: true };

function marker(card: EndCardinality, notation: "crowsfoot" | "uml" | "none" = "crowsfoot") {
  return endMarker(notation, card, right.x, right.y, right.dx, right.dy);
}

describe("endMarker — crow's foot", () => {
  it("draws three prongs for a many end", () => {
    // Two splayed prongs plus the straight one, then the mandatory bar.
    expect(marker(many).lines).toHaveLength(4);
  });

  it("draws a bar instead of prongs for a one end", () => {
    expect(marker(one).lines).toHaveLength(2); // cardinality bar + mandatory bar
    expect(marker(one).circles).toHaveLength(0);
  });

  it("marks an optional end with a hollow circle and no second bar", () => {
    const m = marker(optionalOne);
    expect(m.circles).toHaveLength(1);
    expect(m.lines).toHaveLength(1);
  });

  it("puts the optionality circle further from the table than the cardinality", () => {
    const m = marker(optionalMany);
    const circle = m.circles[0];
    // The line runs in +x from the table edge, so "further" is a larger x.
    const prongApex = Math.max(...m.lines.flat().map(([x]) => x));
    expect(circle.x).toBeGreaterThan(prongApex);
  });

  /** The marker must follow the side it attaches to, not assume one. */
  it("orients along the inward direction", () => {
    const rightward = endMarker("crowsfoot", many, 0, 0, 1, 0);
    const downward = endMarker("crowsfoot", many, 0, 0, 0, 1);
    const rx = Math.max(...rightward.lines.flat().map(([x]) => x));
    const dy = Math.max(...downward.lines.flat().map(([, y]) => y));
    expect(rx).toBeCloseTo(dy, 5);
    // ...and the rotated one does not drift along the other axis.
    expect(Math.max(...downward.lines.flat().map(([x]) => Math.abs(x)))).toBeLessThan(MARKER_LEN);
  });

  it("normalises a non-unit direction", () => {
    const unit = endMarker("crowsfoot", one, 0, 0, 1, 0);
    const long = endMarker("crowsfoot", one, 0, 0, 17, 0);
    expect(long.lines).toEqual(unit.lines);
  });
});

describe("endMarker — other notations", () => {
  it("draws nothing at all for `none`", () => {
    const m = marker(one, "none");
    expect(m.lines).toHaveLength(0);
    expect(m.circles).toHaveLength(0);
    expect(m.label).toBeUndefined();
  });

  it("writes a multiplicity label for `uml` and no strokes", () => {
    const m = marker(optionalMany, "uml");
    expect(m.lines).toHaveLength(0);
    expect(m.label?.text).toBe("0..*");
  });
});

describe("umlMultiplicity", () => {
  it("spells the four combinations", () => {
    expect(umlMultiplicity({ many: false, optional: false })).toBe("1");
    expect(umlMultiplicity({ many: false, optional: true })).toBe("0..1");
    expect(umlMultiplicity({ many: true, optional: false })).toBe("1..*");
    expect(umlMultiplicity({ many: true, optional: true })).toBe("0..*");
  });
});

describe("foreignKeyCardinality", () => {
  it("reads a plain FK as many children to exactly one parent", () => {
    const c = foreignKeyCardinality({ fromMany: true, optional: false });
    expect(c.from.many).toBe(true);
    expect(c.to).toEqual({ many: false, optional: false });
  });

  it("makes the parent end optional when the key is nullable", () => {
    const c = foreignKeyCardinality({ fromMany: true, optional: true });
    expect(c.to.optional).toBe(true);
  });

  it("reads a unique FK as one-to-one", () => {
    const c = foreignKeyCardinality({ fromMany: false, optional: false });
    expect(c.from.many).toBe(false);
  });

  /** A schema never says a parent must have children — so we do not claim it. */
  it("never asserts a mandatory child side", () => {
    for (const fromMany of [true, false]) {
      for (const optional of [true, false]) {
        expect(foreignKeyCardinality({ fromMany, optional }).from.optional).toBe(true);
      }
    }
  });
});
