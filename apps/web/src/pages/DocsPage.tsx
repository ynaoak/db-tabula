import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { SiteFooter } from "../components/SiteFooter";
import { SiteHeader } from "../components/SiteHeader";
import { useT } from "../i18n";

/** Column headers of the type-mapping table; also the per-cell React keys. */
const TYPE_COLUMNS = ["Canonical", "MySQL", "PostgreSQL", "SQLite", "SQL Server"];

const TYPE_ROWS = [
  ["Bool", "TINYINT(1)", "BOOLEAN", "INTEGER", "BIT"],
  ["Int · big", "BIGINT", "BIGINT", "INTEGER", "BIGINT"],
  ["Uuid", "CHAR(36) ⚠", "UUID", "TEXT ⚠", "UNIQUEIDENTIFIER"],
  ["Json", "JSON", "JSONB", "TEXT ⚠", "NVARCHAR(MAX)"],
  ["DateTime · tz", "DATETIME ⚠", "TIMESTAMPTZ", "TEXT ⚠", "DATETIMEOFFSET"],
];

export default function DocsPage() {
  const t = useT();
  const d = t.docs;

  const TOC = [
    { id: "overview", label: d.toc.overview },
    { id: "quick-start", label: d.toc.quickStart },
    { id: "architecture", label: d.toc.architecture },
    { id: "dialects", label: d.toc.dialects },
    { id: "desktop", label: d.toc.desktop },
    { id: "cli", label: d.toc.cli },
    { id: "type-mapping", label: d.toc.typeMapping },
    { id: "roadmap", label: d.toc.roadmap },
  ];

  const CLI_SUBCOMMANDS = [
    "schema",
    "migrate",
    "sync",
    "check",
    "diff",
    "query",
    "tables",
    "explain",
    "lint",
    "schemadiff",
    "sqlgen",
    "history",
    "analyze",
    "csv",
    "export",
    "conn",
    "convert",
    "format",
  ] as const;

  const DIALECTS: { name: string; status: "ready" | "planned"; note: string }[] = [
    { name: "PostgreSQL", status: "ready", note: d.dialects.notes.postgres },
    { name: "MySQL", status: "ready", note: d.dialects.notes.mysql },
    { name: "SQLite", status: "ready", note: d.dialects.notes.sqlite },
    { name: "SQL Server", status: "ready", note: d.dialects.notes.mssql },
    { name: "DBML", status: "ready", note: d.dialects.notes.dbml },
    { name: "Atlas HCL", status: "ready", note: d.dialects.notes.atlas },
    { name: "Tabula DSL", status: "ready", note: d.dialects.notes.tabula },
  ];

  const ROADMAP: { phase: string; title: string; status: "done" | "next" | "planned" }[] = [
    { phase: "Phase 1", title: d.roadmap.phase1, status: "done" },
    { phase: "Phase 2", title: d.roadmap.phase2, status: "done" },
    { phase: "Phase 3", title: d.roadmap.phase3, status: "done" },
    { phase: "Phase 4", title: d.roadmap.phase4, status: "done" },
    { phase: "Phase 5", title: d.roadmap.phase5, status: "done" },
    { phase: "Phase 6", title: d.roadmap.phase6, status: "done" },
    { phase: "Beyond", title: d.roadmap.beyond, status: "done" },
  ];

  return (
    <div className="min-h-screen bg-gray-950 text-gray-100">
      <SiteHeader />

      <div className="mx-auto flex max-w-6xl gap-10 px-6 py-12">
        {/* Sidebar */}
        <aside className="hidden w-48 shrink-0 lg:block">
          <nav className="sticky top-20 space-y-1">
            <p className="mb-2 px-3 text-xs font-semibold uppercase tracking-wider text-gray-600">
              {d.eyebrow}
            </p>
            {TOC.map((item) => (
              <a
                key={item.id}
                href={`#${item.id}`}
                className="block rounded-md px-3 py-1.5 text-sm text-gray-400 transition-colors hover:bg-gray-900 hover:text-gray-100"
              >
                {item.label}
              </a>
            ))}
          </nav>
        </aside>

        {/* Content */}
        <main className="min-w-0 flex-1">
          <p className="text-sm font-semibold uppercase tracking-wider text-brand-500">
            {d.eyebrow}
          </p>
          <h1 className="mt-1 text-3xl font-bold tracking-tight text-white">{d.title}</h1>
          <p className="mt-3 max-w-2xl text-gray-400">{d.intro}</p>

          <Section id="overview" title={d.overview.title}>
            <p>{d.overview.p1}</p>
            <p>{d.overview.p2}</p>
          </Section>

          <Section id="quick-start" title={d.quickStart.title}>
            <h3 className="text-base font-semibold text-gray-100">{d.quickStart.browser}</h3>
            <ol className="ml-5 list-decimal space-y-1.5 text-gray-400">
              <li>
                {d.quickStart.step1Pre}
                <Link to="/app" className="text-brand-400 hover:underline">
                  {d.quickStart.step1Link}
                </Link>
                {d.quickStart.step1Post}
              </li>
              <li>{d.quickStart.step2}</li>
              <li>{d.quickStart.step3}</li>
            </ol>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.quickStart.local}</h3>
            <CodeBlock>{`corepack enable
pnpm install
pnpm build:wasm     # build the Rust → WASM core
pnpm dev            # start the Vite dev server`}</CodeBlock>
          </Section>

          <Section id="architecture" title={d.architecture.title}>
            <p>{d.architecture.p1}</p>
            <CodeBlock>{`React + Vite (UI, Zustand state)
        │  Comlink RPC
        ▼
Web Worker ── WASM core (Rust)
              · Schema IR
              · Parsers  (PostgreSQL, MySQL, SQLite, SQL Server)
              · Emitters (PostgreSQL, MySQL, SQLite, SQL Server)
              · Type conversion + warnings`}</CodeBlock>
            <ul className="ml-5 list-disc space-y-1.5 text-gray-400">
              <li>{d.architecture.b1}</li>
              <li>{d.architecture.b2}</li>
              <li>{d.architecture.b3}</li>
            </ul>
          </Section>

          <Section id="dialects" title={d.dialects.title}>
            {/* `overflow-x-auto`, not `hidden`: these tables are wider than a phone,
                  and clipping them loses columns with no way to reach them. The
                  type-mapping table below already scrolls. */}
            <div className="overflow-x-auto rounded-lg border border-gray-800">
              <table className="w-full min-w-[32rem] text-left text-sm">
                <thead className="bg-gray-900 text-gray-400">
                  <tr>
                    <th className="px-4 py-2 font-medium">{d.dialects.colDialect}</th>
                    <th className="px-4 py-2 font-medium">{d.dialects.colStatus}</th>
                    <th className="hidden px-4 py-2 font-medium sm:table-cell">
                      {d.dialects.colNotes}
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-800">
                  {DIALECTS.map((row) => (
                    <tr key={row.name} className="bg-gray-950">
                      <td className="px-4 py-2.5 font-mono text-gray-200">{row.name}</td>
                      <td className="px-4 py-2.5">
                        <StatusPill ready={row.status === "ready"}>
                          {row.status === "ready" ? d.dialects.available : d.dialects.planned}
                        </StatusPill>
                      </td>
                      <td className="hidden px-4 py-2.5 text-gray-500 sm:table-cell">{row.note}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Section>

          <Section id="desktop" title={d.desktop.title}>
            <p>{d.desktop.p1}</p>
            <p>{d.desktop.p2}</p>

            <h3 className="text-base font-semibold text-gray-100">{d.desktop.studioTitle}</h3>
            <ul className="ml-5 list-disc space-y-1.5 text-gray-400">
              <li>{d.desktop.studioB1}</li>
              <li>{d.desktop.studioB2}</li>
              <li>{d.desktop.studioB3}</li>
              <li>{d.desktop.studioB4}</li>
              <li>{d.desktop.studioB5}</li>
            </ul>
            <p className="text-sm text-gray-500">{d.desktop.ergonomics}</p>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.desktop.dbTitle}</h3>
            <ul className="ml-5 list-disc space-y-1.5 text-gray-400">
              <li>{d.desktop.dbB1}</li>
              <li>{d.desktop.dbB2}</li>
              <li>{d.desktop.dbB3}</li>
            </ul>

            <div className="mt-6 rounded-lg border border-yellow-500/20 bg-yellow-500/5 p-4">
              <h3 className="flex items-center gap-1.5 text-sm font-semibold text-yellow-500">
                <span aria-hidden="true">⚠</span> {d.desktop.confirmTitle}
              </h3>
              <p className="mt-1.5 text-sm text-gray-400">{d.desktop.confirmBody}</p>
            </div>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.desktop.buildTitle}</h3>
            <CodeBlock>{`git clone https://github.com/ynaoak/db-tabula.git
cd db-tabula/apps/desktop
cargo run --release`}</CodeBlock>
          </Section>

          <Section id="cli" title={d.cli.title}>
            <p>{d.cli.intro}</p>

            {/* `overflow-x-auto`, not `hidden`: these tables are wider than a phone,
                  and clipping them loses columns with no way to reach them. The
                  type-mapping table below already scrolls. */}
            <div className="overflow-x-auto rounded-lg border border-gray-800">
              <table className="w-full min-w-[32rem] text-left text-sm">
                <thead className="bg-gray-900 text-gray-400">
                  <tr>
                    <th className="px-4 py-2 font-medium">{d.cli.colCommand}</th>
                    <th className="px-4 py-2 font-medium">{d.cli.colPurpose}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-800">
                  {CLI_SUBCOMMANDS.map((name) => (
                    <tr key={name} className="bg-gray-950">
                      <td className="whitespace-nowrap px-4 py-2.5 font-mono text-gray-200">
                        {name}
                      </td>
                      <td className="px-4 py-2.5 text-gray-400">{d.cli.subcommands[name]}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.cli.configTitle}</h3>
            <p>{d.cli.configIntro}</p>
            <CodeBlock>{`[source]
type = "postgres"
url = "postgres://app:\${DB_PASSWORD}@src-host:5432/analytics"
query = "SELECT id, name, score, updated_at FROM users"

[sink]
type = "mysql"
url = "mysql://app:\${DB_PASSWORD}@sink-host:3306/warehouse"
table = "users"

[sync]
batch_size = 500
prune = false

[schema]
primary_key = ["id"]

[[schema.column]]
name = "id"
type = "INT64"
nullable = false

[[schema.column]]
name = "name"
type = "STRING(MAX)"

[[schema.column]]
name = "score"
type = "FLOAT64"

[[schema.column]]
name = "updated_at"
type = "TIMESTAMP"`}</CodeBlock>
            <ul className="ml-5 list-disc space-y-1.5 text-gray-400">
              <li>{d.cli.configSourceNote}</li>
              <li>{d.cli.configSinkNote}</li>
              <li>{d.cli.configSyncNote}</li>
              <li>{d.cli.configSchemaNote}</li>
            </ul>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.cli.connTitle}</h3>
            <p>{d.cli.connIntro}</p>
            <CodeBlock>{`db-tabula conn add warehouse --type postgres --url postgres://app:pw@db:5432/warehouse
db-tabula conn list
db-tabula conn show warehouse
db-tabula conn remove warehouse

db-tabula query "SELECT 1" -C warehouse
db-tabula export -C warehouse --table users -o users.csv`}</CodeBlock>
            <p>{d.cli.connStorage}</p>

            <h3 className="mt-6 text-base font-semibold text-gray-100">{d.cli.examplesTitle}</h3>
            <CodeBlock>{`db-tabula check                          verify connectivity + sink readiness
db-tabula diff                           show schema drift vs the [schema] design
db-tabula migrate --dry-run              preview the migration plan
db-tabula sync --prune                   sync, deleting rows absent from source
db-tabula csv -f data.csv --pretty       CSV → formatted UPSERT SQL
db-tabula export -t Users -o users.csv   dump a table to CSV
db-tabula format -f dump.sql             pretty-print SQL
db-tabula convert --from pg --to dbml -f schema.sql   convert a schema's dialect
db-tabula analyze -f slow.log --schema schema.sql     digest a query log, suggest indexes`}</CodeBlock>

            <p className="text-sm text-gray-500">
              <span className="font-semibold text-gray-400">{d.cli.flagsTitle}: </span>
              {d.cli.flagsBody}
            </p>
          </Section>

          <Section id="type-mapping" title={d.typeMapping.title}>
            <p>
              {d.typeMapping.bodyPre}
              <span className="text-yellow-500">⚠</span>
              {d.typeMapping.bodyMid}
              <Code>docs/type-mapping.md</Code>
              {d.typeMapping.bodyPost}
            </p>
            <div className="overflow-x-auto rounded-lg border border-gray-800">
              <table className="w-full text-left font-mono text-xs">
                <thead className="bg-gray-900 text-gray-400">
                  <tr>
                    {TYPE_COLUMNS.map((h) => (
                      <th key={h} className="whitespace-nowrap px-4 py-2 font-medium">
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-800">
                  {TYPE_ROWS.map((row) => (
                    <tr key={row[0]} className="bg-gray-950">
                      {row.map((cell, i) => (
                        <td
                          key={TYPE_COLUMNS[i]}
                          className={`whitespace-nowrap px-4 py-2 ${
                            i === 0 ? "text-brand-300" : "text-gray-300"
                          }`}
                        >
                          {cell.includes("⚠") ? (
                            <>
                              {cell.replace(" ⚠", "")} <span className="text-yellow-500">⚠</span>
                            </>
                          ) : (
                            cell
                          )}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Section>

          <Section id="roadmap" title={d.roadmap.title}>
            <ul className="space-y-2.5">
              {ROADMAP.map((r) => (
                <li
                  key={r.phase}
                  className="flex items-center gap-3 rounded-lg border border-gray-800 bg-gray-950 px-4 py-3"
                >
                  <StatusPill ready={r.status === "done"} next={r.status === "next"}>
                    {r.status === "done"
                      ? d.roadmap.done
                      : r.status === "next"
                        ? d.roadmap.next
                        : d.roadmap.planned}
                  </StatusPill>
                  <span className="font-mono text-xs text-gray-500">{r.phase}</span>
                  <span className="text-sm text-gray-200">{r.title}</span>
                </li>
              ))}
            </ul>
          </Section>

          <div className="mt-12 flex flex-wrap gap-3 border-t border-gray-800 pt-8">
            <Link
              to="/app"
              className="rounded-lg bg-brand-700 px-5 py-2.5 font-medium text-white transition-colors hover:bg-brand-600"
            >
              {d.openEditor}
            </Link>
            <a
              href="https://github.com/ynaoak/db-tabula"
              target="_blank"
              rel="noreferrer"
              className="rounded-lg border border-gray-700 px-5 py-2.5 font-medium text-gray-200 transition-colors hover:border-gray-600 hover:bg-gray-900"
            >
              {d.viewGithub}
            </a>
          </div>
        </main>
      </div>

      <SiteFooter />
    </div>
  );
}

function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <section id={id} className="mt-12 scroll-mt-20">
      <h2 className="text-xl font-bold tracking-tight text-white">{title}</h2>
      <div className="mt-4 space-y-4 leading-relaxed text-gray-400">{children}</div>
    </section>
  );
}

function Code({ children }: { children: ReactNode }) {
  return (
    <code className="rounded bg-gray-900 px-1.5 py-0.5 font-mono text-[0.85em] text-brand-300">
      {children}
    </code>
  );
}

function CodeBlock({ children }: { children: string }) {
  return (
    <pre className="overflow-x-auto rounded-lg border border-gray-800 bg-gray-900/60 p-4 font-mono text-[13px] leading-relaxed text-gray-300">
      {children}
    </pre>
  );
}

function StatusPill({
  children,
  ready,
  next,
}: {
  children: ReactNode;
  ready?: boolean;
  next?: boolean;
}) {
  const tone = ready
    ? "bg-emerald-500/15 text-emerald-400"
    : next
      ? "bg-brand-500/15 text-brand-300"
      : "bg-gray-800 text-gray-400";
  return (
    <span className={`inline-flex shrink-0 rounded-full px-2.5 py-0.5 text-xs font-medium ${tone}`}>
      {children}
    </span>
  );
}
