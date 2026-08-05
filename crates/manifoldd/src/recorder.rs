//! asciicast **v3** recording — task 2.11.
//!
//! A session's [`PtyEvent`] stream, written out as the newline-delimited JSON that the asciinema
//! player reads. Hand-rolled over `serde_json` because there is no v3 crate: the `asciicast`
//! crate on crates.io is v2-only, and v2 is a different file (a JSON array of `[time, code,
//! data]` triples with **absolute** times, not NDJSON with intervals).
//!
//! # The spec this implements
//!
//! <https://docs.asciinema.org/manual/asciicast/v3/>, **revision 2025-10-20** (the document lists
//! exactly two revisions: `2025-09-10 – Initial version` and `2025-10-20 – Changed time precision
//! in event examples from microseconds to milliseconds`). Read on 2026-08-04.
//!
//! Header line, then one line per event:
//!
//! ```text
//! {"version": 3, "term": {"cols": 80, "rows": 24, "type": "xterm-256color"}, "timestamp": 1504467315}
//! [0.248, "o", "\u001b[1;31mHello\u001b[0m\n"]
//! [2.050, "r", "90x30"]
//! [3.500, "m", ""]
//! ```
//!
//! Three things about that shape are easy to get wrong and are each pinned by a test below:
//! the first element is an **interval since the previous event**, not an absolute time; the `r`
//! payload is **`COLS x ROWS`**, the opposite order from [`TermSize`]'s fields; and the header
//! must be the very first line (the spec: *"The first line of the file must not be a comment"*).
//!
//! # Timing: an injected clock, and error diffusion
//!
//! The recorder never reads the wall clock. [`Recorder::new`] takes a `FnMut() -> Duration`
//! returning the time elapsed since the recording started, so a test drives it by hand and the
//! output is a pure function of the inputs. In the daemon it is `move || start.elapsed()`.
//!
//! Intervals are written at millisecond precision, which is what the official CLI does. Rounding
//! each interval on its own would throw away up to half a millisecond per event — on a chatty
//! session that is seconds of drift over a recording, and every dropped fraction is lost
//! downhill. So this follows the spec's own instruction:
//!
//! > When rounding intervals to fewer than 6 decimal places (microseconds), naively rounding each
//! > interval independently can accumulate significant timing drift over long recordings.
//! > Implementers are advised to use error diffusion, a.k.a. Bresenham's algorithm (carrying over
//! > the rounding error to the next interval), to keep the sum of written intervals close to the
//! > actual elapsed time.
//!
//! The implementation is the cumulative form: the recorder tracks the total it has already
//! written, and each interval is `round_to_ms(elapsed) - written_so_far`. The sum of every
//! interval in the file is therefore always within half a millisecond of the real elapsed time,
//! no matter how many events there are — the error is carried, never dropped. A thousand events
//! 0.4 ms apart write out to 400 ms total; rounding each one alone would write a thousand zeroes.
//!
//! # What this module deliberately does not do
//!
//! - **No `i` (input) events.** The stream this consumes carries output and resizes only.
//!   Recording keystrokes needs the write path, where [`crate::spawn::WriteOrigin`] already
//!   exists to keep a user's keystroke apart from the daemon's synthesized DSR reply — that
//!   distinction is the seam, but wiring it is not 2.11's file.
//! - **No `x` (exit) events.** Exit status lives in the registry's teardown outcome, not in the
//!   event stream, and 2.11's acceptance does not reach it.
//! - **No dependency on task 2.7.** [`Recorder::note_marker`] takes a `&str` label precisely so
//!   that OSC133 envelopes can feed it later without this module knowing the envelope type.

use std::io::{self, Write};
use std::time::Duration;

use serde::Serialize;

use protocol::daemon_msg::TermSize;

use crate::spawn::pty::PtyEvent;

/// The only format version this module writes.
pub const ASCIICAST_VERSION: u8 = 3;

/// Nanoseconds per written time unit. Milliseconds — three decimal places, matching the official
/// asciinema CLI. The spec permits up to microseconds but calls the extra digits "rarely
/// beneficial and produces noisier output".
const QUANTUM_NANOS: u128 = 1_000_000;

// -------------------------------------------------------------------------------------------
// Header
// -------------------------------------------------------------------------------------------

/// The `term` object of the header.
#[derive(Debug, Clone, Serialize)]
pub struct TermInfo {
    pub cols: u16,
    pub rows: u16,
    /// `TERM`, when known. Serialized as `"type"`.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub term_type: Option<String>,
}

/// The first line of a cast file.
///
/// `version` has no public field and no setter: it is [`ASCIICAST_VERSION`] and a caller cannot
/// construct a header claiming to be anything else. Everything optional is omitted from the JSON
/// rather than written as `null`, which the spec's own example does too.
#[derive(Debug, Clone, Serialize)]
pub struct Header {
    version: u8,
    pub term: TermInfo,
    /// Unix seconds at which the recording started. Supplied by the caller — this module has no
    /// ambient clock, see the module docs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Header {
    /// A minimal valid v3 header for a session of this size.
    pub fn new(size: TermSize) -> Self {
        Self {
            version: ASCIICAST_VERSION,
            term: TermInfo {
                cols: size.cols,
                rows: size.rows,
                term_type: None,
            },
            timestamp: None,
            command: None,
            title: None,
        }
    }
}

// -------------------------------------------------------------------------------------------
// Recorder
// -------------------------------------------------------------------------------------------

/// Writes one session's events as asciicast v3.
///
/// Nothing is buffered beyond what `W` buffers: each event is one `write_all` sequence ending in
/// a newline, so a recording of a session that dies mid-stream is a valid prefix of a cast file
/// rather than a truncated JSON value.
pub struct Recorder<W: Write, C: FnMut() -> Duration> {
    out: W,
    clock: C,
    /// The last clock reading, after monotonic clamping.
    elapsed: Duration,
    /// Total time already written, in [`QUANTUM_NANOS`] units. This is the accumulator that makes
    /// the rounding error diffuse instead of being dropped.
    written: u64,
    /// Trailing bytes of a UTF-8 sequence that was split across output chunks. At most 3.
    carry: Vec<u8>,
    /// How many times the injected clock went backwards.
    regressions: u64,
}

impl<W: Write, C: FnMut() -> Duration> Recorder<W, C> {
    /// Write the header and start recording. `clock` returns the time elapsed since the start of
    /// the recording; it is called once per event and its first reading is time zero's reference,
    /// so a clock that starts at a non-zero value simply shifts the first interval.
    pub fn new(mut out: W, clock: C, header: &Header) -> io::Result<Self> {
        serde_json::to_writer(&mut out, header).map_err(io::Error::other)?;
        out.write_all(b"\n")?;
        Ok(Self {
            out,
            clock,
            elapsed: Duration::ZERO,
            written: 0,
            carry: Vec::new(),
            regressions: 0,
        })
    }

    /// Record one event from the session stream.
    pub fn record(&mut self, event: &PtyEvent) -> io::Result<()> {
        match event {
            PtyEvent::Output(bytes) => self.record_output(bytes),
            PtyEvent::Resized { size, .. } => self.record_resize(*size),
        }
    }

    /// Record an output chunk as an `o` event.
    ///
    /// A chunk that decodes to nothing writes no event: that happens when the whole chunk is the
    /// front half of a multi-byte character, and those bytes are held and emitted with the chunk
    /// that completes them. The time is not lost — it is attributed to that later event, because
    /// intervals are computed from the clock and not accumulated per call.
    pub fn record_output(&mut self, bytes: &[u8]) -> io::Result<()> {
        let text = self.decode(bytes);
        if text.is_empty() {
            return Ok(());
        }
        self.write_event("o", &text)
    }

    /// Record a resize as an `r` event, whose payload is `COLS x ROWS` — cols first.
    pub fn record_resize(&mut self, size: TermSize) -> io::Result<()> {
        self.write_event("r", &format!("{}x{}", size.cols, size.rows))
    }

    /// Record an `m` marker.
    ///
    /// This is the seam task 2.7's command envelopes will feed. It takes a plain label rather
    /// than an envelope type so that the two tasks stay independent; the label is whatever the
    /// caller wants a player's marker list to show, and the empty string is valid per the spec.
    pub fn note_marker(&mut self, label: &str) -> io::Result<()> {
        self.write_event("m", label)
    }

    /// Times the injected clock reported a value earlier than a previous reading.
    ///
    /// Non-zero means intervals were clamped to zero to keep the file monotonic, so the timing in
    /// the recording is no longer the timing of the session. A read value of zero, rather than
    /// the absence of a complaint, is what says the clock behaved.
    pub fn clock_regressions(&self) -> u64 {
        self.regressions
    }

    /// Flush any held partial character and the writer, and give the sink back.
    pub fn finish(mut self) -> io::Result<W> {
        if !self.carry.is_empty() {
            self.carry.clear();
            // One replacement character for the whole truncated sequence, which is what
            // `String::from_utf8_lossy` does with a trailing incomplete one.
            self.write_event("o", "\u{FFFD}")?;
        }
        self.out.flush()?;
        Ok(self.out)
    }

    // ---------------------------------------------------------------------------------------

    /// The interval for an event happening now, in quanta, with the rounding error carried.
    fn tick(&mut self) -> u64 {
        let now = (self.clock)();
        if now < self.elapsed {
            self.regressions += 1;
        } else {
            self.elapsed = now;
        }
        // Round to nearest quantum, ties up. `as_nanos` is u128, so no overflow to worry about
        // at any duration a recording can reach.
        let quanta = ((self.elapsed.as_nanos() + QUANTUM_NANOS / 2) / QUANTUM_NANOS) as u64;
        let interval = quanta.saturating_sub(self.written);
        self.written = quanta;
        interval
    }

    fn write_event(&mut self, code: &str, data: &str) -> io::Result<()> {
        let interval = self.tick();
        let json = serde_json::to_string(data).map_err(io::Error::other)?;
        writeln!(
            self.out,
            "[{}.{:03}, \"{}\", {}]",
            interval / 1000,
            interval % 1000,
            code,
            json
        )
    }

    /// Bytes to text, holding a trailing incomplete UTF-8 sequence for the next chunk.
    ///
    /// A terminal splits its output wherever the read happened to land, so a multi-byte character
    /// straddling two chunks is ordinary, not corruption. Decoding each chunk lossily on its own
    /// would replace both halves with `U+FFFD` and quietly damage every box-drawing character in
    /// a recording. Bytes that are genuinely invalid — not a prefix of anything — do become
    /// `U+FFFD`, because the `data` field is a JSON string and there is nowhere else for them to
    /// go.
    fn decode(&mut self, bytes: &[u8]) -> String {
        let held = std::mem::take(&mut self.carry);
        let joined: Vec<u8>;
        let input: &[u8] = if held.is_empty() {
            bytes
        } else {
            joined = held.into_iter().chain(bytes.iter().copied()).collect();
            &joined
        };

        let mut text = String::with_capacity(input.len());
        let mut at = 0;
        while at < input.len() {
            match std::str::from_utf8(&input[at..]) {
                Ok(rest) => {
                    text.push_str(rest);
                    break;
                }
                Err(err) => {
                    let good = at + err.valid_up_to();
                    // Valid by construction: `valid_up_to` is where the decoder stopped.
                    text.push_str(std::str::from_utf8(&input[at..good]).unwrap_or_default());
                    match err.error_len() {
                        // Ran out of input mid-sequence — at most 3 bytes, hold them.
                        None => {
                            self.carry.extend_from_slice(&input[good..]);
                            break;
                        }
                        Some(bad) => {
                            text.push('\u{FFFD}');
                            at = good + bad;
                        }
                    }
                }
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use super::*;

    /// A clock a test drives by hand. Every `advance` is the gap before the *next* event.
    #[derive(Clone, Default)]
    struct Hand(Rc<RefCell<Duration>>);

    impl Hand {
        fn advance(&self, d: Duration) {
            *self.0.borrow_mut() += d;
        }
        fn set(&self, d: Duration) {
            *self.0.borrow_mut() = d;
        }
        fn reader(&self) -> impl FnMut() -> Duration {
            let cell = Rc::clone(&self.0);
            move || *cell.borrow()
        }
    }

    fn rec(hand: &Hand) -> Recorder<Vec<u8>, impl FnMut() -> Duration> {
        Recorder::new(
            Vec::new(),
            hand.reader(),
            &Header::new(TermSize::new(24, 80)),
        )
        .expect("header")
    }

    fn lines(r: Recorder<Vec<u8>, impl FnMut() -> Duration>) -> Vec<String> {
        let bytes = r.finish().expect("finish");
        String::from_utf8(bytes)
            .expect("the writer holds UTF-8")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The intervals, as they were literally written.
    fn intervals(out: &[String]) -> Vec<String> {
        out[1..]
            .iter()
            .map(|l| l.split(',').next().unwrap().trim_start_matches('[').into())
            .collect()
    }

    fn out(bytes: &[u8]) -> PtyEvent {
        PtyEvent::Output(Arc::from(bytes))
    }

    #[test]
    fn the_header_is_the_first_line_and_declares_version_3() {
        let hand = Hand::default();
        let out = lines(rec(&hand));
        assert_eq!(out.len(), 1, "no events were recorded: {out:?}");
        let header: serde_json::Value = serde_json::from_str(&out[0]).expect("header parses");
        assert_eq!(header["version"], 3);
        assert_eq!(header["term"]["cols"], 80);
        assert_eq!(header["term"]["rows"], 24);
        // Optional fields are omitted, not null — a `null` title is a different document.
        assert!(header.get("title").is_none(), "{}", out[0]);
        assert!(header["term"].get("type").is_none(), "{}", out[0]);
    }

    #[test]
    fn intervals_are_deltas_from_the_previous_event_not_absolute_times() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        hand.set(Duration::from_millis(100));
        r.record(&out(b"a")).unwrap();
        hand.set(Duration::from_millis(250));
        r.record(&out(b"b")).unwrap();
        hand.set(Duration::from_millis(1250));
        r.record(&out(b"c")).unwrap();

        // Absolute times would be 0.100 / 0.250 / 1.250.
        assert_eq!(intervals(&lines(r)), ["0.100", "0.150", "1.000"]);
    }

    #[test]
    fn error_diffusion_carries_the_rounding_error_into_the_next_interval() {
        // The whole point, at sub-millisecond precision: four events 0.4 ms apart. Rounding each
        // interval on its own gives 0.000 four times and loses 1.6 ms. Carrying the error gives
        // an alternating pattern whose running sum tracks the real elapsed time.
        let hand = Hand::default();
        let mut r = rec(&hand);
        for _ in 0..4 {
            hand.advance(Duration::from_nanos(400_000));
            r.record(&out(b"x")).unwrap();
        }
        let written = intervals(&lines(r));
        assert_eq!(written, ["0.000", "0.001", "0.000", "0.001"]);

        // Elapsed is 1.6 ms; the file says 2 ms, which is the nearest millisecond. Independent
        // rounding would have said 0.
        let total: u32 = written
            .iter()
            .map(|s| s.replace('.', "").parse::<u32>().unwrap())
            .sum();
        assert_eq!(total, 2, "sum of written intervals, in ms");
    }

    #[test]
    fn error_diffusion_does_not_drift_over_a_thousand_sub_millisecond_events() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        for _ in 0..1000 {
            hand.advance(Duration::from_nanos(400_000));
            r.record(&out(b"x")).unwrap();
        }
        let written = intervals(&lines(r));
        let each: Vec<u32> = written
            .iter()
            .map(|s| s.replace('.', "").parse::<u32>().unwrap())
            .collect();
        // 1000 x 0.4 ms = 400 ms exactly. Independent per-interval rounding writes 0.
        assert_eq!(each.iter().sum::<u32>(), 400);

        // The total alone is a weak instrument: truncating instead of rounding also lands on 400
        // here, so this test used to survive that mutation while the four-event test above caught
        // it — two guards, one masking the other. What only correct rounding gives is a *running*
        // sum that never strays more than half a quantum from the real elapsed time.
        let mut sum = 0i64;
        let mut worst = 0i64;
        for (i, ms) in each.iter().enumerate() {
            sum += i64::from(*ms);
            // Real elapsed after event i, in tenths of a millisecond, is 4 * (i + 1).
            worst = worst.max((sum * 10 - 4 * (i as i64 + 1)).abs());
        }
        assert!(
            worst <= 5,
            "the written timeline drifted {worst} tenths of a ms from the real one; \
             correct rounding never exceeds 5 (half a millisecond)"
        );
    }

    #[test]
    fn a_resize_is_recorded_as_cols_x_rows() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.record(&PtyEvent::Resized {
            epoch: 1,
            size: TermSize::new(30, 90),
        })
        .unwrap();
        // TermSize is (rows, cols); the payload is the other way round.
        assert_eq!(lines(r)[1], r#"[0.000, "r", "90x30"]"#);
    }

    #[test]
    fn a_marker_carries_its_label_and_an_empty_label_is_valid() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.note_marker("build done").unwrap();
        r.note_marker("").unwrap();
        let out = lines(r);
        assert_eq!(out[1], r#"[0.000, "m", "build done"]"#);
        assert_eq!(out[2], r#"[0.000, "m", ""]"#);
    }

    #[test]
    fn control_bytes_are_json_escaped() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.record(&out(b"\x1b[1;31mHi\x1b[0m\r\n")).unwrap();
        assert_eq!(
            lines(r)[1],
            r#"[0.000, "o", "\u001b[1;31mHi\u001b[0m\r\n"]"#
        );
    }

    #[test]
    fn a_character_split_across_two_chunks_is_recorded_once_intact() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        let heart = "─┤♥".as_bytes(); // 3 + 3 + 3 bytes
        r.record(&out(&heart[..4])).unwrap(); // one whole char + one byte
        hand.advance(Duration::from_millis(10));
        r.record(&out(&heart[4..])).unwrap();
        let out = lines(r);
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[1], r#"[0.000, "o", "─"]"#);
        assert_eq!(out[2], r#"[0.010, "o", "┤♥"]"#);
    }

    #[test]
    fn a_chunk_that_is_only_a_partial_character_writes_no_event() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.record(&out(&"♥".as_bytes()[..2])).unwrap();
        hand.advance(Duration::from_millis(7));
        r.record(&out(&"♥".as_bytes()[2..])).unwrap();
        let out = lines(r);
        assert_eq!(out.len(), 2, "expected one event, got {out:?}");
        // The held bytes' time is attributed to the event that completes them, not lost.
        assert_eq!(out[1], r#"[0.007, "o", "♥"]"#);
    }

    #[test]
    fn genuinely_invalid_bytes_become_replacement_characters_and_do_not_panic() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.record(&out(b"a\xffb\xc3(c")).unwrap();
        assert_eq!(lines(r)[1], "[0.000, \"o\", \"a\u{FFFD}b\u{FFFD}(c\"]");
    }

    #[test]
    fn a_truncated_character_at_end_of_stream_is_flushed_by_finish() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        r.record(&out(b"ok")).unwrap();
        hand.advance(Duration::from_millis(5));
        r.record(&out(&"♥".as_bytes()[..2])).unwrap(); // held, no event
        let out = lines(r);
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[2], "[0.005, \"o\", \"\u{FFFD}\"]");
    }

    #[test]
    fn a_clock_that_goes_backwards_is_clamped_and_counted() {
        let hand = Hand::default();
        let mut r = rec(&hand);
        hand.set(Duration::from_millis(100));
        r.record(&out(b"a")).unwrap();
        hand.set(Duration::from_millis(40));
        r.record(&out(b"b")).unwrap();
        assert_eq!(r.clock_regressions(), 1);
        hand.set(Duration::from_millis(150));
        r.record(&out(b"c")).unwrap();
        assert_eq!(r.clock_regressions(), 1);
        // No negative interval reaches the file, and the recording resynchronises.
        assert_eq!(intervals(&lines(r)), ["0.100", "0.000", "0.050"]);
    }
}
