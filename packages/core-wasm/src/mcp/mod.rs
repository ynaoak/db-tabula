//! Model Context Protocol (MCP) server core.
//!
//! The pure, I/O-free half of db-tabula's MCP server: JSON-RPC 2.0 message
//! handling, the MCP lifecycle (`initialize` / `ping`), and the schema tools
//! (`tools/list` / `tools/call`), plus the review knowledge store as resources
//! (`resources/*`) and a review prompt (`prompts/*`). Each transport is a thin shell around
//! [`handle_message`]:
//!
//! ```text
//! stdio (apps/cli `db-tabula mcp`) ─┐
//!                                   ├─▶ handle_message(json) ─▶ Option<json>
//! Streamable HTTP (Cloudflare Worker,┘      (this module)
//!   via the `mcp_handle` WASM export)
//! ```
//!
//! The server is **stateless**: nothing is remembered between messages, so a
//! request is answered the same way whether or not `initialize` came first.
//! That is what lets the HTTP transport run one message per Worker request
//! without sessions. Tools only transform the text they are given — no
//! database connections, no file system, no network.

mod handlers;
pub mod knowledge;
mod knowledge_tool;
mod library;
mod protocol;
mod summary;
mod tools;

#[cfg(test)]
mod knowledge_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_tests;

pub use protocol::{handle_message, LATEST_PROTOCOL_VERSION, SUPPORTED_PROTOCOL_VERSIONS};
pub use tools::{tool_definitions, MAX_INPUT_BYTES};

/// The `serverInfo.name` reported by `initialize`.
pub const SERVER_NAME: &str = "db-tabula";

/// The `serverInfo.version` reported by `initialize` (the core crate version).
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
