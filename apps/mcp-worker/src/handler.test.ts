/**
 * The HTTP transport against the real WASM core (the committed
 * `packages/core-wasm/pkg` build), instantiated from disk the same way the
 * Worker does — `initSync` with the module bytes — since Node cannot fetch a
 * `file:` URL.
 */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { initSync, mcp_handle } from "@db-tabula/core-wasm";
import { beforeAll, describe, expect, it } from "vitest";
import {
  MAX_BODY_BYTES,
  SUPPORTED_PROTOCOL_VERSIONS,
  handleMcpRequest,
  isMcpPath,
} from "./handler";

const URL_MCP = "https://db-tabula.example/mcp";

beforeAll(() => {
  const wasmPath = fileURLToPath(
    new URL("../../../packages/core-wasm/pkg/core_wasm_bg.wasm", import.meta.url),
  );
  initSync({ module: readFileSync(wasmPath) });
});

function post(body: unknown, headers: Record<string, string> = {}): Request {
  return new Request(URL_MCP, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
      ...headers,
    },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });
}

async function rpc(body: unknown, headers?: Record<string, string>) {
  const res = await handleMcpRequest(post(body, headers), mcp_handle);
  return { res, json: res.status === 202 ? null : await res.json() };
}

describe("MCP over Streamable HTTP", () => {
  it("initializes and echoes each supported protocol version", async () => {
    for (const protocolVersion of SUPPORTED_PROTOCOL_VERSIONS) {
      const { res, json } = await rpc({
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: { protocolVersion, capabilities: {}, clientInfo: { name: "t", version: "0" } },
      });
      expect(res.status).toBe(200);
      expect(res.headers.get("Content-Type")).toBe("application/json");
      expect(res.headers.get("Access-Control-Allow-Origin")).toBe("*");
      expect(json.result.protocolVersion).toBe(protocolVersion);
      expect(json.result.serverInfo.name).toBe("db-tabula");
    }
  });

  it("answers notifications with 202 and no body", async () => {
    const res = await handleMcpRequest(
      post({ jsonrpc: "2.0", method: "notifications/initialized" }),
      mcp_handle,
    );
    expect(res.status).toBe(202);
    expect(await res.text()).toBe("");
  });

  it("lists and calls tools", async () => {
    const headers = { "Mcp-Protocol-Version": "2025-06-18" };
    const list = await rpc({ jsonrpc: "2.0", id: 2, method: "tools/list" }, headers);
    const names = list.json.result.tools.map((t: { name: string }) => t.name);
    expect(names).toContain("convert_schema");

    const call = await rpc(
      {
        jsonrpc: "2.0",
        id: 3,
        method: "tools/call",
        params: {
          name: "convert_schema",
          arguments: {
            input: "CREATE TABLE users (id BIGSERIAL PRIMARY KEY, email TEXT NOT NULL);",
            from: "postgres",
            to: "dbml",
          },
        },
      },
      headers,
    );
    expect(call.res.status).toBe(200);
    expect(call.json.result.isError).toBe(false);
    expect(call.json.result.structuredContent.output).toContain("Table users");
  });

  it("serves knowledge resources and the review prompt", async () => {
    const list = await rpc({ jsonrpc: "2.0", id: 4, method: "resources/list" });
    const uris = list.json.result.resources.map((r: { uri: string }) => r.uri);
    expect(uris).toContain("db-tabula://knowledge/review-checklist");

    const missing = await rpc({
      jsonrpc: "2.0",
      id: 5,
      method: "resources/read",
      params: { uri: "db-tabula://knowledge/nope" },
    });
    expect(missing.json.error.code).toBe(-32002);

    const prompts = await rpc({ jsonrpc: "2.0", id: 6, method: "prompts/list" });
    expect(prompts.json.result.prompts[0].name).toBe("review_schema_design");
  });

  it("rejects an unsupported protocol version header", async () => {
    const { res } = await rpc(
      { jsonrpc: "2.0", id: 1, method: "ping" },
      {
        "Mcp-Protocol-Version": "1999-01-01",
      },
    );
    expect(res.status).toBe(400);
  });

  it("returns 400 with a parse error for malformed JSON", async () => {
    const { res, json } = await rpc("{ nope");
    expect(res.status).toBe(400);
    expect(json.error.code).toBe(-32700);
  });

  it("returns 413 for an oversized body", async () => {
    const { res } = await rpc("x".repeat(MAX_BODY_BYTES + 1));
    expect(res.status).toBe(413);
  });

  it("returns 415 for a non-JSON content type", async () => {
    const { res } = await rpc("{}", { "Content-Type": "text/plain" });
    expect(res.status).toBe(415);
  });

  it("refuses GET with 405 and answers CORS preflight", async () => {
    const get = await handleMcpRequest(new Request(URL_MCP), mcp_handle);
    expect(get.status).toBe(405);
    expect(get.headers.get("Allow")).toBe("POST, OPTIONS");

    const pre = await handleMcpRequest(new Request(URL_MCP, { method: "OPTIONS" }), mcp_handle);
    expect(pre.status).toBe(204);
    expect(pre.headers.get("Access-Control-Allow-Headers")).toContain("Mcp-Protocol-Version");
  });

  it("maps a throwing core to a 500 JSON-RPC error", async () => {
    const res = await handleMcpRequest(post({ jsonrpc: "2.0", id: 1, method: "ping" }), () => {
      throw new Error("boom");
    });
    expect(res.status).toBe(500);
    expect((await res.json()).error.code).toBe(-32603);
  });

  it("matches only the MCP path", () => {
    expect(isMcpPath("/mcp")).toBe(true);
    expect(isMcpPath("/mcp/")).toBe(true);
    expect(isMcpPath("/mcpx")).toBe(false);
    expect(isMcpPath("/")).toBe(false);
  });
});
