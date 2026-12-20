import { type KeyboardEvent, useRef, useState } from "react";
import { useT } from "../i18n";
import { CodeBlock } from "./CopyButton";

type ClientId = "claudeCode" | "claudeDesktop" | "claudeAi" | "chatgpt";

const CLIENTS: { id: ClientId; label: string; hedged: boolean }[] = [
  { id: "claudeCode", label: "Claude Code", hedged: false },
  { id: "claudeDesktop", label: "Claude Desktop", hedged: false },
  { id: "claudeAi", label: "claude.ai", hedged: true },
  { id: "chatgpt", label: "ChatGPT", hedged: true },
];

const DESKTOP_CONFIG = `{
  "mcpServers": {
    "db-tabula": {
      "command": "/path/to/db-tabula",
      "args": ["mcp"]
    }
  }
}`;

/** Accessible tablist of per-client setup instructions. */
export function McpClientTabs({ endpoint }: { endpoint: string }) {
  const { mcp } = useT().landing;
  const [active, setActive] = useState<ClientId>("claudeCode");
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});

  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let next = index;
    if (e.key === "ArrowRight") next = (index + 1) % CLIENTS.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + CLIENTS.length) % CLIENTS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = CLIENTS.length - 1;
    else return;
    e.preventDefault();
    const id = CLIENTS[next].id;
    setActive(id);
    tabRefs.current[id]?.focus();
  };

  const client = CLIENTS.find((c) => c.id === active) ?? CLIENTS[0];

  return (
    <div className="mt-6 min-w-0">
      <div
        role="tablist"
        aria-label={mcp.tabsLabel}
        className="flex overflow-x-auto border-b border-gray-800 sm:gap-1"
      >
        {CLIENTS.map((c, i) => (
          <button
            key={c.id}
            ref={(el) => {
              tabRefs.current[c.id] = el;
            }}
            type="button"
            role="tab"
            id={`mcp-tab-${c.id}`}
            aria-selected={active === c.id}
            aria-controls={`mcp-panel-${c.id}`}
            tabIndex={active === c.id ? 0 : -1}
            onClick={() => setActive(c.id)}
            onKeyDown={(e) => onKeyDown(e, i)}
            className={`-mb-px whitespace-nowrap border-b-2 px-1.5 py-2 text-[13px] font-medium sm:px-3 sm:text-sm transition-colors ${
              active === c.id
                ? "border-brand-500 text-white"
                : "border-transparent text-gray-400 hover:text-gray-200"
            }`}
          >
            {c.label}
          </button>
        ))}
      </div>

      <div
        role="tabpanel"
        id={`mcp-panel-${client.id}`}
        aria-labelledby={`mcp-tab-${client.id}`}
        className="min-w-0 rounded-b-xl border border-t-0 border-gray-800 bg-gray-950 p-5"
      >
        <ol className="list-decimal space-y-2 pl-5 text-sm leading-relaxed text-gray-300 marker:text-gray-500">
          {mcp[client.id].steps.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ol>

        <div className="mt-4 space-y-3">
          {client.id === "claudeCode" && (
            <>
              <CodeBlock
                caption={mcp.remoteLabel}
                code={`claude mcp add --transport http db-tabula ${endpoint}`}
              />
              <CodeBlock
                caption={mcp.localLabel}
                code="claude mcp add db-tabula -- db-tabula mcp"
              />
              <p className="text-xs text-gray-500">{mcp.localNote}</p>
            </>
          )}
          {client.id === "claudeDesktop" && (
            <CodeBlock caption="claude_desktop_config.json" code={DESKTOP_CONFIG} />
          )}
        </div>

        {client.hedged && <p className="mt-4 text-xs text-gray-500">{mcp.hedge}</p>}
      </div>
    </div>
  );
}
