//! OSC 133 command anchors — task 2.7.
//!
//! Where a command started, where its output started, where it ended, and what it exited with.
//! The shell tells us, if it has been asked to; this module is the part that listens.
//!
//! # Why this reads raw bytes and not the grid
//!
//! Every other 2.5 consumer reads [`crate::vt_grid`]. This one deliberately does not, and the
//! reason is reversibility: `alacritty_terminal` was chosen by a bake-off
//! (`daemon/spikes/vt-grid-bakeoff.md`) and the roadmap keeps that choice replaceable. An OSC 133
//! scanner built on the VT crate's OSC dispatch would bind the *command model* — the thing 2.8,
//! 2.10 and the UI all anchor on — to a swappable dependency. Built on the byte stream, it binds
//! to `PtyEvent::Output`, which is frozen.
//!
//! It costs a second pass over the bytes and a second escape-sequence state machine. Both are
//! small: the machine below is six states and no allocation on the common path, and the grid is
//! doing far more work per byte than this is.
//!
//! # The contract 2.8 anchors on
//!
//! A [`CommandEnvelope`]'s spans are **absolute byte offsets into the concatenation of every
//! `PtyEvent::Output` payload, in stream order** — the same byte sequence, in the same order,
//! that [`crate::vt_grid::GridCore::feed`] consumes. That is what makes an offset a legal cut
//! point for `diff-since-mark`: a consumer can drive a second `GridCore` with everything up to
//! `envelope.output.start`, snapshot it, feed the rest, and diff the two snapshots. Offsets are
//! not grid coordinates and cannot be turned into grid coordinates without replaying; that is
//! 2.8's job and this type is shaped so it is possible rather than pretending it is free.
//!
//! Spans are **half-open and exclude the escape sequences themselves**. `prompt` runs from the
//! byte after `A`'s terminator to the byte before `B`'s introducer. A consumer replaying a span
//! gets the prompt the user saw, not the markup that delimited it.
//!
//! `PtyEvent::Resized` does not advance the offset — it carries no payload bytes — but it is
//! recorded on the envelope it interrupts ([`CommandEnvelope::spans_resize`]). Under the OS
//! console host a resize makes ConPTY re-emit the whole viewport (spike 2.2 §5), so an envelope
//! that spans one describes bytes that were partly a repaint of bytes it already covers. 2.8 must
//! not treat such an envelope's output span as a clean capture of what the program printed.
//!
//! # What the shells actually emit
//!
//! Sequences, from the Windows Terminal shell-integration tutorial (`ms.date` 2023-05-23,
//! documented "as of Terminal v1.18", marks stable since v1.21) and the FinalTerm/iTerm2
//! definitions it names:
//!
//! | Sequence | FinalTerm name | Meaning |
//! |---|---|---|
//! | `OSC 133 ; A ST` | `FTCS_PROMPT` | start of a prompt |
//! | `OSC 133 ; B ST` | `FTCS_COMMAND_START` | end of the prompt / start of the command line |
//! | `OSC 133 ; C ST` | `FTCS_COMMAND_EXECUTED` | end of the command line / start of its output |
//! | `OSC 133 ; D [; exit] ST` | `FTCS_COMMAND_FINISHED` | end of the command |
//!
//! `OSC` is `ESC ]`; `ST` is `ESC \` **or** `BEL`. Both terminators are live in the wild and this
//! scanner accepts either: the tutorial's PowerShell profile emits BEL (`` `e]133;A$([char]07) ``)
//! while its `bash` and `cmd` recipes emit `ESC \`. A fixture that only exercised one would miss
//! half of the machine.
//!
//! Three real-emitter details that shape the state machine, all of which would otherwise read as
//! corruption:
//!
//! - **Extra `;key=value` parameters are normal.** kitty's shell integration emits
//!   `OSC 133;A;k=s` for a *secondary* (continuation) prompt and `OSC 133;C;cmdline=…`. Unknown
//!   parameters are ignored; `k=s` is understood, because a continuation prompt inside a
//!   multi-line command must not be mistaken for a new command
//!   ([`CommandEnvelope::continuation_prompts`]).
//! - **A bare `OSC 133;D` with no exit code is legal** — FinalTerm's abort form. The tutorial's
//!   PowerShell profile emits exactly that when the user pressed Enter on an empty line, and
//!   emits `D;-1` for a PowerShell-level error, so the code is signed and "absent" is a distinct
//!   state from "zero" ([`ExitStatus`]).
//! - **A leading orphan `D` is expected under `cmd`.** Its `PROMPT` string starts with
//!   `$e]133;D$e\` unconditionally, so the first prompt of every `cmd` session reports the end of
//!   a command that never began. That is an [`Anomaly::OrphanMark`], not a defect.
//!
//! # Nothing here concludes from an absence
//!
//! An envelope that never sees its `D` is not dropped and is not quietly held forever. It is
//! readable at any time through [`Osc133Scanner::open_envelope`], it is emitted with an explicit
//! [`Outcome::Abandoned`] the moment a new prompt supersedes it, and [`Osc133Scanner::finish`]
//! emits it with [`Outcome::OpenAtEnd`] when the stream ends. **A command whose completion was
//! never reported is a state, not a silence** — the same discipline [`crate::vt_grid::GridHealth`]
//! applies to a lagged grid.
//!
//! Every degradation is counted as well as reported. [`Osc133Stats`] exists so a caller can
//! assert a *read zero* on the healthy path rather than asserting that no complaint arrived; an
//! empty anomaly queue and a scanner that was never fed look identical, and `stats().bytes` is
//! what distinguishes them.

use std::collections::VecDeque;

use crate::spawn::pty::PtyEvent;

// -------------------------------------------------------------------------------------------
// Bounds
// -------------------------------------------------------------------------------------------

/// Largest OSC payload this scanner will buffer before giving up on the string.
///
/// A hostile or broken child can emit `ESC ]` and then never terminate it; without a cap the
/// buffer is the whole rest of the session. 4 KiB is chosen above the largest payload a real
/// emitter is known to produce — kitty's `OSC 133;C;cmdline=<the whole command line>` and Windows
/// Terminal's `OSC 9;9;"<cwd>"` are the two that scale with user data, and both are bounded by
/// path and command-line limits well under this. Overflow is reported
/// ([`Anomaly::OversizedOsc`]), not silently truncated into a payload that would then *parse*.
pub const MAX_OSC_PAYLOAD: usize = 4096;

/// Longest text kept verbatim in an [`Anomaly`] or an [`ExitStatus::Unparsable`].
///
/// The queues are bounded in count; this bounds them in size as well, so a child that emits
/// thousands of 4 KiB malformed payloads cannot turn the diagnostics into the leak.
pub const MAX_ANOMALY_TEXT: usize = 96;

/// Closed envelopes retained before the oldest is dropped.
///
/// Dropping is counted ([`Osc133Stats::dropped_envelopes`]) because a consumer that polls slowly
/// must be able to tell "no commands ran" from "your history scrolled away".
pub const MAX_RETAINED_ENVELOPES: usize = 256;

/// Anomalies retained before the oldest is dropped. Counted the same way.
pub const MAX_RETAINED_ANOMALIES: usize = 256;

// -------------------------------------------------------------------------------------------
// Spans and envelopes
// -------------------------------------------------------------------------------------------

/// A half-open `[start, end)` range of absolute output-stream byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

impl Span {
    fn new(start: u64, end: u64) -> Self {
        // A mark can only ever close a span at or after the offset that opened it, but the
        // saturation is here rather than a debug assert because the arithmetic is driven by a
        // hostile byte stream and an inverted span would be a silently wrong answer downstream.
        Span {
            start,
            end: end.max(start),
        }
    }

    pub fn len(&self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

/// What a command's `D` mark reported.
///
/// Four variants and not `Option<i32>` because the three "no number" cases mean different things
/// and a consumer deciding whether to show a failure badge needs to tell them apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitStatus {
    /// No `D` mark reached this envelope at all. The command's fate is genuinely unknown.
    Unknown,
    /// `OSC 133;D` with no code field — FinalTerm's abort form, emitted by the Windows Terminal
    /// PowerShell profile when Enter was pressed on an empty command line.
    NotReported,
    /// `OSC 133;D;<n>`. Signed: the documented PowerShell integration emits `-1` for a
    /// PowerShell-level error as distinct from a child process's exit code.
    Code(i32),
    /// `OSC 133;D;<something that is not an integer>`. Kept verbatim (truncated to
    /// [`MAX_ANOMALY_TEXT`]) rather than coerced to a number or to "unknown".
    Unparsable(String),
}

impl ExitStatus {
    /// `Some(true)` for a reported success, `Some(false)` for a reported failure, `None` when
    /// nothing usable was reported. Never guesses.
    pub fn succeeded(&self) -> Option<bool> {
        match self {
            ExitStatus::Code(c) => Some(*c == 0),
            _ => None,
        }
    }
}

/// How far through a command an envelope has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// After `A`: the prompt is being drawn.
    AtPrompt,
    /// After `B`: the user is editing a command line. Nothing is running.
    Editing,
    /// After `C`: the command is running and its output is arriving.
    Executing,
}

/// Why an envelope was closed without a `D`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbandonReason {
    /// A new prompt began while the previous one was still drawing. The shell redrew its prompt;
    /// nothing ran.
    PromptRedrawn,
    /// A new prompt began while a command line was being edited — Ctrl-C at the prompt, most
    /// often. The command was never executed.
    CommandDiscarded,
    /// A new prompt began while a command was **executing** and no `D` ever arrived. The
    /// command's exit status is unknowable from this stream. This is the case the module's
    /// "silence is not completion" rule exists for.
    FinishMissing,
}

/// How an envelope ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Closed by its own `OSC 133;D`. The only outcome that carries a trustworthy exit status.
    Finished,
    /// Superseded by a new prompt before `D` arrived.
    Abandoned(AbandonReason),
    /// Still open when the stream ended or when the caller asked. Carries the phase it was in, so
    /// "the user is sitting at a prompt" is distinguishable from "something is still running".
    OpenAtEnd(Phase),
}

impl Outcome {
    /// Whether this envelope's `exit` can be believed. False for both non-`D` outcomes.
    pub fn is_complete(&self) -> bool {
        matches!(self, Outcome::Finished)
    }
}

/// One command, bounded: where its prompt was, where its command line was, where its output was,
/// and how it ended.
///
/// Every span is optional because every mark is optional in practice — a shell whose `PS1` has
/// `A` and `B` but no `PS0` `C` produces envelopes with no output span, and that is a real
/// configuration, not corruption. `None` means "the mark that would have delimited this never
/// arrived", which is different from an empty span (the mark arrived and delimited nothing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEnvelope {
    /// Monotonic within one scanner, starting at 1. Stable once assigned, so 2.8 can name a mark
    /// by it.
    pub id: u64,
    /// `A`'s terminator → `B`'s introducer.
    pub prompt: Option<Span>,
    /// `B`'s terminator → `C`'s introducer. The command line as the user typed it, as echoed.
    pub command: Option<Span>,
    /// `C`'s terminator → `D`'s introducer. What the command printed.
    pub output: Option<Span>,
    pub exit: ExitStatus,
    pub outcome: Outcome,
    /// Secondary (`A;k=s`) prompts seen inside this envelope — a multi-line command's
    /// continuation lines. Non-zero means `command` spans more than one input line.
    pub continuation_prompts: u32,
    /// A `PtyEvent::Resized` fell inside this envelope. Its output span therefore contains a
    /// ConPTY viewport repaint as well as the program's own output (spike 2.2 §5).
    pub spans_resize: bool,
}

// -------------------------------------------------------------------------------------------
// Anomalies
// -------------------------------------------------------------------------------------------

/// Something the scanner declined to interpret as an ordinary mark, reported rather than absorbed.
///
/// Every variant carries `at`, the absolute offset where it was recognised, so a consumer can
/// locate it in the same coordinate space the envelopes use.
///
/// # Two kinds live in here, and conflating them would misread every Windows session
///
/// Most variants mean *the input is broken*. Two mean *this shell's correct output has a different
/// shape than the fullest one*, and both are emitted by emitters that are working exactly as
/// documented:
///
/// - [`Anomaly::FinishWithoutExecute`] fires on **every command** of a PowerShell session using the
///   profile Microsoft documents, because PowerShell has no `PS0`-equivalent hook and that recipe
///   therefore never emits `C` (measured: `daemon/spikes/osc133-powershell.md`).
/// - [`Anomaly::OrphanMark`] with kind `D` fires **once per session** under `bash` and `cmd`,
///   whose `PS1`/`PROMPT` emit `D` unconditionally including before any command has run.
///
/// A consumer that counted this queue to decide "is this session healthy" would score a perfectly
/// healthy PowerShell session as 100% anomalous. **Match on the variant, not on the count**: the
/// two shapes above are already distinguishable by variant (and, for `OrphanMark`, by `kind`), so
/// no aggregate "health" number is offered here — the scanner reports what it saw and declines to
/// rule on which shells are healthy. They stay in one queue because the alternative — dropping
/// them — is the thing this module exists not to do: a `D` with no `C` still changes what the
/// envelope means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anomaly {
    /// An OSC string was abandoned before any terminator: an `ESC` that was not `ESC \`, a `CAN`,
    /// a `SUB`, or the end of the stream. ECMA-48 lets all three cancel a control string.
    UnterminatedOsc { bytes: usize, at: u64 },
    /// The payload passed [`MAX_OSC_PAYLOAD`]. The rest of the string is discarded up to its
    /// terminator; nothing partial is parsed.
    OversizedOsc { limit: usize, at: u64 },
    /// An `OSC 133` payload whose shape this scanner could not read at all — an empty kind field,
    /// most often `ESC ] 133 ; ST`.
    MalformedPayload { text: String, at: u64 },
    /// A well-formed `OSC 133;<k>` whose kind is not A/B/C/D. iTerm2 defines `P` and `L`; more
    /// letters may be defined later. Reported and ignored, never treated as A/B/C/D.
    UnknownKind { kind: String, at: u64 },
    /// A mark arrived with no envelope open for it to belong to.
    ///
    /// **`kind: 'D'` is expected shape, once per session**, under both `bash` and `cmd`: their
    /// `PS1` / `PROMPT` emit `D` for the previous command unconditionally, so the first prompt
    /// reports the end of a command that never began. Only the Windows Terminal PowerShell snippet
    /// guards it (`$Global:__LastHistoryId -ne -1`). Any other kind is a shell-integration bug.
    OrphanMark { kind: char, at: u64 },
    /// `D` closed an envelope that never saw `C`. The envelope is still emitted, with
    /// `output: None` — the command line was submitted but nothing marked its execution.
    ///
    /// **Expected shape on Windows, not a defect.** The documented PowerShell profile emits
    /// `D`, `A`, `OSC 9;9;<cwd>`, prompt text, `B` — and never `C`, because a `prompt` function
    /// runs *before* the user types and PowerShell has no hook that runs between submission and
    /// execution. Windows Terminal covers this by treating the cursor position at Enter as if a
    /// `C` had arrived (`autoMarkPrompts`), which is a **terminal-side** substitution: no `C` is
    /// ever written to the stream, so a terminal that wants one must synthesise it itself.
    FinishWithoutExecute { id: u64, at: u64 },
    /// `A` arrived while an envelope was still open. The open one is emitted as
    /// [`Outcome::Abandoned`] and a new one starts.
    NestedPromptStart { id: u64, phase: Phase, at: u64 },
    /// `B` or `C` arrived in a phase that cannot accept it. The mark is not applied.
    OutOfOrderMark { kind: char, phase: Phase, at: u64 },
}

// -------------------------------------------------------------------------------------------
// Stats
// -------------------------------------------------------------------------------------------

/// Read counters. Exists so "nothing went wrong" is a number a test can assert rather than the
/// absence of a report — see the module's closing note.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Osc133Stats {
    /// Output bytes fed. Zero here means the scanner never ran, which is the reading that makes
    /// every other zero meaningless.
    pub bytes: u64,
    /// `PtyEvent::Resized` events observed.
    pub resizes: u64,
    /// Complete OSC strings seen, of any kind — including the `OSC 0;title` and `OSC 9;9;cwd`
    /// traffic this module ignores. Non-zero with `marks == 0` is the signature of a session
    /// whose shell has no OSC 133 integration installed.
    pub osc_strings: u64,
    /// Well-formed `OSC 133` marks, including [`Anomaly::UnknownKind`] ones.
    pub marks: u64,
    /// Envelopes closed by their own `D`.
    pub envelopes_finished: u64,
    /// Envelopes closed by a new prompt or by end of stream.
    pub envelopes_incomplete: u64,
    /// Every [`Anomaly`] reported. Deliberately one number: see [`Anomaly`]'s docs for why the
    /// scanner does not partition this into "healthy" and "broken" on the consumer's behalf.
    pub anomalies: u64,
    pub dropped_envelopes: u64,
    pub dropped_anomalies: u64,
}

// -------------------------------------------------------------------------------------------
// The byte-level state machine
// -------------------------------------------------------------------------------------------

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Where the scanner is between bytes. **This is the entire chunk-boundary story**: every
/// scanning decision is a function of this enum plus `buf`, both of which live across calls to
/// [`Osc133Scanner::feed`], so a sequence split at any byte position is scanned identically to
/// one that arrived whole. The 2.4 DSR responder solves the same problem with a 3-byte carry
/// buffer, which works only because `ESC[6n` has a fixed length; an OSC string does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanState {
    /// Ordinary output.
    Ground,
    /// Saw `ESC`; the next byte decides whether this is an OSC.
    Esc,
    /// Inside an OSC payload, accumulating into `buf`.
    Osc,
    /// Saw `ESC` inside an OSC payload; `\` terminates it, anything else cancels it.
    OscEsc,
    /// The payload overflowed. Skipping to the terminator so the *next* sequence still parses.
    Discard,
    /// Saw `ESC` while discarding.
    DiscardEsc,
}

// Only 7-bit introducers and terminators are recognised: `ESC ]` and `ESC \` / `BEL`, never the
// 8-bit C1 forms `0x9d` (OSC) / `0x9c` (ST).
//
// This is a decision, not an omission. The stream is UTF-8 text from a console host, and
// `0x9d`/`0x9c` are perfectly ordinary UTF-8 *continuation* bytes — they appear inside the
// encoding of any character from U+0700 upward. Treating them as control characters would make
// this scanner start an OSC string in the middle of a Hebrew, Devanagari or CJK word and swallow
// output up to the next `BEL`. No shell integration cited in the module docs emits the C1 forms;
// all of them use `ESC ]`. `tests::a_c1_osc_introducer_is_text_not_a_mark` pins the behaviour.

// -------------------------------------------------------------------------------------------
// The envelope under construction
// -------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Open {
    id: u64,
    prompt_start: Option<u64>,
    prompt_end: Option<u64>,
    command_start: Option<u64>,
    command_end: Option<u64>,
    output_start: Option<u64>,
    phase: Phase,
    continuation_prompts: u32,
    spans_resize: bool,
}

impl Open {
    /// Render the current state as an envelope, closing whichever span is still open at `at`.
    ///
    /// Closing at `at` rather than dropping the partial span is what makes an abandoned or
    /// still-open envelope *useful* instead of merely honest: the output a command produced
    /// before it was interrupted is exactly the region a consumer wants to show.
    fn materialize(&self, at: u64, outcome: Outcome, exit: ExitStatus) -> CommandEnvelope {
        let span =
            |start: Option<u64>, end: Option<u64>| start.map(|s| Span::new(s, end.unwrap_or(at)));
        CommandEnvelope {
            id: self.id,
            prompt: span(self.prompt_start, self.prompt_end),
            command: span(self.command_start, self.command_end),
            output: span(self.output_start, None),
            exit,
            outcome,
            continuation_prompts: self.continuation_prompts,
            spans_resize: self.spans_resize,
        }
    }
}

// -------------------------------------------------------------------------------------------
// The scanner
// -------------------------------------------------------------------------------------------

/// Incremental OSC 133 scanner. Feed it output bytes in stream order; read envelopes back.
///
/// Deterministic and thread-unaware by construction: it holds no clock, no channel and no lock,
/// so a fixture that replays a byte stream through it produces exactly what a live session
/// producing those bytes would. The threading, if any, belongs to whoever pumps the
/// [`crate::spawn::pty::EventStream`] into it.
pub struct Osc133Scanner {
    state: ScanState,
    /// The OSC payload being accumulated, without the introducer or the terminator.
    buf: Vec<u8>,
    /// Absolute offset of the `ESC` that opened the sequence in flight.
    seq_start: u64,
    /// Absolute offset of the next byte to be fed. Advanced only by output bytes.
    pos: u64,

    open: Option<Open>,
    next_id: u64,

    envelopes: VecDeque<CommandEnvelope>,
    anomalies: VecDeque<Anomaly>,
    stats: Osc133Stats,
}

impl Default for Osc133Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Osc133Scanner {
    pub fn new() -> Self {
        Osc133Scanner {
            state: ScanState::Ground,
            buf: Vec::new(),
            seq_start: 0,
            pos: 0,
            open: None,
            next_id: 1,
            envelopes: VecDeque::new(),
            anomalies: VecDeque::new(),
            stats: Osc133Stats::default(),
        }
    }

    /// Apply one event at its position in the stream — the same entry point
    /// [`crate::vt_grid::GridCore::apply`] offers, so both can be driven from one loop over a
    /// subscription without either being fed a different sequence.
    pub fn apply(&mut self, event: &PtyEvent) {
        match event {
            PtyEvent::Output(bytes) => self.feed(bytes),
            PtyEvent::Resized { .. } => self.note_resize(),
        }
    }

    /// Feed output bytes. **Safe to split anywhere**: see [`ScanState`].
    pub fn feed(&mut self, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let at = self.pos + i as u64;
            self.step(b, at);
        }
        self.pos += bytes.len() as u64;
        self.stats.bytes += bytes.len() as u64;
    }

    /// Record a resize marker. Carries no bytes, so it does not move the offset; it marks the
    /// envelope it interrupts as spanning a ConPTY repaint.
    pub fn note_resize(&mut self) {
        self.stats.resizes += 1;
        if let Some(open) = self.open.as_mut() {
            open.spans_resize = true;
        }
    }

    /// End of stream. Emits any envelope still open as [`Outcome::OpenAtEnd`] and reports an
    /// OSC string still in flight as [`Anomaly::UnterminatedOsc`].
    ///
    /// Idempotent: calling it twice emits nothing the second time. **A caller that never calls it
    /// still loses nothing** — [`Osc133Scanner::open_envelope`] reads the same state without
    /// consuming it — but a caller that treats "the envelope queue is empty" as "no command was
    /// running" needs this to have been called.
    pub fn finish(&mut self) {
        if matches!(
            self.state,
            ScanState::Osc | ScanState::OscEsc | ScanState::Esc
        ) {
            let bytes = self.buf.len();
            self.push_anomaly(Anomaly::UnterminatedOsc {
                bytes,
                at: self.pos,
            });
        }
        self.state = ScanState::Ground;
        self.buf.clear();
        if let Some(open) = self.open.take() {
            let env = open.materialize(
                self.pos,
                Outcome::OpenAtEnd(open.phase),
                ExitStatus::Unknown,
            );
            self.emit(env);
        }
    }

    // --- reading ---------------------------------------------------------------------------

    /// Closed envelopes, oldest first, without consuming them.
    pub fn envelopes(&self) -> &VecDeque<CommandEnvelope> {
        &self.envelopes
    }

    /// Take the closed envelopes, leaving the queue empty.
    pub fn drain_envelopes(&mut self) -> Vec<CommandEnvelope> {
        self.envelopes.drain(..).collect()
    }

    /// The envelope currently in flight, rendered at the current offset — **or `None`, which
    /// means no command is delimited right now, not that nothing is happening.**
    ///
    /// This is the accessor that makes "an envelope that never closes is reportable" true without
    /// waiting for the stream to end. Its `outcome` is always [`Outcome::OpenAtEnd`] and its
    /// `exit` is always [`ExitStatus::Unknown`]; the spans grow as bytes arrive.
    pub fn open_envelope(&self) -> Option<CommandEnvelope> {
        self.open
            .as_ref()
            .map(|o| o.materialize(self.pos, Outcome::OpenAtEnd(o.phase), ExitStatus::Unknown))
    }

    /// The phase of the command in flight, if any.
    pub fn phase(&self) -> Option<Phase> {
        self.open.as_ref().map(|o| o.phase)
    }

    pub fn anomalies(&self) -> &VecDeque<Anomaly> {
        &self.anomalies
    }

    pub fn drain_anomalies(&mut self) -> Vec<Anomaly> {
        self.anomalies.drain(..).collect()
    }

    pub fn stats(&self) -> Osc133Stats {
        self.stats
    }

    /// Bytes fed so far — the offset a span opened right now would start at.
    pub fn position(&self) -> u64 {
        self.pos
    }

    // --- the byte machine ------------------------------------------------------------------

    fn step(&mut self, b: u8, at: u64) {
        match self.state {
            ScanState::Ground => {
                if b == ESC {
                    self.state = ScanState::Esc;
                    self.seq_start = at;
                }
            }
            ScanState::Esc => match b {
                b']' => {
                    self.state = ScanState::Osc;
                    self.buf.clear();
                }
                // `ESC ESC` — the first one introduced nothing; the second one may.
                ESC => self.seq_start = at,
                _ => self.state = ScanState::Ground,
            },
            ScanState::Osc => match b {
                BEL => {
                    self.state = ScanState::Ground;
                    self.dispatch(at + 1);
                }
                ESC => self.state = ScanState::OscEsc,
                // ECMA-48: CAN and SUB cancel a control string in progress.
                CAN | SUB => {
                    let bytes = self.buf.len();
                    self.buf.clear();
                    self.state = ScanState::Ground;
                    self.push_anomaly(Anomaly::UnterminatedOsc { bytes, at });
                }
                _ => {
                    if self.buf.len() >= MAX_OSC_PAYLOAD {
                        self.buf.clear();
                        self.state = ScanState::Discard;
                        self.push_anomaly(Anomaly::OversizedOsc {
                            limit: MAX_OSC_PAYLOAD,
                            at,
                        });
                    } else {
                        self.buf.push(b);
                    }
                }
            },
            ScanState::OscEsc => match b {
                b'\\' => {
                    self.state = ScanState::Ground;
                    self.dispatch(at + 1);
                }
                // An `ESC` that is not `ESC \` cancels the string. If it is itself an `ESC`, it
                // is also the introducer of whatever comes next, so we do not lose it.
                ESC => {
                    let bytes = self.buf.len();
                    self.buf.clear();
                    self.push_anomaly(Anomaly::UnterminatedOsc { bytes, at });
                    self.state = ScanState::Esc;
                    self.seq_start = at;
                }
                _ => {
                    let bytes = self.buf.len();
                    self.buf.clear();
                    self.push_anomaly(Anomaly::UnterminatedOsc { bytes, at });
                    self.state = ScanState::Ground;
                }
            },
            // Already reported as oversized; swallow to the terminator without a second report.
            ScanState::Discard => match b {
                BEL => self.state = ScanState::Ground,
                ESC => self.state = ScanState::DiscardEsc,
                CAN | SUB => self.state = ScanState::Ground,
                _ => {}
            },
            ScanState::DiscardEsc => match b {
                b'\\' => self.state = ScanState::Ground,
                ESC => {
                    self.state = ScanState::Esc;
                    self.seq_start = at;
                }
                _ => self.state = ScanState::Ground,
            },
        }
    }

    /// A complete OSC string is in `buf`. `seq_end` is one past its terminator.
    fn dispatch(&mut self, seq_end: u64) {
        self.stats.osc_strings += 1;
        // Owned, so the borrow of `buf` ends here and the arms below are free to take `&mut self`.
        // Lossy rather than strict: a payload with a bad byte in a `cmdline=` parameter must still
        // let the `A`/`B`/`C`/`D` kind through — the alternative is losing a whole command because
        // one argument was not UTF-8.
        let text = String::from_utf8_lossy(&self.buf).into_owned();
        self.buf.clear();

        // Everything that is not ours — `OSC 0;title`, `OSC 9;9;cwd`, `OSC 7`, `OSC 8` hyperlinks
        // — leaves without a trace beyond the `osc_strings` count. They are not anomalies; they
        // are the rest of the terminal protocol.
        let Some(rest) = text.strip_prefix("133;") else {
            if text == "133" {
                let at = self.seq_start;
                self.push_anomaly(Anomaly::MalformedPayload {
                    text: truncate(&text),
                    at,
                });
            }
            return;
        };

        self.stats.marks += 1;
        let mut fields = rest.split(';');
        let kind = fields.next().unwrap_or("");
        let params: Vec<&str> = fields.collect();

        match kind {
            "A" => {
                // kitty marks a *continuation* prompt with `k=s`; anything else (`k=i`, absent)
                // is a primary prompt.
                let secondary = params.contains(&"k=s");
                self.on_prompt_start(secondary, seq_end);
            }
            "B" => self.on_command_start(seq_end),
            "C" => self.on_command_executed(seq_end),
            "D" => {
                let exit = match params.first() {
                    None => ExitStatus::NotReported,
                    Some(f) => match f.trim().parse::<i32>() {
                        Ok(n) => ExitStatus::Code(n),
                        // An empty field (`D;`) is not a number and is not the abort form either.
                        Err(_) => ExitStatus::Unparsable(truncate(f)),
                    },
                };
                self.on_command_finished(exit);
            }
            "" => {
                let at = self.seq_start;
                self.push_anomaly(Anomaly::MalformedPayload {
                    text: truncate(&text),
                    at,
                });
            }
            other => {
                let at = self.seq_start;
                self.push_anomaly(Anomaly::UnknownKind {
                    kind: truncate(other),
                    at,
                });
            }
        }
    }

    // --- the envelope machine ---------------------------------------------------------------
    //
    // One arm per (phase, mark) pair, each one named. The table is deliberately exhaustive rather
    // than defaulting: every way a real shell can produce an out-of-order mark is a way a user's
    // command history can silently lose an entry.

    fn on_prompt_start(&mut self, secondary: bool, seq_end: u64) {
        if secondary {
            match self.open.as_mut() {
                Some(open) => {
                    open.continuation_prompts += 1;
                    return;
                }
                // A continuation prompt with nothing to continue. Treated as a primary prompt so
                // the following command is still captured, and reported so it is not invisible.
                None => {
                    let at = self.seq_start;
                    self.push_anomaly(Anomaly::OrphanMark { kind: 'A', at });
                }
            }
        }

        if let Some(open) = self.open.take() {
            let reason = match open.phase {
                Phase::AtPrompt => AbandonReason::PromptRedrawn,
                Phase::Editing => AbandonReason::CommandDiscarded,
                Phase::Executing => AbandonReason::FinishMissing,
            };
            let (id, phase, at) = (open.id, open.phase, self.seq_start);
            self.push_anomaly(Anomaly::NestedPromptStart { id, phase, at });
            let env = open.materialize(at, Outcome::Abandoned(reason), ExitStatus::Unknown);
            self.emit(env);
        }

        let id = self.next_id;
        self.next_id += 1;
        self.open = Some(Open {
            id,
            prompt_start: Some(seq_end),
            prompt_end: None,
            command_start: None,
            command_end: None,
            output_start: None,
            phase: Phase::AtPrompt,
            continuation_prompts: 0,
            spans_resize: false,
        });
    }

    fn on_command_start(&mut self, seq_end: u64) {
        let seq_start = self.seq_start;
        match self.open.as_mut() {
            None => {
                // A shell whose `PS1` carries `B` but whose `A` never fired. The command is still
                // worth capturing; it simply has no prompt span.
                self.push_anomaly(Anomaly::OrphanMark {
                    kind: 'B',
                    at: seq_start,
                });
                let id = self.next_id;
                self.next_id += 1;
                self.open = Some(Open {
                    id,
                    prompt_start: None,
                    prompt_end: None,
                    command_start: Some(seq_end),
                    command_end: None,
                    output_start: None,
                    phase: Phase::Editing,
                    continuation_prompts: 0,
                    spans_resize: false,
                });
            }
            Some(open) => match open.phase {
                Phase::AtPrompt => {
                    open.prompt_end = Some(seq_start);
                    open.command_start = Some(seq_end);
                    open.phase = Phase::Editing;
                }
                // A second `B` without an intervening `C`: the shell redrew the command line
                // (PSReadLine does this constantly). The command span restarts at the newest one,
                // because the earlier echo is stale.
                Phase::Editing => {
                    open.command_start = Some(seq_end);
                    self.push_anomaly(Anomaly::OutOfOrderMark {
                        kind: 'B',
                        phase: Phase::Editing,
                        at: seq_start,
                    });
                }
                // A running command does not un-run. Reported and not applied — applying it would
                // silently move the output span's start past output already captured.
                Phase::Executing => self.push_anomaly(Anomaly::OutOfOrderMark {
                    kind: 'B',
                    phase: Phase::Executing,
                    at: seq_start,
                }),
            },
        }
    }

    fn on_command_executed(&mut self, seq_end: u64) {
        let seq_start = self.seq_start;
        match self.open.as_mut() {
            None => {
                self.push_anomaly(Anomaly::OrphanMark {
                    kind: 'C',
                    at: seq_start,
                });
                let id = self.next_id;
                self.next_id += 1;
                self.open = Some(Open {
                    id,
                    prompt_start: None,
                    prompt_end: None,
                    command_start: None,
                    command_end: None,
                    output_start: Some(seq_end),
                    phase: Phase::Executing,
                    continuation_prompts: 0,
                    spans_resize: false,
                });
            }
            Some(open) => match open.phase {
                Phase::Editing => {
                    open.command_end = Some(seq_start);
                    open.output_start = Some(seq_end);
                    open.phase = Phase::Executing;
                }
                // `A` then `C` with no `B`: a `PS0` carrying `C` under a `PS1` that lost its `B`.
                // The prompt closes here and the command line is simply unmarked.
                Phase::AtPrompt => {
                    open.prompt_end = Some(seq_start);
                    open.output_start = Some(seq_end);
                    open.phase = Phase::Executing;
                    self.push_anomaly(Anomaly::OutOfOrderMark {
                        kind: 'C',
                        phase: Phase::AtPrompt,
                        at: seq_start,
                    });
                }
                Phase::Executing => self.push_anomaly(Anomaly::OutOfOrderMark {
                    kind: 'C',
                    phase: Phase::Executing,
                    at: seq_start,
                }),
            },
        }
    }

    fn on_command_finished(&mut self, exit: ExitStatus) {
        let seq_start = self.seq_start;
        let Some(open) = self.open.take() else {
            // `cmd`'s first prompt does exactly this, every session. See the module docs.
            self.push_anomaly(Anomaly::OrphanMark {
                kind: 'D',
                at: seq_start,
            });
            return;
        };
        if open.phase != Phase::Executing {
            let id = open.id;
            self.push_anomaly(Anomaly::FinishWithoutExecute { id, at: seq_start });
        }
        let env = open.materialize(seq_start, Outcome::Finished, exit);
        self.emit(env);
    }

    // --- bounded queues ----------------------------------------------------------------------

    fn emit(&mut self, env: CommandEnvelope) {
        if env.outcome.is_complete() {
            self.stats.envelopes_finished += 1;
        } else {
            self.stats.envelopes_incomplete += 1;
        }
        if self.envelopes.len() == MAX_RETAINED_ENVELOPES {
            self.envelopes.pop_front();
            self.stats.dropped_envelopes += 1;
        }
        self.envelopes.push_back(env);
    }

    fn push_anomaly(&mut self, a: Anomaly) {
        self.stats.anomalies += 1;
        if self.anomalies.len() == MAX_RETAINED_ANOMALIES {
            self.anomalies.pop_front();
            self.stats.dropped_anomalies += 1;
        }
        self.anomalies.push_back(a);
    }
}

/// Truncate on a character boundary, so a multi-byte character split by the limit cannot panic.
fn truncate(s: &str) -> String {
    if s.len() <= MAX_ANOMALY_TEXT {
        return s.to_string();
    }
    let mut end = MAX_ANOMALY_TEXT;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests;
