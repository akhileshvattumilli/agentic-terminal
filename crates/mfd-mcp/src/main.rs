//! `mfd-mcp` — Manifold's MCP recovery server (task 1.3-mcp).
//!
//! A long-lived stdio child, started once per Claude Code session, serving four read-only tools
//! over the buffer store `mfd` writes. It is the sanctioned way for the model to recover what
//! shaping elided.
//!
//! # Why this is a separate binary from `mfd`
//!
//! `mfd` is spawned on every Bash tool call, so it is size-profiled and deliberately no-tokio.
//! None of that reasoning applies here: this process starts once per session and spends its life
//! blocked on stdin, so tokio's cost is paid once and is irrelevant at that frequency, while the
//! correctness of a maintained MCP implementation matters on every request. Hence `rmcp` here, and
//! the `opt-level = 3` package override in the root manifest.
//!
//! The runtime is **current-thread** on purpose: one stdio client, entirely IO-bound, so the
//! multi-thread runtime would buy nothing and cost startup.
//!
//! # `anthropic/maxResultSizeChars`
//!
//! The roadmap asks for this vendor extension "best-effort", noting that rmcp's support for
//! emitting it was unverified. Verified now: it cannot be emitted. `rmcp::model::ToolAnnotations`
//! in 2.2.0 is a closed struct (`title`, `read_only_hint`, `destructive_hint`, `idempotent_hint`,
//! …) with no field for arbitrary vendor keys, and `#[tool(annotations(...))]` only populates
//! those. So the hint is **not** advertised, and our own byte cap is the entire enforcement
//! mechanism — which the roadmap already designated as the real one. Recorded here rather than
//! left as a silent gap; if a later rmcp adds annotation passthrough this becomes a one-line
//! addition.

mod tools;

use rmcp::model::{ProtocolVersion, ServerCapabilities, ServerInfo};
use rmcp::transport::stdio;
use rmcp::{tool_handler, ServerHandler, ServiceExt};

use tools::ManifoldServer;

#[tool_handler(router = self.tool_router)]
impl ServerHandler for ManifoldServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::V_2025_06_18)
            .with_instructions(
                "Manifold stores the full output of shaped Bash commands locally. When a tool \
                 result begins with a [manifold] pointer header, the elided remainder is \
                 recoverable here using the id from that header. Prefer manifold_search_output or \
                 manifold_tail over manifold_fetch_full: the point of shaping is that you rarely \
                 need the whole buffer, and fetching all of it undoes the saving.",
            )
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    // Diagnostics go to stderr and nowhere else. stdout is the JSON-RPC channel, and a stray
    // print there corrupts the protocol stream in a way that is miserable to debug.
    if let Err(e) = run().await {
        eprintln!("mfd-mcp: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let service = ManifoldServer::new().serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
