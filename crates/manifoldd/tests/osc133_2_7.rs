//! Task 2.7 acceptance for the OSC 133 command anchors.
//!
//! The roadmap's acceptance is one sentence — "fixture OSC133 around 3 bash commands → 3 bounded
//! envelopes with correct D exit codes" — and this file is deliberately more than that sentence,
//! for two reasons named in the fixture's own `derivation_notes`:
//!
//! - **Three closed envelopes is not the whole answer.** The fixture's last prompt is never
//!   answered. A scanner that produced three envelopes and silently forgot the fourth would pass
//!   the sentence and fail the requirement that an unclosed envelope be reportable. So the
//!   acceptance here is "three `Finished` **and** one `OpenAtEnd`", and the counts are asserted
//!   against the fixture's committed numbers rather than against whatever the scanner produced.
//! - **The spans are the deliverable, not a detail.** 2.8 anchors `diff-since-mark` on them. Each
//!   expected span is committed as the *text it must slice out of the stream*, so the assertion
//!   fails loudly and legibly if an offset moves by even one byte — which is what would happen if
//!   a span ever included the escape sequence that delimited it.
//!
//! Everything about the byte-level machine — chunk-boundary invariance in general, the hostile
//! arms, the bounds — is unit-tested next to the code in `src/osc133/tests.rs`. This file is
//! platform-neutral: no PTY is spawned and nothing is captured at test time, so it runs
//! identically on Linux. The one live capture belonging to this task is the PowerShell spike,
//! `daemon/spikes/osc133-powershell.md`.

use std::path::PathBuf;

use serde::Deserialize;

use manifoldd::osc133::{
    Anomaly, CommandEnvelope, ExitStatus, Osc133Scanner, Outcome, Phase, Span,
};
use manifoldd::spawn::pty::PtyEvent;
use protocol::daemon_msg::TermSize;

// -------------------------------------------------------------------------------------------
// Fixture format
// -------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Fixture {
    name: String,
    what_it_tests: String,
    provenance: Provenance,
    events: Vec<Ev>,
    expected: Expected,
}

/// Mirrors `tests/fixtures/vt/`'s provenance block. Deserialised rather than ignored so a fixture
/// that omits its shape source fails to load instead of quietly becoming folklore — spike 2.2 §2's
/// rule that a fixture which does not name its origin is measuring the developer's environment.
///
/// Two kinds, and each owes a different disclosure. An `authored` fixture must name the emitter
/// recipe it reproduces; a `captured` one must name the host, flags, program and OS it was taken
/// on, because those are what a re-take would have to match. [`Provenance::check`] enforces it,
/// and an unrecognised `kind` is a load failure rather than a fixture that discloses nothing.
#[derive(Debug, Deserialize)]
struct Provenance {
    kind: String,
    shape_source: Option<String>,
    host: Option<String>,
    program: Option<String>,
    os: Option<String>,
    captured_by: Option<String>,
    note: String,
}

impl Provenance {
    fn check(&self) {
        let required: &[(&str, &Option<String>)] = match self.kind.as_str() {
            "authored" => &[("shape_source", &self.shape_source)],
            "captured" => &[
                ("host", &self.host),
                ("program", &self.program),
                ("os", &self.os),
                ("captured_by", &self.captured_by),
            ],
            other => panic!("unknown provenance kind {other:?}"),
        };
        for (field, value) in required {
            assert!(
                value.as_deref().is_some_and(|v| !v.trim().is_empty()),
                "a {:?} fixture must disclose {field}",
                self.kind
            );
        }
        assert!(!self.note.trim().is_empty(), "provenance note is empty");
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Ev {
    Output { utf8: String },
    Resized { epoch: u64, size: Size },
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Size {
    rows: u16,
    cols: u16,
}

#[derive(Debug, Deserialize)]
struct Expected {
    derivation: String,
    derivation_notes: Vec<String>,
    envelopes: Vec<ExpectedEnvelope>,
    anomalies: Vec<String>,
    stats: ExpectedStats,
}

/// Spans are committed as the text they must slice out, not as numbers: a number is unreviewable
/// and a string is checkable by eye against `derivation`.
#[derive(Debug, Deserialize)]
struct ExpectedEnvelope {
    id: u64,
    prompt: Option<String>,
    command: Option<String>,
    output: Option<String>,
    exit: Option<i32>,
    outcome: String,
    spans_resize: bool,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ExpectedStats {
    resizes: u64,
    osc_strings: u64,
    marks: u64,
    envelopes_finished: u64,
    envelopes_incomplete: u64,
    anomalies: u64,
    dropped_envelopes: u64,
    dropped_anomalies: u64,
}

fn load(name: &str) -> Fixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/osc133")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let fx: Fixture =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    fx.provenance.check();
    fx
}

impl Fixture {
    fn events(&self) -> Vec<PtyEvent> {
        self.events
            .iter()
            .map(|e| match e {
                Ev::Output { utf8 } => PtyEvent::Output(utf8.as_bytes().into()),
                Ev::Resized { epoch, size } => PtyEvent::Resized {
                    epoch: *epoch,
                    size: TermSize::new(size.rows, size.cols),
                },
            })
            .collect()
    }

    /// Every output payload concatenated — the byte sequence the spans index into, and the same
    /// one `GridCore::feed` would see.
    fn stream(&self) -> Vec<u8> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Ev::Output { utf8 } => Some(utf8.as_bytes()),
                Ev::Resized { .. } => None,
            })
            .flatten()
            .copied()
            .collect()
    }
}

// -------------------------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------------------------

fn slice(stream: &[u8], span: Span) -> String {
    assert!(
        span.end as usize <= stream.len(),
        "span {span:?} runs past the {} byte stream",
        stream.len()
    );
    String::from_utf8(stream[span.start as usize..span.end as usize].to_vec())
        .expect("fixture spans are UTF-8")
}

fn opt_slice(stream: &[u8], span: Option<Span>) -> Option<String> {
    span.map(|s| slice(stream, s))
}

fn outcome_name(o: Outcome) -> String {
    match o {
        Outcome::Finished => "finished".into(),
        Outcome::Abandoned(r) => format!("abandoned_{r:?}"),
        Outcome::OpenAtEnd(Phase::AtPrompt) => "open_at_end_at_prompt".into(),
        Outcome::OpenAtEnd(Phase::Editing) => "open_at_end_editing".into(),
        Outcome::OpenAtEnd(Phase::Executing) => "open_at_end_executing".into(),
    }
}

fn anomaly_name(a: &Anomaly) -> String {
    match a {
        Anomaly::UnterminatedOsc { .. } => "unterminated_osc".into(),
        Anomaly::OversizedOsc { .. } => "oversized_osc".into(),
        Anomaly::MalformedPayload { .. } => "malformed_payload".into(),
        Anomaly::UnknownKind { .. } => "unknown_kind".into(),
        Anomaly::OrphanMark { kind, .. } => format!("orphan_mark_{kind}"),
        Anomaly::FinishWithoutExecute { .. } => "finish_without_execute".into(),
        Anomaly::NestedPromptStart { .. } => "nested_prompt_start".into(),
        Anomaly::OutOfOrderMark { kind, .. } => format!("out_of_order_mark_{kind}"),
    }
}

/// Drive the fixture through the scanner exactly as a session would: one `apply` per event, in
/// order, then end of stream.
fn run(
    fx: &Fixture,
) -> (
    Vec<CommandEnvelope>,
    Vec<Anomaly>,
    manifoldd::osc133::Osc133Stats,
) {
    let mut scanner = Osc133Scanner::new();
    for event in fx.events() {
        scanner.apply(&event);
    }
    scanner.finish();
    let envelopes = scanner.drain_envelopes();
    let anomalies = scanner.drain_anomalies();
    (envelopes, anomalies, scanner.stats())
}

// -------------------------------------------------------------------------------------------
// The acceptance
// -------------------------------------------------------------------------------------------

#[test]
fn three_bash_commands_yield_three_bounded_envelopes_with_correct_exit_codes() {
    let fx = load("bash-three-commands");
    assert_eq!(fx.name, "bash-three-commands");
    assert!(!fx.what_it_tests.is_empty());
    assert_eq!(fx.provenance.kind, "authored");
    assert!(
        fx.provenance
            .shape_source
            .as_deref()
            .is_some_and(|s| s.contains("shell-integration")),
        "the fixture names the emitter it reproduces"
    );
    assert!(!fx.expected.derivation.is_empty());
    assert_eq!(fx.expected.derivation_notes.len(), 5);

    let stream = fx.stream();
    let (envelopes, anomalies, stats) = run(&fx);

    // The headline. Stated as a filter over outcomes rather than as `envelopes.len()`, because
    // "three envelopes" and "three COMPLETED commands" are different claims and only the second
    // one is the acceptance.
    let finished: Vec<&CommandEnvelope> = envelopes
        .iter()
        .filter(|e| e.outcome == Outcome::Finished)
        .collect();
    assert_eq!(
        finished.len(),
        3,
        "three commands completed; got {:?}",
        envelopes.iter().map(|e| e.outcome).collect::<Vec<_>>()
    );
    assert_eq!(
        finished
            .iter()
            .map(|e| e.exit.clone())
            .collect::<Vec<ExitStatus>>(),
        vec![
            ExitStatus::Code(0),
            ExitStatus::Code(1),
            ExitStatus::Code(130)
        ],
        "the D exit codes, in order"
    );

    // Every envelope against its committed expectation, spans included.
    assert_eq!(
        envelopes.len(),
        fx.expected.envelopes.len(),
        "envelope count: got {:#?}",
        envelopes
            .iter()
            .map(|e| (e.id, outcome_name(e.outcome)))
            .collect::<Vec<_>>()
    );
    for (got, want) in envelopes.iter().zip(&fx.expected.envelopes) {
        let ctx = format!("envelope {}", want.id);
        assert_eq!(got.id, want.id, "{ctx}");
        assert_eq!(opt_slice(&stream, got.prompt), want.prompt, "{ctx} prompt");
        assert_eq!(
            opt_slice(&stream, got.command),
            want.command,
            "{ctx} command"
        );
        assert_eq!(opt_slice(&stream, got.output), want.output, "{ctx} output");
        assert_eq!(outcome_name(got.outcome), want.outcome, "{ctx} outcome");
        assert_eq!(got.spans_resize, want.spans_resize, "{ctx} spans_resize");
        match want.exit {
            Some(code) => assert_eq!(got.exit, ExitStatus::Code(code), "{ctx} exit"),
            None => assert_eq!(got.exit, ExitStatus::Unknown, "{ctx} exit"),
        }
    }

    // The fourth envelope is the "silence is not completion" arm of the acceptance.
    let open = envelopes.last().expect("a fourth envelope");
    assert_eq!(open.outcome, Outcome::OpenAtEnd(Phase::Editing));
    assert!(!open.outcome.is_complete());
    assert_eq!(open.exit, ExitStatus::Unknown);
    assert_eq!(
        open.exit.succeeded(),
        None,
        "an unfinished command is not a successful one"
    );

    assert_eq!(
        anomalies.iter().map(anomaly_name).collect::<Vec<_>>(),
        fx.expected.anomalies,
        "{anomalies:?}"
    );

    // Read numbers, not an absence of complaint.
    let got_stats = ExpectedStats {
        resizes: stats.resizes,
        osc_strings: stats.osc_strings,
        marks: stats.marks,
        envelopes_finished: stats.envelopes_finished,
        envelopes_incomplete: stats.envelopes_incomplete,
        anomalies: stats.anomalies,
        dropped_envelopes: stats.dropped_envelopes,
        dropped_anomalies: stats.dropped_anomalies,
    };
    assert_eq!(got_stats, fx.expected.stats);
    assert_eq!(
        stats.bytes,
        stream.len() as u64,
        "the scanner saw every byte of the fixture"
    );
}

/// The same acceptance against a **real Windows capture** rather than an authored shape.
///
/// `bash-three-commands` is authored from the spec, so it can only ever confirm that the scanner
/// agrees with the fixture's author. This one is a byte dump of an actual `powershell.exe` behind
/// an actual ConPTY (`osc133_powershell_spike.rs` arm 2, `MANIFOLD_OSC133_DUMP` set), running the
/// prompt function Microsoft documents. It carries three things no authored fixture would have
/// thought to include: PSReadLine's render traffic *inside* the command spans, a foreign
/// `OSC 9;9;<cwd>` string between `A` and the prompt text, and no `C` anywhere.
///
/// Note the arithmetic is the *opposite* of the bash fixture's on both counts that distinguish
/// the platforms, which is why keeping both matters: bash leads with an orphan `D` and emits a
/// full `C`; this one guards the leading `D` (`$Global:__LastHistoryId -ne -1`) and never emits
/// `C` at all.
#[test]
fn the_captured_powershell_session_yields_the_same_three_envelopes_without_any_c() {
    let fx = load("powershell-wt-profile");
    assert_eq!(fx.provenance.kind, "captured");

    let stream = fx.stream();
    let (envelopes, anomalies, stats) = run(&fx);

    // Instrument first: interpreting "there is no C" requires proof the capture is a real session
    // and not an empty file. A capture that produced nothing would also contain no C.
    assert!(
        !stream.is_empty() && stats.marks == 11,
        "the capture is not a live session: {} bytes, {} marks",
        stream.len(),
        stats.marks
    );
    assert!(
        !String::from_utf8_lossy(&stream).contains("133;C"),
        "a C is present — this fixture is no longer the documented-profile shape"
    );
    // ...and the foreign OSC string really is in there, so "the scanner handled 9;9 correctly" is
    // a claim about something that happened rather than about something that was never present.
    assert!(
        String::from_utf8_lossy(&stream).contains("\u{1b}]9;9;"),
        "the CWD report is missing — this fixture no longer covers a foreign OSC string"
    );

    let finished: Vec<&CommandEnvelope> = envelopes
        .iter()
        .filter(|e| e.outcome == Outcome::Finished)
        .collect();
    assert_eq!(
        finished.len(),
        3,
        "three commands completed; got {:?}",
        envelopes.iter().map(|e| e.outcome).collect::<Vec<_>>()
    );
    assert_eq!(
        finished
            .iter()
            .map(|e| e.exit.clone())
            .collect::<Vec<ExitStatus>>(),
        vec![
            ExitStatus::Code(0),
            ExitStatus::Code(3),
            ExitStatus::Code(0)
        ],
        "the D exit codes survive `cmd /c exit 3` round-tripping through PowerShell"
    );

    // The caveat the spike decided to ship with, pinned in both directions: output is ABSENT (not
    // empty), and the reason is reported by a different mechanism than the span assignment — the
    // anomaly queue — so neither is standing in as evidence for the other.
    for e in &finished {
        assert!(
            e.output.is_none(),
            "envelope {} has an output span, but nothing marked execution",
            e.id
        );
        assert!(
            e.command.is_some_and(|s| s.end > s.start),
            "envelope {} lost the command line it did capture",
            e.id
        );
    }
    assert_eq!(
        anomalies.iter().map(anomaly_name).collect::<Vec<_>>(),
        fx.expected.anomalies,
        "{anomalies:?}"
    );
    assert!(
        !anomalies
            .iter()
            .any(|a| matches!(a, Anomaly::OrphanMark { .. })),
        "the WT snippet guards its leading D; an orphan means the guard stopped working"
    );

    // Every envelope against its committed expectation, spans included. The command spans here
    // contain SGR and absolute-CUP sequences PSReadLine emitted while redrawing the line: this is
    // the assertion that makes "a span is a byte range, not a command string" a measured claim.
    assert_eq!(envelopes.len(), fx.expected.envelopes.len());
    for (got, want) in envelopes.iter().zip(&fx.expected.envelopes) {
        let ctx = format!("envelope {}", want.id);
        assert_eq!(got.id, want.id, "{ctx}");
        assert_eq!(opt_slice(&stream, got.prompt), want.prompt, "{ctx} prompt");
        assert_eq!(
            opt_slice(&stream, got.command),
            want.command,
            "{ctx} command"
        );
        assert_eq!(opt_slice(&stream, got.output), want.output, "{ctx} output");
        assert_eq!(outcome_name(got.outcome), want.outcome, "{ctx} outcome");
        match want.exit {
            Some(code) => assert_eq!(got.exit, ExitStatus::Code(code), "{ctx} exit"),
            None => assert_eq!(got.exit, ExitStatus::Unknown, "{ctx} exit"),
        }
    }
    // The prompt span is where a mishandled `OSC 9;9` would show: it opens right after `A` and a
    // scanner that mis-terminated the CWD string would swallow or truncate the `PS> ` after it.
    assert!(
        fx.expected.envelopes.iter().all(|e| e
            .prompt
            .as_deref()
            .is_some_and(|p| p.contains("\u{1b}]9;9;") && p.ends_with("PS> "))),
        "the committed prompt spans no longer straddle the CWD report"
    );

    let got_stats = ExpectedStats {
        resizes: stats.resizes,
        osc_strings: stats.osc_strings,
        marks: stats.marks,
        envelopes_finished: stats.envelopes_finished,
        envelopes_incomplete: stats.envelopes_incomplete,
        anomalies: stats.anomalies,
        dropped_envelopes: stats.dropped_envelopes,
        dropped_anomalies: stats.dropped_anomalies,
    };
    assert_eq!(got_stats, fx.expected.stats);
    assert_eq!(stats.bytes, stream.len() as u64);
}

/// The captured stream, split at every byte offset, must scan identically. Same sweep as the bash
/// arm but over real ConPTY chunking: the capture's own five event boundaries already fall inside
/// escape sequences (`\u{1b}]1` / `33;A`), which is exactly the split an authored fixture has to
/// remember to include and a real one produced by itself.
#[test]
fn the_captured_powershell_session_holds_at_every_chunk_boundary() {
    let fx = load("powershell-wt-profile");
    let stream = fx.stream();

    let reference = {
        let mut s = Osc133Scanner::new();
        s.feed(&stream);
        s.finish();
        (s.drain_envelopes(), s.drain_anomalies(), s.stats())
    };
    assert_eq!(
        reference
            .0
            .iter()
            .filter(|e| e.outcome == Outcome::Finished)
            .count(),
        3,
        "the reference feeding still meets the acceptance"
    );

    for split in 0..=stream.len() {
        let mut s = Osc133Scanner::new();
        s.feed(&stream[..split]);
        s.feed(&stream[split..]);
        s.finish();
        let got = (s.drain_envelopes(), s.drain_anomalies(), s.stats());
        assert_eq!(got, reference, "split at byte {split} of {}", stream.len());
    }
}

#[test]
fn the_acceptance_holds_at_every_chunk_boundary() {
    // The fixture's own event boundaries are adversarial, but they are ten fixed positions. This
    // re-feeds the whole stream split at all 233 of them and demands the identical result.
    //
    // The resize event is dropped for this sweep, so `spans_resize` is compared against the
    // no-resize expectation rather than the fixture's. That is the point: it isolates the byte
    // machine from the event machine, which `apply_and_feed_agree_on_the_same_bytes` covers.
    let fx = load("bash-three-commands");
    let stream = fx.stream();

    let reference = {
        let mut s = Osc133Scanner::new();
        s.feed(&stream);
        s.finish();
        (s.drain_envelopes(), s.drain_anomalies(), s.stats())
    };
    assert_eq!(
        reference
            .0
            .iter()
            .filter(|e| e.outcome == Outcome::Finished)
            .count(),
        3,
        "the reference feeding still meets the acceptance"
    );
    assert!(
        reference.0.iter().all(|e| !e.spans_resize),
        "no resize event in this sweep"
    );

    for split in 0..=stream.len() {
        let mut s = Osc133Scanner::new();
        s.feed(&stream[..split]);
        s.feed(&stream[split..]);
        s.finish();
        let got = (s.drain_envelopes(), s.drain_anomalies(), s.stats());
        assert_eq!(got, reference, "split at byte {split} of {}", stream.len());
    }
}

#[test]
fn the_committed_spans_reconstruct_the_session_transcript() {
    // What the envelope type is *for*, demonstrated end to end: prompt, command and output
    // concatenated in envelope order must be the original stream minus the escape sequences.
    let fx = load("bash-three-commands");
    let stream = fx.stream();
    let (envelopes, _, _) = run(&fx);

    let mut transcript = String::new();
    for e in &envelopes {
        for span in [e.prompt, e.command, e.output].into_iter().flatten() {
            transcript.push_str(&slice(&stream, span));
        }
    }
    assert_eq!(
        transcript,
        "user@host:~$ echo one\r\none\r\n\
         user@host:~$ false\r\n\
         user@host:~$ sleep 5\r\n^C\r\n\
         user@host:~$ ",
        "every byte of the session except the markup, in order, with nothing duplicated"
    );

    // And the complement: the spans never overlap and never run backwards.
    let mut last = 0u64;
    for e in &envelopes {
        for span in [e.prompt, e.command, e.output].into_iter().flatten() {
            assert!(
                span.start >= last,
                "envelope {} span {span:?} starts before {last}",
                e.id
            );
            assert!(span.end >= span.start, "envelope {} span {span:?}", e.id);
            last = span.end;
        }
    }
}

// -------------------------------------------------------------------------------------------
// Provenance::check negative coverage
// -------------------------------------------------------------------------------------------
//
// `load()` calls `Provenance::check()` on every fixture, but both committed fixtures are valid,
// so nothing above ever observes the guard reject anything. These three drive `check()` directly
// against inline JSON, one per failure mode it enforces, so the guard's rejection paths are
// pinned by a committed test rather than by an ephemeral bite-check that leaves no trace.

/// A `captured` fixture missing `host` must fail to load, not silently pass with an absent field
/// — the "measuring the developer's environment" failure mode `Provenance::check` exists to catch.
#[test]
#[should_panic(expected = "a \"captured\" fixture must disclose host")]
fn captured_provenance_missing_host_fails_to_load() {
    let p: Provenance = serde_json::from_str(
        r#"{
            "kind": "captured",
            "shape_source": null,
            "host": null,
            "program": "powershell.exe",
            "os": "windows",
            "captured_by": "spike",
            "note": "missing host on purpose"
        }"#,
    )
    .expect("json deserializes");
    p.check();
}

/// An unrecognised `kind` is a load failure, not a fixture that silently discloses nothing.
#[test]
#[should_panic(expected = "unknown provenance kind \"bogus\"")]
fn unknown_provenance_kind_panics() {
    let p: Provenance = serde_json::from_str(
        r#"{
            "kind": "bogus",
            "shape_source": null,
            "host": null,
            "program": null,
            "os": null,
            "captured_by": null,
            "note": "irrelevant"
        }"#,
    )
    .expect("json deserializes");
    p.check();
}

/// A blank `note` must fail the check even when every kind-specific required field is present.
#[test]
#[should_panic(expected = "provenance note is empty")]
fn blank_provenance_note_fails_the_check() {
    let p: Provenance = serde_json::from_str(
        r#"{
            "kind": "authored",
            "shape_source": "shell-integration spec",
            "host": null,
            "program": null,
            "os": null,
            "captured_by": null,
            "note": "   "
        }"#,
    )
    .expect("json deserializes");
    p.check();
}
