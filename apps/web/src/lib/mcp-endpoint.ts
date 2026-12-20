/** Public production MCP endpoint, used when no browser origin is available. */
export const DEFAULT_MCP_ENDPOINT = "https://db-tabula.ynaoak.dev/mcp";

/**
 * The remote MCP URL for the site being viewed, so preview deploys show their
 * own URL. Falls back to production when there is no usable origin (SSR, tests).
 */
export function resolveMcpEndpoint(origin?: string): string {
  if (!origin || origin === "null") return DEFAULT_MCP_ENDPOINT;
  return `${origin.replace(/\/+$/, "")}/mcp`;
}

/** Endpoint for the current window, or the production default without one. */
export function currentMcpEndpoint(): string {
  return resolveMcpEndpoint(typeof window === "undefined" ? undefined : window.location.origin);
}
