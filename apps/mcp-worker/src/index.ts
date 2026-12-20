/**
 * Cloudflare Worker entry for db-tabula.ynaoak.dev.
 *
 * The site itself is still static assets (apps/web/dist, SPA fallback):
 * `wrangler.jsonc` routes only `/mcp` and `/mcp/*` to this script via
 * `assets.run_worker_first`, and everything else is served from assets
 * without invoking it. The final `env.ASSETS.fetch` is a safety net for any
 * request that reaches the script anyway.
 *
 * The WASM core is imported as a compiled `WebAssembly.Module` (Wrangler's
 * default rule for `.wasm` imports) and instantiated synchronously with
 * wasm-bindgen's `initSync` — Workers cannot `fetch` the module by URL the way
 * the browser build's default initialiser does. Instantiation happens once per
 * isolate, on the first MCP request.
 */

import { initSync, mcp_handle } from "@db-tabula/core-wasm";
import wasmModule from "@db-tabula/core-wasm/core_wasm_bg.wasm";
import { handleMcpRequest, isMcpPath } from "./handler";

/** The bindings declared in wrangler.jsonc. */
interface Env {
  ASSETS: { fetch(request: Request): Promise<Response> };
}

let ready = false;

function handle(message: string): string | undefined {
  if (!ready) {
    initSync({ module: wasmModule });
    ready = true;
  }
  return mcp_handle(message);
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (isMcpPath(pathname)) return handleMcpRequest(request, handle);
    if (pathname.startsWith("/mcp/")) {
      return new Response("Not found", { status: 404 });
    }
    return env.ASSETS.fetch(request);
  },
};
