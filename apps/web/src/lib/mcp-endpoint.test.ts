import { describe, expect, it } from "vitest";
import { DEFAULT_MCP_ENDPOINT, resolveMcpEndpoint } from "./mcp-endpoint";

describe("resolveMcpEndpoint", () => {
  it("appends /mcp to the origin", () => {
    expect(resolveMcpEndpoint("https://preview.example.dev")).toBe(
      "https://preview.example.dev/mcp",
    );
  });
  it("tolerates a trailing slash", () => {
    expect(resolveMcpEndpoint("http://localhost:4173/")).toBe("http://localhost:4173/mcp");
  });
  it("falls back to production without a usable origin", () => {
    expect(resolveMcpEndpoint(undefined)).toBe(DEFAULT_MCP_ENDPOINT);
    expect(resolveMcpEndpoint("")).toBe(DEFAULT_MCP_ENDPOINT);
    expect(resolveMcpEndpoint("null")).toBe(DEFAULT_MCP_ENDPOINT);
  });
});
