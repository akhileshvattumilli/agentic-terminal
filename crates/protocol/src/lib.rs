//! Shared protocol surface for Manifold's L2 buffer store.
//!
//! `mfd` writes the store from its PostToolUse hook; `mfd-mcp` reads it to serve the recovery
//! tools. The two are separate binaries on purpose (`mfd` is spawned once per Bash call and is
//! size-profiled; the MCP server is a long-lived stdio child that wants tokio and `opt-level=3`),
//! so everything they must agree on byte-for-byte lives here and nowhere else:
//!
//! - [`envelope`] — envelope v0, which is also the store's commit marker
//! - [`buf`] — the on-disk layout, commit discipline, and collision-safe directory reservation
//! - [`redact`] — the read-time secret/escape pass both sides apply before text reaches the model

pub mod buf;
pub mod envelope;
pub mod redact;

pub use envelope::{Envelope, ExitSource, PersistedSource};
