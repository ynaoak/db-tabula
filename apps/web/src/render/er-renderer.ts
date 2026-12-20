/**
 * WebGL ER-diagram renderer (PixiJS 8).
 *
 * Draws the layout produced by the WASM layout engine: table nodes (header +
 * column rows, with PK/FK markers) and foreign-key edges, on a pan/zoom world
 * container. Framework-agnostic — `ErDiagram.tsx` drives it from React.
 *
 * Performance (Phase 5): each node container is cached as a texture so the
 * hundreds of Text objects only rasterise once; off-screen nodes *and* edges
 * are culled on every pan/zoom (see `./viewport`) so the GPU only draws what's
 * in view.
 *
 * Interaction: drag the background to pan, scroll to zoom, drag a table to
 * reposition it, click a table to select it (its edges highlight, the rest
 * dim), click the background to clear.
 *
 * Edge anchoring: every edge attaches to a point on one of the four sides of
 * each table. By default a side is chosen automatically (the one facing the
 * other table), but the endpoints of a selected table's edges expose drag
 * handles so the attach point can be placed anywhere on any side. In "connect"
 * mode, dragging from one table to another draws a new hand-made connection.
 * Anchor overrides and hand-drawn edges are reported back to React (which
 * persists them); they are diagram-only and never touch the schema/SQL.
 */

import type {
  EdgeAnchor,
  EdgeAnchorMap,
  EdgeLineStyle,
  EdgeSide,
  EdgeWaypoint,
  ErNotation,
  LayoutEdge,
  LayoutNode,
  LayoutResult,
  ManualEdge,
  SubjectArea,
} from "@db-tabula/shared-types";
import {
  Application,
  Container,
  type FederatedPointerEvent,
  Graphics,
  Text,
  TextStyle,
} from "pixi.js";
import { endMarker, foreignKeyCardinality } from "./edge-markers";
import { effectiveBends, routeEdge, segmentMidpoints } from "./edge-route";
import { type ViewBox, boxesIntersect, edgeBounds, nodeBounds } from "./viewport";

const COLORS = {
  bg: 0x0d1117,
  node: 0x1c2230,
  nodeBorder: 0x2b3340,
  header: 0x252d3d,
  accent: 0x5eb1ff,
  pk: 0xf2cc60,
  fk: 0x7ee787,
  text: 0xe6edf3,
  muted: 0x9aa7b4,
  edge: 0x5eb1ff,
  manual: 0xc6a0ff,
  selected: 0xf2cc60,
  handle: 0xf2cc60,
};

const FONT = '"SF Mono", "JetBrains Mono", Menlo, Consolas, monospace';
const HEADER_H = 30;
const ROW_H = 20;
const HANDLE_R = 5;

/** Cap the text rasterisation resolution so memory stays bounded while zoomed. */
const MAX_TEXT_RES = 4;
/** At/above this world scale, render nodes live (crisp); below it, cache them. */
const CACHE_BELOW_SCALE = 1.05;
/** Debounce (ms) before re-tuning resolution after a zoom settles. */
const RECACHE_DELAY = 120;

const headerStyle = new TextStyle({
  fill: COLORS.text,
  fontSize: 13,
  fontFamily: FONT,
  fontWeight: "700",
});

interface NodeView {
  container: Container;
  node: LayoutNode;
  /** Text objects in this node, so their resolution can be tuned on zoom. */
  texts: Text[];
  /** Whether the node is currently cached as a single texture. */
  cached: boolean;
  /** Resolution the node's text was last rasterised at (when uncached). */
  appliedRes: number;
}

/** An edge ready to draw: FK-derived or hand-drawn, with resolved anchors. */
interface InternalEdge {
  id: string;
  from: string;
  to: string;
  enforced: boolean;
  manual: boolean;
  fromAnchor?: EdgeAnchor;
  toAnchor?: EdgeAnchor;
  waypoints?: EdgeWaypoint[];
  /**
   * Bends the auto-layout routed this edge through — present only when it
   * spans several layers. Used while both endpoints are where the layout
   * put them and no bend was placed by hand; see `bendsOf`.
   */
  autoWaypoints?: EdgeWaypoint[];
  style?: EdgeLineStyle;
  color?: string;
  /** Crow's-foot inputs, derived in the core from the schema. */
  fromMany?: boolean;
  optional?: boolean;
}

type AnchorEnd = "from" | "to";

/** A drawn edge plus its endpoints, so it can be viewport-culled. */
interface EdgeView {
  gfx: Graphics;
  from: LayoutNode;
  to: LayoutNode;
  /** Bends, so culling can account for an edge routed outside its tables. */
  waypoints?: readonly EdgeWaypoint[];
}

/** Stable id for an FK-derived edge (survives re-layout). */
function fkEdgeId(e: LayoutEdge): string {
  return `fk:${e.from}>${e.to}:${e.fromColumns.join(",")}>${e.toColumns.join(",")}`;
}

export class ErRenderer {
  private app: Application;
  private world: Container;
  private areasLayer: Container; // subject-area background rects (below edges)
  private edgesLayer: Container;
  private nodesLayer: Container;
  private overlayLayer: Container; // selection outline (not cached)
  private handlesLayer: Container; // endpoint drag handles + delete buttons
  private connectLayer: Container; // rubber-band line while drawing
  private rubber: Graphics;
  private ready = false;
  private destroyed = false;

  // Resolution handling: nodes render live (crisp vector graphics) with text
  // rasterised at a resolution that tracks the zoom. When zoomed out far
  // enough, nodes are cached as single textures instead (perf at scale).
  private dpr = Math.min(window.devicePixelRatio || 1, 2);
  private textRes = 1;
  private cacheNodes = true;
  private recacheTimer: ReturnType<typeof setTimeout> | null = null;

  // Interaction state.
  private panning = false;
  private lastX = 0;
  private lastY = 0;
  private draggingNode: NodeView | null = null;
  private anchorDrag: { edgeId: string; end: AnchorEnd; node: LayoutNode } | null = null;
  private drawing: { from: string; fromAnchor: EdgeAnchor } | null = null;
  private connectMode = false;

  // Scene state.
  private nodeViews = new Map<string, NodeView>();
  private fkEdges: LayoutEdge[] = [];
  /**
   * Tables dragged since the last layout. The layout's routes were computed
   * for where tables *were*; once one moves, a route ending at it would bend
   * through a channel that no longer lines up with anything.
   */
  private movedNodes = new Set<string>();
  private anchors: EdgeAnchorMap = {};
  private notation: ErNotation = "crowsfoot";
  /** Per-table colour overrides, keyed by table name. */
  private nodeColors: Record<string, string> = {};
  /** Whether table/column comments are drawn inside the nodes. */
  private showComments = false;
  /** The waypoint being dragged, if any. */
  private waypointDrag: { edgeId: string; index: number } | null = null;
  private manualEdges: ManualEdge[] = [];
  private internalEdges: InternalEdge[] = [];
  private edgeViews: EdgeView[] = [];
  private selected: string | null = null;
  private extent = { w: 0, h: 0 };
  private onSelect: ((table: string | null) => void) | null = null;
  private onWaypointsChange: ((edgeId: string, waypoints: EdgeWaypoint[]) => void) | null = null;
  private onStyleChange: ((edgeId: string, style: EdgeLineStyle) => void) | null = null;
  /** Asks the host to open a colour picker for an edge or a table. */
  private onPickColor:
    | ((target: { kind: "edge" | "table"; id: string }, gx: number, gy: number) => void)
    | null = null;
  private onAnchorChange: ((edgeId: string, end: AnchorEnd, anchor: EdgeAnchor) => void) | null =
    null;
  private onCreateEdge:
    | ((from: string, to: string, fromAnchor: EdgeAnchor, toAnchor: EdgeAnchor) => void)
    | null = null;
  private onRemoveManualEdge: ((id: string) => void) | null = null;
  private onEdgeClick:
    | ((
        from: string,
        to: string,
        fromCols: string[],
        toCols: string[],
        gx: number,
        gy: number,
      ) => void)
    | null = null;
  private subjectAreas: SubjectArea[] = [];

  constructor() {
    this.app = new Application();
    this.world = new Container();
    this.areasLayer = new Container();
    this.edgesLayer = new Container();
    this.nodesLayer = new Container();
    this.overlayLayer = new Container();
    this.handlesLayer = new Container();
    this.connectLayer = new Container();
    this.rubber = new Graphics();
    this.textRes = this.dpr;
  }

  /** Initialise the Pixi app against a host element (creates the canvas). */
  async init(host: HTMLElement): Promise<void> {
    await this.app.init({
      background: COLORS.bg,
      antialias: true,
      resizeTo: host,
      autoDensity: true,
      resolution: this.dpr,
    });
    // The component may have unmounted while init() was awaiting (React 18
    // StrictMode mounts/unmounts effects twice in dev). Bail out instead of
    // wiring up a renderer that's already been torn down.
    if (this.destroyed) return;
    host.appendChild(this.app.canvas);
    this.app.stage.addChild(this.world);
    this.world.addChild(this.areasLayer);
    this.world.addChild(this.edgesLayer);
    this.world.addChild(this.nodesLayer);
    this.world.addChild(this.overlayLayer);
    this.world.addChild(this.handlesLayer);
    this.connectLayer.addChild(this.rubber);
    this.world.addChild(this.connectLayer);
    this.attachControls();
    this.ready = true;
  }

  /** Register a callback fired when the selected table changes (or clears). */
  setOnSelect(cb: (table: string | null) => void): void {
    this.onSelect = cb;
  }

  /** Register edge-editing callbacks (anchor moves, new/removed connections). */
  setOnEdgeChange(handlers: {
    onAnchorChange?: (edgeId: string, end: AnchorEnd, anchor: EdgeAnchor) => void;
    onWaypointsChange?: (edgeId: string, waypoints: EdgeWaypoint[]) => void;
    onStyleChange?: (edgeId: string, style: EdgeLineStyle) => void;
    onPickColor?: (target: { kind: "edge" | "table"; id: string }, gx: number, gy: number) => void;
    onCreateEdge?: (from: string, to: string, fromAnchor: EdgeAnchor, toAnchor: EdgeAnchor) => void;
    onRemoveManualEdge?: (id: string) => void;
  }): void {
    this.onAnchorChange = handlers.onAnchorChange ?? null;
    this.onWaypointsChange = handlers.onWaypointsChange ?? null;
    this.onStyleChange = handlers.onStyleChange ?? null;
    this.onPickColor = handlers.onPickColor ?? null;
    this.onCreateEdge = handlers.onCreateEdge ?? null;
    this.onRemoveManualEdge = handlers.onRemoveManualEdge ?? null;
  }

  /** Register a callback fired when the user clicks an FK info badge. */
  setOnEdgeClick(
    cb: (
      from: string,
      to: string,
      fromCols: string[],
      toCols: string[],
      gx: number,
      gy: number,
    ) => void,
  ): void {
    this.onEdgeClick = cb;
  }

  /** Push new subject areas — redraws area backgrounds without a full re-layout. */
  setSubjectAreas(areas: SubjectArea[]): void {
    this.subjectAreas = areas;
    this.redrawAreas();
  }

  /** Toggle "connect" mode — drag from one table to another to draw an edge. */
  setConnectMode(on: boolean): void {
    this.connectMode = on;
    if (this.app.renderer) this.app.canvas.style.cursor = on ? "crosshair" : "grab";
    if (!on) {
      this.drawing = null;
      this.clearRubber();
    }
  }

  /**
   * Replace the rendered diagram with a new layout.
   *
   * By default the view is re-fitted to the new content. Pass `fit: false`
   * to keep the current pan/zoom — used when the same schema is re-laid-out
   * (e.g. a column edit) so the user's viewport isn't fought over.
   */
  setLayout(layout: LayoutResult, opts?: { fit?: boolean }): void {
    if (!this.ready) return;
    this.areasLayer.removeChildren();
    this.edgesLayer.removeChildren();
    this.nodesLayer.removeChildren();
    this.overlayLayer.removeChildren();
    this.handlesLayer.removeChildren();
    this.nodeViews.clear();
    this.fkEdges = layout.edges;
    this.movedNodes.clear();
    this.selected = null;
    this.extent = { w: layout.width, h: layout.height };

    for (const n of layout.nodes) this.addNodeView(n);

    this.rebuildEdges();
    this.redrawAreas();
    if (opts?.fit ?? true) {
      this.fit();
    } else {
      // Keep the viewport, but still re-cull and re-tune text resolution for
      // the freshly built nodes.
      this.cull();
      this.refreshResolution();
    }
  }

  /**
   * Apply the current resolution strategy to one node: cache it as a texture
   * when zoomed out (cheap at scale), or render it live with high-resolution
   * text when zoomed in (crisp under magnification). Idempotent.
   */
  private tuneNode(view: NodeView): void {
    if (this.cacheNodes) {
      if (!view.cached) {
        if (view.appliedRes !== this.dpr) {
          for (const t of view.texts) t.resolution = this.dpr;
          view.appliedRes = this.dpr;
        }
        view.container.cacheAsTexture(true);
        view.cached = true;
      }
      return;
    }
    if (view.cached) {
      view.container.cacheAsTexture(false);
      view.cached = false;
    }
    if (view.appliedRes !== this.textRes) {
      for (const t of view.texts) t.resolution = this.textRes;
      view.appliedRes = this.textRes;
    }
  }

  /** Recompute the resolution strategy from the current zoom and apply it. */
  private refreshResolution(): void {
    if (!this.ready) return;
    const scale = this.world.scale.x;
    this.cacheNodes = scale < CACHE_BELOW_SCALE;
    const raw = this.dpr * scale;
    this.textRes = Math.round(Math.min(MAX_TEXT_RES, Math.max(this.dpr, raw)) * 2) / 2;
    for (const view of this.nodeViews.values()) {
      if (view.container.visible) this.tuneNode(view);
    }
  }

  /** Debounce a resolution refresh until a zoom gesture settles. */
  private scheduleRecache(): void {
    if (this.recacheTimer) clearTimeout(this.recacheTimer);
    this.recacheTimer = setTimeout(() => {
      this.recacheTimer = null;
      this.refreshResolution();
    }, RECACHE_DELAY);
  }

  /** Apply per-table colour overrides. */
  setNodeColors(colors: Record<string, string>): void {
    this.nodeColors = colors;
    this.rebuildNodeViews();
  }

  /**
   * Show or hide comments inside the nodes.
   *
   * The caller re-runs the layout with the matching option — comments change
   * node heights, and only the layout can keep nodes from overlapping — and
   * this just tells the renderer to draw them.
   */
  setShowComments(show: boolean): void {
    if (this.showComments === show) return;
    this.showComments = show;
    this.rebuildNodeViews();
  }

  /** Switch the relationship notation drawn at the edge ends. */
  setNotation(notation: ErNotation): void {
    if (this.notation === notation) return;
    this.notation = notation;
    this.redrawEdges();
  }

  /** Apply diagram-only annotations (anchor overrides + hand-drawn edges). */
  setAnnotations(anchors: EdgeAnchorMap, manualEdges: ManualEdge[]): void {
    this.anchors = anchors;
    this.manualEdges = manualEdges;
    this.rebuildEdges();
    this.redrawHandles();
  }

  /** Scale + center the world so the whole diagram is visible. */
  fit(): void {
    const { w, h } = this.extent;
    const sw = this.app.screen.width;
    const sh = this.app.screen.height;
    if (w <= 0 || h <= 0 || sw <= 0 || sh <= 0) return;
    const scale = Math.min(sw / w, sh / h, 1.5) * 0.92;
    this.world.scale.set(scale);
    this.world.position.set((sw - w * scale) / 2, (sh - h * scale) / 2);
    this.cull();
    this.refreshResolution();
  }

  /** Currently selected table, if any. */
  getSelected(): string | null {
    return this.selected;
  }

  // ─── Subject areas ────────────────────────────────────────────────────────

  private redrawAreas(): void {
    this.areasLayer.removeChildren();
    for (const area of this.subjectAreas) {
      const color = hexColor(area.color ?? null) ?? 0x3b82f6;
      let minX = Number.POSITIVE_INFINITY;
      let minY = Number.POSITIVE_INFINITY;
      let maxX = Number.NEGATIVE_INFINITY;
      let maxY = Number.NEGATIVE_INFINITY;
      let found = false;
      for (const tbl of area.tables) {
        const view = this.nodeViews.get(tbl);
        if (!view) continue;
        const n = view.node;
        minX = Math.min(minX, n.x);
        minY = Math.min(minY, n.y);
        maxX = Math.max(maxX, n.x + n.width);
        maxY = Math.max(maxY, n.y + n.height);
        found = true;
      }
      if (!found) continue;
      const pad = 16;
      const g = new Graphics();
      g.roundRect(
        minX - pad,
        minY - pad - 18,
        maxX - minX + pad * 2,
        maxY - minY + pad * 2 + 18,
        12,
      )
        .fill({ color, alpha: 0.08 })
        .stroke({ width: 1.5, color, alpha: 0.3 });
      // Area label
      const label = new Text({
        text: area.name,
        style: new TextStyle({ fill: color, fontSize: 11, fontFamily: FONT, fontWeight: "600" }),
      });
      label.position.set(minX - pad + 6, minY - pad - 16);
      this.areasLayer.addChild(g);
      this.areasLayer.addChild(label);
    }
  }

  // ─── Edges ────────────────────────────────────────────────────────────────

  /** Merge FK edges (with overrides) and hand-drawn edges, then redraw. */
  private addNodeView(n: LayoutNode): void {
    const { container, texts } = drawNode(n, this.nodeColors[n.table], this.showComments);
    container.eventMode = "static";
    container.cursor = "pointer";
    const view: NodeView = { container, node: n, texts, cached: false, appliedRes: this.dpr };
    container.on("pointerdown", (e: FederatedPointerEvent) => this.onNodePointerDown(e, view));
    this.nodeViews.set(n.table, view);
    this.nodesLayer.addChild(container);
  }

  /**
   * Redraw every node in place, keeping its position and the current
   * selection — for changes that alter how a node looks but not where the
   * layout put it.
   */
  private rebuildNodeViews(): void {
    if (!this.ready) return;
    const nodes = [...this.nodeViews.values()].map((v) => v.node);
    const selected = this.selected;
    this.nodesLayer.removeChildren();
    this.nodeViews.clear();
    for (const n of nodes) this.addNodeView(n);
    this.selected = null;
    if (selected) this.select(selected);
    this.cull();
    this.redrawEdges();
    this.redrawHandles();
  }

  private rebuildEdges(): void {
    const fk: InternalEdge[] = this.fkEdges.map((e) => {
      const id = fkEdgeId(e);
      const ov = this.anchors[id];
      return {
        id,
        from: e.from,
        to: e.to,
        enforced: e.enforced,
        manual: false,
        fromAnchor: ov?.from,
        toAnchor: ov?.to,
        waypoints: ov?.waypoints,
        autoWaypoints: e.waypoints,
        style: ov?.style,
        color: ov?.color,
        fromMany: e.fromMany,
        optional: e.optional,
      };
    });
    const manual: InternalEdge[] = this.manualEdges
      .filter((m) => this.nodeViews.has(m.from) && this.nodeViews.has(m.to))
      .map((m) => ({
        id: m.id,
        from: m.from,
        to: m.to,
        enforced: m.enforced,
        manual: true,
        fromAnchor: m.fromAnchor,
        toAnchor: m.toAnchor,
        waypoints: m.waypoints,
        style: m.style,
        color: m.color,
      }));
    this.internalEdges = [...fk, ...manual];
    this.redrawEdges();
  }

  private redrawEdges(): void {
    this.edgesLayer.removeChildren();
    this.edgeViews = [];
    const anySelected = this.selected !== null;
    for (const e of this.internalEdges) {
      const from = this.nodeViews.get(e.from)?.node;
      const to = this.nodeViews.get(e.to)?.node;
      if (!from || !to) continue;
      const connected = !anySelected || e.from === this.selected || e.to === this.selected;
      const gfx = this.drawEdge(e, from, to, connected, anySelected);
      this.edgesLayer.addChild(gfx);
      this.edgeViews.push({ gfx, from, to, waypoints: this.bendsOf(e) });
    }
    // Skip drawing edges that fall outside the current viewport.
    if (this.ready) this.cullEdges(this.viewportBounds());
  }

  /**
   * The bends an edge is drawn through: the ones placed by hand if there are
   * any (an explicitly emptied list included), otherwise the layout's route —
   * but only while neither endpoint has been dragged away from where that
   * route was computed.
   */
  private bendsOf(e: InternalEdge): readonly EdgeWaypoint[] | undefined {
    return effectiveBends(
      e.waypoints,
      e.autoWaypoints,
      this.movedNodes.has(e.from) || this.movedNodes.has(e.to),
    );
  }

  /**
   * Resolve both endpoints of an edge to anchors. An auto anchor faces the
   * nearest bend when the edge has any — a routed edge leaves its table
   * toward its first bend, not toward the far table it will reach eventually.
   */
  private edgeAnchors(e: InternalEdge, from: LayoutNode, to: LayoutNode): [EdgeAnchor, EdgeAnchor] {
    const bends = this.bendsOf(e) ?? [];
    const centre = (n: LayoutNode) => ({ x: n.x + n.width / 2, y: n.y + n.height / 2 });
    const fromToward = bends[0] ?? centre(to);
    const toToward = bends[bends.length - 1] ?? centre(from);
    return [
      this.endAnchor(from, fromToward, e.fromAnchor),
      this.endAnchor(to, toToward, e.toAnchor),
    ];
  }

  /** Resolve an edge endpoint to an anchor (override, or the side facing `toward`). */
  private endAnchor(
    self: LayoutNode,
    toward: { x: number; y: number },
    override?: EdgeAnchor,
  ): EdgeAnchor {
    if (override) return override;
    const sx = self.x + self.width / 2;
    const sy = self.y + self.height / 2;
    const ox = toward.x;
    const oy = toward.y;
    const dx = ox - sx;
    const dy = oy - sy;
    if (Math.abs(dx) >= Math.abs(dy)) {
      return { side: dx >= 0 ? "right" : "left", offset: 0.5 };
    }
    return { side: dy >= 0 ? "bottom" : "top", offset: 0.5 };
  }

  private drawEdge(
    e: InternalEdge,
    from: LayoutNode,
    to: LayoutNode,
    connected: boolean,
    anySelected: boolean,
  ): Graphics {
    const [fa, ta] = this.edgeAnchors(e, from, to);
    const p0 = anchorPoint(from, fa);
    const p3 = anchorPoint(to, ta);

    const pts = routeEdge(p0, p3, this.bendsOf(e) ?? [], e.style ?? "curved");

    const g = new Graphics();
    // A chosen colour wins over the kind-based default; the defaults still
    // distinguish enforced, soft and hand-drawn edges when none is set.
    const color =
      hexColor(e.color) ?? (e.manual ? COLORS.manual : e.enforced ? COLORS.edge : COLORS.muted);
    if (e.enforced) {
      g.moveTo(pts[0][0], pts[0][1]);
      for (let i = 1; i < pts.length; i++) g.lineTo(pts[i][0], pts[i][1]);
    } else {
      // Dashed (soft / hand-drawn reference): stroke alternating segments.
      for (let i = 0; i + 1 < pts.length; i++) {
        if (i % 2 === 0) g.moveTo(pts[i][0], pts[i][1]).lineTo(pts[i + 1][0], pts[i + 1][1]);
      }
    }
    const highlighted = anySelected && connected;
    const alpha = anySelected && !connected ? 0.2 : 0.75;
    g.stroke({ width: highlighted ? 2.5 : 1.5, color, alpha });

    this.drawEndMarkers(g, e, pts, color, alpha);
    return g;
  }

  /**
   * Relationship notation at both ends.
   *
   * The inward direction comes from the route's own first/last step rather
   * than the anchor normal, so a marker lines up with the stroke even where a
   * bend pulls the line away immediately — which is exactly where an
   * axis-assuming marker would sit crooked.
   *
   * A hand-drawn edge carries no cardinality (it is not a foreign key and the
   * schema says nothing about it), so it keeps the plain dot.
   */
  private drawEndMarkers(
    g: Graphics,
    e: InternalEdge,
    pts: Array<[number, number]>,
    color: number,
    alpha: number,
  ): void {
    const head = pts[0];
    const tail = pts[pts.length - 1];
    if (this.notation === "none" || e.manual || e.fromMany === undefined) {
      if (e.enforced) g.circle(tail[0], tail[1], 3).fill({ color, alpha });
      else g.circle(tail[0], tail[1], 3).stroke({ width: 1.2, color, alpha });
      return;
    }

    const card = foreignKeyCardinality({ fromMany: e.fromMany, optional: e.optional ?? false });
    const inward = (a: [number, number], b: [number, number]) => {
      const dx = b[0] - a[0];
      const dy = b[1] - a[1];
      return Math.hypot(dx, dy) < 1e-6 ? { dx: 1, dy: 0 } : { dx, dy };
    };
    const atFrom = inward(head, pts[Math.min(1, pts.length - 1)]);
    const atTo = inward(tail, pts[Math.max(0, pts.length - 2)]);

    for (const [p, dir, c] of [
      [head, atFrom, card.from],
      [tail, atTo, card.to],
    ] as const) {
      const m = endMarker(this.notation, c, p[0], p[1], dir.dx, dir.dy);
      for (const line of m.lines) {
        g.moveTo(line[0][0], line[0][1]);
        for (let i = 1; i < line.length; i++) g.lineTo(line[i][0], line[i][1]);
        g.stroke({ width: 1.5, color, alpha });
      }
      for (const circle of m.circles) {
        g.circle(circle.x, circle.y, circle.r).stroke({ width: 1.4, color, alpha });
      }
      if (m.label) this.addMultiplicityLabel(m.label.text, m.label.x, m.label.y, color, alpha);
    }
  }

  /** UML multiplicity text, drawn into the edge layer beside its end. */
  private addMultiplicityLabel(
    text: string,
    x: number,
    y: number,
    color: number,
    alpha: number,
  ): void {
    const t = new Text({
      text,
      style: new TextStyle({ fill: color, fontSize: 10, fontFamily: FONT }),
    });
    t.alpha = alpha;
    t.position.set(x - t.width / 2, y - t.height / 2);
    this.edgesLayer.addChild(t);
  }

  // ─── Selection ──────────────────────────────────────────────────────────

  private select(table: string | null): void {
    if (this.selected === table) return;
    this.selected = table;
    // Dim unrelated nodes; keep the selected and its neighbours bright.
    const related = this.relatedTables(table);
    for (const [name, view] of this.nodeViews) {
      view.container.alpha = table === null || related.has(name) ? 1 : 0.35;
    }
    this.drawSelectionOutline();
    this.redrawEdges();
    this.redrawHandles();
    this.onSelect?.(table);
  }

  private relatedTables(table: string | null): Set<string> {
    const set = new Set<string>();
    if (table === null) return set;
    set.add(table);
    for (const e of this.internalEdges) {
      if (e.from === table) set.add(e.to);
      if (e.to === table) set.add(e.from);
    }
    return set;
  }

  private drawSelectionOutline(): void {
    this.overlayLayer.removeChildren();
    if (this.selected === null) return;
    const view = this.nodeViews.get(this.selected);
    if (!view) return;
    const { x, y, width, height } = view.node;
    const g = new Graphics();
    g.roundRect(x - 2, y - 2, width + 4, height + 4, 10).stroke({
      width: 2,
      color: COLORS.selected,
      alpha: 0.9,
    });
    this.overlayLayer.addChild(g);
  }

  // ─── Edge handles ─────────────────────────────────────────────────────────

  /** Draw drag handles on the endpoints of the selected table's edges. */
  private redrawHandles(): void {
    this.handlesLayer.removeChildren();
    if (this.selected === null) return;
    // The selected table's own colour control, at its top-right corner. It
    // lives in this layer, so it is drawn here: anything added to the layer
    // elsewhere is wiped by the `removeChildren` above on the next redraw.
    const node = this.nodeViews.get(this.selected)?.node;
    if (node) {
      this.addColorHandle(
        { kind: "table", id: this.selected },
        node.x + node.width - 2,
        node.y - 8,
      );
    }
    for (const e of this.internalEdges) {
      if (e.from !== this.selected && e.to !== this.selected) continue;
      const from = this.nodeViews.get(e.from)?.node;
      const to = this.nodeViews.get(e.to)?.node;
      if (!from || !to) continue;
      const [fa, ta] = this.edgeAnchors(e, from, to);
      this.addHandle(e.id, "from", anchorPoint(from, fa));
      this.addHandle(e.id, "to", anchorPoint(to, ta));
      // Bend handles: one draggable dot per waypoint, plus a small "+" in
      // each gap that inserts a new one there. Showing the inserters only for
      // the selected table's edges keeps the canvas quiet — otherwise every
      // edge on screen would sprout controls.
      const pf0 = anchorPoint(from, fa);
      const pt0 = anchorPoint(to, ta);
      const waypoints = this.bendsOf(e) ?? [];
      waypoints.forEach((w, i) => this.addWaypointHandle(e.id, i, w));
      for (const m of segmentMidpoints(pf0, pt0, waypoints)) {
        this.addInsertHandle(e.id, m.index, m.x, m.y);
      }
      // Curve/straight toggle, parked just off the first gap so it does not
      // collide with the insert handle sitting on it.
      const first = segmentMidpoints(pf0, pt0, waypoints)[0];
      if (first) {
        this.addStyleHandle(e.id, e.style ?? "curved", first.x, first.y - 16);
        this.addColorHandle({ kind: "edge", id: e.id }, first.x + 18, first.y - 16);
      }

      if (e.manual) {
        // Delete button for hand-drawn edges, offset from the bend controls.
        const pf = anchorPoint(from, fa);
        const pt = anchorPoint(to, ta);
        this.addDeleteHandle(e.id, (pf.x + pt.x) / 2, (pf.y + pt.y) / 2 - 16);
      } else if (e.enforced) {
        // Info badge on enforced FK edges at the 1/3 point of the bezier.
        const pf = anchorPoint(from, fa);
        const pt = anchorPoint(to, ta);
        const mx = pf.x * 0.67 + pt.x * 0.33;
        const my = pf.y * 0.67 + pt.y * 0.33;
        this.addInfoHandle(e, mx, my);
      }
    }
  }

  private addHandle(edgeId: string, end: AnchorEnd, p: { x: number; y: number }): void {
    const g = new Graphics();
    g.circle(0, 0, HANDLE_R)
      .fill({ color: COLORS.handle })
      .stroke({ width: 1.5, color: COLORS.bg });
    g.position.set(p.x, p.y);
    g.eventMode = "static";
    g.cursor = "move";
    const node = this.nodeViews.get(
      end === "from" ? this.edgeNode(edgeId, "from") : this.edgeNode(edgeId, "to"),
    )?.node;
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      if (node) this.anchorDrag = { edgeId, end, node };
    });
    this.handlesLayer.addChild(g);
  }

  /**
   * A placed bend: drag to move it, double-click to remove it.
   *
   * Square rather than round so it reads as a different kind of control from
   * the round endpoint anchors — the two sit on the same line and do
   * different things.
   */
  private addWaypointHandle(edgeId: string, index: number, w: EdgeWaypoint): void {
    const g = new Graphics();
    g.rect(-HANDLE_R, -HANDLE_R, HANDLE_R * 2, HANDLE_R * 2)
      .fill({ color: COLORS.handle })
      .stroke({ width: 1.5, color: COLORS.bg });
    g.position.set(w.x, w.y);
    g.eventMode = "static";
    g.cursor = "move";
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      this.waypointDrag = { edgeId, index };
    });
    g.on("pointertap", (e: FederatedPointerEvent) => {
      // Pixi reports the click count the same way the DOM does.
      if ((e.detail ?? 1) < 2) return;
      e.stopPropagation();
      this.removeWaypoint(edgeId, index);
    });
    this.handlesLayer.addChild(g);
  }

  /** A "+" in a gap between route points: click to put a bend there. */
  private addInsertHandle(edgeId: string, index: number, x: number, y: number): void {
    const g = new Graphics();
    const r = 2.5;
    g.circle(0, 0, HANDLE_R)
      .fill({ color: COLORS.bg, alpha: 0.85 })
      .stroke({ width: 1.2, color: COLORS.handle, alpha: 0.9 });
    g.moveTo(-r, 0).lineTo(r, 0).moveTo(0, -r).lineTo(0, r);
    g.stroke({ width: 1.2, color: COLORS.handle, alpha: 0.9 });
    g.position.set(x, y);
    g.eventMode = "static";
    g.cursor = "copy";
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      const next = this.waypointsOf(edgeId).slice();
      next.splice(index, 0, { x, y });
      this.setWaypointsLocal(edgeId, next);
      this.onWaypointsChange?.(edgeId, next);
      // Grab the new bend straight away, so placing and positioning it is one
      // gesture rather than click-then-find-the-handle.
      this.waypointDrag = { edgeId, index };
      this.redrawEdges();
      this.redrawHandles();
    });
    this.handlesLayer.addChild(g);
  }

  /**
   * The bends an edit starts from. For an edge still on its layout route
   * that is the route itself, so dragging one of its bends turns the whole
   * route into hand-placed bends rather than throwing it away.
   */
  private waypointsOf(edgeId: string): EdgeWaypoint[] {
    const edge = this.internalEdges.find((e) => e.id === edgeId);
    return edge ? (this.bendsOf(edge) ?? []).map((w) => ({ ...w })) : [];
  }

  private setWaypointsLocal(edgeId: string, waypoints: EdgeWaypoint[]): void {
    const edge = this.internalEdges.find((e) => e.id === edgeId);
    if (edge) edge.waypoints = waypoints;
  }

  private removeWaypoint(edgeId: string, index: number): void {
    const next = this.waypointsOf(edgeId).filter((_, i) => i !== index);
    this.setWaypointsLocal(edgeId, next);
    this.onWaypointsChange?.(edgeId, next);
    this.redrawEdges();
    this.redrawHandles();
  }

  /**
   * Toggles this connector between a curve and straight segments.
   *
   * Per connector rather than per diagram: which one reads better depends on
   * the individual line — a hand-routed edge wants segments that go exactly
   * where its bends are, while an untouched one looks better curved.
   */
  private addStyleHandle(edgeId: string, style: EdgeLineStyle, x: number, y: number): void {
    const g = new Graphics();
    g.circle(0, 0, HANDLE_R + 1)
      .fill({ color: COLORS.bg })
      .stroke({ width: 1.2, color: COLORS.handle });
    // The glyph shows what pressing it gives you: a corner when curved, an
    // arc when straight.
    if (style === "curved") g.moveTo(-3.5, 2.5).lineTo(0, -2.5).lineTo(3.5, 2.5);
    else g.moveTo(-3.5, 2.5).quadraticCurveTo(0, -4, 3.5, 2.5);
    g.stroke({ width: 1.3, color: COLORS.handle });
    g.position.set(x, y);
    g.eventMode = "static";
    g.cursor = "pointer";
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      const next: EdgeLineStyle = style === "curved" ? "straight" : "curved";
      const edge = this.internalEdges.find((x2) => x2.id === edgeId);
      if (edge) edge.style = next;
      this.onStyleChange?.(edgeId, next);
      this.redrawEdges();
      this.redrawHandles();
    });
    this.handlesLayer.addChild(g);
  }

  /** Opens the host's colour picker for an edge or a table. */
  private addColorHandle(
    target: { kind: "edge" | "table"; id: string },
    x: number,
    y: number,
  ): void {
    const g = new Graphics();
    g.circle(0, 0, HANDLE_R + 1)
      .fill({ color: COLORS.bg })
      .stroke({ width: 1.2, color: COLORS.handle });
    g.circle(0, 0, 2.6).fill({ color: COLORS.handle });
    g.position.set(x, y);
    g.eventMode = "static";
    g.cursor = "pointer";
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      this.onPickColor?.(target, e.global.x, e.global.y);
    });
    this.handlesLayer.addChild(g);
  }

  private addDeleteHandle(edgeId: string, x: number, y: number): void {
    const g = new Graphics();
    g.circle(0, 0, HANDLE_R + 1)
      .fill({ color: COLORS.bg })
      .stroke({ width: 1.5, color: COLORS.manual });
    const r = 2.5;
    g.moveTo(-r, -r)
      .lineTo(r, r)
      .moveTo(r, -r)
      .lineTo(-r, r)
      .stroke({ width: 1.5, color: COLORS.manual });
    g.position.set(x, y);
    g.eventMode = "static";
    g.cursor = "pointer";
    g.on("pointerdown", (e: FederatedPointerEvent) => {
      e.stopPropagation();
      this.onRemoveManualEdge?.(edgeId);
    });
    this.handlesLayer.addChild(g);
  }

  private addInfoHandle(e: InternalEdge, x: number, y: number): void {
    const fkEdge = this.fkEdges.find((f) => f.from === e.from && f.to === e.to);
    if (!fkEdge) return;
    const g = new Graphics();
    g.circle(0, 0, HANDLE_R + 1)
      .fill({ color: COLORS.bg })
      .stroke({ width: 1.5, color: COLORS.edge });
    const dot = new Graphics();
    dot.circle(0, -2, 1).fill({ color: COLORS.edge });
    dot.rect(-0.8, -0.5, 1.6, 4).fill({ color: COLORS.edge });
    g.position.set(x, y);
    g.eventMode = "static";
    g.cursor = "pointer";
    g.on("pointerdown", (ev: FederatedPointerEvent) => {
      ev.stopPropagation();
      this.onEdgeClick?.(
        e.from,
        e.to,
        fkEdge.fromColumns,
        fkEdge.toColumns,
        ev.global.x,
        ev.global.y,
      );
    });
    g.addChild(dot);
    this.handlesLayer.addChild(g);
  }

  private edgeNode(edgeId: string, end: AnchorEnd): string {
    const e = this.internalEdges.find((x) => x.id === edgeId);
    return e ? (end === "from" ? e.from : e.to) : "";
  }

  // ─── Culling ──────────────────────────────────────────────────────────────

  /** The viewport rectangle in world coordinates, padded by a small margin. */
  private viewportBounds(): ViewBox {
    const sw = this.app.screen.width;
    const sh = this.app.screen.height;
    const s = this.world.scale.x;
    const m = 80;
    return {
      minX: (-this.world.x - m) / s,
      minY: (-this.world.y - m) / s,
      maxX: (sw - this.world.x + m) / s,
      maxY: (sh - this.world.y + m) / s,
    };
  }

  /** Hide nodes and edges fully outside the viewport (cheap visibility toggle). */
  private cull(): void {
    const vp = this.viewportBounds();
    for (const view of this.nodeViews.values()) {
      const { container, node } = view;
      const visible = boxesIntersect(nodeBounds(node), vp);
      const wasVisible = container.visible;
      container.visible = visible;
      // Bring a newly-revealed node up to the current resolution strategy.
      if (visible && !wasVisible) this.tuneNode(view);
    }
    this.cullEdges(vp);
  }

  /** Hide edges whose endpoint span lies entirely outside the viewport. */
  private cullEdges(vp: ViewBox): void {
    for (const e of this.edgeViews) {
      e.gfx.visible = boxesIntersect(edgeBounds(e.from, e.to, e.waypoints), vp);
    }
  }

  // ─── Controls ─────────────────────────────────────────────────────────────

  private toWorld(gx: number, gy: number): { x: number; y: number } {
    return {
      x: (gx - this.world.x) / this.world.scale.x,
      y: (gy - this.world.y) / this.world.scale.y,
    };
  }

  private nodeAt(wx: number, wy: number): NodeView | null {
    let hit: NodeView | null = null;
    for (const view of this.nodeViews.values()) {
      const n = view.node;
      if (wx >= n.x && wx <= n.x + n.width && wy >= n.y && wy <= n.y + n.height) hit = view;
    }
    return hit;
  }

  /** Snap a world point to the nearest side of a node → anchor {side, offset}. */
  private nearestSideAnchor(n: LayoutNode, wx: number, wy: number): EdgeAnchor {
    const l = Math.abs(wx - n.x);
    const r = Math.abs(n.x + n.width - wx);
    const t = Math.abs(wy - n.y);
    const b = Math.abs(n.y + n.height - wy);
    const min = Math.min(l, r, t, b);
    const clamp = (v: number) => Math.max(0.04, Math.min(0.96, v));
    let side: EdgeSide;
    let offset: number;
    if (min === t) {
      side = "top";
      offset = clamp((wx - n.x) / n.width);
    } else if (min === b) {
      side = "bottom";
      offset = clamp((wx - n.x) / n.width);
    } else if (min === l) {
      side = "left";
      offset = clamp((wy - n.y) / n.height);
    } else {
      side = "right";
      offset = clamp((wy - n.y) / n.height);
    }
    return { side, offset };
  }

  private setEdgeAnchorLocal(edgeId: string, end: AnchorEnd, anchor: EdgeAnchor): void {
    const e = this.internalEdges.find((x) => x.id === edgeId);
    if (!e) return;
    if (end === "from") e.fromAnchor = anchor;
    else e.toAnchor = anchor;
  }

  private clearRubber(): void {
    this.rubber.clear();
  }

  private updateRubber(wx: number, wy: number): void {
    if (!this.drawing) return;
    const fromNode = this.nodeViews.get(this.drawing.from)?.node;
    if (!fromNode) return;
    const p = anchorPoint(fromNode, this.drawing.fromAnchor);
    this.rubber.clear();
    this.rubber
      .moveTo(p.x, p.y)
      .lineTo(wx, wy)
      .stroke({ width: 2, color: COLORS.manual, alpha: 0.9 });
    this.rubber.circle(wx, wy, 4).fill({ color: COLORS.manual, alpha: 0.9 });
  }

  private attachControls(): void {
    const canvas = this.app.canvas;
    canvas.style.cursor = "grab";

    this.app.stage.eventMode = "static";
    this.app.stage.hitArea = this.app.screen;
    this.app.stage.on("pointerdown", (e: FederatedPointerEvent) => {
      // Reached the stage → background press (nodes/handles stop propagation).
      this.panning = true;
      this.lastX = e.global.x;
      this.lastY = e.global.y;
      canvas.style.cursor = "grabbing";
      this.select(null);
    });
    this.app.stage.on("pointermove", (e: FederatedPointerEvent) => this.onPointerMove(e));
    this.app.stage.on("pointerup", (e: FederatedPointerEvent) => this.onPointerUp(e));
    this.app.stage.on("pointerupoutside", (e: FederatedPointerEvent) => this.onPointerUp(e));

    canvas.addEventListener(
      "wheel",
      (ev: WheelEvent) => {
        ev.preventDefault();
        const factor = ev.deltaY < 0 ? 1.1 : 1 / 1.1;
        const rect = canvas.getBoundingClientRect();
        const px = ev.clientX - rect.left;
        const py = ev.clientY - rect.top;
        const wx = (px - this.world.x) / this.world.scale.x;
        const wy = (py - this.world.y) / this.world.scale.y;
        const next = Math.min(Math.max(this.world.scale.x * factor, 0.1), 4);
        this.world.scale.set(next);
        this.world.position.set(px - wx * next, py - wy * next);
        this.cull();
        this.scheduleRecache();
      },
      { passive: false },
    );
  }

  private onNodePointerDown(e: FederatedPointerEvent, view: NodeView): void {
    e.stopPropagation(); // don't let the stage start a pan
    if (this.connectMode) {
      // Begin drawing a hand-made connection from this table's nearest side.
      const w = this.toWorld(e.global.x, e.global.y);
      this.drawing = {
        from: view.node.table,
        fromAnchor: this.nearestSideAnchor(view.node, w.x, w.y),
      };
      return;
    }
    this.select(view.node.table);
    this.draggingNode = view;
    this.lastX = e.global.x;
    this.lastY = e.global.y;
    this.app.canvas.style.cursor = "grabbing";
  }

  private onPointerMove(e: FederatedPointerEvent): void {
    if (this.waypointDrag) {
      const w = this.toWorld(e.global.x, e.global.y);
      const { edgeId, index } = this.waypointDrag;
      const next = this.waypointsOf(edgeId).slice();
      if (next[index]) {
        next[index] = { x: w.x, y: w.y };
        this.setWaypointsLocal(edgeId, next);
        this.redrawEdges();
        this.redrawHandles();
      }
      return;
    }
    if (this.anchorDrag) {
      const w = this.toWorld(e.global.x, e.global.y);
      const anchor = this.nearestSideAnchor(this.anchorDrag.node, w.x, w.y);
      this.setEdgeAnchorLocal(this.anchorDrag.edgeId, this.anchorDrag.end, anchor);
      this.redrawEdges();
      this.redrawHandles();
      return;
    }
    if (this.drawing) {
      const w = this.toWorld(e.global.x, e.global.y);
      this.updateRubber(w.x, w.y);
      return;
    }
    if (this.draggingNode) {
      const s = this.world.scale.x;
      const dx = (e.global.x - this.lastX) / s;
      const dy = (e.global.y - this.lastY) / s;
      this.lastX = e.global.x;
      this.lastY = e.global.y;
      const n = this.draggingNode.node;
      n.x += dx;
      n.y += dy;
      this.movedNodes.add(n.table);
      this.draggingNode.container.position.set(n.x, n.y);
      this.drawSelectionOutline();
      this.redrawEdges();
      this.redrawHandles();
      return;
    }
    if (this.panning) {
      this.world.x += e.global.x - this.lastX;
      this.world.y += e.global.y - this.lastY;
      this.lastX = e.global.x;
      this.lastY = e.global.y;
      this.cull();
    }
  }

  private onPointerUp(e: FederatedPointerEvent): void {
    if (this.waypointDrag) {
      const { edgeId } = this.waypointDrag;
      // Committed on release, not on every move: a drag would otherwise write
      // a session save per pointer event.
      this.onWaypointsChange?.(edgeId, this.waypointsOf(edgeId));
      this.waypointDrag = null;
    }
    if (this.anchorDrag) {
      const edge = this.internalEdges.find((x) => x.id === this.anchorDrag?.edgeId);
      const anchor = edge && (this.anchorDrag.end === "from" ? edge.fromAnchor : edge.toAnchor);
      if (anchor) this.onAnchorChange?.(this.anchorDrag.edgeId, this.anchorDrag.end, anchor);
      this.anchorDrag = null;
    }
    if (this.drawing) {
      const w = this.toWorld(e.global.x, e.global.y);
      const target = this.nodeAt(w.x, w.y);
      if (target && target.node.table !== this.drawing.from) {
        const toAnchor = this.nearestSideAnchor(target.node, w.x, w.y);
        this.onCreateEdge?.(
          this.drawing.from,
          target.node.table,
          this.drawing.fromAnchor,
          toAnchor,
        );
      }
      this.drawing = null;
      this.clearRubber();
    }
    this.panning = false;
    this.draggingNode = null;
    this.app.canvas.style.cursor = this.connectMode ? "crosshair" : "grab";
  }

  destroy(): void {
    if (this.destroyed) return;
    this.destroyed = true;
    this.ready = false;
    if (this.recacheTimer) clearTimeout(this.recacheTimer);
    // `init()` is async; if we're torn down before it resolves the Pixi app
    // was never initialised (no renderer) and `destroy()` would throw. Guard
    // on `renderer` and swallow any teardown error so React effect cleanup
    // never propagates an exception (which would blank the whole page).
    try {
      if (this.app.renderer) this.app.destroy(true, { children: true });
    } catch (e) {
      console.error("ER renderer destroy failed", e);
    }
  }
}

/** Parse a `#rrggbb` colour to a Pixi numeric colour, or `null` if invalid. */
function hexColor(hex: string | null | undefined): number | null {
  if (!hex) return null;
  const m = /^#?([0-9a-fA-F]{6})$/.exec(hex);
  return m ? Number.parseInt(m[1], 16) : null;
}

/** A point on a node's side, plus the outward normal of that side. */
function anchorPoint(
  n: LayoutNode,
  a: EdgeAnchor,
): { x: number; y: number; nx: number; ny: number } {
  switch (a.side) {
    case "top":
      return { x: n.x + a.offset * n.width, y: n.y, nx: 0, ny: -1 };
    case "bottom":
      return { x: n.x + a.offset * n.width, y: n.y + n.height, nx: 0, ny: 1 };
    case "left":
      return { x: n.x, y: n.y + a.offset * n.height, nx: -1, ny: 0 };
    case "right":
      return { x: n.x + n.width, y: n.y + a.offset * n.height, nx: 1, ny: 0 };
  }
}

function drawNode(
  n: LayoutNode,
  override?: string,
  showComments = false,
): { container: Container; texts: Text[] } {
  const c = new Container();
  c.position.set(n.x, n.y);
  const texts: Text[] = [];

  // A colour chosen for this table wins over the one its subject area
  // implies — the override exists precisely to say "not that one".
  const area = hexColor(override) ?? hexColor(n.areaColor);
  const headerFill = area ?? COLORS.header;
  const accent = area ?? COLORS.accent;
  const border = area ?? COLORS.nodeBorder;

  const g = new Graphics();
  g.roundRect(0, 0, n.width, n.height, 8).fill(COLORS.node).stroke({ width: 1, color: border });
  g.roundRect(0, 0, n.width, HEADER_H, 8).fill(headerFill);
  g.rect(0, HEADER_H - 8, n.width, 8).fill(headerFill);
  g.moveTo(0, HEADER_H).lineTo(n.width, HEADER_H).stroke({ width: 1, color: accent });
  c.addChild(g);

  const title = new Text({ text: n.table, style: headerStyle });
  title.position.set(10, (HEADER_H - title.height) / 2);
  c.addChild(title);
  texts.push(title);

  const pk = new Set(n.primaryKey);
  const fk = new Set(n.foreignKeyColumns);
  const commentStyle = new TextStyle({
    fill: COLORS.muted,
    fontSize: 10,
    fontFamily: FONT,
    fontStyle: "italic",
  });

  // Rows are laid out with a running cursor rather than an index, because a
  // comment line takes a row of its own and would otherwise push every
  // following column out of its slot.
  let row = 0;
  const place = (t: Text) => {
    t.position.set(10, HEADER_H + 4 + row * ROW_H);
    c.addChild(t);
    texts.push(t);
    row += 1;
  };

  if (showComments && n.comment) {
    place(new Text({ text: n.comment, style: commentStyle }));
  }

  n.columns.forEach((line, i) => {
    const colName = line.split(":")[0]?.trim() ?? "";
    const marker = pk.has(colName) ? "● " : fk.has(colName) ? "◆ " : "";
    place(
      new Text({
        text: marker + line,
        style: new TextStyle({
          fill: pk.has(colName) ? COLORS.pk : fk.has(colName) ? COLORS.fk : COLORS.muted,
          fontSize: 11,
          fontFamily: FONT,
        }),
      }),
    );
    const comment = showComments ? (n.columnComments?.[i] ?? "") : "";
    if (comment) place(new Text({ text: `    ${comment}`, style: commentStyle }));
  });

  return { container: c, texts };
}
