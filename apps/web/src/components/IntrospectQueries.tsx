import { useState } from "react";
import { useT } from "../i18n";

/** Introspection queries that dump a database's DDL as SQL text. */
const INTROSPECT_QUERIES: Record<string, { label: string; query: string; hint: string }> = {
  postgres: {
    label: "PostgreSQL",
    query: `-- Run this with psql or any PG client:
pg_dump --schema-only --no-owner --no-acl <database> | \\
  grep -v '^--' | \\
  grep -v '^$' | \\
  grep -v '^SET' | \\
  grep -v '^SELECT' | \\
  grep -v '^COMMENT ON EXTENSION'

-- Or for a specific schema only:
pg_dump --schema-only --no-owner --no-acl --schema=public <database>`,
    hint: "Copy the output and paste it into the editor as PostgreSQL DDL.",
  },
  mysql: {
    label: "MySQL / MariaDB",
    query: `-- Run with mysqldump (preferred — cleanest output):
mysqldump --no-data --compact <database>

-- Or from the mysql client, list tables then script each one:
SHOW TABLES;
SHOW CREATE TABLE <table>;`,
    hint: "Use mysqldump --no-data --compact <db> for the cleanest output.",
  },
  sqlite: {
    label: "SQLite",
    query: `-- In the sqlite3 CLI:
.output /tmp/schema.sql
.schema
.quit

-- Or programmatically:
SELECT sql || ';' FROM sqlite_master
WHERE type IN ('table', 'index', 'view', 'trigger')
  AND sql IS NOT NULL
ORDER BY type, name;`,
    hint: "Paste the .schema output or the SELECT result into the editor as SQLite DDL.",
  },
  mssql: {
    label: "SQL Server",
    query: `-- In SSMS or sqlcmd, run the built-in Script Objects wizard,
-- or use this T-SQL snippet for table definitions:
SELECT
  'CREATE TABLE [' + t.TABLE_SCHEMA + '].[' + t.TABLE_NAME + '] (' +
    STRING_AGG(
      '\\n  [' + c.COLUMN_NAME + '] ' + c.DATA_TYPE +
      CASE WHEN c.CHARACTER_MAXIMUM_LENGTH IS NOT NULL
           THEN '(' + CAST(c.CHARACTER_MAXIMUM_LENGTH AS VARCHAR) + ')' ELSE '' END +
      CASE WHEN c.IS_NULLABLE = 'NO' THEN ' NOT NULL' ELSE ' NULL' END,
      ','
    ) WITHIN GROUP (ORDER BY c.ORDINAL_POSITION) +
  '\\n);' AS ddl
FROM INFORMATION_SCHEMA.TABLES t
JOIN INFORMATION_SCHEMA.COLUMNS c
  ON t.TABLE_NAME = c.TABLE_NAME AND t.TABLE_SCHEMA = c.TABLE_SCHEMA
WHERE t.TABLE_TYPE = 'BASE TABLE'
GROUP BY t.TABLE_SCHEMA, t.TABLE_NAME;`,
    hint: "For the most complete output, use SSMS → Tasks → Generate Scripts.",
  },
};

/**
 * The connection dialog's "introspect" tab: a copy-ready command per database
 * that dumps its DDL, to run locally and paste back in.
 */
export function IntrospectQueries({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [introspectDialect, setIntrospectDialect] = useState("postgres");
  const [copied, setCopied] = useState(false);
  const entry = INTROSPECT_QUERIES[introspectDialect];

  const handleCopyQuery = () => {
    navigator.clipboard.writeText(entry.query).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };

  return (
    <>
      <p className="text-xs text-gray-400">{t.dbConnect.introspectHint}</p>
      <div className="flex gap-2 flex-wrap">
        {Object.entries(INTROSPECT_QUERIES).map(([k, v]) => (
          <button
            key={k}
            type="button"
            onClick={() => setIntrospectDialect(k)}
            className={`px-2 py-1 text-xs rounded border transition-colors ${
              introspectDialect === k
                ? "border-brand-500 text-brand-400 bg-brand-950/30"
                : "border-gray-700 text-gray-500 hover:text-gray-300 hover:border-gray-600"
            }`}
          >
            {v.label}
          </button>
        ))}
      </div>
      <pre className="text-[10px] font-mono text-gray-400 bg-gray-800 rounded p-3 overflow-auto max-h-48 leading-relaxed whitespace-pre-wrap">
        {entry.query}
      </pre>
      <p className="text-xs text-gray-500 italic">{entry.hint}</p>
      <div className="flex items-center gap-2 pt-1">
        <button
          type="button"
          onClick={handleCopyQuery}
          className="px-3 py-1.5 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600 text-white transition-colors"
        >
          {copied ? t.dbConnect.queryCopied : t.dbConnect.copyQuery}
        </button>
        <button
          type="button"
          onClick={onClose}
          className="px-3 py-1.5 text-xs rounded bg-gray-800 hover:bg-gray-700 text-gray-300 border border-gray-700"
        >
          {t.dbConnect.cancel}
        </button>
      </div>
    </>
  );
}
