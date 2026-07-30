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
    /// The exit status is known, by either of the two routes the L2 surface provides:
    ///
    /// - **read directly**: parsed from `Exit code N` on the first line of a
    ///   `PostToolUseFailure` payload's `error`, or a P2 PTY child's actual wait status;
    /// - **observed by partition**: probes P5 and P7 established that `PostToolUse` and
    ///   `PostToolUseFailure` partition Bash outcomes exactly, with no overlap and no gap. A
    ///   `PostToolUse` payload therefore only exists for a command that exited 0, so its arrival
    ///   is itself the observation — the platform is reporting success by choosing which event to
    ///   fire, rather than by filling in a field.
    ///
    /// The partition is a property of the platform, which is why it sits on the 1.10
    /// cross-version watch list: a CC release that let failures reach `PostToolUse` would make
    /// `exit: 0` wrong here without any field changing.
    Observed,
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

    /// Present **only on failure records**, and the marker that identifies one.
    ///
    /// A failure record is META-ONLY: there is no `raw.out` beside it, and `bytes_raw` is 0.
    /// `PostToolUseFailure` is append-only — Manifold cannot replace or shrink failing output —
    /// so there is nothing to shape and nothing to make recoverable that the model was not
    /// already handed verbatim. What the record buys is telemetry: the command, its exit code,
    /// and enough of the error to recognize it.
    ///
    /// **Readers must check this before opening `raw.out`.** `Some(_)` means the file is absent
    /// by design, not missing through corruption.
    ///
    /// Held **raw**, like the buffer: for a failure this field *is* the stored record, and a
    /// redacted forensic record is not one. `mfd-mcp` applies the read-time pass when serving it,
    /// which is the same store-raw/redact-on-read rule the buffer follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary: Option<String>,

    /// Why the hook declined to replace the payload, when it did — and absent exactly when it did
    /// not, so `truncated` and this field can never tell two different stories.
    ///
    /// **The vocabulary is defined and documented in `crates/mfd/src/hook/post.rs`'s `decline`
    /// module**, one frozen string per path on which that hook decides not to reply. It is not
    /// restated here, because a second copy of a list is a second thing to keep true: the strings
    /// are chosen by the code that emits them, and the only consumer outside the crate
    /// (`bench/injected-errors/harness.mjs`) is pinned against that module's source rather than
    /// against this comment.
    ///
    /// **Why it exists at all.** A hook that declines and a hook whose shaper is dead both emit
    /// nothing and exit 0, so an observer reading silence cannot tell health from a dead stage —
    /// and every attempt to reconstruct the decision from outside had to predict it from
    /// `(lines, bytes, thresholds)`, which is not the variable set the decision is actually made
    /// on. The product states the outcome instead; the reader reads it. **Observational only**: no
    /// decision anywhere branches on this field.
    ///
    /// Held as a plain `String` rather than an enum on purpose. The protocol crate is frozen and
    /// has no business learning the shaping pipeline's refusal taxonomy, and a reader that meets a
    /// string it does not recognize must treat that as "a newer Manifold declined for a reason I
    /// cannot interpret" — which is a legible state — rather than as a parse failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decline_reason: Option<String>,

    /// Whether the command was interrupted rather than having failed on its own. Present only on
    /// failure records, mirroring `is_interrupt` from the `PostToolUseFailure` payload.
    ///
    /// It is carried because it is the *only* thing that distinguishes "this command was killed"
    /// from "this command failed" once the exit code is absent — and an interrupt is exactly the
    /// case that produces `exit: null` with [`ExitSource::Unavailable`], so without this field a
    /// reader cannot tell a cancelled command from one whose error line we simply could not
    /// parse. Nothing in P1 branches on it; it exists so the record is not ambiguous.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_interrupt: Option<bool>,
}

/// Parse `Exit code N` from the first line of a `PostToolUseFailure` payload's `error`.
///
/// This is a **string** contract, not a field, so it is the kind of thing a Claude Code release
/// can break without any schema changing. It lives here next to the envelope that consumes it,
/// and `crates/mfd/tests/contract.rs` pins the input format against live-captured fixtures so a
/// format change fails a test instead of quietly producing `exit: null` forever.
///
/// Returns `None` for anything unrecognized — including, most likely, an interrupted command,
/// whose payload carries `is_interrupt: true` and may have no exit line at all. That case lands
/// in the ratified degraded branch (`exit: null`, `ExitSource::Unavailable`) rather than being
/// guessed at.
pub fn parse_exit_code(error: &str) -> Option<i64> {
    error
        .lines()
        .next()?
        .strip_prefix("Exit code ")?
        .trim()
        .parse()
        .ok()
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

    /// Fields that are omitted when they do not apply, rather than serialized as null.
    ///
    /// Kept beside [`Self::FIELDS`] so the conformance test can reject anything in neither list.
    /// **The freeze is final after task 1.3f**: adding to either list is a schema change and must
    /// be a deliberate, ratified decision, not a side effect of adding a struct member.
    pub const OPTIONAL_FIELDS: &'static [&'static str] = &[
        "persisted_output_size",
        "error_summary",
        "is_interrupt",
        "decline_reason",
    ];

    /// `mfd://buf/<id>` — the only place this string is constructed.
    pub fn full_ref_for(id: &str) -> String {
        format!("mfd://buf/{id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record written before an optional field existed must still parse, which is the whole
    /// content of "absent = legal" and the reason adding one is not a version bump.
    ///
    /// Written as a literal document rather than by serializing an [`Envelope`] and deleting keys: a
    /// round-trip through this crate's own types would move with the struct and could not represent
    /// a v0 record the struct can no longer produce. Every [`Self::OPTIONAL_FIELDS`] entry is absent
    /// here on purpose — the list is asserted against the document so a newly added optional field
    /// cannot quietly escape this check by simply not being mentioned.
    #[test]
    fn a_record_written_without_the_optional_fields_still_parses() {
        let doc = r#"{
            "v": 0,
            "id": "toolu_old",
            "cmd": "cargo build",
            "cwd": "/tmp",
            "exit": 0,
            "exit_source": "observed",
            "duration_ms": 12,
            "bytes_raw": 3,
            "bytes_shaped": 3,
            "truncated": false,
            "shaped_output": "",
            "full_ref": "mfd://buf/toolu_old",
            "persisted_source": "hook_payload",
            "source_truncated_upstream": false,
            "buffer_truncated": false
        }"#;
        for field in Envelope::OPTIONAL_FIELDS {
            assert!(
                !doc.contains(&format!("\"{field}\"")),
                "the fixture above mentions the optional field `{field}`, so this test no longer \
                 proves that a record omitting it parses"
            );
        }
        let env: Envelope = serde_json::from_str(doc).expect("a v0 record with no optional fields");
        assert_eq!(env.decline_reason, None);
        assert_eq!(env.error_summary, None);
        assert_eq!(env.is_interrupt, None);
        assert_eq!(env.persisted_output_size, None);
    }

    /// The two lists must stay disjoint. A field in both would be required AND omittable, and the
    /// conformance test in `crates/mfd/tests/store_1_3.rs` accepts a key found in either — so a
    /// duplicate entry there is how a required field stops being checked for presence.
    #[test]
    fn no_field_is_both_required_and_optional() {
        for field in Envelope::OPTIONAL_FIELDS {
            assert!(
                !Envelope::FIELDS.contains(field),
                "`{field}` is in both FIELDS and OPTIONAL_FIELDS"
            );
        }
    }
}
