// ─── Schema IR types ──────────────────────────────────────────────────────
// Defined here (not re-exported from core-wasm) so TS code never depends on
// the WASM pkg for types. The WASM pkg exports only runtime functions.

export interface Schema {
  name: string;
  tables: Table[];
  enums: EnumType[];
  references: SoftReference[];
  functions?: Function[];
  triggers?: Trigger[];
  subjectAreas?: SubjectArea[];
  warnings: Warning[];
}

/** A named, visual grouping of tables (DBML `TableGroup` / DrawDB area). */
export interface SubjectArea {
  name: string;
  /** Display colour (e.g. `#1d4ed8`); the layout engine fills one if absent. */
  color?: string;
  tables: string[];
}

/** A stored database function/routine. */
export interface Function {
  name: string;
  params?: string;
  returns?: string;
  language?: string;
  body: string;
}

export type TriggerTiming = "before" | "after" | "insteadOf";
export type TriggerForEach = "row" | "statement";
export type TriggerEvent = "insert" | "delete" | "truncate" | { update: { columns: string[] } };

export interface Trigger {
  name: string;
  table: string;
  timing: TriggerTiming;
  events: TriggerEvent[];
  forEach: TriggerForEach;
  when?: string;
  action: string;
}

export interface Table {
  name: string;
  schema?: string;
  columns: Column[];
  primaryKey?: PrimaryKey;
  indexes: Index[];
  foreignKeys: ForeignKey[];
  checks: CheckConstraint[];
  comment?: string;
}

export interface Column {
  name: string;
  canonicalType: CanonicalType;
  nativeType: string;
  nullable: boolean;
  default?: string;
  isAutoIncrement: boolean;
  generated?: GeneratedColumn;
  comment?: string;
}

export type CanonicalType =
  | { kind: "int"; size: "small" | "regular" | "big"; signed: boolean }
  | { kind: "float"; precision: "single" | "double" }
  | { kind: "decimal"; precision: number; scale: number }
  | { kind: "text"; max?: number }
  | { kind: "bool" }
  | { kind: "dateTime"; withTz: boolean; precision: number }
  | { kind: "date" }
  | { kind: "time"; withTz: boolean; precision: number }
  | { kind: "json" }
  | { kind: "uuid" }
  | { kind: "binary"; max?: number }
  | { kind: "enum"; name: string }
  | { kind: "array"; element: CanonicalType }
  | { kind: "custom"; raw: string };

export interface GeneratedColumn {
  expression: string;
  stored: boolean;
}

export interface PrimaryKey {
  columns: string[];
  name?: string;
}

export interface Index {
  name?: string;
  columns: string[];
  unique: boolean;
  partialPredicate?: string;
}

export interface ForeignKey {
  name?: string;
  columns: string[];
  refTable: string;
  refSchema?: string;
  refColumns: string[];
  onDelete?: ReferentialAction;
  onUpdate?: ReferentialAction;
  /** Enforced DB constraint (`->`) vs. soft/logical reference (`~>`). */
  enforced: boolean;
}

export type ReferentialAction = "cascade" | "setNull" | "setDefault" | "restrict" | "noAction";

export interface CheckConstraint {
  name?: string;
  expression: string;
}

export interface EnumType {
  name: string;
  schema?: string;
  values: string[];
}

export interface Reference {
  fromTable: string;
  fromSchema?: string;
  fromColumns: string[];
  toTable: string;
  toSchema?: string;
  toColumns: string[];
  onDelete?: ReferentialAction;
  onUpdate?: ReferentialAction;
}

export interface Warning {
  severity: "info" | "warning" | "error";
  category: "lossyConversion" | "unsupportedFeature" | "ambiguousType" | "parseError";
  message: string;
  location?: string;
}

// ─── Schema lint (design-rule engine) ────────────────────────────────────

/** Severity shared by conversion warnings and lint findings. */
export type Severity = "info" | "warning" | "error";

/** A single design-rule violation found by the lint engine. */
export interface LintFinding {
  /** The rule id that produced this finding (e.g. `naming-convention-column`). */
  rule: string;
  severity: Severity;
  message: string;
  table?: string;
  column?: string;
  /** An optional human-readable suggestion for how to fix it. */
  hint?: string;
}

// ─── AI design review (`ai_review` in the core) ──────────────────────────

/** What an AI review finding is about. */
export type AiCategory =
  | "naming"
  | "normalization"
  | "relationship"
  | "type"
  | "index"
  | "constraint"
  | "other";

/**
 * A validated finding from the model. Same shape as {@link LintFinding} so the
 * review UI can render both; `rule` is `ai/<category>` and `hint` is the
 * model's suggested fix. Never `error` severity — that is reserved for the
 * deterministic rules.
 */
export interface AiFinding extends LintFinding {
  rule: `ai/${AiCategory}`;
  severity: "info" | "warning";
  source: "ai";
}

/** Options for `aiReviewChunks`. */
export interface AiReviewOptions {
  /** Digest budget per chunk in estimated tokens (default 2500). */
  maxTokens?: number;
  /** Language the model writes `msg` / `fix` in (default `"en"`). */
  locale?: "en" | "ja";
}

/** One independent model call: ready-to-send prompts plus what they cover. */
export interface ReviewChunk {
  index: number;
  /** System prompt (legend, output format, constraints, one example). */
  system: string;
  /** User text: the compact digest of this chunk's tables. */
  prompt: string;
  /** Tables reviewed in this chunk (context-only `~T` tables excluded). */
  tables: string[];
  /** Estimated tokens of `prompt`. */
  estTokens: number;
}

/** Outcome of validating one (or, merged, several) model answers. */
export interface AiReviewParseResult {
  findings: AiFinding[];
  /** Entries discarded: malformed, hallucinated, duplicate, lint overlap, over the cap. */
  dropped: number;
  /** No JSON could be read; show the raw model text instead. */
  rawFallback: boolean;
}

/** How strongly the evidence supports an inferred relationship. */
export type RelationConfidence = "low" | "medium" | "high";

/**
 * One reason an undeclared relationship was inferred. Structured (tagged by
 * `kind`) so the UI can word it in its own language.
 */
export type RelationEvidence =
  | { kind: "namesTable"; stem: string }
  | { kind: "namesTableWithRole"; role: string; stem: string }
  | { kind: "sameNameAsKey" }
  | { kind: "parentOfSameTable" }
  | { kind: "namesTablePrefix"; stem: string }
  | { kind: "matchesConvention"; examples: number }
  | { kind: "breaksConvention"; examples: number }
  | { kind: "sameType" }
  | { kind: "compatibleType" }
  | { kind: "targetIsPrimaryKey" }
  | { kind: "targetIsUnique" }
  | { kind: "indexed" }
  | { kind: "ambiguous"; tables: number }
  // Read from live data (CLI `relations --discover`), never by the web app:
  | { kind: "valuesContained"; distinct: number }
  | { kind: "referenceLikeName" }
  | { kind: "fewValues"; distinct: number };

/** A relationship the schema implies by its names and types but never declares. */
export interface RelationCandidate {
  fromTable: string;
  fromColumn: string;
  toTable: string;
  toColumn: string;
  confidence: RelationConfidence;
  /** The score behind the confidence, 0–1. */
  score: number;
  evidence: RelationEvidence[];
}

/** An unenforced single-column reference (`analyze::declare::Reference`). */
export interface SoftReference {
  fromTable: string;
  fromColumn: string;
  toTable: string;
  toColumn: string;
}

/** The migration that makes a schema's unenforced references real foreign keys. */
export interface DeclaredReferences {
  /** Every unenforced single-column reference in the schema. */
  references: SoftReference[];
  /** The DDL, or `null` on SQLite (no `ALTER TABLE … ADD CONSTRAINT`). */
  sql: string | null;
}

/** A single configurable option of a lint rule, for the settings UI. */
export interface LintRuleOption {
  name: string;
  type: "enum" | "stringList";
  default: unknown;
  /** Allowed values when `type` is `"enum"`. */
  choices?: string[];
}

/** Static metadata describing a built-in lint rule (from `lint_rule_catalog`). */
export interface LintRuleMeta {
  id: string;
  title: string;
  description: string;
  defaultSeverity: Severity;
  defaultEnabled: boolean;
  /** Configurable options, or `null` when the rule has none. */
  optionsSchema: LintRuleOption[] | null;
}

/** Per-rule configuration: enabled flag, optional severity override, options. */
export interface LintRuleConfig {
  enabled: boolean;
  severity?: Severity;
  /** Rule-specific options (shape depends on the rule). */
  options?: Record<string, unknown>;
}

/** Full lint configuration: a map of rule id → per-rule config. */
export interface LintConfig {
  rules: Record<string, LintRuleConfig>;
}

// ─── Schema diff (computed by the WASM diff engine) ──────────────────────

/** A single migration operation. Discriminated by `op`. */
export type DiffOp =
  | { op: "createTable"; table: Table }
  | { op: "dropTable"; table: string; schema?: string }
  | { op: "addColumn"; table: string; schema?: string; column: Column }
  | { op: "dropColumn"; table: string; schema?: string; column: string }
  | { op: "alterColumn"; table: string; schema?: string; before: Column; after: Column }
  | { op: "addIndex"; table: string; schema?: string; index: Index }
  | { op: "dropIndex"; table: string; schema?: string; index: Index }
  | { op: "addForeignKey"; table: string; schema?: string; foreignKey: ForeignKey }
  | { op: "dropForeignKey"; table: string; schema?: string; foreignKey: ForeignKey }
  | { op: "addPrimaryKey"; table: string; schema?: string; primaryKey: PrimaryKey }
  | { op: "dropPrimaryKey"; table: string; schema?: string }
  | { op: "addCheck"; table: string; schema?: string; check: CheckConstraint }
  | { op: "dropCheck"; table: string; schema?: string; check: CheckConstraint }
  | { op: "createEnum"; enumType: EnumType }
  | { op: "dropEnum"; name: string; schema?: string };

/** Result of diffing two schemas: an ordered list of migration ops. */
export interface SchemaDiff {
  ops: DiffOp[];
}

// ─── UI-layer types ────────────────────────────────────────────────────────

export type Dialect =
  | "postgres"
  | "mysql"
  | "sqlite"
  | "mssql"
  | "dbml"
  | "atlas"
  | "tabula"
  | "json-schema"
  | "markdown"
  | "yaml"
  | "typescript"
  | "go"
  | "python"
  | "rust"
  | "php"
  | "ruby"
  | "moonbit"
  | "csharp"
  | "java"
  | "kotlin"
  | "swift"
  | "dart"
  | "elixir"
  | "scala"
  | "cpp"
  | "protobuf"
  | "graphql"
  | "prisma"
  | "openapi";

export interface ParseResponse {
  schema: Schema;
  elapsedMs: number;
}

export interface EmitResponse {
  sql: string;
  elapsedMs: number;
}

export interface ParseRequest {
  sql: string;
  dialect: Dialect;
}

export interface EmitRequest {
  schema: Schema;
  dialect: Dialect;
}

// ─── ER-diagram layout (computed by the WASM layout engine) ──────────────

export interface Point {
  x: number;
  y: number;
}

/** A positioned table box in the ER diagram. */
export interface LayoutNode {
  table: string;
  schema: string | null;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Column display lines (`name: type`), in order. */
  columns: string[];
  primaryKey: string[];
  foreignKeyColumns: string[];
  /** Subject area this table belongs to, if any. */
  area?: string | null;
  /** Resolved subject-area colour (`#rrggbb`), if any. */
  areaColor?: string | null;
  /** The table's own comment, when the schema carries one. */
  comment?: string | null;
  /** Per-column comments, aligned with `columns`; empty string for none. */
  columnComments?: string[];
}

/** A foreign-key edge between two table nodes. */
export interface LayoutEdge {
  from: string;
  to: string;
  fromColumns: string[];
  toColumns: string[];
  /** Enforced FK constraint (solid) vs. soft reference (dashed). */
  enforced: boolean;
  /** Child (FK-holding) end is a "many" side — false when the FK is unique. */
  fromMany: boolean;
  /** A child row may reference no parent (any FK column is nullable). */
  optional: boolean;
  /**
   * Bends the auto-layout routed this edge through, from `from` to `to`.
   * Present only for an edge spanning several layers — the ones that would
   * otherwise cut straight through the tables in between. Describes the
   * layout as computed: drop it once an endpoint is moved by hand, and let a
   * bend the user placed win over it.
   */
  waypoints?: EdgeWaypoint[];
}

/**
 * How a connector is drawn between its endpoints and bends.
 *
 * `curved` is the default the diagram has always used. `straight` joins the
 * points with plain segments, which is what you want once an edge is routed
 * by hand: a curve through your bends is still guessing at the path between
 * them, while segments go exactly where you put them.
 */
export type EdgeLineStyle = "curved" | "straight";

/**
 * Which relationship notation the diagram draws at the edge ends.
 *
 * `crowsfoot` is IE/crow's-foot — the notation most ER tools use. `uml` writes
 * the multiplicity as text (`1`, `0..1`, `*`, `1..*`). `none` keeps the plain
 * dot the diagram used before either existed.
 */
export type ErNotation = "crowsfoot" | "uml" | "none";

/** Full ER-diagram layout: positioned nodes + edges + total extent. */
export interface LayoutResult {
  nodes: LayoutNode[];
  edges: LayoutEdge[];
  width: number;
  height: number;
}

// ─── ER-diagram edge annotations (diagram-only, not part of the schema IR) ──

/** One of the four sides of a table node. */
export type EdgeSide = "top" | "right" | "bottom" | "left";

/**
 * Where an edge attaches to a node: a `side` plus a normalised `offset`
 * (0..1) along that side. Stored relative so it survives node moves/resizes.
 */
export interface EdgeAnchor {
  side: EdgeSide;
  offset: number;
}

/**
 * A hand-placed bend in an edge, in **world** coordinates.
 *
 * Anchors are stored relative to their node (side + offset) so they survive a
 * move or resize. A waypoint has no node to be relative to — it is a point in
 * the space *between* tables — so it is absolute, and stays where the user
 * put it when the tables move. That is the behaviour a hand-routed line wants:
 * the bend exists to avoid something at that spot on the canvas.
 */
export interface EdgeWaypoint {
  x: number;
  y: number;
}

/** Per-endpoint anchor overrides for an edge (either end may be manual). */
export interface EdgeAnchorOverride {
  from?: EdgeAnchor;
  to?: EdgeAnchor;
  /** Bends the edge passes through, in order from the `from` end. */
  waypoints?: EdgeWaypoint[];
  /** Per-connector line style; falls back to `curved`. */
  style?: EdgeLineStyle;
  /** Per-connector colour override (`#rrggbb`). */
  color?: string;
}

/** Map of edge id → anchor overrides. Keyed so it survives re-layout. */
export type EdgeAnchorMap = Record<string, EdgeAnchorOverride>;

/**
 * A connection the user drew on the diagram by hand. Purely visual — it is
 * not emitted to SQL or stored in the schema IR, only in the saved session.
 */
export interface ManualEdge {
  id: string;
  from: string;
  to: string;
  enforced: boolean;
  fromAnchor?: EdgeAnchor;
  toAnchor?: EdgeAnchor;
  /** Bends the edge passes through, in order from the `from` end. */
  waypoints?: EdgeWaypoint[];
  /** Per-connector line style; falls back to `curved`. */
  style?: EdgeLineStyle;
  /** Per-connector colour override (`#rrggbb`). */
  color?: string;
}
