/**
 * Local persistence over IndexedDB (offline-capable, dependency-free).
 *
 * A tiny promise-based key/value store backs two things:
 *  - the **working session** (current input + dialect), auto-saved/restored so
 *    a reload picks up where you left off;
 *  - named **snapshots** the user explicitly saves and reloads.
 *
 * All operations degrade to no-ops when IndexedDB is unavailable (e.g. SSR or
 * a privacy mode), so callers never need to guard.
 */
import type {
  Dialect,
  EdgeAnchorMap,
  ErNotation,
  LintConfig,
  ManualEdge,
  SubjectArea,
} from "@db-tabula/shared-types";
import type { AiSettings } from "./ai";

const DB_NAME = "db-tabula";
const STORE = "kv";
const SESSION_KEY = "session";
const SNAPSHOT_PREFIX = "snapshot:";
const LINT_CONFIG_KEY = "lint-config";
const AI_SETTINGS_KEY = "ai-settings";
const MIGRATION_PREFIX = "migration:";

/** Diagram-only annotations saved alongside a session/snapshot. */
export interface DiagramAnnotations {
  edgeAnchors: EdgeAnchorMap;
  manualEdges: ManualEdge[];
  /** Last chosen auto-layout direction — restored on next load. */
  layoutDirection?: "vertical" | "horizontal";
  /** Relationship notation drawn at the connector ends. */
  erNotation?: ErNotation;
  /** Per-table colour overrides, keyed by table name. */
  nodeColors?: Record<string, string>;
  /** Whether table/column comments are drawn inside the nodes. */
  showComments?: boolean;
  /** Whether the auto-layout keeps each subject area together. */
  groupByArea?: boolean;
  subjectAreas?: SubjectArea[];
  /** PII-flagged columns per table: tableName → column names. */
  columnPiiFlags?: Record<string, string[]>;
}

// ─── OPFS helpers ────────────────────────────────────────────────────────────

async function opfsDir(): Promise<FileSystemDirectoryHandle | null> {
  try {
    if (typeof navigator === "undefined" || !navigator.storage?.getDirectory) return null;
    const root = await navigator.storage.getDirectory();
    return root.getDirectoryHandle("db-tabula", { create: true });
  } catch {
    return null;
  }
}

async function opfsWrite(name: string, content: string): Promise<boolean> {
  const dir = await opfsDir();
  if (!dir) return false;
  try {
    const fh = await dir.getFileHandle(name, { create: true });
    const w = await fh.createWritable();
    await w.write(content);
    await w.close();
    return true;
  } catch {
    return false;
  }
}

async function opfsRead(name: string): Promise<string | null> {
  const dir = await opfsDir();
  if (!dir) return null;
  try {
    const fh = await dir.getFileHandle(name);
    const f = await fh.getFile();
    return f.text();
  } catch {
    return null;
  }
}

async function opfsDel(name: string): Promise<void> {
  const dir = await opfsDir();
  if (!dir) return;
  try {
    await dir.removeEntry(name);
  } catch {
    /* not found is fine */
  }
}

async function opfsKeys(prefix: string): Promise<string[]> {
  const dir = await opfsDir();
  if (!dir) return [];
  const keys: string[] = [];
  try {
    // FileSystemDirectoryHandle is async-iterable; cast to any for older TS lib defs.
    for await (const [key] of dir as unknown as AsyncIterable<[string, FileSystemHandle]>) {
      if (key.startsWith(prefix)) keys.push(key);
    }
  } catch {
    /* ignore */
  }
  return keys;
}

/** A persisted editor session / snapshot payload. */
export interface PersistedSession {
  inputSql: string;
  dialect: Dialect;
  savedAt: number;
  /** ER-diagram edge annotations (optional — older sessions lack it). */
  diagram?: DiagramAnnotations;
}

function openDb(): Promise<IDBDatabase | null> {
  return new Promise((resolve) => {
    if (typeof indexedDB === "undefined") {
      resolve(null);
      return;
    }
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => {
      if (!req.result.objectStoreNames.contains(STORE)) {
        req.result.createObjectStore(STORE);
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => resolve(null);
  });
}

function tx<T>(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => IDBRequest,
): Promise<T | null> {
  return openDb().then(
    (db) =>
      new Promise<T | null>((resolve) => {
        if (!db) {
          resolve(null);
          return;
        }
        const store = db.transaction(STORE, mode).objectStore(STORE);
        const req = run(store);
        req.onsuccess = () => resolve(req.result as T);
        req.onerror = () => resolve(null);
      }),
  );
}

async function kvSet(key: string, value: unknown): Promise<void> {
  await tx("readwrite", (s) => s.put(value, key));
}
async function kvGet<T>(key: string): Promise<T | null> {
  return tx<T>("readonly", (s) => s.get(key));
}
async function kvDel(key: string): Promise<void> {
  await tx("readwrite", (s) => s.delete(key));
}
async function kvKeys(): Promise<string[]> {
  const keys = await tx<IDBValidKey[]>("readonly", (s) => s.getAllKeys());
  return (keys ?? []).map(String);
}

// ─── Working session ────────────────────────────────────────────────────────

/** Save the working session — tries OPFS for the payload, falls back to IDB. */
export async function saveSession(
  inputSql: string,
  dialect: Dialect,
  diagram?: DiagramAnnotations,
): Promise<void> {
  const payload: PersistedSession = { inputSql, dialect, savedAt: Date.now(), diagram };
  const json = JSON.stringify(payload);
  // Attempt OPFS first (fast for large SQL texts); fall back to IndexedDB.
  const wrote = await opfsWrite(`${SESSION_KEY}.json`, json);
  if (!wrote) {
    await kvSet(SESSION_KEY, payload);
  } else {
    // Keep a lightweight marker in IDB so loadSession() knows where to look.
    await kvSet(SESSION_KEY, { opfs: true, dialect, savedAt: payload.savedAt });
  }
}

export async function loadSession(): Promise<PersistedSession | null> {
  const marker = await kvGet<{ opfs?: boolean } & PersistedSession>(SESSION_KEY);
  if (marker?.opfs) {
    const json = await opfsRead(`${SESSION_KEY}.json`);
    if (json) return JSON.parse(json) as PersistedSession;
  }
  return marker as PersistedSession | null;
}

// ─── Named snapshots ──────────────────────────────────────────────────────

export async function saveSnapshot(
  name: string,
  inputSql: string,
  dialect: Dialect,
  diagram?: DiagramAnnotations,
): Promise<void> {
  const payload: PersistedSession = { inputSql, dialect, savedAt: Date.now(), diagram };
  const json = JSON.stringify(payload);
  const opfsName = `${SNAPSHOT_PREFIX + name}.json`;
  const wrote = await opfsWrite(opfsName, json);
  if (!wrote) {
    await kvSet(SNAPSHOT_PREFIX + name, payload);
  } else {
    await kvSet(SNAPSHOT_PREFIX + name, { opfs: true, dialect, savedAt: payload.savedAt });
  }
}

export async function loadSnapshot(name: string): Promise<PersistedSession | null> {
  const marker = await kvGet<{ opfs?: boolean } & PersistedSession>(SNAPSHOT_PREFIX + name);
  if (marker?.opfs) {
    const json = await opfsRead(`${SNAPSHOT_PREFIX + name}.json`);
    if (json) return JSON.parse(json) as PersistedSession;
  }
  return marker as PersistedSession | null;
}

export async function deleteSnapshot(name: string): Promise<void> {
  await kvDel(SNAPSHOT_PREFIX + name);
  await opfsDel(`${SNAPSHOT_PREFIX + name}.json`);
}

export async function listSnapshots(): Promise<string[]> {
  const [idbKeys, opfsFiles] = await Promise.all([kvKeys(), opfsKeys(SNAPSHOT_PREFIX)]);
  const fromIdb = idbKeys
    .filter((k) => k.startsWith(SNAPSHOT_PREFIX))
    .map((k) => k.slice(SNAPSHOT_PREFIX.length));
  const fromOpfs = opfsFiles.map((k) => k.slice(SNAPSHOT_PREFIX.length).replace(/\.json$/, ""));
  return [...new Set([...fromIdb, ...fromOpfs])].sort();
}

// ─── Lint config ──────────────────────────────────────────────────────────

/** Persist the project's lint config (design rules). */
export function saveLintConfig(config: LintConfig): Promise<void> {
  return kvSet(LINT_CONFIG_KEY, config);
}

/** Load the saved lint config, or `null` if none has been saved yet. */
export function loadLintConfig(): Promise<LintConfig | null> {
  return kvGet<LintConfig>(LINT_CONFIG_KEY);
}

// ─── AI assistant settings ──────────────────────────────────────────────────

/**
 * Persist AI-assistant settings (provider, model, endpoint, and — for the
 * bring-your-own-key Claude provider — the API key). Stored only in the local
 * browser; never sent anywhere except the chosen provider's own endpoint.
 */
export function saveAiSettings(settings: AiSettings): Promise<void> {
  return kvSet(AI_SETTINGS_KEY, settings);
}

/** Load saved AI settings, or `null` if none have been saved yet. */
export function loadAiSettings(): Promise<AiSettings | null> {
  return kvGet<AiSettings>(AI_SETTINGS_KEY);
}

// ─── Migration history ───────────────────────────────────────────────────────

/** A single saved migration script entry. */
export interface MigrationRecord {
  /** Unique ID: ISO timestamp string used as the IDB key suffix. */
  id: string;
  /** User-provided label, or auto-generated if omitted. */
  name: string;
  /** The full migration SQL text. */
  sql: string;
  /** Target dialect the SQL was emitted for. */
  dialect: string;
  /** Unix-ms timestamp of when it was saved. */
  savedAt: number;
  /** Total number of diff ops. */
  opCount: number;
  /** Number of destructive ops (DROP TABLE / DROP COLUMN / etc.). */
  destructiveCount: number;
}

/** Save a migration to history. Returns the new record. */
export async function saveMigration(
  record: Omit<MigrationRecord, "id" | "savedAt">,
): Promise<MigrationRecord> {
  const id = new Date().toISOString().replace(/[:.]/g, "-");
  const full: MigrationRecord = { ...record, id, savedAt: Date.now() };
  await kvSet(`${MIGRATION_PREFIX}${id}`, full);
  return full;
}

/** Load all saved migration records, newest first. */
export async function listMigrations(): Promise<MigrationRecord[]> {
  const keys = await kvKeys();
  const ids = keys
    .filter((k) => k.startsWith(MIGRATION_PREFIX))
    .map((k) => k.slice(MIGRATION_PREFIX.length))
    .sort()
    .reverse();
  const records = await Promise.all(
    ids.map((id) => kvGet<MigrationRecord>(`${MIGRATION_PREFIX}${id}`)),
  );
  return records.filter((r): r is MigrationRecord => r !== null);
}

/** Delete a migration record by ID. */
export function deleteMigration(id: string): Promise<void> {
  return kvDel(`${MIGRATION_PREFIX}${id}`);
}
