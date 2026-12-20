//! `db-tabula mcp` — serve the schema tools to an MCP client (Claude Code,
//! Claude Desktop, …) over the stdio transport.
//!
//! Newline-delimited JSON-RPC: one message per line on stdin, one response per
//! line on stdout, nothing else on stdout (logs go to stderr through
//! `tracing`). The protocol itself lives in `core_wasm::mcp`, shared with the
//! remote (Cloudflare Worker) transport, so both expose exactly the same tools.
//! Exits cleanly when the client closes stdin.

use std::io::{self, BufRead, Write};

use core_wasm::mcp;
use db_tabula::Result;

/// Arguments of `db-tabula mcp`.
#[derive(clap::Args)]
pub(crate) struct McpArgs {}

pub(crate) async fn run(_args: McpArgs) -> Result<()> {
    tracing::info!(
        "db-tabula MCP server {} (protocol {}) on stdio",
        mcp::SERVER_VERSION,
        mcp::LATEST_PROTOCOL_VERSION
    );
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(stdin.lock(), stdout.lock())?;
    tracing::info!("stdin closed; MCP server exiting");
    Ok(())
}

/// Answer every line of `input` on `output` until EOF.
///
/// Lines are read as bytes and decoded lossily, so a stray invalid UTF-8 byte
/// produces a JSON-RPC parse error for that message rather than ending the
/// session. Blank lines are skipped.
fn serve<R: BufRead, W: Write>(mut input: R, mut output: W) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(reply) = mcp::handle_message(text) {
            // serde_json never emits a raw newline inside a message, so one
            // reply is always exactly one line.
            output.write_all(reply.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::serve;

    #[test]
    fn answers_requests_line_by_line_and_skips_notifications() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            "not json\n",
        );
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf-8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].contains("\"protocolVersion\":\"2025-06-18\""));
        assert!(lines[1].contains("\"tools\""));
        assert!(lines[2].contains("-32700"));
    }
}
