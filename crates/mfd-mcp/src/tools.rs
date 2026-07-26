//! The four read-only recovery tools over `protocol::buf`.
//!
//! # What this server is for
//!
//! `mfd`'s PostToolUse hook shapes a command's output down and hands the model a pointer header.
//! These tools are how the model gets back what the shaping elided. They are the *only* sanctioned
//! way in — the store is a raw local record, and every byte that leaves this process for the
//! model's context goes through [`protocol::redact::read_time_pass`] first.
//!
//! # Three rules that shape every tool below
//!
//! 1. **Read-only, always.** Nothing here writes to the store, ever. `mfd` is the sole writer.
//! 2. **Capped in bytes, and paged.** A single unbounded `fetch_full` would re-inject roughly
//!    everything shaping removed and undo the phase. Claude Code's own 25,000-token MCP ceiling
//!    stops a catastrophe; it does not protect the token thesis, so our cap sits far below it.
//! 3. **Never block the agent.** An unknown id, an uncommitted buffer, a disabled kill-switch —
//!    all return a structured, readable result. A tool that errors makes the agent's problem
//!    worse than the missing output did.

use std::path::PathBuf;

use protocol::buf;
use protocol::redact;
use protocol::Envelope;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

/// Default per-response byte cap.
///
/// 16 KiB is roughly 4,000 tokens at the ~4-chars-per-token rule of thumb. That ratio is a rule of
/// thumb and is stated as one: this binary ships no tokenizer and will not pretend to count
/// tokens. For context, Claude Code's own MCP tool-result limit defaults to 25,000 tokens
/// (`MAX_MCP_OUTPUT_TOKENS`), so this sits roughly six times below the platform ceiling — which is
/// the point. The ceiling prevents a catastrophe; this cap is what keeps recovery from silently
/// undoing the shaping that justified the phase.
const DEFAULT_MAX_BYTES: usize = 16 * 1024;

/// Hard ceiling on the override, so a stray env var cannot turn recovery into a context bomb.
const ABSOLUTE_MAX_BYTES: usize = 512 * 1024;

/// Ceiling on `search_output`'s `context_lines`, the last numeric argument that had none.
///
/// Sized against its neighbours: at the default `max_matches` of 20 this bounds a response at
/// 20 × 201 ≈ 4,000 lines, just under `tail`'s 5,000-line ceiling, so no tool can be argued into
/// returning more of a buffer than the tool whose job is returning a lot of it. The byte cap is
/// the real backstop; this stops a single context block from swallowing the whole cap on its own,
/// which is how `context_lines: 100000` turned an ordinary buffer into a zero-match response.
const MAX_CONTEXT_LINES: usize = 100;

/// Floor on a caller-supplied `limit_bytes`. A page smaller than this cannot make useful progress
/// through a buffer, and a zero-sized one cannot make ANY — see where this floor is applied in
/// `manifold_fetch_full` for what that cost before it existed, and why it is not a `clamp`.
const MIN_PAGE_BYTES: usize = 1024;

/// `FetchFullArgs::limit_bytes` advertises this floor to the model as a schema `minimum`, and a
/// `#[schemars(range(..))]` attribute takes a literal — it cannot reference the constant. This
/// pins the two together so the schema cannot drift away from the behaviour it describes.
const _: () = assert!(MIN_PAGE_BYTES == 1024, "update the schemars range on limit_bytes to match");

pub fn max_response_bytes() -> usize {
    std::env::var("MANIFOLD_MCP_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_MAX_BYTES)
        .min(ABSOLUTE_MAX_BYTES)
}

/// `MANIFOLD_DISABLE=1` degrades this server to empty results rather than errors.
///
/// The kill-switch has to be trustworthy under stress, which means a user who sets it while
/// something is going wrong must not then have to debug a second failure caused by setting it.
fn disabled() -> bool {
    std::env::var_os("MANIFOLD_DISABLE").is_some_and(|v| v == "1")
}

// -------------------------------------------------------------------------------------------
// tool arguments
// -------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FetchFullArgs {
    /// Buffer id, as printed in the pointer header (the `tool_use_id` of the command).
    pub id: String,
    /// Reserved. Claude Code folds stderr into stdout, so a buffer has exactly one stream on this
    /// version; naming anything other than `out`/`combined` returns a note rather than data.
    pub stream: Option<String>,
    /// Byte offset to resume from. Use `next_offset` from the previous page.
    ///
    /// Offsets index the **redacted view** of the buffer, not the raw stored bytes: redaction is
    /// applied to the whole buffer before any of it is sliced, so that a credential can never be
    /// cut in half and reassembled across two pages. That makes redacted coordinates the only ones
    /// a caller can observe, and paging over them is self-consistent.
    pub offset: Option<u64>,
    /// Per-response byte cap for this call. Raised to at least 1 KiB, then capped at the server's
    /// configured maximum (which wins if it is lower than 1 KiB), so a zero or tiny value cannot
    /// stall paging.
    ///
    /// The advertised minimum is the real floor, not `1`. A schema saying `min = 1` while the
    /// handler silently rounded 1..=1023 up to 1024 told the model it had control it did not have,
    /// and the schema is the first thing the model reads.
    #[schemars(range(min = 1024))]
    pub limit_bytes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// Buffer id.
    pub id: String,
    /// Regular expression (Rust `regex` syntax). Linear-time matching, so a pathological pattern
    /// costs time proportional to the buffer rather than exploding.
    pub pattern: String,
    /// Lines of context on each side of a match. Default 2.
    pub context_lines: Option<usize>,
    /// Maximum matches to return. Default 20.
    pub max_matches: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TailArgs {
    /// Buffer id.
    pub id: String,
    /// Reserved; see `FetchFullArgs::stream`.
    pub stream: Option<String>,
    /// Number of trailing lines. Default 50.
    pub lines: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRecentArgs {
    /// Maximum buffers to list, newest first. Default 20.
    pub limit: Option<usize>,
}

// -------------------------------------------------------------------------------------------
// server
// -------------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct ManifoldServer {
    pub tool_router: rmcp::handler::server::router::tool::ToolRouter<Self>,
    /// Resolved once at startup. Held rather than re-resolved per call so that a mid-session
    /// environment change cannot make successive calls disagree about which store they serve.
    root: Option<PathBuf>,
}

/// What resolving an id produced. Every failure is a *result*, not an error.
enum Resolved {
    Ok(Box<(PathBuf, Envelope)>),
    /// No committed buffer under that id — unknown, pruned, or still being written.
    NotFound(String),
    /// A failure record: `meta.json` only, no `raw.out`, by design.
    MetaOnly(Box<Envelope>),
}

impl ManifoldServer {
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
            root: buf::root(),
        }
    }

    fn resolve(&self, id: &str) -> Resolved {
        let Some(root) = self.root.as_ref() else {
            return Resolved::NotFound("no Manifold home directory could be resolved".into());
        };
        if !buf::is_safe_id(id) {
            // Same deny-by-default posture as the writer: an id is a path component, and one that
            // does not look like a `tool_use_id` is refused rather than sanitized.
            return Resolved::NotFound(format!("{id:?} is not a valid buffer id"));
        }
        let dir = buf::dir_for(root, id);
        // The commit-marker check IS this: a directory without a parseable `meta.json` is a write
        // in flight, and treating it as absent is what makes concurrent Bash calls safe to read
        // across.
        let Ok(envelope) = buf::read_envelope(&dir) else {
            return Resolved::NotFound(format!(
                "no committed buffer for id {id:?} (unknown, pruned, or still being written)"
            ));
        };
        if envelope.error_summary.is_some() && envelope.bytes_raw == 0 {
            return Resolved::MetaOnly(Box::new(envelope));
        }
        Resolved::Ok(Box::new((dir, envelope)))
    }
}

impl Default for ManifoldServer {
    fn default() -> Self {
        Self::new()
    }
}

#[tool_router(router = tool_router)]
impl ManifoldServer {
    /// Recover a stored command output, byte-capped and paged.
    #[tool(
        name = "manifold_fetch_full",
        description = "Retrieve the full stored output of a shaped command, in byte-capped pages. \
                       Pass the id from a [manifold] pointer header. Continue with next_offset.",
        annotations(title = "Fetch stored output", read_only_hint = true)
    )]
    pub async fn manifold_fetch_full(&self, args: Parameters<FetchFullArgs>) -> CallToolResult {
        let a = args.0;
        if disabled() {
            return disabled_result();
        }
        if let Some(note) = wrong_stream(&a.stream) {
            return note;
        }
        let (dir, envelope) = match self.resolve(&a.id) {
            Resolved::Ok(b) => *b,
            Resolved::NotFound(why) => return not_found(&a.id, &why),
            Resolved::MetaOnly(e) => return meta_only_result(&e),
        };

        // Floor of MIN_PAGE_BYTES, not just `max(1)`. With a cap of 0 the window came back empty,
        // `next_offset` equalled the current offset, and the continuation hint told the model to
        // call again with that same offset — an infinite paging loop, on a server whose whole
        // premise is that it never blocks the agent. A one-byte floor would terminate but would
        // still burn thousands of round trips, so the floor is a page size worth fetching.
        //
        // `max` then `min`, NOT `clamp`: the two bounds are independent — the floor is a constant,
        // the ceiling comes from the environment — so nothing stops `MANIFOLD_MCP_MAX_BYTES=512`
        // from putting the ceiling below the floor. `Ord::clamp` asserts `min <= max` and PANICS
        // there, and a panicking handler returns no JSON-RPC response at all, so the agent blocks
        // until its own timeout on every call for the rest of the session — strictly worse than
        // the paging loop this floor exists to prevent. Applying the bounds in this order also
        // decides the conflict the right way: the server's configured ceiling wins, so a sub-floor
        // cap yields a small page rather than one that ignores the operator's limit.
        let cap = a
            .limit_bytes
            .unwrap_or_else(max_response_bytes)
            .max(MIN_PAGE_BYTES)
            .min(max_response_bytes());
        // REDACT FIRST, then slice. Offsets below are therefore positions in the redacted view,
        // not in the stored bytes — which is the honest coordinate system for a caller that can
        // only ever see redacted text, and it keeps paging self-consistent across calls.
        let view = match redacted_view(&dir, &envelope) {
            Ok(v) => v,
            Err(e) => return not_found(&a.id, &format!("buffer content unreadable: {e}")),
        };

        let total = view.len() as u64;
        let offset = floor_boundary(&view, a.offset.unwrap_or(0) as usize) as u64;
        if offset >= total {
            return page_result(&a.id, String::new(), offset, total, None, &envelope);
        }

        let window = page_window(&view[offset as usize..], cap);
        let next = offset + window.len() as u64;
        let next_offset = if next < total { Some(next) } else { None };
        page_result(&a.id, window.to_string(), offset, total, next_offset, &envelope)
    }

    /// Search a stored buffer, returning matches with context instead of the whole thing.
    #[tool(
        name = "manifold_search_output",
        description = "Search a stored command output with a regular expression and return \
                       matching lines with surrounding context. Far cheaper than fetching the \
                       whole buffer when you know what you are looking for.",
        annotations(title = "Search stored output", read_only_hint = true)
    )]
    pub async fn manifold_search_output(&self, args: Parameters<SearchArgs>) -> CallToolResult {
        let a = args.0;
        if disabled() {
            return disabled_result();
        }
        let (dir, envelope) = match self.resolve(&a.id) {
            Resolved::Ok(b) => *b,
            Resolved::NotFound(why) => return not_found(&a.id, &why),
            Resolved::MetaOnly(e) => return meta_only_result(&e),
        };
        // Bounded so a model-supplied pattern cannot compile into something enormous. The regex
        // crate is linear-time, so there is no catastrophic-backtracking risk to defend against —
        // only compiled-program size.
        let re = match regex::RegexBuilder::new(&a.pattern).size_limit(1 << 20).build() {
            Ok(re) => re,
            Err(e) => return structured_note(json!({
                "id": a.id,
                "error": "invalid pattern",
                "detail": e.to_string(),
            }), format!("Invalid search pattern: {e}")),
        };

        // Redact the whole buffer before searching it. Two things follow, both wanted: a context
        // window can never expose the body of a multi-line key whose header sits outside it, and
        // a pattern aimed at a credential simply finds nothing rather than confirming it.
        let text = match redacted_view(&dir, &envelope) {
            Ok(v) => v,
            Err(e) => return not_found(&a.id, &format!("buffer content unreadable: {e}")),
        };
        let lines: Vec<&str> = text.lines().collect();
        let ctx = a.context_lines.unwrap_or(2).min(MAX_CONTEXT_LINES);
        let max_matches = a.max_matches.unwrap_or(20).min(200);

        let mut out = String::new();
        let mut matches = 0usize;
        let mut truncated_by_bytes = false;
        let cap = max_response_bytes();
        for (i, line) in lines.iter().enumerate() {
            if matches >= max_matches {
                break;
            }
            if !re.is_match(line) {
                continue;
            }
            let lo = i.saturating_sub(ctx);
            let hi = (i + ctx + 1).min(lines.len());
            let block = format!(
                "--- line {} ---\n{}\n",
                i + 1,
                lines[lo..hi].join("\n")
            );
            if out.len() + block.len() > cap {
                truncated_by_bytes = true;
                break;
            }
            out.push_str(&block);
            // Counted only once the block is actually emitted. Incrementing before the cap check
            // made `matches_returned` describe matches FOUND rather than matches RETURNED, so a
            // capped response overstated what the caller had received.
            matches += 1;
        }

        let body = redact::read_time_pass(&out);
        structured_note(
            json!({
                "id": a.id,
                "pattern": a.pattern,
                "matches_returned": matches,
                "total_lines": lines.len(),
                "truncated_by_byte_cap": truncated_by_bytes,
                "hint": if truncated_by_bytes {
                    "Response hit the byte cap. Narrow the pattern or lower context_lines."
                } else {
                    "All matches up to max_matches are included."
                },
            }),
            match (matches, truncated_by_bytes) {
                // A match WAS found — its context block alone just did not fit the byte cap. The
                // body is what the model reads, so "No matches" here is a false negative about
                // output that demonstrably contains the pattern, and it contradicts the
                // `truncated_by_byte_cap: true` sitting beside it. Not a corner case: one 30 KB
                // line is routine for `kubectl -o json`, `docker inspect`, a minified bundle or a
                // long stack trace, and the first match landing on one is enough.
                (0, true) => format!(
                    "Matched {:?}, but the first match's context block on its own exceeded the \
                     {cap}-byte response cap, so no context could be returned. The pattern IS \
                     present — this is not a no-match. Lower context_lines, raise \
                     MANIFOLD_MCP_MAX_BYTES, or read around it with manifold_fetch_full using \
                     offset and limit_bytes.",
                    a.pattern
                ),
                (0, false) => format!("No matches for {:?} in {} lines.", a.pattern, lines.len()),
                _ => body,
            },
        )
    }

    /// The end of a stored buffer, which is usually where a build or test run says what happened.
    #[tool(
        name = "manifold_tail",
        description = "Return the last N lines of a stored command output. Usually the fastest \
                       way to see how a long run ended.",
        annotations(title = "Tail stored output", read_only_hint = true)
    )]
    pub async fn manifold_tail(&self, args: Parameters<TailArgs>) -> CallToolResult {
        let a = args.0;
        if disabled() {
            return disabled_result();
        }
        if let Some(note) = wrong_stream(&a.stream) {
            return note;
        }
        let (dir, envelope) = match self.resolve(&a.id) {
            Resolved::Ok(b) => *b,
            Resolved::NotFound(why) => return not_found(&a.id, &why),
            Resolved::MetaOnly(e) => return meta_only_result(&e),
        };
        // Redacted before any of the slicing below. The front-cut in particular used to strand a
        // credential's body after dropping its anchoring prefix, which matched nothing and went
        // straight to the model.
        let text = match redacted_view(&dir, &envelope) {
            Ok(v) => v,
            Err(e) => return not_found(&a.id, &format!("buffer content unreadable: {e}")),
        };
        let want = a.lines.unwrap_or(50).min(5_000);
        let all: Vec<&str> = text.lines().collect();
        let start = all.len().saturating_sub(want);
        let mut body = all[start..].join("\n");

        // Cap from the FRONT: the point of a tail is the end, so if it does not all fit, the
        // beginning is what should go.
        let cap = max_response_bytes();
        let mut capped = false;
        if body.len() > cap {
            let cut = body.len() - cap;
            let cut = (cut..=body.len())
                .find(|i| body.is_char_boundary(*i))
                .unwrap_or(body.len());
            body = body[cut..].to_string();
            capped = true;
        }
        structured_note(
            json!({
                "id": a.id,
                "lines_returned": all.len() - start,
                "total_lines": all.len(),
                "truncated_by_byte_cap": capped,
            }),
            body,
        )
    }

    /// What is currently recoverable.
    #[tool(
        name = "manifold_list_recent",
        description = "List recently stored command outputs, newest first, with their ids, \
                       commands and sizes. Use this when you do not have a pointer header to hand.",
        annotations(title = "List recent buffers", read_only_hint = true)
    )]
    pub async fn manifold_list_recent(&self, args: Parameters<ListRecentArgs>) -> CallToolResult {
        let a = args.0;
        if disabled() {
            return disabled_result();
        }
        let Some(root) = self.root.as_ref() else {
            return structured_note(json!({ "buffers": [] }), "No Manifold store found.".into());
        };
        let limit = a.limit.unwrap_or(20).min(200);
        // Uncommitted directories are skipped inside `list_committed`, so a concurrent write in
        // flight is invisible rather than an error.
        let listed = buf::list_committed(root, limit).unwrap_or_default();

        let entries: Vec<Value> = listed
            .iter()
            .map(|(_, e)| {
                json!({
                    "id": e.id,
                    "cmd": redact::read_time_pass(&e.cmd),
                    "exit": e.exit,
                    "bytes_raw": e.bytes_raw,
                    "truncated": e.truncated,
                    "kind": if e.error_summary.is_some() { "failure" } else { "output" },
                })
            })
            .collect();

        let mut body = String::new();
        for (_, e) in &listed {
            let kind = if e.error_summary.is_some() { "FAIL" } else { "ok  " };
            body.push_str(&format!(
                "{kind} {:>10} B  {}  {}\n",
                e.bytes_raw,
                e.id,
                redact::read_time_pass(&e.cmd).trim()
            ));
        }
        if body.is_empty() {
            body.push_str("No committed buffers.\n");
        }
        structured_note(json!({ "count": entries.len(), "buffers": entries }), body)
    }
}

// -------------------------------------------------------------------------------------------
// response helpers
// -------------------------------------------------------------------------------------------

/// Read a buffer and apply the read-time pass to **the whole of it**, before anything is sliced.
///
/// This ordering is the security invariant of this module, and it is worth stating plainly because
/// an earlier version got it wrong in a way that looked safe.
///
/// Every curated pattern is prefix-anchored — `ghp_`, `AKIA`, `-----BEGIN`. So a cut landing
/// inside a credential produces two halves that match *nothing*: the leading half has the anchor
/// but is too short, the trailing half is unanchored. Redacting after such a cut therefore
/// redacts neither, and a model that receives both pages can rejoin them trivially.
///
/// The previous design tried to avoid this by aligning pages to line boundaries. That is a
/// mitigation standing in for an invariant, and it failed in three reachable places: a line longer
/// than one page (routine for `kubectl -o json`, `docker inspect`, or a one-line `.env`), `tail`'s
/// cut from the front, and a multi-line key block extending past a search context window.
///
/// Redacting the entire buffer first makes all of that structurally impossible: every subsequent
/// slice operates on text where the secrets are already `[manifold:redacted]`, so the worst a cut
/// can do is split a placeholder.
///
/// Cost: the whole buffer (bounded at 8 MiB by the store's per-buffer cap) is read and scanned per
/// call. For a server started once per session that is not a trade worth agonizing over against a
/// credential leak.
///
/// # The buffer-cap marker is bound to the id here (task 1.7)
///
/// This read path is the one place a genuine Manifold marker and a forged one could arrive in the
/// same response with nothing to tell them apart. `mfd`'s hook stamps the buffer id into every
/// marker it emits, but it cannot reach this one: `protocol::buf::BUFFER_TRUNCATION_MARKER` is
/// appended to `raw.out` by the writer's per-buffer cap and is on disk, in a frozen crate, before
/// any reader exists. Meanwhile the surrounding bytes are the command's own raw output, which was
/// never neutralized — `shape`'s neutralizer only ever sees text on the hook path.
///
/// So the stamp is applied on the way out, to the one occurrence whose provenance is known: the
/// **trailing** one, and only when the envelope records that the writer actually capped this
/// buffer. Every other `[manifold …]` in the view is the command's own text and stays bare, which
/// under the binding convention is exactly what marks it as not ours.
///
/// Stamping before any slicing keeps `offset`/`next_offset` indexing one consistent view, the same
/// reason redaction happens here rather than per page.
fn redacted_view(dir: &std::path::Path, envelope: &Envelope) -> std::io::Result<String> {
    let raw = std::fs::read(dir.join(buf::RAW_OUT))?;
    let view = redact::read_time_pass(&String::from_utf8_lossy(&raw));
    Ok(stamp_buffer_cap_marker(view, envelope))
}

/// Rewrite a trailing [`buf::BUFFER_TRUNCATION_MARKER`] into its id-bound form.
///
/// Both conditions are required and neither is redundant. `buffer_truncated` says the writer
/// appended a marker; `ends_with` says the bytes on disk still end in one. A buffer whose own
/// output happens to end with that exact text has `buffer_truncated == false` and is left alone,
/// and a capped buffer whose marker somehow did not survive is left alone too rather than having
/// one invented for it.
///
/// The marker survives `read_time_pass` unchanged — it holds no ESC and matches no secret pattern
/// — so matching it on the redacted view is sound.
fn stamp_buffer_cap_marker(view: String, envelope: &Envelope) -> String {
    if !envelope.buffer_truncated || !view.ends_with(buf::BUFFER_TRUNCATION_MARKER) {
        return view;
    }
    let stamped = buf::BUFFER_TRUNCATION_MARKER.replacen(
        "[manifold",
        &format!("[manifold:{}", envelope.id),
        1,
    );
    let keep = view.len() - buf::BUFFER_TRUNCATION_MARKER.len();
    format!("{}{}", &view[..keep], stamped)
}

/// Largest index `<= i` that is a UTF-8 character boundary. (`str::floor_char_boundary` is still
/// unstable.)
fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The slice of `rest` this page covers, preferring to end on a line boundary.
///
/// **Operates on already-redacted text** — see [`redacted_view`]. Line alignment survives here
/// purely because whole lines are easier to read and to resume from, not because anything about
/// redaction depends on it any more.
///
/// # Progress is guaranteed, which the line-alignment preferences do not provide on their own
///
/// Every preference below can independently return an EMPTY window on a non-empty `rest`, and an
/// empty window is not merely a small page: `manifold_fetch_full` computes `next_offset` as
/// `offset + window.len()`, so a zero-length window hands the caller back the offset it already
/// has, with a hint telling it to call again. That is an infinite paging loop on a server whose
/// stated first rule is that it never blocks the agent.
///
/// Three routes reach it, and `MIN_PAGE_BYTES` closes none of them, because the floor is applied
/// to the *caller's* `limit_bytes` and is then itself `min`'d against `max_response_bytes()` —
/// so `MANIFOLD_MCP_MAX_BYTES` ∈ {1,2,3} puts the effective cap below one character's width:
///
/// - `floor_boundary` walks back to 0 when the first character is wider than the cap;
/// - `rfind('\n')` finds nothing and the `None` arm returns that same empty head;
/// - `trim_partial_placeholder` can shorten a window to nothing if it is entirely a placeholder
///   prefix (`[`, `[m`, …), which a one- or two-byte cap produces.
///
/// So rather than patch each preference, the guarantee is asserted once at the end: **a non-empty
/// `rest` always yields a non-empty window.** One character is the smallest unit that is still
/// valid UTF-8, and paging one character at a time is a self-evidently broken configuration's
/// problem — but it terminates, which is the property that matters.
fn page_window(rest: &str, cap: usize) -> &str {
    if rest.len() <= cap {
        return rest;
    }
    let head = &rest[..floor_boundary(rest, cap)];
    let window = match head.rfind('\n') {
        // +1 so the newline belongs to this page and the next one starts cleanly.
        Some(nl) => &rest[..=nl],
        // A single line longer than the cap. Safe now: the text is already redacted, so this cuts
        // through ordinary characters or at worst a placeholder, never a live credential.
        None => head,
    };
    let window = trim_partial_placeholder(window);
    if window.is_empty() {
        // `rest` is non-empty here (it is longer than `cap`, and `cap` is at least 0 with the
        // `<=` case already returned), so a first character exists.
        let one = rest.chars().next().map(char::len_utf8).unwrap_or(rest.len());
        return &rest[..one];
    }
    window
}

/// Avoid ending a page part-way through a `[manifold:redacted]` marker.
///
/// Purely cosmetic — a split placeholder is not a leak — but half a marker reads like output
/// corruption, and a reader who distrusts the tool's output will stop using the tool.
fn trim_partial_placeholder(window: &str) -> &str {
    for cut in 1..redact::PLACEHOLDER.len() {
        if window.len() >= cut && window.ends_with(&redact::PLACEHOLDER[..cut]) {
            return &window[..window.len() - cut];
        }
    }
    window
}

fn page_result(
    id: &str,
    body: String,
    offset: u64,
    total: u64,
    next_offset: Option<u64>,
    envelope: &Envelope,
) -> CallToolResult {
    let mut meta = json!({
        "id": id,
        "offset": offset,
        // The redacted view's length, which is what `offset`/`next_offset` index. It can differ
        // from the stored buffer's size, since redaction replaces credentials with a placeholder.
        "bytes_total": total,
        "bytes_stored": envelope.bytes_raw,
        "returned_bytes": body.len(),
        "truncated": next_offset.is_some(),
        "source_truncated_upstream": envelope.source_truncated_upstream,
        "buffer_truncated": envelope.buffer_truncated,
    });
    // The continuation hint is explicit on every truncated response, and absent when there is
    // nothing left — so "no next_offset" is a positive statement that the read is complete.
    if let Some(next) = next_offset {
        meta["next_offset"] = json!(next);
        meta["hint"] = json!(format!(
            "Truncated at the response byte cap. Call again with offset={next} for the next page."
        ));
    }
    structured_note(meta, body)
}

/// A failure record has no `raw.out` — by design, not by corruption.
fn meta_only_result(envelope: &Envelope) -> CallToolResult {
    let summary = envelope.error_summary.clone().unwrap_or_default();
    structured_note(
        json!({
            "id": envelope.id,
            "kind": "failure",
            "exit": envelope.exit,
            "is_interrupt": envelope.is_interrupt,
            "cmd": redact::read_time_pass(&envelope.cmd),
            "note": "This command failed. Manifold cannot shape or elide failing output, so no \
                     buffer was stored — the error you already saw is the whole of it. What \
                     follows is the recorded summary.",
        }),
        redact::read_time_pass(&summary),
    )
}

fn not_found(id: &str, why: &str) -> CallToolResult {
    structured_note(
        json!({ "id": id, "found": false, "reason": why }),
        format!(
            "No recoverable output for id {id:?}: {why}. \
             Use manifold_list_recent to see what is available."
        ),
    )
}

fn wrong_stream(stream: &Option<String>) -> Option<CallToolResult> {
    let s = stream.as_deref()?;
    if s.eq_ignore_ascii_case("out") || s.eq_ignore_ascii_case("combined") || s.is_empty() {
        return None;
    }
    Some(structured_note(
        json!({ "requested_stream": s, "available_streams": ["out"] }),
        format!(
            "This buffer has a single combined stream, so {s:?} does not exist. Claude Code folds \
             a command's stderr into its stdout before a hook ever sees it; separate streams \
             return with Phase 2's PTY capture. Retry without `stream`."
        ),
    ))
}

fn disabled_result() -> CallToolResult {
    structured_note(
        json!({ "disabled": true, "buffers": [], "count": 0 }),
        "Manifold is disabled (MANIFOLD_DISABLE=1), so nothing was stored to recover.".to_string(),
    )
}

/// Every response carries both a machine-readable header and a human-readable body.
fn structured_note(meta: Value, body: String) -> CallToolResult {
    let mut result = CallToolResult::success(vec![ContentBlock::text(body)]);
    result.structured_content = Some(meta);
    result
}

// -------------------------------------------------------------------------------------------
// tests
// -------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    /// `MANIFOLD_HOME` is process-global, so tests that set it must not run concurrently. Rust
    /// runs a binary's tests on parallel threads, and two of these racing would produce exactly
    /// the kind of intermittent failure nobody trusts.
    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    struct Fixture {
        home: PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Fixture {
        /// Build a real store by driving `mfd`'s hook, then point a server at it.
        fn new(tag: &str) -> Fixture {
            let guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
            let home = std::env::temp_dir().join(format!(
                "mfd-mcp-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default()
            ));
            std::fs::create_dir_all(&home).unwrap();
            std::env::set_var("MANIFOLD_HOME", &home);
            std::env::remove_var("MANIFOLD_DISABLE");
            std::env::remove_var("MANIFOLD_MCP_MAX_BYTES");
            Fixture { home, _guard: guard }
        }

        fn buf(&self) -> PathBuf {
            self.home.join("buf")
        }

        /// Run a successful command through the real `hook post`, storing its output.
        fn store_success(&self, id: &str, stdout: &str) {
            let payload = json!({
                "session_id": "s", "transcript_path": "t", "cwd": "C:\\repo",
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_input": { "command": "cargo build --verbose" },
                "tool_response": {
                    "stdout": stdout, "stderr": "", "interrupted": false,
                    "isImage": false, "noOutputExpected": false
                },
                "tool_use_id": id, "duration_ms": 1234
            });
            mfd::hook::post::decide(&payload);
        }

        /// Store a buffer big enough that the writer's per-buffer cap truncates it, so the
        /// response carries a genuine `BUFFER_TRUNCATION_MARKER`.
        ///
        /// Routed through CC's persisted-file path rather than through `stdout`: the cap applies
        /// to the bytes going to disk, while shaping only ever sees the payload. That keeps the
        /// oversized half on the filesystem where it is cheap, instead of pushing 8 MiB through
        /// the shaping pipeline to reach a property that has nothing to do with shaping.
        ///
        /// `head` is placed at the FRONT, inside the region the cap keeps — the cap tail-truncates,
        /// so anything appended after the filler is dropped and could not be asserted against.
        ///
        /// Returns the raw content that was offered, so a caller can assert against it.
        fn store_capped(&self, id: &str, head: &str) -> String {
            let filler = "x".repeat(protocol::buf::MAX_BUFFER_BYTES as usize);
            let content = format!("{head}\n{filler}");
            let dir = self.home.join("session-cap").join("tool-results");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{id}.txt"));
            std::fs::write(&path, &content).unwrap();

            let payload = json!({
                "session_id": "s", "transcript_path": "t", "cwd": "C:\\repo",
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_input": { "command": "cargo build --verbose" },
                "tool_response": {
                    "stdout": big_output(50), "stderr": "", "interrupted": false,
                    "isImage": false, "noOutputExpected": false,
                    "persistedOutputPath": path.to_string_lossy(),
                    "persistedOutputSize": content.len(),
                },
                "tool_use_id": id, "duration_ms": 1234
            });
            mfd::hook::post::decide(&payload);
            content
        }

        fn store_failure(&self, id: &str, error: &str) {
            let payload = json!({
                "session_id": "s", "transcript_path": "t", "cwd": "C:\\repo",
                "hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
                "tool_input": { "command": "cargo test" },
                "tool_use_id": id, "error": error, "is_interrupt": false, "duration_ms": 9
            });
            mfd::hook::post::decide(&payload);
        }

        fn server(&self) -> ManifoldServer {
            ManifoldServer::new()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::env::remove_var("MANIFOLD_HOME");
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    fn body_of(r: &CallToolResult) -> String {
        r.content
            .iter()
            .filter_map(|c| match c {
                ContentBlock::Text(t) => Some(t.text.clone()),
                _ => None,
            })
            .collect()
    }

    fn meta_of(r: &CallToolResult) -> Value {
        r.structured_content.clone().unwrap_or(Value::Null)
    }

    fn big_output(lines: usize) -> String {
        (0..lines)
            .map(|i| format!("build step {i:06} of the verbose compiler output\n"))
            .collect()
    }

    fn walk(dir: &PathBuf) -> Vec<(PathBuf, u64)> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    out.extend(walk(&p));
                } else if let Ok(m) = e.metadata() {
                    out.push((p, m.len()));
                }
            }
        }
        out
    }

    /// The roadmap's integration test: shape a >64 KB output through `hook post`, then recover it
    /// through `manifold_fetch_full` paging and reassemble it.
    ///
    /// Byte-identity is asserted against the STORE (which is raw) modulo redaction -- the U1 rule.
    /// The store is a raw forensic record and the recovery path is redacted; conflating the two
    /// would either hide a store corruption or demand that recovery leak secrets.
    #[tokio::test]
    async fn fetch_full_pages_a_large_buffer_and_reassembles_it() {
        let fx = Fixture::new("paging");
        let content = big_output(2_000); // ~90 KB, comfortably over 64 KB
        assert!(content.len() > 64 * 1024, "fixture must exceed 64 KB");
        fx.store_success("toolu_paging", &content);

        let stored = std::fs::read_to_string(fx.buf().join("toolu_paging").join("raw.out"))
            .expect("the hook should have stored a buffer");
        assert_eq!(stored, content, "store must hold the raw bytes");

        let server = fx.server();
        let mut reassembled = String::new();
        let mut offset = Some(0u64);
        let mut pages = 0;
        while let Some(o) = offset {
            let r = server
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_paging".into(),
                    stream: None,
                    offset: Some(o),
                    limit_bytes: None,
                }))
                .await;
            reassembled.push_str(&body_of(&r));
            offset = meta_of(&r)["next_offset"].as_u64();
            pages += 1;
            assert!(pages < 100, "paging did not terminate");
        }

        assert!(pages > 1, "a 90 KB buffer should need several 16 KiB pages, got {pages}");
        assert_eq!(
            reassembled,
            redact::read_time_pass(&stored),
            "reassembled pages must equal the stored buffer with the read-time pass applied"
        );
    }

    /// Every page must be capped, and every truncated page must say how to continue.
    #[tokio::test]
    async fn each_page_is_capped_and_carries_a_continuation_hint() {
        let fx = Fixture::new("cap");
        fx.store_success("toolu_cap", &big_output(2_000));
        let r = fx
            .server()
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_cap".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        let meta = meta_of(&r);
        assert!(body_of(&r).len() <= max_response_bytes(), "page exceeded the cap");
        assert_eq!(meta["truncated"], true);
        assert!(meta["next_offset"].is_u64(), "no continuation hint on a truncated page");
        assert!(meta["hint"].as_str().unwrap().contains("offset="));
    }

    /// The U1 three-way rule from this side: redacted out of every tool response, still raw in the
    /// store.
    #[tokio::test]
    async fn every_tool_response_is_redacted_while_the_store_stays_raw() {
        const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
        let fx = Fixture::new("redact");
        let content = format!("start\ntoken={SECRET}\n{}", big_output(50));
        fx.store_success("toolu_secret", &content);

        let server = fx.server();
        let fetched = body_of(
            &server
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_secret".into(),
                    stream: None,
                    offset: None,
                    limit_bytes: None,
                }))
                .await,
        );
        let searched = body_of(
            &server
                .manifold_search_output(Parameters(SearchArgs {
                    id: "toolu_secret".into(),
                    pattern: "token".into(),
                    context_lines: Some(1),
                    max_matches: None,
                }))
                .await,
        );
        let tailed = body_of(
            &server
                .manifold_tail(Parameters(TailArgs {
                    id: "toolu_secret".into(),
                    stream: None,
                    lines: Some(10_000),
                }))
                .await,
        );

        for (name, out) in [("fetch_full", &fetched), ("search", &searched), ("tail", &tailed)] {
            assert!(!out.contains(SECRET), "{name} leaked the secret");
            assert!(out.contains(redact::PLACEHOLDER), "{name} did not redact anything");
        }

        let stored = std::fs::read_to_string(fx.buf().join("toolu_secret").join("raw.out")).unwrap();
        assert!(
            stored.contains(SECRET),
            "the store must stay raw -- it is a local forensic record, not a second leak path"
        );
    }

    /// Paging is line-aligned precisely so a secret cannot straddle a page boundary: the leading
    /// half of a split credential matches no pattern and would pass through unredacted.
    #[tokio::test]
    async fn a_secret_near_a_page_boundary_is_still_redacted() {
        const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
        let fx = Fixture::new("boundary");
        let cap = max_response_bytes();
        let filler_line = "x".repeat(99) + "\n";
        let per_line = filler_line.len();
        let mut content = String::new();
        while content.len() < cap - per_line {
            content.push_str(&filler_line);
        }
        content.push_str(&format!("token={SECRET}\n"));
        content.push_str(&big_output(200));
        fx.store_success("toolu_boundary", &content);

        let server = fx.server();
        let mut all = String::new();
        let mut offset = Some(0u64);
        while let Some(o) = offset {
            let r = server
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_boundary".into(),
                    stream: None,
                    offset: Some(o),
                    limit_bytes: None,
                }))
                .await;
            all.push_str(&body_of(&r));
            offset = meta_of(&r)["next_offset"].as_u64();
        }
        assert!(!all.contains(SECRET), "a secret survived across a page boundary");
        assert!(
            !all.contains("ghp_0123456789"),
            "a PREFIX of the secret leaked at the seam"
        );
    }

    /// A half-written buffer is the normal state of a concurrent Bash call, not an error.
    #[tokio::test]
    async fn list_recent_returns_committed_buffers_only_and_does_not_error() {
        let fx = Fixture::new("concurrent");
        fx.store_success("toolu_good", &big_output(300));

        // Content present, no commit marker: exactly what a writer looks like mid-flight.
        let partial = fx.buf().join("toolu_partial");
        std::fs::create_dir_all(&partial).unwrap();
        std::fs::write(partial.join("raw.out"), b"half written").unwrap();

        let r = fx
            .server()
            .manifold_list_recent(Parameters(ListRecentArgs { limit: None }))
            .await;
        let meta = meta_of(&r);
        assert_eq!(meta["count"], 1, "expected only the committed buffer: {meta}");
        assert_eq!(meta["buffers"][0]["id"], "toolu_good");
        assert!(!body_of(&r).contains("toolu_partial"));
        assert_ne!(r.is_error, Some(true), "a partial buffer must not make this an error");
    }

    /// An unknown id must not block the agent.
    #[tokio::test]
    async fn an_unknown_id_is_a_structured_result_not_an_error() {
        let fx = Fixture::new("unknown");
        let r = fx
            .server()
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_nope".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        assert_ne!(r.is_error, Some(true));
        assert_eq!(meta_of(&r)["found"], false);
        assert!(body_of(&r).contains("manifold_list_recent"), "should say how to recover");
    }

    /// An id that is not usable as a path component is refused, same as on the writer side.
    #[tokio::test]
    async fn a_traversing_id_is_refused() {
        let fx = Fixture::new("traversal");
        for hostile in ["../../etc/passwd", "..", "a/b"] {
            let r = fx
                .server()
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: hostile.into(),
                    stream: None,
                    offset: None,
                    limit_bytes: None,
                }))
                .await;
            assert_eq!(meta_of(&r)["found"], false, "id {hostile:?} was not refused");
            assert_ne!(r.is_error, Some(true));
        }
    }

    /// A failure record is meta-only by design. Hunting for a `raw.out` beside it would report a
    /// corruption that is not there.
    #[tokio::test]
    async fn a_failure_record_returns_its_summary_and_never_hunts_for_raw_out() {
        let fx = Fixture::new("failure");
        fx.store_failure("toolu_fail", "Exit code 101\nerror[E0308]: mismatched types\n");
        assert!(
            !fx.buf().join("toolu_fail").join("raw.out").exists(),
            "precondition: a failure record has no raw.out"
        );

        let r = fx
            .server()
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_fail".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        let meta = meta_of(&r);
        assert_eq!(meta["kind"], "failure");
        assert_eq!(meta["exit"], 101);
        assert_ne!(r.is_error, Some(true));
        assert!(body_of(&r).contains("E0308"), "the recorded summary should come back");
    }

    #[tokio::test]
    async fn search_returns_matching_lines_with_context() {
        let fx = Fixture::new("search");
        let mut content = big_output(100);
        content.push_str("error[E0599]: no method named frobnicate\n");
        content.push_str(&big_output(100));
        fx.store_success("toolu_search", &content);

        let r = fx
            .server()
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_search".into(),
                pattern: r"error\[E\d+\]".into(),
                context_lines: Some(1),
                max_matches: None,
            }))
            .await;
        let meta = meta_of(&r);
        assert_eq!(meta["matches_returned"], 1);
        let body = body_of(&r);
        assert!(body.contains("frobnicate"));
        assert!(body.contains("--- line "), "context blocks should be labelled");
        assert!(body.len() < 2_000, "search should be far cheaper than the whole buffer");
    }

    #[tokio::test]
    async fn an_invalid_pattern_reports_itself_instead_of_erroring() {
        let fx = Fixture::new("badpattern");
        fx.store_success("toolu_bad", &big_output(10));
        let r = fx
            .server()
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_bad".into(),
                pattern: "unclosed(".into(),
                context_lines: None,
                max_matches: None,
            }))
            .await;
        assert_ne!(r.is_error, Some(true));
        assert_eq!(meta_of(&r)["error"], "invalid pattern");
    }

    #[tokio::test]
    async fn tail_returns_the_end_of_the_buffer() {
        let fx = Fixture::new("tail");
        fx.store_success("toolu_tail", &big_output(500));
        let r = fx
            .server()
            .manifold_tail(Parameters(TailArgs {
                id: "toolu_tail".into(),
                stream: None,
                lines: Some(5),
            }))
            .await;
        let body = body_of(&r);
        assert!(body.contains("build step 000499"), "the last line must be present");
        assert!(!body.contains("build step 000000"), "the start should not be");
        assert_eq!(meta_of(&r)["lines_returned"], 5);
    }

    /// The kill-switch must be trustworthy under stress: setting it while something is going wrong
    /// must not produce a second failure to debug.
    #[tokio::test]
    async fn the_kill_switch_yields_empty_results_not_errors() {
        let fx = Fixture::new("killswitch");
        fx.store_success("toolu_ks", &big_output(300));
        std::env::set_var("MANIFOLD_DISABLE", "1");

        let server = fx.server();
        let listed = server
            .manifold_list_recent(Parameters(ListRecentArgs { limit: None }))
            .await;
        let fetched = server
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_ks".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        // All four, not the two the first version of this test checked. A kill-switch that half
        // the surface honors is not one, and the two it missed are the two that read a buffer's
        // CONTENT — the half where an error would be most disruptive to the agent.
        let searched = server
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_ks".into(),
                pattern: "build".into(),
                context_lines: None,
                max_matches: None,
            }))
            .await;
        let tailed = server
            .manifold_tail(Parameters(TailArgs {
                id: "toolu_ks".into(),
                stream: None,
                lines: None,
            }))
            .await;
        std::env::remove_var("MANIFOLD_DISABLE");

        for (name, r) in [
            ("list_recent", &listed),
            ("fetch_full", &fetched),
            ("search_output", &searched),
            ("tail", &tailed),
        ] {
            assert_ne!(r.is_error, Some(true), "{name}: kill-switch must not produce errors");
            assert_eq!(meta_of(r)["disabled"], true, "{name}: not reported as disabled");
            // Empty of the buffer's content, not merely non-erroring. `store_success` planted
            // 300 lines of "build step …"; a tool that served them while claiming to be disabled
            // would satisfy every assertion above.
            assert!(
                !body_of(r).contains("build step"),
                "{name}: served buffer content with the kill-switch on"
            );
        }
        assert_eq!(meta_of(&listed)["count"], 0);
    }

    /// The server is a reader. Nothing it does may change the store.
    #[tokio::test]
    async fn the_server_never_writes_to_the_store() {
        let fx = Fixture::new("readonly");
        fx.store_success("toolu_ro", &big_output(400));

        let snapshot = |dir: &PathBuf| {
            let mut v = walk(dir);
            v.sort();
            v
        };

        let before = snapshot(&fx.buf());
        let server = fx.server();
        let _ = server
            .manifold_list_recent(Parameters(ListRecentArgs { limit: None }))
            .await;
        let _ = server
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_ro".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        let _ = server
            .manifold_tail(Parameters(TailArgs {
                id: "toolu_ro".into(),
                stream: None,
                lines: None,
            }))
            .await;
        let _ = server
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_ro".into(),
                pattern: "build".into(),
                context_lines: None,
                max_matches: None,
            }))
            .await;
        let _ = server
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_missing".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        assert_eq!(before, snapshot(&fx.buf()), "the server modified the store");
    }

    /// There is one stream on this CC version; asking for another gets an explanation, not data.
    #[tokio::test]
    async fn naming_a_nonexistent_stream_explains_rather_than_failing() {
        let fx = Fixture::new("stream");
        fx.store_success("toolu_stream", &big_output(300));
        let r = fx
            .server()
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_stream".into(),
                stream: Some("stderr".into()),
                offset: None,
                limit_bytes: None,
            }))
            .await;
        assert_ne!(r.is_error, Some(true));
        assert_eq!(meta_of(&r)["requested_stream"], "stderr");
        assert!(body_of(&r).contains("single combined stream"));
    }

    #[tokio::test]
    async fn the_byte_cap_is_configurable_and_bounded() {
        let fx = Fixture::new("capenv");
        fx.store_success("toolu_capenv", &big_output(2_000));
        std::env::set_var("MANIFOLD_MCP_MAX_BYTES", "4096");
        let small = body_of(
            &fx.server()
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_capenv".into(),
                    stream: None,
                    offset: None,
                    limit_bytes: None,
                }))
                .await,
        );
        std::env::remove_var("MANIFOLD_MCP_MAX_BYTES");
        assert!(small.len() <= 4096, "override ignored: {} bytes", small.len());
        assert!(small.len() > 3_000, "override made pages uselessly small");
    }

    /// A server cap BELOW the 1 KiB page floor used to panic the handler.
    ///
    /// `Ord::clamp` asserts `min <= max`, and `max_response_bytes()` accepts any positive value,
    /// so `MANIFOLD_MCP_MAX_BYTES` anywhere in `1..=1023` made `min = 1024 > max` and the handler
    /// panicked. A panicking handler emits no JSON-RPC response at all, so the agent blocked until
    /// its own timeout on every `fetch_full` for the rest of the session — worse than the paging
    /// loop the floor was added to prevent, and a direct breach of this module's "never block the
    /// agent" rule.
    ///
    /// `the_byte_cap_is_configurable_and_bounded` above cannot catch this: 4096 is over the floor.
    /// The `Fixture` holds the env mutex for its whole lifetime and clears this variable on
    /// construction, so setting it here is serialized against every other test in the binary.
    #[tokio::test]
    async fn a_server_cap_below_the_page_floor_is_bounded_rather_than_a_panic() {
        let fx = Fixture::new("subfloor");
        fx.store_success("toolu_subfloor", &big_output(2_000));
        std::env::set_var("MANIFOLD_MCP_MAX_BYTES", "512");

        // Both ways in: no `limit_bytes` at all, and one explicitly under the floor. The floor is
        // applied to both, so both used to reach the same panic.
        let mut results = Vec::new();
        for limit in [None, Some(0usize), Some(700)] {
            results.push((
                limit,
                fx.server()
                    .manifold_fetch_full(Parameters(FetchFullArgs {
                        id: "toolu_subfloor".into(),
                        stream: None,
                        offset: Some(0),
                        limit_bytes: limit,
                    }))
                    .await,
            ));
        }
        std::env::remove_var("MANIFOLD_MCP_MAX_BYTES");

        for (limit, r) in &results {
            let body = body_of(r);
            let meta = meta_of(r);
            assert_ne!(r.is_error, Some(true), "limit_bytes={limit:?} errored");
            assert!(!body.is_empty(), "limit_bytes={limit:?} returned an empty page");
            // The server's configured ceiling has to win over the floor, or an operator who set a
            // small cap does not have one.
            assert!(
                body.len() <= 512,
                "limit_bytes={limit:?} returned {} B, over the 512 B server cap",
                body.len()
            );
            assert_ne!(
                meta["next_offset"].as_u64(),
                Some(0),
                "limit_bytes={limit:?} stalled: next_offset == offset"
            );
        }
    }

    /// `page_window` must never return an empty window for a non-empty input, by any of the three
    /// routes that could produce one.
    ///
    /// Asserted at the unit level as well as end-to-end below, because the three routes are
    /// independent and an end-to-end test exercises whichever one the fixture happens to hit —
    /// which is how a mutually-masking pair of guards gets through. Each case here is built to
    /// reach exactly one route, and each fails on its own with the progress guarantee removed.
    #[test]
    fn page_window_always_advances() {
        // Route 1: `floor_boundary` walks back to 0 because the first character is wider than the
        // cap. Route 2 rides along (an empty head has no newline), which is unavoidable — they are
        // the same `head`.
        let wide = "\u{4e2d}\u{4e2d}";
        for cap in 1..=2 {
            let w = page_window(wide, cap);
            assert!(!w.is_empty(), "wide char, cap {cap}: empty window");
            assert!(wide.starts_with(w), "wide char, cap {cap}: window is not a prefix");
        }

        // Route 2 alone: an ASCII line longer than the cap, with no newline in the head. The head
        // is non-empty here, so this passes without the guarantee — it is the control that shows
        // the assertion above is about the empty case and not about caps in general.
        let long_line = "abcdefghij";
        assert_eq!(page_window(long_line, 4), "abcd");

        // Route 3: `trim_partial_placeholder` shortens a one-byte window to nothing, because `[`
        // is a prefix of the placeholder.
        let placeheld = "[manifold:redacted] and more text";
        let w = page_window(placeheld, 1);
        assert!(!w.is_empty(), "placeholder prefix, cap 1: empty window");
        assert_eq!(w, "[");
    }

    /// The end-to-end consequence: a sub-character byte cap must terminate rather than loop.
    ///
    /// `a_zero_or_tiny_limit_cannot_stall_paging` cannot catch this — `limit_bytes` is floored at
    /// `MIN_PAGE_BYTES`, so a caller cannot request a cap this small. The *server* cap can go
    /// there, because `max_response_bytes()` accepts any positive value and is applied as the
    /// `min` after the floor. A self-evidently broken configuration, hence LOW, but "the agent
    /// never blocks" is the rule this module opens with.
    #[tokio::test]
    async fn a_sub_character_server_cap_terminates_instead_of_looping() {
        let fx = Fixture::new("subchar");
        // Five 3-byte code points: every candidate cap below is narrower than one character.
        let content = "\u{4e2d}".repeat(5);
        fx.store_success("toolu_subchar", &content);

        for cap in ["1", "2", "3"] {
            std::env::set_var("MANIFOLD_MCP_MAX_BYTES", cap);
            let server = fx.server();
            let mut all = String::new();
            let mut offset = Some(0u64);
            let mut pages = 0;
            let mut last = None;
            while let Some(o) = offset {
                let r = server
                    .manifold_fetch_full(Parameters(FetchFullArgs {
                        id: "toolu_subchar".into(),
                        stream: None,
                        offset: Some(o),
                        limit_bytes: None,
                    }))
                    .await;
                all.push_str(&body_of(&r));
                offset = meta_of(&r)["next_offset"].as_u64();
                assert_ne!(
                    offset,
                    Some(o),
                    "cap={cap}: next_offset did not advance past {o} — this is the paging loop"
                );
                assert_ne!(offset, last, "cap={cap}: next_offset went backwards or repeated");
                last = Some(o);
                pages += 1;
                assert!(pages <= 10, "cap={cap}: paging did not terminate in {pages} pages");
            }
            // Termination alone is not the whole claim: the content must still all arrive, or a
            // "fix" that returned one empty page and stopped would pass.
            assert_eq!(all, content, "cap={cap}: paging lost content");
            assert_eq!(pages, 5, "cap={cap}: expected one page per character");
        }
        std::env::remove_var("MANIFOLD_MCP_MAX_BYTES");
    }

    // ---------------------------------------------------------------------------------------
    // marker binding (task 1.7) on the read path
    // ---------------------------------------------------------------------------------------

    /// The hole `shape` structurally cannot reach: a response that mixes a genuine Manifold marker
    /// with whatever markers the command's own output contained.
    ///
    /// The store is raw and was never neutralized — `shape`'s neutralizer only runs on the hook
    /// path — so a forged `[manifold: …]` in the buffer arrives here verbatim, beside a real
    /// `[manifold: buffer cap reached …]` the writer appended. Binding the genuine one to the id
    /// is what separates them, and it has to happen on this side because the marker is a frozen
    /// constant already written to disk.
    #[tokio::test]
    async fn the_buffer_cap_marker_is_bound_to_the_id_and_a_forgery_is_not() {
        let fx = Fixture::new("capmarker");
        // The command's own output opens with text identical to the marker the writer appends, so
        // the stored buffer genuinely holds one of each and the response has to distinguish them.
        let forged = "[manifold: buffer cap reached; earlier bytes retained, remainder dropped]";
        fx.store_capped("toolu_capmarker", forged);
        let dir = fx.buf().join("toolu_capmarker");
        let envelope = buf::read_envelope(&dir).expect("committed");
        assert!(
            envelope.buffer_truncated,
            "the fixture did not trip the per-buffer cap, so there is no genuine marker to bind"
        );

        let view = redacted_view(&dir, &envelope).expect("readable");
        let stamped = "[manifold:toolu_capmarker: buffer cap reached";

        // The genuine one, at the tail, names the buffer.
        assert!(
            view.ends_with(&format!(
                "\n{stamped}; earlier bytes retained, remainder dropped]\n"
            )),
            "the genuine trailing marker was not bound to the id; tail was: {:?}",
            &view[view.len().saturating_sub(120)..]
        );
        // The forged one, at the head, does not — and exactly one of the two was stamped.
        assert!(
            view.starts_with(forged),
            "the fixture no longer places a forged marker in the buffer; head was: {:?}",
            &view[..120.min(view.len())]
        );
        assert_eq!(view.matches(stamped).count(), 1, "more than one marker was stamped");
    }

    /// A buffer that was NOT capped must not acquire a marker it never had, even if its own last
    /// bytes happen to read like one.
    ///
    /// This is the half that keeps the stamp honest: without the `buffer_truncated` condition the
    /// reader would bind a *forged* trailing marker to a genuine id, which is worse than leaving
    /// it bare.
    #[tokio::test]
    async fn an_uncapped_buffer_whose_output_ends_in_the_marker_text_is_left_bare() {
        let fx = Fixture::new("fakecap");
        let forged = protocol::buf::BUFFER_TRUNCATION_MARKER;
        fx.store_success("toolu_fakecap", &format!("{}{forged}", big_output(20)));

        let dir = fx.buf().join("toolu_fakecap");
        let envelope = buf::read_envelope(&dir).expect("committed");
        assert!(!envelope.buffer_truncated, "fixture should be under the cap");

        let view = redacted_view(&dir, &envelope).expect("readable");
        assert!(
            !view.contains("[manifold:toolu_fakecap"),
            "a forged trailing marker was stamped with a genuine id:\n{view}"
        );
        assert!(view.contains(forged.trim_end()), "the forgery should still be present, bare");
    }

    // ---------------------------------------------------------------------------------------
    // Regressions for the slice-then-redact leak (review CRITICAL)
    // ---------------------------------------------------------------------------------------
    //
    // Every curated pattern is prefix-anchored: `ghp_`, `AKIA`, `-----BEGIN`. So a cut that lands
    // inside a credential leaves two halves that match nothing, and the model receives them both
    // and can trivially rejoin them. Line-aligned paging was a mitigation, not the invariant --
    // it fails wherever a single line is longer than a page, which is routine for `kubectl -o
    // json`, `docker inspect`, or a one-line `.env`.
    //
    // The invariant is: redact the WHOLE buffer before anything is sliced.

    /// One enormous line containing a secret, so the page cut has no newline to land on.
    #[tokio::test]
    async fn a_secret_inside_an_over_long_line_is_not_split_across_pages() {
        const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
        let fx = Fixture::new("longline");
        let cap = max_response_bytes();
        // A single line with no newline anywhere near the cut, secret straddling it.
        let mut line = "x".repeat(cap - 12);
        line.push_str(&format!("token={SECRET}"));
        line.push_str(&"y".repeat(4_000));
        fx.store_success("toolu_longline", &line);

        let server = fx.server();
        let mut all = String::new();
        let mut offset = Some(0u64);
        let mut pages = 0;
        while let Some(o) = offset {
            let r = server
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_longline".into(),
                    stream: None,
                    offset: Some(o),
                    limit_bytes: None,
                }))
                .await;
            all.push_str(&body_of(&r));
            offset = meta_of(&r)["next_offset"].as_u64();
            pages += 1;
            assert!(pages < 50, "paging did not terminate");
        }

        assert!(pages > 1, "the fixture must actually span pages");
        assert!(
            !all.contains(SECRET),
            "the credential reassembled from the concatenated pages"
        );
        // Not just the whole secret: neither half may appear either, or the model can rejoin them.
        assert!(!all.contains("ghp_0123456789"), "the head half of the secret leaked");
        assert!(
            !all.contains("qrstuvwxyzAB"),
            "the tail half of the secret leaked"
        );
    }

    /// `tail` cuts from the FRONT, which drops the anchoring prefix and leaves the body.
    #[tokio::test]
    async fn tails_front_cut_does_not_strand_an_unmatched_secret_body() {
        const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
        let fx = Fixture::new("tailcut");
        let cap = max_response_bytes();
        // Put the secret so the front-cut lands inside it: everything after it must exceed the
        // cap, so the cut point falls partway through the secret's own line.
        let mut content = String::from("head\n");
        content.push_str(&format!("token={SECRET}"));
        content.push_str(&"z".repeat(cap - 20));
        content.push('\n');
        fx.store_success("toolu_tailcut", &content);

        let body = body_of(
            &fx.server()
                .manifold_tail(Parameters(TailArgs {
                    id: "toolu_tailcut".into(),
                    stream: None,
                    lines: Some(5_000),
                }))
                .await,
        );
        assert!(!body.contains(SECRET), "tail returned the whole credential");
        assert!(
            !body.contains("qrstuvwxyzAB"),
            "tail's front-cut stranded the secret's body without its prefix"
        );
    }

    /// A multi-line private key whose BEGIN line falls outside the context window must not have
    /// its body returned bare.
    #[tokio::test]
    async fn search_context_never_returns_key_material_without_its_header() {
        let fx = Fixture::new("keyblock");
        let mut content = String::from("preamble\n");
        content.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for i in 0..40 {
            content.push_str(&format!("MIIEowIBAAKCAQEAsecretkeymaterialline{i:03}\n"));
        }
        content.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        content.push_str("interesting: the thing being searched for\n");
        fx.store_success("toolu_keyblock", &content);

        let body = body_of(
            &fx.server()
                .manifold_search_output(Parameters(SearchArgs {
                    id: "toolu_keyblock".into(),
                    // Matches a line in the MIDDLE of the key body, so the context window sits
                    // entirely inside the block and never sees the BEGIN line.
                    pattern: "secretkeymaterialline020".into(),
                    context_lines: Some(2),
                    max_matches: None,
                }))
                .await,
        );
        // The response echoes the pattern back in its no-match message, so assert on the KEY
        // MATERIAL itself rather than on the search term — otherwise the echo fails the test and
        // hides the fact that the fix worked.
        assert!(
            !body.contains("MIIEow"),
            "search returned private-key material with no anchoring header: {body}"
        );
        // And confirm it is a genuine no-match rather than a lucky formatting accident: with the
        // whole buffer redacted first, the key block collapsed to a placeholder before the search
        // ever ran.
        let meta = meta_of(
            &fx.server()
                .manifold_search_output(Parameters(SearchArgs {
                    id: "toolu_keyblock".into(),
                    pattern: "secretkeymaterialline020".into(),
                    context_lines: Some(2),
                    max_matches: None,
                }))
                .await,
        );
        assert_eq!(meta["matches_returned"], 0);

        // The store itself must still hold the key, unredacted — it is a forensic record.
        let stored =
            std::fs::read_to_string(fx.buf().join("toolu_keyblock").join("raw.out")).unwrap();
        assert!(stored.contains("MIIEow"), "the store was redacted; it must stay raw");
    }


    // ---------------------------------------------------------------------------------------
    // Review LOWs
    // ---------------------------------------------------------------------------------------

    /// Redaction can GROW text: `[manifold:redacted]` is 19 bytes and replaces matches shorter
    /// than that (a short `ya29.` token, say). Windowing after redaction is what keeps the cap
    /// honest — capping first and redacting second could push a page past its own limit.
    #[tokio::test]
    async fn a_page_stays_under_the_cap_even_when_redaction_expands_the_text() {
        let fx = Fixture::new("expand");
        // Many short matches, each replaced by a longer placeholder.
        let content: String = (0..4_000).map(|i| format!("ya29.t{i}\n")).collect();
        fx.store_success("toolu_expand", &content);

        let cap = max_response_bytes();
        let r = fx
            .server()
            .manifold_fetch_full(Parameters(FetchFullArgs {
                id: "toolu_expand".into(),
                stream: None,
                offset: None,
                limit_bytes: None,
            }))
            .await;
        let body = body_of(&r);
        assert!(
            body.contains(redact::PLACEHOLDER),
            "fixture should have produced expanding redactions"
        );
        assert!(
            body.len() <= cap,
            "redaction expansion pushed the page past the cap: {} > {cap}",
            body.len()
        );
    }

    /// `limit_bytes: 0` must not stall paging. It used to yield an empty window whose
    /// `next_offset` equalled the offset it was given, with a hint telling the caller to retry at
    /// that same offset — an unbounded loop on a server whose premise is never blocking the agent.
    #[tokio::test]
    async fn a_zero_or_tiny_limit_cannot_stall_paging() {
        let fx = Fixture::new("zerolimit");
        fx.store_success("toolu_zero", &big_output(2_000));

        for limit in [Some(0usize), Some(1), Some(7)] {
            let r = fx
                .server()
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_zero".into(),
                    stream: None,
                    offset: Some(0),
                    limit_bytes: limit,
                }))
                .await;
            let meta = meta_of(&r);
            assert!(
                !body_of(&r).is_empty(),
                "limit_bytes={limit:?} returned an empty page"
            );
            assert_ne!(
                meta["next_offset"].as_u64(),
                Some(0),
                "limit_bytes={limit:?} stalled: next_offset == offset"
            );
        }
    }

    /// A match the byte cap could not fit must never be reported to the model as "no matches".
    ///
    /// One 30 KB line is ordinary output — `kubectl -o json`, `docker inspect`, a minified bundle,
    /// a long stack trace. When the first match's context block alone exceeds the cap, the loop
    /// emits nothing and `matches` stays 0; the body selector then said "No matches for ...",
    /// contradicting the `truncated_by_byte_cap: true` beside it. The body is what the model
    /// reads, so it concluded the string was absent from output that contains it.
    #[tokio::test]
    async fn a_match_too_big_for_the_cap_is_reported_as_truncated_not_as_absent() {
        let fx = Fixture::new("bigmatch");
        let content = format!(
            "preamble\nerror: {}\ntrailer\n{}",
            "D".repeat(30 * 1024),
            big_output(19)
        );
        fx.store_success("toolu_bigmatch", &content);

        let r = fx
            .server()
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_bigmatch".into(),
                pattern: "error".into(),
                context_lines: Some(2),
                max_matches: None,
            }))
            .await;
        let meta = meta_of(&r);
        let body = body_of(&r);

        // Precondition: this fixture must actually hit the cap, or the test proves nothing.
        assert_eq!(meta["truncated_by_byte_cap"], true, "fixture did not reach the byte cap");
        assert_eq!(meta["matches_returned"], 0, "fixture did not exercise the zero-returned path");

        assert!(
            !body.contains("No matches"),
            "the model was told the pattern is absent from output that contains it: {body}"
        );
        assert!(
            body.contains("Matched"),
            "the body should state that a match was found: {body}"
        );
        assert!(
            body.contains("context_lines") || body.contains("MANIFOLD_MCP_MAX_BYTES"),
            "the body should point at a remedy: {body}"
        );
        assert!(body.len() <= max_response_bytes(), "the explanation itself blew the cap");
    }

    /// `context_lines` was the only unclamped numeric argument, so an absurd value reproduced the
    /// same wrong body on an ordinary buffer: one context block swallowed the whole cap, nothing
    /// was emitted, and the response said "No matches".
    #[tokio::test]
    async fn an_absurd_context_lines_is_bounded() {
        let fx = Fixture::new("ctxclamp");
        let mut content = big_output(1_000);
        content.push_str("error[E0599]: no method named frobnicate\n");
        content.push_str(&big_output(1_000));
        fx.store_success("toolu_ctxclamp", &content);

        let r = fx
            .server()
            .manifold_search_output(Parameters(SearchArgs {
                id: "toolu_ctxclamp".into(),
                pattern: "E0599".into(),
                context_lines: Some(100_000),
                max_matches: None,
            }))
            .await;
        let meta = meta_of(&r);
        let body = body_of(&r);

        assert_eq!(
            meta["matches_returned"], 1,
            "the match was lost to an unbounded context window: {body}"
        );
        assert!(body.contains("frobnicate"), "the matching line should come back: {body}");
        assert!(body.len() <= max_response_bytes(), "the response exceeded the byte cap");
        // 100000 context lines would be 200001 lines of a 2001-line buffer; the ceiling caps the
        // block at 2 * MAX_CONTEXT_LINES + 1 lines.
        assert!(
            body.lines().count() <= 2 * MAX_CONTEXT_LINES + 2,
            "context_lines was not clamped: {} lines returned",
            body.lines().count()
        );
    }

    /// `list_recent` echoes each buffer's command, which is payload-derived text and can carry a
    /// credential just as output can.
    #[tokio::test]
    async fn list_recent_redacts_the_command_line_too() {
        const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
        let fx = Fixture::new("listredact");
        let payload = json!({
            "session_id": "s", "transcript_path": "t", "cwd": "C:\\repo",
            "hook_event_name": "PostToolUse", "tool_name": "Bash",
            "tool_input": { "command": format!("curl -H \"Authorization: Bearer {SECRET}\" https://api.example.com") },
            "tool_response": {
                "stdout": big_output(400), "stderr": "", "interrupted": false,
                "isImage": false, "noOutputExpected": false
            },
            "tool_use_id": "toolu_listredact", "duration_ms": 5
        });
        mfd::hook::post::decide(&payload);

        let r = fx
            .server()
            .manifold_list_recent(Parameters(ListRecentArgs { limit: None }))
            .await;
        let body = body_of(&r);
        let meta = meta_of(&r).to_string();
        assert!(!body.contains(SECRET), "list_recent leaked a credential in the command text");
        assert!(!meta.contains(SECRET), "list_recent leaked a credential in structured content");
        assert!(
            body.contains(redact::PLACEHOLDER) || meta.contains(redact::PLACEHOLDER),
            "nothing was redacted; the assertion above would pass vacuously"
        );
    }

    /// Decoding happens ONCE over the whole buffer, so a cut can no longer land inside a
    /// multi-byte character and mint a U+FFFD replacement char in the middle of a page.
    #[tokio::test]
    async fn paging_multibyte_text_does_not_introduce_replacement_characters() {
        let fx = Fixture::new("multibyte");
        // 3-byte code points with no newlines, so cuts land inside the run.
        let content = "\u{4e2d}".repeat(20_000);
        fx.store_success("toolu_mb", &content);

        let server = fx.server();
        let mut all = String::new();
        let mut offset = Some(0u64);
        let mut pages = 0;
        while let Some(o) = offset {
            let r = server
                .manifold_fetch_full(Parameters(FetchFullArgs {
                    id: "toolu_mb".into(),
                    stream: None,
                    offset: Some(o),
                    limit_bytes: None,
                }))
                .await;
            all.push_str(&body_of(&r));
            offset = meta_of(&r)["next_offset"].as_u64();
            pages += 1;
            assert!(pages < 40, "paging did not terminate");
        }
        assert!(pages > 1, "the fixture must span pages");
        assert!(
            !all.contains('\u{fffd}'),
            "a page cut split a multi-byte character"
        );
        assert_eq!(all, content, "the reassembled text should be byte-identical");
    }

}
