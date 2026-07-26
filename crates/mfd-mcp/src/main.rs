//! `mfd-mcp` — the MCP recovery server. **Scaffold only** (task 1.3f).
//!
//! Task 1.3-mcp implements this: four read-only tools over `protocol::buf` —
//! `manifold_fetch_full`, `manifold_search_output`, `manifold_tail`, `manifold_list_recent` —
//! each byte-capped and paginated, each passing its response through `protocol::redact` before it
//! leaves the process, and each skipping buffer directories that lack a committed `meta.json`.
//!
//! This file exists so the workspace manifest is complete before Wave 2 dispatches. It compiles
//! and does nothing; the owning session replaces it wholesale.

fn main() {
    eprintln!(
        "mfd-mcp is not implemented yet (task 1.3-mcp). The buffer store it will serve is at \
         {}.",
        protocol::buf::root()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<no home directory>".to_string())
    );
    std::process::exit(1);
}
