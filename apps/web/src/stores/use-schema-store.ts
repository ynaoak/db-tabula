import type {
  EdgeAnchor,
  EdgeAnchorMap,
  EdgeLineStyle,
  EdgeWaypoint,
  ErNotation,
  LintConfig,
  LintFinding,
  LintRuleConfig,
  LintRuleMeta,
  ManualEdge,
  Schema,
  SchemaDiff,
  Severity,
  SubjectArea,
} from "@db-tabula/shared-types";
import type { AiFinding, Dialect } from "@db-tabula/shared-types";
import { create } from "zustand";
import {
  type AiMessage,
  type AiSettings,
  DEFAULT_AI_SETTINGS,
  chatWithSchema,
  generateDdl,
  getProvider,
  normalizeAiSettings,
  reviewSchema,
  reviewSchemaStructured,
} from "../lib/ai";
import { isDestructive } from "../lib/diff-utils";
import { type ImportFormat, importText } from "../lib/import";
import {
  type MigrationRecord,
  deleteMigration,
  deleteSnapshot,
  listMigrations,
  listSnapshots,
  loadAiSettings,
  loadLintConfig,
  loadSession,
  loadSnapshot,
  saveAiSettings,
  saveLintConfig,
  saveMigration,
  saveSession,
  saveSnapshot,
} from "../lib/persistence";
import type { SharedState } from "../lib/share";
import { getCoreWorker } from "../lib/worker-client";

/** AI panel mode: generate DDL, review the schema, or chat about it. */
export type AiMode = "generate" | "review" | "chat";
type AiStatus = "idle" | "running" | "error";

type Status = "idle" | "parsing" | "error";

/** SQL dialects the diff engine can emit a migration for. */
export type DiffDialect = "postgres" | "mysql" | "sqlite" | "mssql";

/** The migration dialects, labelled for a picker. */
export const DIFF_DIALECTS: { value: DiffDialect; label: string }[] = [
  { value: "postgres", label: "PostgreSQL" },
  { value: "mysql", label: "MySQL" },
  { value: "sqlite", label: "SQLite" },
  { value: "mssql", label: "SQL Server" },
];

interface SchemaStore {
  // ── State ──────────────────────────────────────────────────────────────
  schema: Schema | null;
  status: Status;
  error: string | null;
  elapsedMs: number | null;
  dialect: Dialect;
  inputSql: string;
  exportDialect: Dialect;
  exportSql: string | null;
  exportWarnings: number;

  // Diff view: compare the current schema (old) against a target SQL (new).
  compareSql: string;
  diffDialect: DiffDialect;
  diffResult: SchemaDiff | null;
  migrationSql: string | null;
  diffError: string | null;

  // Local persistence (IndexedDB): named snapshots of the current input.
  snapshots: string[];
  /** Name of the snapshot that was last explicitly saved/loaded ("current project"). */
  currentProjectName: string | null;
  /** Unix ms timestamp of the last successful auto-save. */
  lastSavedAt: number | null;
  /**
   * Session saves asked for and finished. A save requested now has finished
   * once `savesCompleted` reaches the `savesRequested` it was given — which
   * is how anything that must not race the save (a reload, a test) waits for
   * it, without guessing at timings.
   */
  savesRequested: number;
  savesCompleted: number;
  /** Preferred ER-diagram layout direction, persisted across sessions. */
  layoutDirection: "vertical" | "horizontal";
  /** Relationship notation drawn at the connector ends, persisted. */
  erNotation: ErNotation;
  /** Per-table colour overrides, keyed by table name. */
  nodeColors: Record<string, string>;
  /** Whether table/column comments are drawn inside the nodes. */
  showComments: boolean;
  /** Lay each subject area out as its own block, persisted. */
  groupByArea: boolean;

  // ER-diagram edge annotations (diagram-only; never emitted to SQL).
  edgeAnchors: EdgeAnchorMap;
  manualEdges: ManualEdge[];
  subjectAreas: SubjectArea[];
  /** PII-flagged columns per table: tableName → column names. */
  columnPiiFlags: Record<string, string[]>;

  // Migration history (IndexedDB).
  migrationHistory: MigrationRecord[];

  // Schema review (design-rule lint).
  lintConfig: LintConfig | null;
  lintFindings: LintFinding[] | null;
  ruleCatalog: LintRuleMeta[];

  // AI assistant.
  aiSettings: AiSettings | null;
  aiMode: AiMode;
  aiPrompt: string;
  aiResult: string | null;
  /** Structured review findings (browser provider); `null` when none ran. */
  aiFindings: AiFinding[] | null;
  /** The structured review's JSON was unreadable; `aiResult` holds the raw text. */
  aiRawFallback: boolean;
  aiStatus: AiStatus;
  aiError: string | null;
  /** Q&A chat history (chat mode). */
  aiChat: AiMessage[];

  // ── Actions ────────────────────────────────────────────────────────────
  setDialect: (d: Dialect) => void;
  setInputSql: (sql: string) => void;
  /** Pretty-print the SQL pane in place. */
  formatInputSql: () => Promise<void>;
  setExportDialect: (d: Dialect) => void;
  parse: () => Promise<void>;
  exportToDialect: () => Promise<void>;
  clearError: () => void;
  setCompareSql: (sql: string) => void;
  setDiffDialect: (d: DiffDialect) => void;
  computeDiff: () => Promise<void>;
  /** Apply an edited schema: re-emit to the input dialect, then re-parse. */
  applySchemaEdit: (updated: Schema) => Promise<void>;
  /** Move one endpoint of an edge to a chosen point on a node's side. */
  setEdgeAnchor: (edgeId: string, end: "from" | "to", anchor: EdgeAnchor) => void;
  setEdgeWaypoints: (edgeId: string, waypoints: EdgeWaypoint[]) => void;
  setEdgeStyle: (edgeId: string, style: EdgeLineStyle) => void;
  setErNotation: (notation: ErNotation) => void;
  setNodeColor: (table: string, color: string | null) => void;
  setEdgeColor: (edgeId: string, color: string | null) => void;
  setShowComments: (show: boolean) => void;
  setGroupByArea: (group: boolean) => void;
  /** Add a hand-drawn diagram connection. */
  addManualEdge: (edge: ManualEdge) => void;
  /** Remove a hand-drawn diagram connection. */
  removeManualEdge: (id: string) => void;
  restoreSession: () => Promise<boolean>;
  persistSession: () => Promise<void>;
  refreshSnapshots: () => Promise<void>;
  saveSnapshotAs: (name: string) => Promise<void>;
  loadSnapshotByName: (name: string) => Promise<void>;
  removeSnapshot: (name: string) => Promise<void>;
  /** Clear the active project name (e.g. when starting a fresh schema). */
  clearProjectName: () => void;
  /** Persist the chosen layout direction and save the session. */
  setLayoutDirection: (dir: "vertical" | "horizontal") => Promise<void>;

  // ── PII flags ─────────────────────────────────────────────────────────────
  /** Toggle a PII annotation for a column (diagram-only; not emitted to SQL). */
  togglePiiFlag: (table: string, column: string) => void;

  // ── Migration history ──────────────────────────────────────────────────────
  /** Reload migration records from IndexedDB. */
  refreshMigrationHistory: () => Promise<void>;
  /** Save the current migration SQL to history with an optional name. */
  saveCurrentMigration: (name?: string) => Promise<void>;
  /** Delete a migration record from history. */
  removeMigration: (id: string) => Promise<void>;

  // ── Subject areas ─────────────────────────────────────────────────────────
  addSubjectArea: (name: string, color: string) => void;
  updateSubjectArea: (name: string, patch: Partial<SubjectArea>) => void;
  deleteSubjectArea: (name: string) => void;
  addTableToSubjectArea: (areaName: string, tableName: string) => void;
  removeTableFromSubjectArea: (areaName: string, tableName: string) => void;

  // ── Schema review (lint) ─────────────────────────────────────────────────
  /** Load the rule catalog and saved/default lint config (call on app init). */
  initLint: () => Promise<void>;
  /** Run the design rules against the current schema. */
  runLint: () => Promise<void>;
  /** Toggle a rule on/off, persist, and re-run. */
  setRuleEnabled: (ruleId: string, enabled: boolean) => Promise<void>;
  /** Override a rule's severity, persist, and re-run. */
  setRuleSeverity: (ruleId: string, severity: Severity) => Promise<void>;
  /** Set a rule-specific option value, persist, and re-run. */
  setRuleOption: (ruleId: string, name: string, value: unknown) => Promise<void>;
  /** Reset every rule to the recommended defaults, persist, and re-run. */
  resetLintConfig: () => Promise<void>;

  // ── AI assistant ──────────────────────────────────────────────────────────
  /** Load saved AI settings (call on app init). */
  initAi: () => Promise<void>;
  /** Merge and persist AI settings. */
  updateAiSettings: (patch: Partial<AiSettings>) => Promise<void>;
  setAiMode: (mode: AiMode) => void;
  setAiPrompt: (prompt: string) => void;
  /**
   * Run the active AI mode (generate DDL, or review the current schema).
   * `locale` is the language structured-review findings are written in.
   */
  runAi: (locale?: "en" | "ja") => Promise<void>;
  /** Replace the AI text result (the user's edits in the result textarea). */
  setAiResult: (text: string) => void;
  /** Replace the SQL editor input with the (possibly edited) AI result and parse it. */
  applyGeneratedDdl: () => Promise<void>;
  /** Send a chat message about the current schema and append the reply. */
  sendChat: (text: string) => Promise<void>;
  /** Abort the in-flight AI request (if any) and settle back to idle. */
  cancelAi: () => void;
  /** Clear the Q&A chat history. */
  clearAiChat: () => void;

  // ── Import / share ─────────────────────────────────────────────────────────
  /** Import DrawDB JSON or a Prisma schema: convert to DDL, load, and parse. */
  importFromText: (text: string, format?: ImportFormat) => Promise<void>;
  /** Load state decoded from a share link, then parse. */
  loadSharedState: (state: SharedState) => Promise<void>;
}

/**
 * The AbortController backing the in-flight `runAi`/`sendChat` request, if
 * any. Kept outside the store state (it isn't serializable/reactive data) —
 * `cancelAi` aborts it, and each new request replaces it after aborting the
 * previous one so only one AI call is ever in flight.
 */
let activeAiController: AbortController | null = null;

const DEMO_SQL_BY_DIALECT: Partial<Record<Dialect, string>> = {
  postgres: `-- PostgreSQL example
CREATE TYPE user_role AS ENUM ('admin', 'editor', 'viewer');

CREATE TABLE users (
  id          UUID         PRIMARY KEY DEFAULT gen_random_uuid(),
  email       VARCHAR(255) NOT NULL UNIQUE,
  role        user_role    NOT NULL DEFAULT 'viewer',
  created_at  TIMESTAMPTZ  NOT NULL DEFAULT now(),
  updated_at  TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE posts (
  id         BIGSERIAL    PRIMARY KEY,
  author_id  UUID         NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  title      VARCHAR(512) NOT NULL,
  body       TEXT,
  published  BOOLEAN      NOT NULL DEFAULT FALSE,
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE comments (
  id         BIGSERIAL    PRIMARY KEY,
  post_id    BIGINT       NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  author_id  UUID         NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  body       TEXT         NOT NULL,
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);
`,
  mysql: `-- MySQL example
CREATE TABLE users (
  id         INT          NOT NULL AUTO_INCREMENT,
  email      VARCHAR(255) NOT NULL,
  username   VARCHAR(50)  NOT NULL,
  is_active  TINYINT(1)   NOT NULL DEFAULT 1,
  created_at DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE (email),
  UNIQUE (username)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE posts (
  id          INT           NOT NULL AUTO_INCREMENT,
  user_id     INT           NOT NULL,
  title       VARCHAR(512)  NOT NULL,
  body        LONGTEXT,
  published   TINYINT(1)    NOT NULL DEFAULT 0,
  created_at  DATETIME      NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  CONSTRAINT fk_posts_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE INDEX idx_posts_user ON posts (user_id);
`,
  sqlite: `-- SQLite example
CREATE TABLE users (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  email      TEXT    NOT NULL UNIQUE,
  username   TEXT    NOT NULL UNIQUE,
  is_active  INTEGER NOT NULL DEFAULT 1,
  created_at TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE posts (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id    INTEGER NOT NULL,
  title      TEXT    NOT NULL,
  body       TEXT,
  published  INTEGER NOT NULL DEFAULT 0,
  created_at TEXT    NOT NULL DEFAULT (datetime('now')),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

CREATE INDEX idx_posts_user ON posts (user_id);
`,
  mssql: `-- SQL Server example
CREATE TABLE users (
  id         INT           IDENTITY(1,1) NOT NULL,
  email      NVARCHAR(255) NOT NULL,
  username   NVARCHAR(50)  NOT NULL,
  is_active  BIT           NOT NULL DEFAULT 1,
  created_at DATETIME2(7)  NOT NULL DEFAULT GETUTCDATE(),
  CONSTRAINT pk_users       PRIMARY KEY (id),
  CONSTRAINT uq_users_email UNIQUE (email),
  CONSTRAINT uq_users_uname UNIQUE (username)
);

CREATE TABLE posts (
  id         BIGINT        IDENTITY(1,1) NOT NULL,
  user_id    INT           NOT NULL,
  title      NVARCHAR(512) NOT NULL,
  body       NVARCHAR(MAX),
  published  BIT           NOT NULL DEFAULT 0,
  created_at DATETIME2(7)  NOT NULL DEFAULT GETUTCDATE(),
  CONSTRAINT pk_posts      PRIMARY KEY (id),
  CONSTRAINT fk_posts_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

CREATE INDEX idx_posts_user ON posts (user_id);
`,
  dbml: `// DBML example
Table users {
  id int [pk, increment]
  email varchar(255) [not null, unique]
  role varchar(20) [not null, default: 'viewer']
  created_at timestamptz
}

Table posts {
  id int [pk, increment]
  author_id int [not null]
  title varchar(255) [not null]
  body text
}

Ref: posts.author_id > users.id [delete: cascade]`,
  tabula: `# Tabula DSL example — NOT NULL by default, nullable types use ?
table users {
  id         int @pk @auto
  email      varchar(255) @unique
  role       varchar(20) = 'viewer'
  created_at timestamptz?
}

table posts {
  id        int @pk @auto
  author_id int -> users.id @cascade
  title     varchar(255)
  body      text?
}`,
};

// Export-only targets (Atlas HCL, JSON Schema, Markdown, YAML) have no parser,
// so they are not selectable as input dialects and need no demo entry.

/**
 * The input dialects the SQL pretty-printer may be pointed at.
 *
 * The pane holds `inputSql` whatever the input dialect is, so a DBML or Tabula
 * source sits in the same editor as SQL — and the formatter is *textual*, it
 * does not parse. Run it over DBML and you get the whole document collapsed
 * onto one line behind a `//`, written back over the user's source. Gating on
 * the editor tab is not enough; the dialect is what decides.
 */
export const FORMATTABLE_DIALECTS: readonly Dialect[] = ["postgres", "mysql", "sqlite", "mssql"];

export function isFormattableDialect(dialect: Dialect): boolean {
  return FORMATTABLE_DIALECTS.includes(dialect);
}

/**
 * What the SQL pane should become after formatting, or `null` to leave it be.
 *
 * `null` for an empty pane (nothing to do) and for an unchanged result: writing
 * back an identical value would clear Monaco's undo stack for no gain.
 */
export function formattedInputSql(inputSql: string, formatted: string): string | null {
  if (!inputSql.trim()) return null;
  return formatted === inputSql ? null : formatted;
}

/** The tail of the session-save queue; see `persistSession`. */
let saveChain: Promise<void> = Promise.resolve();

export const useSchemaStore = create<SchemaStore>((set, get) => ({
  schema: null,
  status: "idle",
  error: null,
  elapsedMs: null,
  dialect: "postgres",
  inputSql: DEMO_SQL_BY_DIALECT.postgres ?? "",
  exportDialect: "mysql",
  exportSql: null,
  exportWarnings: 0,

  compareSql: "",
  diffDialect: "postgres",
  diffResult: null,
  migrationSql: null,
  diffError: null,
  snapshots: [],
  currentProjectName: null,
  lastSavedAt: null,
  savesRequested: 0,
  savesCompleted: 0,
  layoutDirection: "vertical",
  erNotation: "crowsfoot",
  nodeColors: {},
  showComments: false,
  groupByArea: false,
  edgeAnchors: {},
  manualEdges: [],
  subjectAreas: [],
  columnPiiFlags: {},
  migrationHistory: [],
  lintConfig: null,
  lintFindings: null,
  ruleCatalog: [],
  aiSettings: null,
  aiMode: "generate",
  aiPrompt: "",
  aiResult: null,
  aiFindings: null,
  aiRawFallback: false,
  aiStatus: "idle",
  aiError: null,
  aiChat: [],

  setDialect: (dialect) =>
    set((s) => ({
      dialect,
      // Switch demo SQL when dialect changes (only if input matches a known
      // demo and the new dialect has one)
      inputSql:
        Object.values(DEMO_SQL_BY_DIALECT).includes(s.inputSql) && DEMO_SQL_BY_DIALECT[dialect]
          ? (DEMO_SQL_BY_DIALECT[dialect] as string)
          : s.inputSql,
      schema: null,
      exportSql: null,
    })),

  setInputSql: (inputSql) => set({ inputSql }),

  formatInputSql: async () => {
    const { inputSql, dialect } = get();
    // Guarded here as well as on the button: the keyboard shortcut reaches
    // this directly, and formatting DBML destroys it.
    if (!inputSql.trim() || !isFormattableDialect(dialect)) return;
    try {
      const formatted = await getCoreWorker().formatSql(inputSql, 2, false);
      const next = formattedInputSql(inputSql, formatted);
      if (next !== null) set({ inputSql: next, error: null });
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) });
    }
  },

  setExportDialect: (exportDialect) => set({ exportDialect, exportSql: null }),

  clearError: () => set({ error: null }),

  parse: async () => {
    const { inputSql, dialect } = get();
    set({ status: "parsing", error: null });
    const t0 = performance.now();
    try {
      const worker = getCoreWorker();
      const schema = (await worker.parseSql(inputSql, dialect)) as Schema;
      // Drop hand-drawn edges whose endpoints no longer exist in the schema.
      const tableNames = new Set(schema.tables.map((t) => t.name));
      const manualEdges = get().manualEdges.filter(
        (e) => tableNames.has(e.from) && tableNames.has(e.to),
      );
      set({
        schema,
        status: "idle",
        error: null,
        elapsedMs: performance.now() - t0,
        exportSql: null,
        manualEdges,
      });
      // Re-review the freshly parsed schema (no-op until lint is initialised).
      void get().runLint();
      // Auto-convert to the selected export dialect so the export pane never
      // sits on a stale "click Export" state after a successful parse.
      void get().exportToDialect();
    } catch (err) {
      set({
        schema: null,
        status: "error",
        error: err instanceof Error ? err.message : String(err),
        elapsedMs: null,
      });
    }
  },

  exportToDialect: async () => {
    const { schema, exportDialect } = get();
    if (!schema) return;
    try {
      const worker = getCoreWorker();
      const result = await worker.emitSqlWithWarnings(JSON.stringify(schema), exportDialect);
      const { sql, warnings } = result as { sql: string; warnings: unknown[] };
      set({ exportSql: sql, exportWarnings: warnings.length });
    } catch (err) {
      set({
        exportSql: `-- Error: ${err instanceof Error ? err.message : String(err)}`,
        exportWarnings: 0,
      });
    }
  },

  setCompareSql: (compareSql) => set({ compareSql }),

  setDiffDialect: (diffDialect) => set({ diffDialect }),

  computeDiff: async () => {
    const { schema, compareSql, dialect, diffDialect } = get();
    if (!schema) {
      set({ diffError: "Parse the current schema first." });
      return;
    }
    try {
      const worker = getCoreWorker();
      // The "target" SQL is parsed with the same input dialect as the source.
      const target = (await worker.parseSql(compareSql, dialect)) as Schema;
      const [diffResult, migrationSql] = await Promise.all([
        worker.diffSchema(schema, target),
        worker.diffSql(schema, target, diffDialect),
      ]);
      set({ diffResult, migrationSql, diffError: null });
    } catch (err) {
      set({
        diffResult: null,
        migrationSql: null,
        diffError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  applySchemaEdit: async (updated) => {
    const { dialect } = get();
    try {
      const worker = getCoreWorker();
      // Re-emit the edited schema to the current input dialect so the SQL
      // editor stays the source of truth, then re-parse to normalise (e.g. a
      // free-text column type becomes a proper canonical type again).
      const sql = await worker.emitSql(updated, dialect);
      set({ inputSql: sql });
      await get().parse();
    } catch (err) {
      set({ status: "error", error: err instanceof Error ? err.message : String(err) });
    }
  },

  // ── ER-diagram edge annotations ───────────────────────────────────────────

  setEdgeAnchor: (edgeId, end, anchor) => {
    set((s) => {
      // A hand-drawn edge carries its anchors inline; FK-derived edges keep
      // them in the keyed override map.
      const idx = s.manualEdges.findIndex((e) => e.id === edgeId);
      if (idx >= 0) {
        const manualEdges = s.manualEdges.slice();
        const key = end === "from" ? "fromAnchor" : "toAnchor";
        manualEdges[idx] = { ...manualEdges[idx], [key]: anchor };
        return { manualEdges };
      }
      return {
        edgeAnchors: {
          ...s.edgeAnchors,
          [edgeId]: { ...s.edgeAnchors[edgeId], [end]: anchor },
        },
      };
    });
    void get().persistSession();
  },

  setEdgeWaypoints: (edgeId, waypoints) => {
    set((s) => {
      // Same split as the anchors: a hand-drawn edge owns its bends inline,
      // an FK-derived one keeps them in the keyed override map. Dropping an
      // empty list rather than storing `[]` keeps a cleared edge out of the
      // saved session entirely.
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
      const next = {
        ...existing,
        waypoints: waypoints.length > 0 ? waypoints : undefined,
      };
      // An override with nothing left in it is removed, not left as an empty
      // object, so the session does not accumulate dead keys.
      if (!next.from && !next.to && !next.waypoints && !next.style) {
        const { [edgeId]: _dropped, ...rest } = s.edgeAnchors;
        return { edgeAnchors: rest };
      }
      return { edgeAnchors: { ...s.edgeAnchors, [edgeId]: next } };
    });
    void get().persistSession();
  },

  setEdgeStyle: (edgeId, style) => {
    set((s) => {
      const idx = s.manualEdges.findIndex((e) => e.id === edgeId);
      if (idx >= 0) {
        const manualEdges = s.manualEdges.slice();
        // `curved` is the default, so it is stored as absence — the session
        // records only what differs from it.
        manualEdges[idx] = {
          ...manualEdges[idx],
          style: style === "curved" ? undefined : style,
        };
        return { manualEdges };
      }
      const existing = s.edgeAnchors[edgeId];
      const next = { ...existing, style: style === "curved" ? undefined : style };
      if (!next.from && !next.to && !next.waypoints && !next.style) {
        const { [edgeId]: _dropped, ...rest } = s.edgeAnchors;
        return { edgeAnchors: rest };
      }
      return { edgeAnchors: { ...s.edgeAnchors, [edgeId]: next } };
    });
    void get().persistSession();
  },

  setErNotation: (erNotation) => {
    set({ erNotation });
    void get().persistSession();
  },

  setNodeColor: (table, color) => {
    set((s) => {
      // Clearing returns the table to its subject-area colour, so the entry is
      // removed rather than stored as an empty string.
      if (!color) {
        const { [table]: _cleared, ...rest } = s.nodeColors;
        return { nodeColors: rest };
      }
      return { nodeColors: { ...s.nodeColors, [table]: color } };
    });
    void get().persistSession();
  },

  setEdgeColor: (edgeId, color) => {
    set((s) => {
      const idx = s.manualEdges.findIndex((e) => e.id === edgeId);
      if (idx >= 0) {
        const manualEdges = s.manualEdges.slice();
        manualEdges[idx] = { ...manualEdges[idx], color: color ?? undefined };
        return { manualEdges };
      }
      const next = { ...s.edgeAnchors[edgeId], color: color ?? undefined };
      if (!next.from && !next.to && !next.waypoints && !next.style && !next.color) {
        const { [edgeId]: _dropped, ...rest } = s.edgeAnchors;
        return { edgeAnchors: rest };
      }
      return { edgeAnchors: { ...s.edgeAnchors, [edgeId]: next } };
    });
    void get().persistSession();
  },

  setShowComments: (showComments) => {
    set({ showComments });
    void get().persistSession();
  },

  setGroupByArea: (groupByArea) => {
    set({ groupByArea });
    void get().persistSession();
  },

  addManualEdge: (edge) => {
    set((s) => ({ manualEdges: [...s.manualEdges, edge] }));
    void get().persistSession();
  },

  removeManualEdge: (id) => {
    set((s) => ({ manualEdges: s.manualEdges.filter((e) => e.id !== id) }));
    void get().persistSession();
  },

  // ── Local persistence ────────────────────────────────────────────────────

  restoreSession: async () => {
    const session = await loadSession();
    if (!session) return false;
    set({
      dialect: session.dialect,
      inputSql: session.inputSql,
      schema: null,
      edgeAnchors: session.diagram?.edgeAnchors ?? {},
      manualEdges: session.diagram?.manualEdges ?? [],
      layoutDirection: session.diagram?.layoutDirection ?? "vertical",
      erNotation: session.diagram?.erNotation ?? "crowsfoot",
      nodeColors: session.diagram?.nodeColors ?? {},
      showComments: session.diagram?.showComments ?? false,
      groupByArea: session.diagram?.groupByArea ?? false,
      subjectAreas: session.diagram?.subjectAreas ?? [],
      columnPiiFlags: session.diagram?.columnPiiFlags ?? {},
    });
    return true;
  },

  // Saves run one at a time, in order, each reading the state when it starts.
  // They used to run concurrently: a save begun with older state (say the
  // debounced save after an edit) could finish after one begun with newer
  // state (a toggle) and overwrite it — OPFS writes complete in any order —
  // so a setting changed just before a reload could come back undone.
  // Chained, the last save to finish is always the one that read last.
  persistSession: () => {
    set((s) => ({ savesRequested: s.savesRequested + 1 }));
    saveChain = saveChain
      .then(async () => {
        const {
          inputSql,
          dialect,
          edgeAnchors,
          manualEdges,
          layoutDirection,
          erNotation,
          nodeColors,
          showComments,
          groupByArea,
          subjectAreas,
          columnPiiFlags,
        } = get();
        await saveSession(inputSql, dialect, {
          edgeAnchors,
          manualEdges,
          layoutDirection,
          erNotation,
          nodeColors,
          showComments,
          groupByArea,
          subjectAreas,
          columnPiiFlags,
        });
        set({ lastSavedAt: Date.now() });
      })
      .catch((e) => console.error("session save failed", e))
      .finally(() => set((s) => ({ savesCompleted: s.savesCompleted + 1 })));
    return saveChain;
  },

  setLayoutDirection: async (layoutDirection) => {
    set({ layoutDirection });
    await get().persistSession();
  },

  togglePiiFlag: (table, column) => {
    set((s) => {
      const cols = s.columnPiiFlags[table] ?? [];
      const next = cols.includes(column) ? cols.filter((c) => c !== column) : [...cols, column];
      const columnPiiFlags = { ...s.columnPiiFlags };
      if (next.length === 0) {
        delete columnPiiFlags[table];
      } else {
        columnPiiFlags[table] = next;
      }
      return { columnPiiFlags };
    });
    void get().persistSession();
  },

  refreshMigrationHistory: async () => {
    const migrationHistory = await listMigrations();
    set({ migrationHistory });
  },

  saveCurrentMigration: async (name) => {
    const { migrationSql, diffResult, diffDialect } = get();
    if (!migrationSql || !diffResult) return;
    const destructiveCount = diffResult.ops.filter(isDestructive).length;
    const autoName = name?.trim() || `Migration ${new Date().toLocaleString()}`;
    await saveMigration({
      name: autoName,
      sql: migrationSql,
      dialect: diffDialect,
      opCount: diffResult.ops.length,
      destructiveCount,
    });
    await get().refreshMigrationHistory();
  },

  removeMigration: async (id) => {
    await deleteMigration(id);
    await get().refreshMigrationHistory();
  },

  addSubjectArea: (name, color) => {
    set((s) => ({ subjectAreas: [...s.subjectAreas, { name, color, tables: [] }] }));
    get().persistSession();
  },
  updateSubjectArea: (name, patch) => {
    set((s) => ({
      subjectAreas: s.subjectAreas.map((a) => (a.name === name ? { ...a, ...patch } : a)),
    }));
    get().persistSession();
  },
  deleteSubjectArea: (name) => {
    set((s) => ({ subjectAreas: s.subjectAreas.filter((a) => a.name !== name) }));
    get().persistSession();
  },
  addTableToSubjectArea: (areaName, tableName) => {
    set((s) => ({
      subjectAreas: s.subjectAreas.map((a) =>
        a.name === areaName && !a.tables.includes(tableName)
          ? { ...a, tables: [...a.tables, tableName] }
          : a,
      ),
    }));
    get().persistSession();
  },
  removeTableFromSubjectArea: (areaName, tableName) => {
    set((s) => ({
      subjectAreas: s.subjectAreas.map((a) =>
        a.name === areaName ? { ...a, tables: a.tables.filter((t) => t !== tableName) } : a,
      ),
    }));
    get().persistSession();
  },

  refreshSnapshots: async () => {
    set({ snapshots: await listSnapshots() });
  },

  saveSnapshotAs: async (name) => {
    const { inputSql, dialect, edgeAnchors, manualEdges, subjectAreas, columnPiiFlags } = get();
    await saveSnapshot(name, inputSql, dialect, {
      edgeAnchors,
      manualEdges,
      subjectAreas,
      columnPiiFlags,
    });
    set({ currentProjectName: name });
    await get().refreshSnapshots();
  },

  loadSnapshotByName: async (name) => {
    const snap = await loadSnapshot(name);
    if (!snap) return;
    set({
      dialect: snap.dialect,
      inputSql: snap.inputSql,
      schema: null,
      currentProjectName: name,
      edgeAnchors: snap.diagram?.edgeAnchors ?? {},
      manualEdges: snap.diagram?.manualEdges ?? [],
      layoutDirection: snap.diagram?.layoutDirection ?? "vertical",
      subjectAreas: snap.diagram?.subjectAreas ?? [],
      columnPiiFlags: snap.diagram?.columnPiiFlags ?? {},
    });
    await get().parse();
  },

  removeSnapshot: async (name) => {
    await deleteSnapshot(name);
    if (get().currentProjectName === name) set({ currentProjectName: null });
    await get().refreshSnapshots();
  },

  clearProjectName: () => set({ currentProjectName: null }),

  // ── Schema review (lint) ───────────────────────────────────────────────────

  initLint: async () => {
    const worker = getCoreWorker();
    const [ruleCatalog, saved] = await Promise.all([worker.lintRuleCatalog(), loadLintConfig()]);
    const lintConfig = saved ?? (await worker.defaultLintConfig());
    set({ ruleCatalog, lintConfig });
    // Also load migration history on first init.
    void get().refreshMigrationHistory();
    await get().runLint();
  },

  runLint: async () => {
    const { schema, lintConfig } = get();
    if (!schema || !lintConfig) {
      set({ lintFindings: schema ? get().lintFindings : null });
      return;
    }
    try {
      const findings = await getCoreWorker().lintSchema(schema, lintConfig);
      set({ lintFindings: findings });
    } catch {
      set({ lintFindings: [] });
    }
  },

  setRuleEnabled: async (ruleId, enabled) => {
    await updateRule(get, set, ruleId, (r) => ({ ...r, enabled }));
  },

  setRuleSeverity: async (ruleId, severity) => {
    await updateRule(get, set, ruleId, (r) => ({ ...r, severity }));
  },

  setRuleOption: async (ruleId, name, value) => {
    await updateRule(get, set, ruleId, (r) => ({
      ...r,
      options: { ...(r.options ?? {}), [name]: value },
    }));
  },

  resetLintConfig: async () => {
    const lintConfig = await getCoreWorker().defaultLintConfig();
    set({ lintConfig });
    await saveLintConfig(lintConfig);
    await get().runLint();
  },

  // ── AI assistant ────────────────────────────────────────────────────────────

  initAi: async () => {
    const saved = await loadAiSettings();
    set({ aiSettings: normalizeAiSettings(saved) });
  },

  updateAiSettings: async (patch) => {
    const next = { ...(get().aiSettings ?? DEFAULT_AI_SETTINGS), ...patch };
    set({ aiSettings: next });
    await saveAiSettings(next);
  },

  setAiMode: (aiMode) =>
    set({ aiMode, aiResult: null, aiFindings: null, aiRawFallback: false, aiError: null }),

  setAiPrompt: (aiPrompt) => set({ aiPrompt }),

  runAi: async (locale = "en") => {
    const { aiSettings, aiMode, aiPrompt, schema, dialect, lintFindings } = get();
    const settings = aiSettings ?? DEFAULT_AI_SETTINGS;
    if (!getProvider(settings).isConfigured(settings)) {
      set({ aiStatus: "error", aiError: "Configure the AI provider first." });
      return;
    }
    activeAiController?.abort();
    const controller = new AbortController();
    activeAiController = controller;
    set({
      aiStatus: "running",
      aiError: null,
      aiResult: null,
      aiFindings: null,
      aiRawFallback: false,
    });
    try {
      let result: string;
      if (aiMode === "generate") {
        if (!aiPrompt.trim()) {
          set({ aiStatus: "idle" });
          return;
        }
        result = await generateDdl(settings, aiPrompt, dialect, controller.signal);
      } else {
        if (!schema) {
          set({ aiStatus: "error", aiError: "Parse a schema to review it." });
          return;
        }
        if (settings.provider === "browser") {
          const review = await reviewSchemaStructured(
            settings,
            schema,
            lintFindings ?? [],
            locale,
            controller.signal,
          );
          if (controller.signal.aborted) return;
          set({
            aiFindings: review.rawFallback ? null : review.findings,
            aiResult: review.rawFallback ? review.raw : null,
            aiRawFallback: review.rawFallback,
            aiStatus: "idle",
          });
          return;
        }
        result = await reviewSchema(settings, schema, lintFindings ?? [], controller.signal);
      }
      if (controller.signal.aborted) return;
      set({ aiResult: result, aiStatus: "idle" });
    } catch (err) {
      if (controller.signal.aborted) {
        set({ aiStatus: "idle" });
        return;
      }
      set({
        aiStatus: "error",
        aiError: err instanceof Error ? err.message : String(err),
      });
    } finally {
      if (activeAiController === controller) activeAiController = null;
    }
  },

  setAiResult: (text) => set({ aiResult: text }),

  applyGeneratedDdl: async () => {
    const { aiResult } = get();
    if (!aiResult) return;
    set({ inputSql: aiResult });
    await get().parse();
  },

  sendChat: async (text) => {
    const trimmed = text.trim();
    if (!trimmed) return;
    const { aiSettings, aiChat, schema, dialect } = get();
    const settings = aiSettings ?? DEFAULT_AI_SETTINGS;
    if (!getProvider(settings).isConfigured(settings)) {
      set({ aiStatus: "error", aiError: "Configure the AI provider first." });
      return;
    }
    activeAiController?.abort();
    const controller = new AbortController();
    activeAiController = controller;
    const history: AiMessage[] = [
      ...aiChat,
      { id: crypto.randomUUID(), role: "user", content: trimmed },
    ];
    set({ aiChat: history, aiStatus: "running", aiError: null });
    try {
      const reply = await chatWithSchema(settings, history, schema, dialect, controller.signal);
      if (controller.signal.aborted) return;
      set({
        aiChat: [...history, { id: crypto.randomUUID(), role: "assistant", content: reply }],
        aiStatus: "idle",
      });
    } catch (err) {
      if (controller.signal.aborted) {
        set({ aiStatus: "idle" });
        return;
      }
      set({
        aiStatus: "error",
        aiError: err instanceof Error ? err.message : String(err),
      });
    } finally {
      if (activeAiController === controller) activeAiController = null;
    }
  },

  cancelAi: () => {
    activeAiController?.abort();
    activeAiController = null;
    set({ aiStatus: "idle" });
  },

  clearAiChat: () => set({ aiChat: [], aiError: null }),

  // ── Import / share ─────────────────────────────────────────────────────────

  importFromText: async (text, format) => {
    try {
      const { sql, dialect } = importText(text, format);
      set({ dialect, inputSql: sql, schema: null, exportSql: null, error: null });
      await get().parse();
    } catch (err) {
      set({ status: "error", error: err instanceof Error ? err.message : String(err) });
    }
  },

  loadSharedState: async (state) => {
    set({ dialect: state.dialect, inputSql: state.sql, schema: null, exportSql: null });
    await get().parse();
  },
}));

/**
 * Apply a functional update to one rule in the lint config, persist the result,
 * and re-run the review. Rules absent from the saved config start from a
 * sensible enabled default so toggling an un-customised rule still works.
 */
async function updateRule(
  get: () => SchemaStore,
  set: (partial: Partial<SchemaStore>) => void,
  ruleId: string,
  fn: (rule: LintRuleConfig) => LintRuleConfig,
) {
  const current = get().lintConfig ?? { rules: {} };
  const existing: LintRuleConfig = current.rules[ruleId] ?? { enabled: true };
  const lintConfig: LintConfig = {
    rules: { ...current.rules, [ruleId]: fn(existing) },
  };
  set({ lintConfig });
  await saveLintConfig(lintConfig);
  await get().runLint();
}
