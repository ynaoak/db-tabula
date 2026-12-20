import { useMemo } from "react";
import { useT } from "../i18n";
import { currentMcpEndpoint } from "../lib/mcp-endpoint";
import { CopyButton } from "./CopyButton";
import { McpClientTabs } from "./McpClientTabs";

/** Landing-page guide for connecting AI assistants to the db-tabula MCP server. */
export function McpSetupSection() {
  const { mcp } = useT().landing;
  const endpoint = useMemo(currentMcpEndpoint, []);
  const items = [mcp.tools, mcp.knowledge, mcp.prompt];

  return (
    <section id="mcp" className="mx-auto max-w-6xl scroll-mt-16 px-6 py-20">
      <p className="text-sm font-semibold uppercase tracking-wider text-brand-500">{mcp.kicker}</p>
      <h2 className="mt-2 max-w-2xl text-3xl font-bold tracking-tight text-white">{mcp.title}</h2>
      <p className="mt-3 max-w-2xl text-gray-400">{mcp.body}</p>

      <div className="mt-10 grid min-w-0 gap-10 lg:grid-cols-2">
        <div className="min-w-0">
          <div className="rounded-xl border border-gray-800 bg-gray-900/50 p-4">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
              <span className="text-xs font-medium text-gray-500">{mcp.endpointLabel}</span>
              <span className="text-xs text-gray-400">{mcp.transport}</span>
            </div>
            <div className="mt-2 flex min-w-0 items-center gap-2 rounded-md border border-gray-800 bg-gray-950 p-2">
              <code
                data-testid="mcp-endpoint"
                className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap px-1 py-1 font-mono text-sm text-brand-300"
              >
                {endpoint}
              </code>
              <CopyButton text={endpoint} label={mcp.copy} />
            </div>
          </div>
          <McpClientTabs endpoint={endpoint} />
        </div>

        <div className="min-w-0">
          <h3 className="text-sm font-semibold uppercase tracking-wider text-gray-500">
            {mcp.canDoTitle}
          </h3>
          <div className="mt-4 grid gap-4">
            {items.map((item) => (
              <div key={item.title} className="rounded-xl border border-gray-800 bg-gray-950 p-5">
                <h4 className="font-semibold text-gray-100">{item.title}</h4>
                <p className="mt-2 text-sm leading-relaxed text-gray-400">{item.body}</p>
              </div>
            ))}
          </div>

          <div className="mt-4 rounded-xl border border-brand-500/30 bg-brand-500/5 p-5">
            <p className="text-xs font-medium uppercase tracking-wider text-brand-400">
              {mcp.exampleLabel}
            </p>
            <p className="mt-2 break-words text-sm leading-relaxed text-gray-200">
              {mcp.examplePrompt}
            </p>
          </div>
          <p className="mt-4 text-xs text-gray-500">{mcp.footnote}</p>
        </div>
      </div>
    </section>
  );
}
