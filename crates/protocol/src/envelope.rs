//! Envelope v0 — the buffer-store record, written as `meta.json`.
//!
//! Under L2 the agent reads *text*, so the envelope is no longer something the model sees. It is
//! (i) the store's own record and (ii) the return shape of the `mfd-mcp` tools. What the model
//! sees inline is the one-line pointer header built in `hook::post`.
//!
//! **`meta.json` is also the commit marker.** A buffer directory counts as committed if and only
//! if it contains a complete, parseable `meta.json`; see `buf`. That is why this type is written
//! last and via a temp-file rename, never in place.

use serde::{Deserialize, Serialize};

/// Envelope schema version. Bumping this is a break; extend-never-break is the standing rule and
/// the `exit` widening below was the one ratified exception, taken while there were no external
/// consumers.
pub const ENVELOPE_VERSION: u32 = 0;

/// How the `exit` value was arrived at. Recording the provenance is the whole point of the
/// ratified widening: a sentinel `exit: -1` lies to every consumer, and a bare `null` cannot be
/// distinguished from "we did not look".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitSource {
    /// Read from a real field or a documented format — e.g. parsing `Exit code N` out of a
    /// `PostToolUseFailure` payload, or a P2 PTY child's actual wait status.
    Observed,
    /// Deduced from platform behavior rather than read anywhere. On CC 2.1.220 a `PostToolUse`
    /// payload only ever exists for a command that exited 0 (probe P5), so the L2 hook path
    /// records `exit: 0` with this provenance. It is a claim about the platform, and it is
    /// exactly the kind of claim a CC release can invalidate silently — hence the 1.10 watch
    /// list entry for success-only firing.
    Implied,
    /// Derived from output content or heuristics. **Nothing in P1 may produce this.** A guessed
    /// exit code is worse than a null one, because a consumer cannot tell it is a guess.
    Inferred,
    /// No exit information available on this path or version.
    Unavailable,
}

/// Where the stored bytes came from, which is what makes `full_ref`'s promise checkable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedSource {
    /// Copied from CC's own persisted output file (`tool_response.persistedOutputPath`) during
    /// hook execution. The buffer holds the command's complete output.
    CcPersisted,
    /// Copied from the payload the hook was handed. Above CC's ~30 KB clamp that is a prefix of
    /// the real output, not the whole of it — `source_truncated_upstream` says so.
    HookPayload,
}

/// The `meta.json` record for one buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// Always [`ENVELOPE_VERSION`].
    pub v: u32,
    /// `tool_use_id`, or that id plus a disambiguating suffix when a collision-safe write had to
    /// pick a new directory. Probe P6 found ids unique in-session and stable across `/resume`,
    /// but the store never relies on that: see `buf::reserve_dir`.
    pub id: String,
    /// `tool_input.command`, read-only. Inspection, not rewriting — Manifold may never alter a
    /// command, and reading one carries none of the permission-rebinding risk that killed L1.
    pub cmd: String,
    /// The payload's top-level `cwd`.
    pub cwd: String,

    /// The command's exit status. See [`ExitSource`] for how it was determined; the two fields
    /// are meaningless apart and must always be read together.
    pub exit: Option<i64>,
    pub exit_source: ExitSource,

    /// Claude Code's **tool-call** duration in milliseconds — *not* the child process's runtime.
    ///
    /// Do not relabel this as a command duration anywhere. The committed contract fixtures show
    /// the gap plainly: 2,354 ms for a `git log` producing 84 bytes, 3,316 ms for a command
    /// emitting 104 KB. The number tracks the tool call CC made, including overhead the child
    /// never paid. P2's PTY children will have a real child duration; this field will not become
    /// it, a separate one will be added.
    pub duration_ms: Option<u64>,

    /// Byte length of the raw output as stored (after any [`Self::buffer_truncated`] cap).
    pub bytes_raw: u64,
    /// Byte length of the shaped replacement handed back to Claude Code.
    pub bytes_shaped: u64,
    /// Whether shaping changed anything. `false` means byte-identical passthrough, and in that
    /// case no pointer header is emitted either.
    pub truncated: bool,
    /// The shaped text, as the model received it — **after** redaction, so `meta.json` never
    /// becomes a second copy of a secret the replacement was scrubbed of.
    pub shaped_output: String,

    /// `mfd://buf/<id>`, the handle the MCP recovery tools resolve.
    pub full_ref: String,

    /// Which of the two ingest paths produced the stored bytes.
    pub persisted_source: PersistedSource,
    /// CC's reported size of its own persisted file, when it gave us one. Lets a reader check
    /// the stored buffer against what CC claimed without re-reading CC's file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persisted_output_size: Option<u64>,
    /// Set when the stored bytes are only what the hook was handed and CC had already truncated
    /// upstream. When this is true the pointer header must say "recoverable up to Claude Code's
    /// own truncation" and must never say "full".
    pub source_truncated_upstream: bool,
    /// Set when **Manifold's** own per-buffer cap truncated the stored bytes. Distinct from
    /// `source_truncated_upstream`: that one is CC's doing, this one is ours, and conflating them
    /// would hide which layer lost the data.
    pub buffer_truncated: bool,
}

impl Envelope {
    /// The field set pinned by the conformance test. Kept next to the struct so adding a field
    /// without deciding whether it is part of the contract is not possible by accident.
    pub const FIELDS: &'static [&'static str] = &[
        "v",
        "id",
        "cmd",
        "cwd",
        "exit",
        "exit_source",
        "duration_ms",
        "bytes_raw",
        "bytes_shaped",
        "truncated",
        "shaped_output",
        "full_ref",
        "persisted_source",
        "source_truncated_upstream",
        "buffer_truncated",
    ];

    /// `mfd://buf/<id>` — the only place this string is constructed.
    pub fn full_ref_for(id: &str) -> String {
        format!("mfd://buf/{id}")
    }
}
