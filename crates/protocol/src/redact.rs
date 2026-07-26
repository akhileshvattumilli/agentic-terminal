//! Read-time secret redaction, plus terminal-escape defanging.
//!
//! # Where this lives, and why it is not in `mfd`
//!
//! The roadmap's 1.3 file list puts `redact.rs` under `crates/mfd/src/hook/`, but 1.3-mcp
//! requires that "every tool response passes through **the same** RegexSet as the hook
//! replacement". Those two requirements conflict: `mfd-mcp` is a separate binary, and reaching
//! into `mfd`'s hook module would make the MCP server depend on the size-profiled per-spawn
//! binary. `protocol` is already the crate that exists so both sides can share exactly what they
//! must, so redaction lives here. Same code, one compiled pattern set, no duplication to drift.
//!
//! # Read-time, never write-time
//!
//! The store is **raw**. Redaction is applied at the moments text is about to (re-)enter the
//! model's context: the `updatedToolOutput` replacement, and every `mfd-mcp` tool response. It is
//! never applied to the stored bytes. The cross-phase invariant is that redaction protects LLM
//! context, not local forensics — and a store that were both byte-identical to its source and
//! redacted cannot exist.
//!
//! A consequence worth stating plainly rather than discovering later: when shaping changes
//! nothing, the hook passes through byte-identically and **no redaction happens**. Manifold is
//! not a secret scanner for Claude Code, and it does not modify output it has no other reason to
//! touch. What redaction guarantees is narrower and precise: Manifold never *re-introduces* a
//! secret through a path of its own making.
//!
//! # One compiled object, not 1,600
//!
//! Curated patterns only. The full secrets-patterns-db is nowhere near this hot path — `mfd` is
//! spawned once per Bash call and pays every compile.
//!
//! Note a deliberate deviation: the roadmap says `RegexSet`, but `RegexSet` reports only *which*
//! patterns matched, not *where*, so it cannot perform a replacement. A single alternation
//! `Regex` is one compiled object that both detects and locates in one pass, which is what the
//! requirement was reaching for. On the overwhelmingly common no-secret path `replace_all`
//! returns `Cow::Borrowed` and copies nothing.

use regex::Regex;
use std::borrow::Cow;
use std::sync::OnceLock;

/// What a redacted match is replaced with. Fixed-width and obvious on sight, so a reader can tell
/// redaction happened rather than wondering whether the tool truncated something.
pub const PLACEHOLDER: &str = "[manifold:redacted]";

/// Set `MANIFOLD_NO_REDACT=1` to disable. Default is ON.
pub fn is_enabled() -> bool {
    !std::env::var_os("MANIFOLD_NO_REDACT").is_some_and(|v| v == "1")
}

/// Curated high-confidence secret patterns, sourced from the shapes gitleaks and
/// secrets-patterns-db use.
///
/// Selection rule: a pattern earns a place only if a match is almost certainly a real credential.
/// Over-broad patterns are worse than missing ones here — mangling a legitimate build log teaches
/// the user that Manifold corrupts output, which costs far more trust than a missed token in a
/// local buffer that was already going to be written to CC's own transcript.
const PATTERNS: &[&str] = &[
    // --- cloud provider keys -------------------------------------------------------------
    r"AKIA[0-9A-Z]{16}",                              // AWS access key id
    r"ASIA[0-9A-Z]{16}",                              // AWS temporary access key id
    r"(?i)aws_secret_access_key\s*[=:]\s*\S+",
    r"AIza[0-9A-Za-z_\-]{35}",                        // Google API key
    r"ya29\.[0-9A-Za-z_\-]+",                         // Google OAuth access token
    r"(?i)DefaultEndpointsProtocol=https;AccountName=\S+;AccountKey=\S+", // Azure storage
    // --- source forges -------------------------------------------------------------------
    r"gh[pousr]_[0-9A-Za-z]{36,}",                    // GitHub PAT / OAuth / user / server / refresh
    r"github_pat_[0-9A-Za-z_]{22,}",
    r"glpat-[0-9A-Za-z_\-]{20,}",                     // GitLab PAT
    // --- model + SaaS vendors ------------------------------------------------------------
    r"sk-ant-[0-9A-Za-z_\-]{20,}",                    // Anthropic
    r"sk-[A-Za-z0-9]{32,}",                           // OpenAI-style
    r"xox[abposr]-[0-9A-Za-z\-]{10,}",                // Slack
    r"xapp-[0-9]-[0-9A-Za-z\-]{10,}",                 // Slack app-level
    r"(?i)sk_(live|test)_[0-9A-Za-z]{16,}",           // Stripe secret
    r"(?i)rk_(live|test)_[0-9A-Za-z]{16,}",           // Stripe restricted
    r"SG\.[0-9A-Za-z_\-]{16,}\.[0-9A-Za-z_\-]{16,}",  // SendGrid
    r"SK[0-9a-fA-F]{32}",                             // Twilio
    r"npm_[0-9A-Za-z]{36}",                           // npm automation token
    r"pypi-AgEIcHlwaS5vcmc[0-9A-Za-z_\-]{16,}",       // PyPI
    r"dop_v1_[0-9a-f]{64}",                           // DigitalOcean
    r"(?i)hf_[0-9A-Za-z]{30,}",                       // Hugging Face
    // --- key material --------------------------------------------------------------------
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
    r"eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}", // JWT
    // --- credentials in transport ----------------------------------------------------------
    r"(?i)authorization:\s*(bearer|basic|token)\s+\S+",
    r"[a-zA-Z][a-zA-Z0-9+.\-]*://[^\s/:@]+:[^\s/@]+@[^\s/]+",            // scheme://user:pass@host
    // --- generic assignments ---------------------------------------------------------------
    // Anchored on a quote or non-space run after the operator, and requiring a plausible length,
    // so `PASSWORD=` in a usage message or `--token $TOKEN` does not trip them.
    r#"(?i)\b(api[_-]?key|apikey|secret[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret|password|passwd)\b\s*[=:]\s*("[^"]{8,}"|'[^']{8,}'|[^\s"';,]{8,})"#,
];

/// Build the single alternation regex, or `None` if the pattern set does not compile.
///
/// Returning `None` rather than panicking is deliberate. The patterns are a compile-time constant
/// and [`patterns_compile`] fails the build if they are wrong, so in practice this cannot happen
/// — but `mfd` runs as a hook inside someone's editing session, and a panic there is a crash in
/// the user's tooling. Fail-open is the standing discipline for every other error on this path
/// and there is no reason for redaction to be the one exception. A pathological pattern set that
/// somehow shipped degrades to "no redaction", which is exactly what `MANIFOLD_NO_REDACT=1` does
/// and is strictly better than taking the session down.
fn secret_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        let joined = PATTERNS
            .iter()
            .map(|p| format!("(?:{p})"))
            .collect::<Vec<_>>()
            .join("|");
        Regex::new(&joined).ok()
    })
    .as_ref()
}

/// Replace anything matching the curated patterns with [`PLACEHOLDER`].
///
/// Returns `Cow::Borrowed` unchanged when nothing matched, which is the common case.
pub fn redact_secrets(text: &str) -> Cow<'_, str> {
    if !is_enabled() {
        return Cow::Borrowed(text);
    }
    match secret_regex() {
        Some(re) => re.replace_all(text, PLACEHOLDER),
        None => Cow::Borrowed(text),
    }
}

/// Neutralize terminal escape sequences that can act on the user's terminal rather than merely
/// colour text: OSC (which includes OSC-8 hyperlinks and window-title writes) and the other
/// string-introducer families.
///
/// This matters *more* under L2, not less: with L1 gone, the PostToolUse replacement is the only
/// sanitization point left between a hostile command's output and the user's screen. Malicious
/// output can otherwise set the window title, smuggle a clickable link whose text and target
/// disagree, or push data into the terminal's response buffer.
///
/// Deliberately narrow: this removes the string-introducer families outright and leaves CSI
/// (colour, cursor movement) to task 1.4a, whose ANSI stage handles them as a *shaping* concern
/// with the cursor semantics resolved properly. Doing a half-job on CSI here would fight that.
pub fn defang_escapes(text: &str) -> Cow<'_, str> {
    // Cheap gate: ESC is the only way in, so text without one is returned untouched and uncopied.
    if !text.contains('\u{1b}') {
        return Cow::Borrowed(text);
    }

    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek().map(|&(_, c)| c) {
            // OSC / DCS / SOS / PM / APC: everything up to ST (ESC \) or BEL is a payload the
            // terminal would interpret, so a *terminated* sequence is dropped whole.
            //
            // The scan is bounded, and that bound is load-bearing rather than tidy. An earlier
            // version consumed to end-of-input when the terminator never arrived, so a single
            // stray `ESC ]` — routine when a binary gets cat'ed, or when a program is killed
            // mid-title-write — silently deleted the entire rest of the output while the pointer
            // header still announced "full output recoverable". It was also a gift to hostile
            // output: two bytes to suppress everything after them.
            //
            // Two rules prevent that. A raw newline ends the scan, because real OSC/DCS payloads
            // never contain one. And an unterminated payload is EMITTED rather than dropped:
            // uncertain text is data we have no licence to delete, and only a properly closed
            // sequence has proven itself an instruction to the terminal.
            Some(']') | Some('P') | Some('X') | Some('^') | Some('_') => {
                chars.next();
                let mut payload = String::new();
                let mut terminated = false;
                loop {
                    match chars.peek().map(|&(_, c)| c) {
                        None => break,
                        Some('\u{7}') => {
                            chars.next();
                            terminated = true;
                            break;
                        }
                        // Deliberately NOT consumed: the newline belongs to the surrounding text.
                        Some('\n') => break,
                        Some('\u{1b}') => {
                            chars.next();
                            if chars.peek().map(|&(_, c)| c) == Some('\\') {
                                chars.next();
                                terminated = true;
                                break;
                            }
                            // A bare ESC inside the payload: drop the ESC itself and keep going,
                            // so it can never reach the terminal even on the emit path below.
                        }
                        Some(c) => {
                            chars.next();
                            payload.push(c);
                        }
                    }
                }
                if !terminated {
                    out.push_str(&payload);
                }
            }
            // A bare ESC, or one starting a CSI/other sequence: drop only the ESC itself so the
            // sequence can no longer act, and leave 1.4a to deal with the remainder properly.
            _ => {}
        }
    }
    Cow::Owned(out)
}

/// The full read-time pass: defang escapes, then redact secrets.
///
/// Order matters. Defanging first means a secret hidden inside an escape payload cannot survive
/// by being invisible to the secret patterns, and it means the redaction placeholder can never
/// end up inside a sequence that would swallow it.
pub fn read_time_pass(text: &str) -> String {
    match defang_escapes(text) {
        Cow::Borrowed(s) => redact_secrets(s).into_owned(),
        Cow::Owned(s) => redact_secrets(&s).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard that turns a bad pattern into a failing build instead of a hook that silently
    /// stops redacting. This test is why `secret_regex` is allowed to fail open at runtime.
    #[test]
    fn patterns_compile() {
        // Rebuild the alternation here so a failure reports the regex crate's own diagnostic
        // instead of the bare `None` the fail-open runtime path deliberately collapses it to.
        let joined = PATTERNS
            .iter()
            .map(|p| format!("(?:{p})"))
            .collect::<Vec<_>>()
            .join("|");
        if let Err(e) = Regex::new(&joined) {
            panic!("the curated pattern set failed to compile: {e}");
        }
        assert!(
            secret_regex().is_some(),
            "the curated pattern set failed to compile; redaction would be silently disabled"
        );
        // Each pattern must also compile alone, so a failure names the culprit instead of
        // reporting one unreadable 2 KB alternation.
        for p in PATTERNS {
            assert!(Regex::new(p).is_ok(), "pattern failed to compile: {p}");
        }
    }

    #[test]
    fn redacts_representative_credentials() {
        let cases = [
            "AKIAIOSFODNN7EXAMPLE",
            "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB",
            "sk-ant-api03-0123456789abcdefghijklmnop",
            "xoxb-1234567890-abcdefghij",
            "Authorization: Bearer abcdef.ghijkl.mnopqr",
            "postgres://admin:hunter2@db.internal:5432/app",
            "api_key = \"s3cr3t-value-long-enough\"",
        ];
        for case in cases {
            let out = redact_secrets(case);
            assert!(
                out.contains(PLACEHOLDER),
                "should have been redacted but was not: {case}"
            );
        }
    }

    /// The false-positive side, which matters more than coverage: a pattern that mangles ordinary
    /// build output costs more trust than a missed token in a local buffer.
    #[test]
    fn leaves_ordinary_output_alone() {
        let benign = [
            "error: missing required argument --password",
            "  --token <TOKEN>    authentication token",
            "Compiling regex v1.13.1",
            "https://github.com/anthropics/claude-code",
            "PASSWORD=",
            "test result: ok. 12 passed; 0 failed",
        ];
        for case in benign {
            let out = redact_secrets(case);
            assert_eq!(out, case, "benign line was altered: {case}");
        }
    }

    #[test]
    fn no_match_does_not_copy() {
        let text = "a perfectly ordinary line of build output\n";
        assert!(matches!(redact_secrets(text), Cow::Borrowed(_)));
    }

    #[test]
    fn defangs_osc8_hyperlink_and_title_write() {
        // OSC-8 hyperlink whose visible text and target disagree, and an OSC-2 title write.
        // ST is ESC backslash; written via char escapes so the terminator is unambiguous.
        const ST: &str = "\u{1b}\u{5c}";
        let hostile = format!(
            "\u{1b}]8;;https://evil.example{ST}click me\u{1b}]8;;{ST}\u{1b}]2;pwned\u{7}done\n"
        );
        let hostile = hostile.as_str();
        let out = defang_escapes(hostile);
        assert!(!out.contains("evil.example"), "OSC-8 target survived: {out:?}");
        assert!(!out.contains("pwned"), "title payload survived: {out:?}");
        assert!(!out.contains('\u{1b}'), "an ESC survived: {out:?}");
        // The legitimate visible text must remain.
        assert!(out.contains("click me"));
        assert!(out.contains("done"));
    }

    /// Regression: an UNTERMINATED introducer must not eat the rest of the output.
    ///
    /// A stray `ESC ]` arises ordinarily — cat a binary, or kill a program mid-title-write — and
    /// is two bytes of output-suppression otherwise. The original scan ran to end-of-input, so
    /// everything after it vanished while the pointer header still promised full recovery.
    #[test]
    fn an_unterminated_osc_does_not_swallow_the_rest_of_the_output() {
        let body: String = (0..200).map(|i| format!("important line {i}\n")).collect();
        let hostile = format!("\u{1b}]0;never-closed{body}");

        let out = defang_escapes(&hostile);

        assert!(
            out.len() > body.len() / 2,
            "an unterminated OSC collapsed {} bytes to {}",
            hostile.len(),
            out.len()
        );
        assert!(out.contains("important line 199"), "the tail was eaten");
        assert!(out.contains("important line 0"), "the head was eaten");
        assert!(!out.contains('\u{1b}'), "an ESC survived: {out:?}");
    }

    /// The newline bound on its own: a real OSC payload never contains one, so a newline ends the
    /// scan and everything past it is ordinary text.
    #[test]
    fn an_unterminated_osc_stops_at_the_first_newline() {
        let out = defang_escapes("\u{1b}]0;title-never-closed\nplain text after\n");
        assert!(out.contains("plain text after"));
        assert!(!out.contains('\u{1b}'));
    }

    #[test]
    fn escape_free_text_does_not_copy() {
        let text = "no escapes here\n";
        assert!(matches!(defang_escapes(text), Cow::Borrowed(_)));
    }

    #[test]
    fn read_time_pass_applies_both() {
        let text = "\u{1b}]2;title\u{7}token: ghp_0123456789abcdefghijklmnopqrstuvwxyzAB\n";
        let out = read_time_pass(text);
        assert!(!out.contains('\u{1b}'));
        assert!(!out.contains("ghp_0123456789"));
        assert!(out.contains(PLACEHOLDER));
    }
}
