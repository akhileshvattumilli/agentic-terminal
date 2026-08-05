//! Task 2.7 unit tests.
//!
//! The acceptance itself (three bash commands, three envelopes, correct `D` exit codes) is in
//! `tests/osc133_2_7.rs` against a committed fixture. What lives here is everything that is about
//! the *machine* rather than the shape: chunk-boundary invariance, the hostile arms, the bounds,
//! and the exact offsets 2.8 will anchor on.
//!
//! Every fixture below states which emitter's shape it reproduces. Nothing here was captured from
//! a live shell — these are synthesised from the sequence definitions in the module docs — and the
//! one capture that *is* live is the PowerShell spike, `daemon/spikes/osc133-powershell.md`.

use super::*;

// -------------------------------------------------------------------------------------------
// Fixture construction
// -------------------------------------------------------------------------------------------

/// Terminator choice, because both are live in the wild and a fixture that fixes one tests half
/// the machine: the Windows Terminal PowerShell profile emits BEL, its `bash` and `cmd` recipes
/// emit `ESC \`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Term {
    St,
    Bel,
}

struct Fx {
    bytes: Vec<u8>,
    term: Term,
}

impl Fx {
    fn new(term: Term) -> Self {
        Fx {
            bytes: Vec::new(),
            term,
        }
    }

    fn at(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// Ordinary output.
    fn text(&mut self, s: &str) -> &mut Self {
        self.bytes.extend_from_slice(s.as_bytes());
        self
    }

    /// `OSC <payload> <terminator>`.
    fn osc(&mut self, payload: &str) -> &mut Self {
        self.bytes.extend_from_slice(b"\x1b]");
        self.bytes.extend_from_slice(payload.as_bytes());
        match self.term {
            Term::St => self.bytes.extend_from_slice(b"\x1b\\"),
            Term::Bel => self.bytes.push(0x07),
        }
        self
    }

    fn mark(&mut self, kind: &str) -> &mut Self {
        self.osc(&format!("133;{kind}"))
    }
}

/// The whole scanner's observable output, so tests can compare two feedings for equality rather
/// than spot-checking fields and missing a difference in the part they did not check.
type Observed = (Vec<CommandEnvelope>, Vec<Anomaly>, Osc133Stats);

fn scan_chunks(chunks: &[&[u8]]) -> Observed {
    let mut s = Osc133Scanner::new();
    for c in chunks {
        s.feed(c);
    }
    s.finish();
    let envelopes = s.drain_envelopes();
    let anomalies = s.drain_anomalies();
    (envelopes, anomalies, s.stats())
}

fn scan(bytes: &[u8]) -> Observed {
    scan_chunks(&[bytes])
}

/// The Windows Terminal `bash` recipe's shape, `n` commands long, `ESC \` terminators.
///
/// Source: the tutorial's `.bash_profile` script — `PS1` is
/// `\[\e]133;D;$?\e\\\]\[\e]133;A\e\\\]<prompt>\[\e]133;B\e\\\]` and `PS0` is `\[\e]133;C\e\\\]`.
/// Two consequences the fixture reproduces and which are easy to get wrong when synthesising by
/// hand: **`D` for command N is emitted at the top of prompt N+1, not after command N's output**,
/// and **the very first prompt therefore emits a `D` for a command that never ran**.
fn bash_session(commands: &[(&str, &str, i32)]) -> Vec<u8> {
    let mut fx = Fx::new(Term::St);
    for (i, (cmd, out, exit)) in commands.iter().enumerate() {
        if i == 0 {
            fx.mark("D;0");
        } else {
            fx.mark(&format!("D;{}", commands[i - 1].2));
        }
        fx.mark("A").text("user@host:~$ ").mark("B");
        fx.text(cmd).text("\r\n").mark("C");
        fx.text(out);
        let _ = exit;
    }
    // The prompt that reports the last command's status and then waits for input.
    let last = commands.last().map_or(0, |c| c.2);
    fx.mark(&format!("D;{last}"))
        .mark("A")
        .text("user@host:~$ ")
        .mark("B");
    fx.bytes
}

// -------------------------------------------------------------------------------------------
// The offsets 2.8 anchors on
// -------------------------------------------------------------------------------------------

#[test]
fn spans_are_the_content_between_the_marks_and_exclude_the_marks_themselves() {
    // Hand-built so every boundary is a number written down here, not one read back off the
    // scanner. If the scanner ever includes an escape sequence in a span, 2.8's diff-since-mark
    // replays markup into the grid and the diff is wrong by the length of the sequence.
    let mut fx = Fx::new(Term::St);
    fx.mark("A");
    let prompt_start = fx.at();
    fx.text("$ ");
    let prompt_end = fx.at();
    fx.mark("B");
    let command_start = fx.at();
    fx.text("echo hi\r\n");
    let command_end = fx.at();
    fx.mark("C");
    let output_start = fx.at();
    fx.text("hi\r\n");
    let output_end = fx.at();
    fx.mark("D;0");

    let (envelopes, anomalies, stats) = scan(&fx.bytes);
    assert_eq!(anomalies, vec![], "clean stream");
    assert_eq!(envelopes.len(), 1);
    let e = &envelopes[0];
    assert_eq!(e.id, 1);
    assert_eq!(e.prompt, Some(Span::new(prompt_start, prompt_end)));
    assert_eq!(e.command, Some(Span::new(command_start, command_end)));
    assert_eq!(e.output, Some(Span::new(output_start, output_end)));
    assert_eq!(e.exit, ExitStatus::Code(0));
    assert_eq!(e.outcome, Outcome::Finished);
    assert_eq!(e.prompt.unwrap().len(), 2, "`$ `");
    assert_eq!(e.command.unwrap().len(), 9, "`echo hi\\r\\n`");
    assert_eq!(e.output.unwrap().len(), 4, "`hi\\r\\n`");
    // A read zero, not an absent complaint.
    assert_eq!(stats.anomalies, 0);
    assert_eq!(stats.marks, 4);
    assert_eq!(stats.bytes, fx.bytes.len() as u64);
}

#[test]
fn the_spans_slice_the_original_stream_back_into_prompt_command_and_output() {
    // The property the offsets exist for, stated as a slice rather than as arithmetic.
    let bytes = bash_session(&[("ls -la", "total 0\r\n", 0)]);
    let (envelopes, _, _) = scan(&bytes);
    let e = &envelopes[0];
    let slice =
        |s: Span| String::from_utf8(bytes[s.start as usize..s.end as usize].to_vec()).unwrap();
    assert_eq!(slice(e.prompt.unwrap()), "user@host:~$ ");
    assert_eq!(slice(e.command.unwrap()), "ls -la\r\n");
    assert_eq!(slice(e.output.unwrap()), "total 0\r\n");
}

// -------------------------------------------------------------------------------------------
// Chunk-boundary invariance
// -------------------------------------------------------------------------------------------

#[test]
fn a_sequence_split_at_any_offset_scans_identically_to_one_that_arrived_whole() {
    // The acceptance-grade version of the 2.4 carry-buffer test. `bash_session` is used because
    // it contains every mark, both a multi-byte `ESC \` terminator and a payload with a `;`, so
    // every state in the machine is entered and every one of them is split.
    for term in [Term::St, Term::Bel] {
        let bytes = {
            let mut fx = Fx::new(term);
            fx.mark("D;0")
                .mark("A")
                .text("$ ")
                .mark("B")
                .text("true\r\n")
                .mark("C")
                .text("out\r\n")
                .mark("D;7")
                .mark("A")
                .text("$ ")
                .mark("B");
            fx.bytes
        };
        let whole = scan(&bytes);
        for split in 0..=bytes.len() {
            let got = scan_chunks(&[&bytes[..split], &bytes[split..]]);
            assert_eq!(
                got,
                whole,
                "split at {split} of {} differs (terminator {})",
                bytes.len(),
                if term == Term::St { "ESC\\" } else { "BEL" }
            );
        }
    }
}

#[test]
fn a_sequence_split_at_every_pair_of_offsets_scans_identically() {
    // Two-way splits cannot produce a chunk that both begins and ends inside one escape sequence.
    // Three-way splits can, and that is the case a carry buffer sized for the previous chunk gets
    // wrong. Kept short so the O(n^2) sweep stays cheap.
    let bytes = {
        let mut fx = Fx::new(Term::St);
        fx.mark("A")
            .text("$")
            .mark("B")
            .text("x")
            .mark("C")
            .mark("D;0");
        fx.bytes
    };
    let whole = scan(&bytes);
    for i in 0..=bytes.len() {
        for j in i..=bytes.len() {
            let got = scan_chunks(&[&bytes[..i], &bytes[i..j], &bytes[j..]]);
            assert_eq!(got, whole, "split at {i}/{j} of {}", bytes.len());
        }
    }
}

#[test]
fn one_byte_at_a_time_scans_identically() {
    let bytes = bash_session(&[("a", "1\r\n", 0), ("b", "2\r\n", 2)]);
    let whole = scan(&bytes);
    let chunks: Vec<&[u8]> = bytes.iter().map(std::slice::from_ref).collect();
    assert_eq!(scan_chunks(&chunks), whole);
}

#[test]
fn both_terminators_produce_the_same_envelope() {
    let st = {
        let mut fx = Fx::new(Term::St);
        fx.mark("A")
            .text("$ ")
            .mark("B")
            .text("c\r\n")
            .mark("C")
            .text("o")
            .mark("D;0");
        fx.bytes
    };
    let bel = {
        let mut fx = Fx::new(Term::Bel);
        fx.mark("A")
            .text("$ ")
            .mark("B")
            .text("c\r\n")
            .mark("C")
            .text("o")
            .mark("D;0");
        fx.bytes
    };
    let (a, _, _) = scan(&st);
    let (b, _, _) = scan(&bel);
    // Offsets differ (BEL is one byte, ESC\ is two), so compare the shape and the content.
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_eq!(a[0].exit, b[0].exit);
    assert_eq!(a[0].outcome, b[0].outcome);
    assert_eq!(a[0].prompt.unwrap().len(), b[0].prompt.unwrap().len());
    assert_eq!(a[0].command.unwrap().len(), b[0].command.unwrap().len());
    assert_eq!(a[0].output.unwrap().len(), b[0].output.unwrap().len());
    assert_ne!(a[0].prompt.unwrap().start, b[0].prompt.unwrap().start);
}

// -------------------------------------------------------------------------------------------
// Exit codes
// -------------------------------------------------------------------------------------------

#[test]
fn the_four_exit_status_shapes_are_distinguished() {
    let cases: [(&str, ExitStatus); 5] = [
        ("D;0", ExitStatus::Code(0)),
        ("D;130", ExitStatus::Code(130)),
        // The Windows Terminal PowerShell profile's PowerShell-level-error code.
        ("D;-1", ExitStatus::Code(-1)),
        // FinalTerm's abort form; the same profile emits it for Enter on an empty line.
        ("D", ExitStatus::NotReported),
        ("D;oops", ExitStatus::Unparsable("oops".into())),
    ];
    for (payload, want) in cases {
        let mut fx = Fx::new(Term::St);
        fx.mark("A").mark("B").mark("C").mark(payload);
        let (envelopes, _, _) = scan(&fx.bytes);
        assert_eq!(envelopes.len(), 1, "{payload}");
        assert_eq!(envelopes[0].exit, want, "{payload}");
    }
}

#[test]
fn an_empty_exit_field_is_unparsable_and_not_silently_the_abort_form() {
    // `D;` and `D` are different bytes and must not collapse to the same reading: one is a shell
    // that reported nothing, the other is a shell whose substitution produced an empty string.
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("B").mark("C").mark("D;");
    let (envelopes, _, _) = scan(&fx.bytes);
    assert_eq!(envelopes[0].exit, ExitStatus::Unparsable(String::new()));
    assert_eq!(envelopes[0].exit.succeeded(), None);
}

#[test]
fn succeeded_never_guesses() {
    assert_eq!(ExitStatus::Code(0).succeeded(), Some(true));
    assert_eq!(ExitStatus::Code(1).succeeded(), Some(false));
    assert_eq!(ExitStatus::NotReported.succeeded(), None);
    assert_eq!(ExitStatus::Unknown.succeeded(), None);
    assert_eq!(ExitStatus::Unparsable("x".into()).succeeded(), None);
}

// -------------------------------------------------------------------------------------------
// Hostile and malformed arms
// -------------------------------------------------------------------------------------------

#[test]
fn an_unterminated_osc_is_reported_and_the_next_sequence_still_parses() {
    // `ESC ] 133;A` then an `ESC [` — a CSI, i.e. ordinary output that happened to follow a shell
    // integration bug. ECMA-48 says the ESC cancels the string.
    let mut bytes = b"\x1b]133;A".to_vec();
    bytes.extend_from_slice(b"\x1b[2J");
    let mut fx = Fx::new(Term::St);
    fx.mark("A")
        .text("$ ")
        .mark("B")
        .text("c\r\n")
        .mark("C")
        .text("o")
        .mark("D;0");
    bytes.extend_from_slice(&fx.bytes);

    let (envelopes, anomalies, stats) = scan(&bytes);
    assert!(
        // `\x1b]133;A` is bytes 0..=6; the cancelling `[` — the byte that proves the `ESC` at 7
        // was not `ESC \` — is at 8, and that is where the problem is *recognised*.
        matches!(
            anomalies.first(),
            Some(Anomaly::UnterminatedOsc { bytes: 5, at: 8 })
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes.len(), 1, "the following command still lands");
    assert_eq!(envelopes[0].exit, ExitStatus::Code(0));
    assert_eq!(stats.anomalies, 1);
}

#[test]
fn an_osc_still_open_when_the_stream_ends_is_reported_rather_than_forgotten() {
    let (_, anomalies, _) = scan(b"output\x1b]133;D;0");
    assert!(
        matches!(anomalies.as_slice(), [Anomaly::UnterminatedOsc { .. }]),
        "{anomalies:?}"
    );
}

#[test]
fn can_and_sub_cancel_an_osc_the_way_escape_does() {
    for cancel in [0x18u8, 0x1a] {
        let mut bytes = b"\x1b]133;A".to_vec();
        bytes.push(cancel);
        bytes.extend_from_slice(b"\x1b]133;A\x1b\\\x1b]133;B\x1b\\");
        let (_, anomalies, stats) = scan(&bytes);
        assert!(
            matches!(anomalies.as_slice(), [Anomaly::UnterminatedOsc { .. }]),
            "cancel {cancel:#x}: {anomalies:?}"
        );
        assert_eq!(stats.marks, 2, "cancel {cancel:#x}: A and B, not three");
    }
}

#[test]
fn output_interleaved_between_every_mark_does_not_disturb_the_envelope() {
    // The realistic hostile case is not garbage, it is *plausible* traffic: a program printing
    // escape sequences and OSC strings of its own between the shell's marks.
    let mut fx = Fx::new(Term::St);
    fx.osc("0;a title")
        .mark("A")
        .text("\x1b[32m$\x1b[0m ")
        .osc("9;9;\"C:\\\\Users\\\\x\"")
        .mark("B")
        .text("git status\r\n")
        .mark("C")
        .osc("8;;https://example.invalid")
        .text("on branch main\r\n")
        .osc("8;;")
        .mark("D;0");
    let (envelopes, anomalies, stats) = scan(&fx.bytes);
    assert_eq!(anomalies, vec![], "foreign OSC strings are not anomalies");
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].exit, ExitStatus::Code(0));
    assert_eq!(stats.osc_strings, 8, "four 133 marks and four foreign");
    assert_eq!(stats.marks, 4);
}

#[test]
fn a_d_with_no_open_envelope_is_an_orphan_and_produces_no_envelope() {
    // `cmd`'s `PROMPT` leads with `$e]133;D$e\` unconditionally, so this happens once per session.
    let mut fx = Fx::new(Term::St);
    fx.mark("D;0").mark("A").text("$ ").mark("B");
    let (envelopes, anomalies, stats) = scan(&fx.bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::OrphanMark { kind: 'D', .. }]
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes.len(), 1, "only the open-at-end prompt");
    assert_eq!(envelopes[0].outcome, Outcome::OpenAtEnd(Phase::Editing));
    assert_eq!(stats.envelopes_finished, 0);
}

#[test]
fn a_d_that_closes_an_envelope_which_never_executed_says_so_and_still_emits_it() {
    // Enter on an empty command line under the documented PowerShell profile: `A`, `B`, then the
    // next prompt's bare `D`. Nothing ran, but the envelope must not vanish.
    let mut fx = Fx::new(Term::St);
    fx.mark("A").text("$ ").mark("B").mark("D");
    let (envelopes, anomalies, _) = scan(&fx.bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::FinishWithoutExecute { id: 1, .. }]
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].outcome, Outcome::Finished);
    assert_eq!(envelopes[0].output, None, "no C, so no output span");
    assert_eq!(envelopes[0].exit, ExitStatus::NotReported);
}

#[test]
fn a_nested_a_abandons_the_open_envelope_with_a_reason_naming_the_phase_it_died_in() {
    let cases: [(&[&str], AbandonReason, Phase); 3] = [
        (&["A"], AbandonReason::PromptRedrawn, Phase::AtPrompt),
        (&["A", "B"], AbandonReason::CommandDiscarded, Phase::Editing),
        (
            &["A", "B", "C"],
            AbandonReason::FinishMissing,
            Phase::Executing,
        ),
    ];
    for (marks, reason, phase) in cases {
        let mut fx = Fx::new(Term::St);
        for m in marks {
            fx.mark(m);
        }
        fx.text("interrupted").mark("A").text("$ ").mark("B");
        let (envelopes, anomalies, stats) = scan(&fx.bytes);
        assert!(
            matches!(
                anomalies.as_slice(),
                [Anomaly::NestedPromptStart { id: 1, phase: p, .. }] if *p == phase
            ),
            "{marks:?}: {anomalies:?}"
        );
        assert_eq!(envelopes.len(), 2, "{marks:?}");
        assert_eq!(
            envelopes[0].outcome,
            Outcome::Abandoned(reason),
            "{marks:?}"
        );
        assert_eq!(envelopes[0].exit, ExitStatus::Unknown, "{marks:?}");
        assert_eq!(stats.envelopes_finished, 0, "{marks:?}");
        assert_eq!(stats.envelopes_incomplete, 2, "{marks:?}");
    }
}

#[test]
fn an_abandoned_executing_envelope_keeps_the_output_it_did_produce() {
    // Ctrl-C during a build: the output up to the interrupt is exactly what a consumer wants to
    // show, so the span is closed at the interrupting mark rather than discarded.
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("B").text("make\r\n").mark("C");
    let out_start = fx.at();
    fx.text("compiling...\r\n");
    let out_end = fx.at();
    fx.mark("A");
    let (envelopes, _, _) = scan(&fx.bytes);
    assert_eq!(envelopes[0].output, Some(Span::new(out_start, out_end)));
    assert_eq!(
        envelopes[0].outcome,
        Outcome::Abandoned(AbandonReason::FinishMissing)
    );
}

#[test]
fn a_b_or_c_arriving_in_a_phase_that_cannot_accept_it_is_reported_and_not_applied() {
    // `C` while already executing: applying it would move the output span past output already
    // captured, i.e. silently lose the first part of the command's output.
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("B").mark("C");
    let out_start = fx.at();
    fx.text("first").mark("C").text("second").mark("D;0");
    let (envelopes, anomalies, _) = scan(&fx.bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::OutOfOrderMark {
                kind: 'C',
                phase: Phase::Executing,
                ..
            }]
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes[0].output.unwrap().start, out_start);
    let slice = &fx.bytes
        [envelopes[0].output.unwrap().start as usize..envelopes[0].output.unwrap().end as usize];
    assert!(
        String::from_utf8_lossy(slice).contains("first"),
        "the first half of the output survived"
    );
}

#[test]
fn a_b_without_an_a_still_captures_the_command() {
    let mut fx = Fx::new(Term::St);
    fx.mark("B")
        .text("cmd\r\n")
        .mark("C")
        .text("out")
        .mark("D;0");
    let (envelopes, anomalies, _) = scan(&fx.bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::OrphanMark { kind: 'B', .. }]
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].prompt, None);
    assert!(envelopes[0].command.is_some());
    assert_eq!(envelopes[0].exit, ExitStatus::Code(0));
}

#[test]
fn a_c_directly_after_an_a_closes_the_prompt_and_leaves_the_command_unmarked() {
    let mut fx = Fx::new(Term::St);
    fx.mark("A").text("$ ").mark("C").text("out").mark("D;0");
    let (envelopes, anomalies, _) = scan(&fx.bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::OutOfOrderMark {
                kind: 'C',
                phase: Phase::AtPrompt,
                ..
            }]
        ),
        "{anomalies:?}"
    );
    assert_eq!(envelopes[0].prompt.unwrap().len(), 2);
    assert_eq!(envelopes[0].command, None);
    assert!(envelopes[0].output.is_some());
}

#[test]
fn a_secondary_prompt_continues_the_command_instead_of_starting_a_new_one() {
    // kitty's `OSC 133;A;k=s`. A multi-line command must be one envelope; treating the
    // continuation prompt as a new `A` would abandon the command the user is still typing.
    let mut fx = Fx::new(Term::St);
    fx.mark("A")
        .text("$ ")
        .mark("B")
        .text("for i in 1 2; do\r\n");
    fx.mark("A;k=s").text("> ").text("echo $i\r\n");
    fx.mark("A;k=s").text("> ").text("done\r\n");
    fx.mark("C").text("1\r\n2\r\n").mark("D;0");
    let (envelopes, anomalies, _) = scan(&fx.bytes);
    assert_eq!(anomalies, vec![], "a continuation prompt is not an anomaly");
    assert_eq!(envelopes.len(), 1, "one command, not three");
    assert_eq!(envelopes[0].continuation_prompts, 2);
    let c = envelopes[0].command.unwrap();
    let text = String::from_utf8_lossy(&fx.bytes[c.start as usize..c.end as usize]);
    assert!(text.contains("for i in 1 2"), "{text:?}");
    assert!(text.contains("done"), "{text:?}");
}

#[test]
fn an_unknown_133_kind_is_reported_and_changes_nothing() {
    // iTerm2 defines `OSC 133;P` and `OSC 133;L`; more may be defined later.
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("P;k=i").mark("B").mark("C").mark("D;0");
    let (envelopes, anomalies, stats) = scan(&fx.bytes);
    assert!(
        matches!(anomalies.as_slice(), [Anomaly::UnknownKind { kind, .. }] if kind == "P"),
        "{anomalies:?}"
    );
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].outcome, Outcome::Finished);
    assert_eq!(stats.marks, 5, "the unknown kind is still a mark");
}

#[test]
fn a_133_payload_with_no_kind_is_malformed() {
    for payload in ["133", "133;"] {
        let mut fx = Fx::new(Term::St);
        fx.osc(payload);
        let (_, anomalies, _) = scan(&fx.bytes);
        assert!(
            matches!(anomalies.as_slice(), [Anomaly::MalformedPayload { .. }]),
            "{payload}: {anomalies:?}"
        );
    }
}

#[test]
fn a_c1_osc_introducer_is_text_not_a_mark() {
    // 0x9d is the C1 OSC byte *and* an ordinary UTF-8 continuation byte. Recognising it would
    // make the scanner swallow output starting inside a non-Latin word. "日本" is E6 97 A5 E6 9C
    // AC — no 0x9d — so the test supplies one explicitly alongside real text.
    let mut bytes = "こんにちは".as_bytes().to_vec();
    bytes.push(0x9d);
    bytes.extend_from_slice(b"133;A\x07");
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("B").mark("C").mark("D;0");
    bytes.extend_from_slice(&fx.bytes);
    let (envelopes, anomalies, stats) = scan(&bytes);
    assert_eq!(anomalies, vec![]);
    assert_eq!(stats.marks, 4, "the C1 form contributed nothing");
    assert_eq!(envelopes.len(), 1);
}

// -------------------------------------------------------------------------------------------
// Bounds
// -------------------------------------------------------------------------------------------

#[test]
fn an_oversized_osc_is_bounded_reported_and_does_not_break_the_next_sequence() {
    let mut bytes = b"\x1b]133;C;cmdline=".to_vec();
    bytes.extend(std::iter::repeat_n(b'x', MAX_OSC_PAYLOAD * 3));
    bytes.extend_from_slice(b"\x1b\\");
    let mut fx = Fx::new(Term::St);
    fx.mark("A").mark("B").mark("C").mark("D;0");
    bytes.extend_from_slice(&fx.bytes);

    let (envelopes, anomalies, stats) = scan(&bytes);
    assert!(
        matches!(
            anomalies.as_slice(),
            [Anomaly::OversizedOsc {
                limit: MAX_OSC_PAYLOAD,
                ..
            }]
        ),
        "{anomalies:?}"
    );
    // The oversized string was NOT parsed as a `C` — a truncated payload that happened to parse
    // would be worse than one that did not.
    assert_eq!(stats.marks, 4);
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].outcome, Outcome::Finished);
}

#[test]
fn an_unterminated_osc_cannot_grow_without_bound() {
    // A child that emits `ESC ]` and then never terminates it. Fed in chunks so the growth would
    // be across calls if it happened at all.
    let mut s = Osc133Scanner::new();
    s.feed(b"\x1b]");
    for _ in 0..64 {
        s.feed(&vec![b'a'; 4096]);
    }
    assert!(
        s.stats().anomalies >= 1,
        "the overflow was reported: {:?}",
        s.stats()
    );
    assert_eq!(s.stats().bytes, 2 + 64 * 4096);
    // The internal buffer is what is bounded; `buf` is private, so assert the observable proxy:
    // exactly one overflow report, then discard, rather than one per byte.
    assert_eq!(s.stats().anomalies, 1, "{:?}", s.anomalies());
}

#[test]
fn the_envelope_queue_drops_the_oldest_and_counts_it() {
    let mut s = Osc133Scanner::new();
    let one = {
        let mut fx = Fx::new(Term::St);
        fx.mark("A").mark("B").mark("C").mark("D;0");
        fx.bytes
    };
    for _ in 0..(MAX_RETAINED_ENVELOPES + 5) {
        s.feed(&one);
    }
    assert_eq!(s.envelopes().len(), MAX_RETAINED_ENVELOPES);
    assert_eq!(s.stats().dropped_envelopes, 5);
    assert_eq!(
        s.stats().envelopes_finished,
        (MAX_RETAINED_ENVELOPES + 5) as u64,
        "the count is of what happened, not of what was retained"
    );
    // Oldest dropped, newest kept.
    assert_eq!(s.envelopes().front().unwrap().id, 6);
    assert_eq!(
        s.envelopes().back().unwrap().id,
        (MAX_RETAINED_ENVELOPES + 5) as u64
    );
}

#[test]
fn the_anomaly_queue_drops_the_oldest_and_counts_it() {
    let mut s = Osc133Scanner::new();
    for _ in 0..(MAX_RETAINED_ANOMALIES + 3) {
        s.feed(b"\x1b]133;D;0\x1b\\"); // orphan D, over and over
    }
    assert_eq!(s.anomalies().len(), MAX_RETAINED_ANOMALIES);
    assert_eq!(s.stats().dropped_anomalies, 3);
    assert_eq!(s.stats().anomalies, (MAX_RETAINED_ANOMALIES + 3) as u64);
}

#[test]
fn anomaly_text_is_truncated_on_a_character_boundary() {
    let long = "é".repeat(MAX_OSC_PAYLOAD / 4);
    let mut fx = Fx::new(Term::St);
    fx.osc(&format!("133;D;{long}"));
    let mut s = Osc133Scanner::new();
    s.feed(b"\x1b]133;A\x1b\\\x1b]133;B\x1b\\\x1b]133;C\x1b\\");
    s.feed(&fx.bytes);
    let e = &s.envelopes()[0];
    match &e.exit {
        ExitStatus::Unparsable(t) => {
            assert!(t.len() <= MAX_ANOMALY_TEXT, "{}", t.len());
            assert!(t.chars().all(|c| c == 'é'), "boundary preserved");
        }
        other => panic!("{other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// Concluding from an absence
// -------------------------------------------------------------------------------------------

#[test]
fn an_envelope_that_never_closes_is_readable_while_it_is_still_open() {
    let mut s = Osc133Scanner::new();
    assert_eq!(s.open_envelope(), None);
    assert_eq!(s.phase(), None);

    s.feed(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\sleep 100\r\n\x1b]133;C\x1b\\");
    assert_eq!(s.phase(), Some(Phase::Executing));
    let before = s.open_envelope().expect("an envelope is in flight");
    assert_eq!(before.outcome, Outcome::OpenAtEnd(Phase::Executing));
    assert_eq!(before.exit, ExitStatus::Unknown);
    assert_eq!(before.output.unwrap().len(), 0);
    assert!(s.envelopes().is_empty(), "not emitted yet");

    s.feed(b"still going\r\n");
    let after = s.open_envelope().unwrap();
    assert_eq!(after.id, before.id, "same envelope, grown");
    assert_eq!(after.output.unwrap().len(), 13);

    // Reading it does not consume it.
    assert_eq!(s.open_envelope().unwrap(), after);
}

#[test]
fn end_of_stream_emits_the_open_envelope_rather_than_dropping_it() {
    let mut s = Osc133Scanner::new();
    s.feed(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\vim\r\n\x1b]133;C\x1b\\editing");
    assert!(s.envelopes().is_empty());
    s.finish();
    let envelopes = s.drain_envelopes();
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].outcome, Outcome::OpenAtEnd(Phase::Executing));
    assert_eq!(envelopes[0].exit, ExitStatus::Unknown);
    assert!(!envelopes[0].outcome.is_complete());
    assert_eq!(s.stats().envelopes_incomplete, 1);
    assert_eq!(s.stats().envelopes_finished, 0);
    // Idempotent.
    s.finish();
    assert!(s.drain_envelopes().is_empty());
}

#[test]
fn a_shell_with_no_integration_is_distinguishable_from_a_scanner_that_never_ran() {
    // The reading that makes every other zero mean something. Both of these have zero envelopes
    // and zero anomalies; only `bytes` and `osc_strings` tell them apart.
    let never_ran = Osc133Scanner::new().stats();
    assert_eq!(never_ran.bytes, 0);

    let mut s = Osc133Scanner::new();
    s.feed(b"$ echo hi\r\nhi\r\n$ \x1b]0;bash\x07");
    s.finish();
    let no_integration = s.stats();
    assert_eq!(no_integration.envelopes_finished, 0);
    assert_eq!(no_integration.anomalies, 0);
    assert_eq!(no_integration.marks, 0);
    assert_eq!(
        no_integration.osc_strings, 1,
        "the title, and nothing of ours"
    );
    assert!(no_integration.bytes > 0, "the instrument ran");
    assert_ne!(never_ran, no_integration);
}

// -------------------------------------------------------------------------------------------
// The event seam
// -------------------------------------------------------------------------------------------

#[test]
fn a_resize_marks_the_envelope_it_interrupts_and_does_not_move_the_offsets() {
    use protocol::daemon_msg::TermSize;
    let mut s = Osc133Scanner::new();
    s.apply(&PtyEvent::Output(
        b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\c\r\n\x1b]133;C\x1b\\"[..].into(),
    ));
    let before = s.position();
    s.apply(&PtyEvent::Resized {
        epoch: 1,
        size: TermSize::new(30, 120),
    });
    assert_eq!(s.position(), before, "a resize carries no payload bytes");
    s.apply(&PtyEvent::Output(b"out\x1b]133;D;0\x1b\\"[..].into()));
    let envelopes = s.drain_envelopes();
    assert_eq!(envelopes.len(), 1);
    assert!(
        envelopes[0].spans_resize,
        "the output span contains a ConPTY viewport repaint (spike 2.2 §5)"
    );
    assert_eq!(s.stats().resizes, 1);

    // The next envelope is clean again.
    s.apply(&PtyEvent::Output(
        b"\x1b]133;A\x1b\\\x1b]133;B\x1b\\\x1b]133;C\x1b\\\x1b]133;D;0\x1b\\"[..].into(),
    ));
    let envelopes = s.drain_envelopes();
    assert!(!envelopes[0].spans_resize);
}

#[test]
fn apply_and_feed_agree_on_the_same_bytes() {
    let bytes = bash_session(&[("a", "1\r\n", 0), ("b", "2\r\n", 5)]);
    let (via_feed, _, fs) = scan(&bytes);
    let mut s = Osc133Scanner::new();
    s.apply(&PtyEvent::Output(bytes[..].into()));
    s.finish();
    let via_apply = s.drain_envelopes();
    assert_eq!(via_apply, via_feed);
    assert_eq!(s.stats().bytes, fs.bytes);
}
