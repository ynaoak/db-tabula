import { Link } from "react-router-dom";
import { McpSetupSection } from "../components/McpSetupSection";
import { SiteFooter } from "../components/SiteFooter";
import { SiteHeader } from "../components/SiteHeader";
import { useT } from "../i18n";

const DIALECTS = ["PostgreSQL", "MySQL", "SQLite", "SQL Server", "DBML", "Atlas HCL", "Tabula DSL"];

export default function LandingPage() {
  const t = useT();
  const lp = t.landing;
  const FEATURES: { title: string; body: string; icon: JSX.Element }[] = [
    { title: lp.features.wasm.title, body: lp.features.wasm.body, icon: <BoltIcon /> },
    { title: lp.features.lossless.title, body: lp.features.lossless.body, icon: <SwapIcon /> },
    { title: lp.features.webgl.title, body: lp.features.webgl.body, icon: <DiagramIcon /> },
    { title: lp.features.convert.title, body: lp.features.convert.body, icon: <StackIcon /> },
    { title: lp.features.diff.title, body: lp.features.diff.body, icon: <DiffIcon /> },
    { title: lp.features.local.title, body: lp.features.local.body, icon: <LockIcon /> },
  ];
  return (
    <div className="min-h-screen bg-gray-950 text-gray-100">
      <SiteHeader />

      {/* Hero */}
      <section className="relative overflow-hidden border-b border-gray-800/60">
        <div
          className="pointer-events-none absolute inset-x-0 -top-40 h-80 opacity-40 blur-3xl"
          style={{
            background:
              "radial-gradient(60% 60% at 50% 0%, rgba(14,165,233,0.35) 0%, rgba(14,165,233,0) 70%)",
          }}
          aria-hidden="true"
        />
        <div className="relative mx-auto max-w-6xl px-6 pb-20 pt-20 sm:pt-28">
          <span className="inline-flex items-center gap-2 rounded-full border border-gray-800 bg-gray-900/60 px-3 py-1 text-xs font-medium text-gray-400">
            <span className="h-1.5 w-1.5 rounded-full bg-brand-500" />
            {lp.badge}
          </span>

          <h1 className="mt-6 max-w-3xl text-4xl font-bold leading-tight tracking-tight text-white sm:text-5xl">
            {lp.heroTitle}
            <span className="text-brand-500">{lp.heroTitleAccent}</span>
          </h1>

          <p className="mt-5 max-w-2xl text-lg leading-relaxed text-gray-400">{lp.heroBody}</p>

          <div className="mt-8 flex flex-wrap items-center gap-3">
            <Link
              to="/app"
              className="rounded-lg bg-brand-700 px-5 py-2.5 font-medium text-white shadow-lg shadow-brand-900/40 transition-colors hover:bg-brand-600"
            >
              {lp.openEditor}
            </Link>
            <Link
              to="/docs"
              className="rounded-lg border border-gray-700 px-5 py-2.5 font-medium text-gray-200 transition-colors hover:border-gray-600 hover:bg-gray-900"
            >
              {lp.readDocs}
            </Link>
          </div>

          <div className="mt-8 flex flex-wrap items-center gap-2 text-xs">
            {DIALECTS.map((d) => (
              <span
                key={d}
                className="rounded-md border border-gray-800 bg-gray-900/60 px-2.5 py-1 font-mono text-gray-300"
              >
                {d}
              </span>
            ))}
          </div>

          {/* Product mock */}
          <div className="mt-14">
            <HeroMock />
          </div>
        </div>
      </section>

      {/* Features */}
      <section id="features" className="mx-auto max-w-6xl px-6 py-20">
        <p className="text-sm font-semibold uppercase tracking-wider text-brand-500">
          {lp.whyKicker}
        </p>
        <h2 className="mt-2 max-w-2xl text-3xl font-bold tracking-tight text-white">
          {lp.whyTitle}
        </h2>
        <p className="mt-3 max-w-2xl text-gray-400">{lp.whyBody}</p>

        <div className="mt-12 grid gap-px overflow-hidden rounded-xl border border-gray-800 bg-gray-800 sm:grid-cols-2 lg:grid-cols-3">
          {FEATURES.map((f) => (
            <div key={f.title} className="bg-gray-950 p-6">
              <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-brand-500/10 text-brand-400">
                {f.icon}
              </div>
              <h3 className="mt-4 font-semibold text-gray-100">{f.title}</h3>
              <p className="mt-2 text-sm leading-relaxed text-gray-400">{f.body}</p>
            </div>
          ))}
        </div>
      </section>

      {/* Pipeline */}
      <section className="border-y border-gray-800/60 bg-gray-900/30">
        <div className="mx-auto max-w-6xl px-6 py-20">
          <p className="text-sm font-semibold uppercase tracking-wider text-brand-500">
            {lp.pipelineKicker}
          </p>
          <h2 className="mt-2 text-3xl font-bold tracking-tight text-white">{lp.pipelineTitle}</h2>

          <div className="mt-10 flex flex-col items-stretch gap-4 lg:flex-row lg:items-center">
            <PipelineCard
              kicker={lp.pipeline.inputKicker}
              title={lp.pipeline.inputTitle}
              body={lp.pipeline.inputBody}
            />
            <Arrow />
            <PipelineCard
              kicker={lp.pipeline.coreKicker}
              title={lp.pipeline.coreTitle}
              body={lp.pipeline.coreBody}
              highlight
            />
            <Arrow />
            <PipelineCard
              kicker={lp.pipeline.outputKicker}
              title={lp.pipeline.outputTitle}
              body={lp.pipeline.outputBody}
            />
          </div>
        </div>
      </section>

      {/* Surfaces */}
      <section className="mx-auto max-w-6xl px-6 py-20">
        <p className="text-sm font-semibold uppercase tracking-wider text-brand-500">
          {lp.surfacesKicker}
        </p>
        <h2 className="mt-2 max-w-2xl text-3xl font-bold tracking-tight text-white">
          {lp.surfacesTitle}
        </h2>
        <p className="mt-3 max-w-2xl text-gray-400">{lp.surfacesBody}</p>

        <div className="mt-12 grid gap-6 sm:grid-cols-2 lg:grid-cols-3">
          <SurfaceCard
            title={lp.surfaces.web.title}
            body={lp.surfaces.web.body}
            code={lp.surfaces.web.code}
          />
          <SurfaceCard
            title={lp.surfaces.desktop.title}
            body={lp.surfaces.desktop.body}
            code={lp.surfaces.desktop.code}
          />
          <SurfaceCard
            title={lp.surfaces.cli.title}
            body={lp.surfaces.cli.body}
            code={lp.surfaces.cli.code}
          />
        </div>
      </section>

      <McpSetupSection />

      {/* CTA */}
      <section className="mx-auto max-w-6xl px-6 py-20">
        <div className="relative overflow-hidden rounded-2xl border border-gray-800 bg-gray-900/50 px-8 py-14 text-center">
          <div
            className="pointer-events-none absolute inset-0 opacity-30 blur-2xl"
            style={{
              background:
                "radial-gradient(50% 80% at 50% 100%, rgba(14,165,233,0.4) 0%, rgba(14,165,233,0) 70%)",
            }}
            aria-hidden="true"
          />
          <h2 className="relative text-3xl font-bold tracking-tight text-white">{lp.ctaTitle}</h2>
          <p className="relative mx-auto mt-3 max-w-xl text-gray-400">{lp.ctaBody}</p>
          <Link
            to="/app"
            className="relative mt-7 inline-flex rounded-lg bg-brand-700 px-6 py-3 font-medium text-white shadow-lg shadow-brand-900/40 transition-colors hover:bg-brand-600"
          >
            {lp.openEditor}
          </Link>
        </div>
      </section>

      <SiteFooter />
    </div>
  );
}

function HeroMock() {
  const { mock } = useT().landing;
  return (
    <div className="overflow-hidden rounded-xl border border-gray-800 bg-gray-900/70 shadow-2xl shadow-black/40">
      <div className="flex items-center gap-2 border-b border-gray-800 bg-gray-900 px-4 py-2.5">
        <span className="h-3 w-3 rounded-full bg-gray-700" />
        <span className="h-3 w-3 rounded-full bg-gray-700" />
        <span className="h-3 w-3 rounded-full bg-gray-700" />
        <span className="ml-3 font-mono text-xs text-gray-500">{mock.file}</span>
      </div>
      <div className="grid gap-px bg-gray-800 md:grid-cols-2">
        {/* SQL side */}
        <pre className="overflow-x-auto bg-gray-950 p-5 font-mono text-[13px] leading-relaxed text-gray-300">
          <span className="text-gray-600">{mock.pgIn}</span>
          {"\n"}
          <span className="text-brand-400">CREATE TABLE</span> users ({"\n"} id{" "}
          <span className="text-emerald-400">uuid</span>{" "}
          <span className="text-brand-400">PRIMARY KEY</span>,{"\n"} email{" "}
          <span className="text-emerald-400">text</span>{" "}
          <span className="text-brand-400">NOT NULL</span>{" "}
          <span className="text-brand-400">UNIQUE</span>,{"\n"} is_active{" "}
          <span className="text-emerald-400">boolean</span>{" "}
          <span className="text-brand-400">DEFAULT</span> true,
          {"\n"} created_at <span className="text-emerald-400">timestamptz</span>
          {"\n"});
        </pre>
        {/* IR side */}
        <div className="bg-gray-950 p-5">
          <div className="mb-3 font-mono text-xs uppercase tracking-wider text-gray-600">
            {mock.mysqlOut}
          </div>
          <div className="rounded-lg border border-gray-800 bg-gray-900">
            <div className="flex items-center gap-2 border-b border-gray-800 px-3 py-2">
              <span className="font-mono text-xs text-brand-400">TABLE</span>
              <span className="font-semibold text-gray-100">users</span>
            </div>
            <dl className="divide-y divide-gray-800/70 font-mono text-xs">
              <MockRow name="id" type="char(36)" badge="PK" warn />
              <MockRow name="email" type="varchar(255)" badge="UQ" />
              <MockRow name="is_active" type="tinyint(1)" />
              <MockRow name="created_at" type="datetime(6)" warn />
            </dl>
          </div>
          <p className="mt-3 flex items-center gap-1.5 text-xs text-yellow-500/90">
            <WarnIcon /> {mock.warnings}
          </p>
        </div>
      </div>
    </div>
  );
}

function MockRow({
  name,
  type,
  badge,
  warn,
}: {
  name: string;
  type: string;
  badge?: string;
  warn?: boolean;
}) {
  return (
    <div className="flex items-center gap-2 px-3 py-1.5">
      <span className="text-gray-200">{name}</span>
      <span className="text-gray-500">{type}</span>
      {badge && (
        <span className="rounded bg-brand-500/15 px-1.5 text-[10px] font-semibold text-brand-300">
          {badge}
        </span>
      )}
      {warn && <span className="ml-auto text-yellow-500/80">⚠</span>}
    </div>
  );
}

function PipelineCard({
  kicker,
  title,
  body,
  highlight,
}: {
  kicker: string;
  title: string;
  body: string;
  highlight?: boolean;
}) {
  return (
    <div
      className={`flex-1 rounded-xl border p-6 ${
        highlight ? "border-brand-500/40 bg-brand-500/5" : "border-gray-800 bg-gray-950"
      }`}
    >
      <span
        className={`font-mono text-xs uppercase tracking-wider ${
          highlight ? "text-brand-400" : "text-gray-500"
        }`}
      >
        {kicker}
      </span>
      <h3 className="mt-1.5 text-lg font-semibold text-gray-100">{title}</h3>
      <p className="mt-2 text-sm leading-relaxed text-gray-400">{body}</p>
    </div>
  );
}

function SurfaceCard({
  title,
  body,
  code,
}: {
  title: string;
  body: string;
  code: string;
}) {
  return (
    <div className="flex flex-col rounded-xl border border-gray-800 bg-gray-950 p-6">
      <h3 className="font-semibold text-gray-100">{title}</h3>
      <p className="mt-2 flex-1 text-sm leading-relaxed text-gray-400">{body}</p>
      <code className="mt-4 block truncate rounded-md border border-gray-800 bg-gray-900/60 px-3 py-2 font-mono text-xs text-brand-300">
        {code}
      </code>
    </div>
  );
}

function Arrow() {
  return (
    <div className="flex items-center justify-center text-gray-700 lg:px-1">
      <svg
        aria-hidden="true"
        width="24"
        height="24"
        viewBox="0 0 24 24"
        fill="none"
        className="rotate-90 lg:rotate-0"
      >
        <path
          d="M5 12h14m0 0-5-5m5 5-5 5"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    </div>
  );
}

/* ── icons ─────────────────────────────────────────────────────────── */

function BoltIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <path
        d="M13 2 4 14h6l-1 8 9-12h-6l1-8Z"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
      />
    </svg>
  );
}
function SwapIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <path
        d="M4 7h13l-3-3m3 3-3 3M20 17H7l3-3m-3 3 3 3"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
function DiagramIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <rect x="3" y="4" width="7" height="6" rx="1" stroke="currentColor" strokeWidth="1.5" />
      <rect x="14" y="14" width="7" height="6" rx="1" stroke="currentColor" strokeWidth="1.5" />
      <path d="M10 7h4v7" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}
function StackIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <path
        d="M12 3 3 8l9 5 9-5-9-5Z"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
      />
      <path d="m3 13 9 5 9-5" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" />
    </svg>
  );
}
function DiffIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <path
        d="M6 3v12m0 0a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm0-12a3 3 0 1 0 0 0ZM18 21V9m0 0a3 3 0 1 0 0-6 3 3 0 0 0 0 6Zm0 0-6-3"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
function LockIcon() {
  return (
    <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none">
      <rect x="4" y="10" width="16" height="11" rx="2" stroke="currentColor" strokeWidth="1.5" />
      <path d="M8 10V7a4 4 0 0 1 8 0v3" stroke="currentColor" strokeWidth="1.5" />
    </svg>
  );
}
function WarnIcon() {
  return (
    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none">
      <path
        d="M12 3 2 20h20L12 3Z"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
      />
      <path d="M12 10v4m0 3h.01" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}
