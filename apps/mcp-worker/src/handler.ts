/**
 * The MCP Streamable HTTP transport (spec 2025-06-18, "basic/transports"),
 * reduced to what a stateless server with synchronous tools needs:
 *
 * - `POST /mcp` — one JSON-RPC message (or a 2025-03-26 batch) per request,
 *   answered with a single `application/json` body, or `202 Accepted` with no
 *   body when the message needs no reply (notifications, client responses).
 *   No SSE: every tool finishes inside the request, so there is nothing to
 *   stream.
 * - `GET /mcp` — `405`: the spec's way of saying "no server-initiated stream".
 * - `DELETE /mcp` — `405`: there are no sessions to terminate.
 * - `OPTIONS` — CORS preflight, so browser-based MCP clients can connect.
 *
 * The JSON-RPC handling itself is the Rust core's `mcp_handle`, injected as
 * `handle` so this module can be tested without a Workers runtime.
 *
 * Security posture (see docs/mcp.md): the tools are pure functions over the
 * text in the request — no credentials, no stored data, no outbound calls —
 * so there is no authentication and any `Origin` is accepted. The spec's
 * Origin check exists to stop DNS rebinding against servers on localhost
 * that hold local privileges; a public, stateless endpoint has nothing such a
 * page could reach that it cannot already reach by calling it directly.
 */

/** Handles one JSON-RPC message string; `undefined` means "no response". */
export type McpHandle = (message: string) => string | undefined;

/** Largest accepted request body. The core also caps each argument at 1 MB. */
export const MAX_BODY_BYTES = 2 * 1024 * 1024;

/** Protocol versions the core negotiates (`SUPPORTED_PROTOCOL_VERSIONS`). */
export const SUPPORTED_PROTOCOL_VERSIONS = ["2025-06-18", "2025-03-26", "2024-11-05"];

/** The path the MCP endpoint answers on. */
export const MCP_PATH = "/mcp";

const CORS_HEADERS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "POST, GET, OPTIONS",
  "Access-Control-Allow-Headers":
    "Content-Type, Accept, Authorization, Mcp-Session-Id, Mcp-Protocol-Version, Last-Event-ID",
  "Access-Control-Expose-Headers": "Mcp-Session-Id, Mcp-Protocol-Version",
  "Access-Control-Max-Age": "86400",
};

function respond(status: number, body: string | null, extra: Record<string, string> = {}) {
  const headers = new Headers({
    ...CORS_HEADERS,
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
    ...extra,
  });
  if (body !== null) headers.set("Content-Type", "application/json");
  return new Response(body, { status, headers });
}

/** A JSON-RPC error with a null id, for failures before a message is read. */
function rpcError(status: number, code: number, message: string, extra?: Record<string, string>) {
  const body = JSON.stringify({ jsonrpc: "2.0", id: null, error: { code, message } });
  return respond(status, body, extra);
}

/** `true` when `pathname` is the MCP endpoint (with or without a trailing slash). */
export function isMcpPath(pathname: string): boolean {
  return pathname === MCP_PATH || pathname === `${MCP_PATH}/`;
}

/**
 * Read the body as text, refusing more than `MAX_BODY_BYTES` without
 * buffering the rest — `Content-Length` can be absent (chunked) or wrong.
 */
async function readLimited(request: Request): Promise<string | null> {
  const declared = Number(request.headers.get("Content-Length") ?? "0");
  if (declared > MAX_BODY_BYTES) return null;
  if (!request.body) return "";
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > MAX_BODY_BYTES) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return new TextDecoder().decode(bytes);
}

/** A reply that is a lone error with a null id means the input was unreadable. */
function isUnreadableInput(reply: string): boolean {
  try {
    const parsed: unknown = JSON.parse(reply);
    return (
      typeof parsed === "object" &&
      parsed !== null &&
      !Array.isArray(parsed) &&
      "error" in parsed &&
      "id" in parsed &&
      parsed.id === null
    );
  } catch {
    return false;
  }
}

async function handlePost(request: Request, handle: McpHandle): Promise<Response> {
  const version = request.headers.get("Mcp-Protocol-Version");
  if (version !== null && !SUPPORTED_PROTOCOL_VERSIONS.includes(version)) {
    return rpcError(400, -32600, `Unsupported MCP-Protocol-Version: ${version}`);
  }
  const contentType = request.headers.get("Content-Type");
  if (contentType !== null && !contentType.toLowerCase().includes("application/json")) {
    return rpcError(415, -32600, "Content-Type must be application/json");
  }
  const body = await readLimited(request);
  if (body === null) {
    return rpcError(413, -32600, `Request body exceeds ${MAX_BODY_BYTES} bytes`);
  }
  let reply: string | undefined;
  try {
    reply = handle(body);
  } catch (error) {
    console.error("mcp_handle failed", error);
    return rpcError(500, -32603, "Internal error");
  }
  if (reply === undefined) return respond(202, null);
  return respond(isUnreadableInput(reply) ? 400 : 200, reply);
}

/** Serve one request to the MCP endpoint. */
export async function handleMcpRequest(request: Request, handle: McpHandle): Promise<Response> {
  switch (request.method) {
    case "OPTIONS":
      return respond(204, null);
    case "POST":
      return handlePost(request, handle);
    default:
      return rpcError(405, -32600, `Method ${request.method} not allowed; POST JSON-RPC here`, {
        Allow: "POST, OPTIONS",
      });
  }
}
