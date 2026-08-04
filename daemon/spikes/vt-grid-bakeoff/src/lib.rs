//! Task 2.5 Phase A — the VT crate bake-off.
//!
//! One fixture format, one `GridUnderTest` trait, two implementations of it. Every fixture is
//! streamed through both crates and the SAME assertions are applied to both, so the comparison is
//! about the crates and not about how each one was driven.
//!
//! The fixtures live in `crates/manifoldd/tests/fixtures/vt/` rather than here, because the
//! product's grid tests are their primary consumer — this crate is the second reader, not the
//! owner. See `daemon/spikes/vt-grid-bakeoff.md` for the decision this evidence produced.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// -------------------------------------------------------------------------------------------
// The fixture format
// -------------------------------------------------------------------------------------------

/// A recorded or authored `PtyEvent` stream plus the screen it must produce.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fixture {
    pub name: String,
    pub what_it_tests: String,
    pub provenance: Provenance,
    pub initial_size: Size,
    /// Scrollback rows the grid must be given. Fixtures that resize smaller need it; a grid with
    /// no scrollback discards the very lines a reflow fixture is about.
    pub scrollback: usize,
    pub events: Vec<Ev>,
    pub expected: Expected,
}

/// Where the bytes came from. Spike 2.2 §2 and the 2.4 amendment both require this: a fixture
/// that does not name its host AND its flags is measuring the developer's `PATH` and the
/// developer's `PSEUDOCONSOLE_INHERIT_CURSOR`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    /// `captured` (recorded off a real PTY) or `authored` (written by hand).
    pub kind: String,
    /// Short name of the pinned ConPTY host, e.g. `os-kernel32`. `n/a` for authored fixtures.
    pub host: String,
    /// Absolute path the ConPTY entry points were resolved from, read back after binding.
    pub host_path: String,
    /// `PSEUDOCONSOLE_INHERIT_CURSOR`. The daemon's regime is `false`; spike 2.2 measured `true`.
    pub inherit_cursor: bool,
    /// Whether the bridge's `ESC[6n` responder was on while capturing.
    pub answer_dsr: bool,
    pub program: String,
    pub os_build: String,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

/// One `PtyEvent`, in fixture form. The variants mirror `manifoldd::spawn::pty::PtyEvent` exactly;
/// nothing else may appear in the stream, because nothing else exists on the frozen interface.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Ev {
    /// `PtyEvent::Output`. Exactly one of `utf8` / `hex` is present — `utf8` when the chunk is
    /// valid UTF-8 (which is every chunk ConPTY has produced here) so the fixture stays readable
    /// and reviewable, `hex` otherwise so the format cannot lose a byte it cannot spell.
    Output {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        utf8: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hex: Option<String>,
    },
    /// `PtyEvent::Resized`. The epoch is carried so a consumer can prove it saw every resize.
    Resized { epoch: u64, size: Size },
}

impl Ev {
    pub fn output(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(s) => Ev::Output {
                utf8: Some(s.to_string()),
                hex: None,
            },
            Err(_) => {
                let mut hex = String::with_capacity(bytes.len() * 2);
                for b in bytes {
                    let _ = write!(hex, "{b:02x}");
                }
                Ev::Output {
                    utf8: None,
                    hex: Some(hex),
                }
            }
        }
    }

    /// The bytes this event carries, or none if it is a marker.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Ev::Output { utf8: Some(s), .. } => Some(s.as_bytes().to_vec()),
            Ev::Output {
                hex: Some(h),
                utf8: None,
            } => Some(
                (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&h[i..i + 2], 16).expect("fixture hex"))
                    .collect(),
            ),
            Ev::Output { .. } => panic!("output event carries neither utf8 nor hex"),
            Ev::Resized { .. } => None,
        }
    }
}

/// What the final screen must be. `screen` is the whole visible viewport, one string per row,
/// trailing spaces trimmed; `cursor` is 0-based `[row, col]` within that viewport.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expected {
    /// How this expectation was produced. `hand` means a human read the escape sequences and
    /// wrote the screen down; **`cross-checked` means it was read off implementations and only
    /// proves determinism**, which is a materially weaker claim and is labelled as such.
    pub derivation: String,
    /// The step-by-step reasoning, for the `hand` fixtures. Committed so a reviewer can redo it
    /// without rerunning anything.
    pub derivation_notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<[u16; 2]>,
    /// Emulator-independent structural claims, used where a full screen would be a transcript of
    /// one implementation rather than a derivation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<MarkerExpectation>,
    pub final_size: Size,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerExpectation {
    /// Every marker that must be visible, in the order it must appear.
    pub visible_in_order: Vec<String>,
    /// The suffix appended to a marker to find it as a *line head* rather than as the trailing
    /// copy inside the same payload line.
    pub head_suffix: String,
    /// How many times each of them may appear on the visible screen. Exactly 1 is the whole point
    /// of the reflow fixture: spike 2.2 arm C saw 11 of them twice.
    pub max_occurrences: usize,
}

impl Fixture {
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("reading fixture {}: {e}", path.display()));
        serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("parsing fixture {}: {e}", path.display()))
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("fixture directory");
        }
        let text = serde_json::to_string_pretty(self).expect("serialising fixture");
        std::fs::write(path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
    }
}

/// Where the fixtures live, relative to this crate.
pub fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/manifoldd/tests/fixtures/vt")
}

pub const FIXTURES: [&str; 4] = [
    "plain-output.json",
    "reflow-conpty.json",
    "resize-epoch.json",
    "sgr-cursor-soup.json",
];

// -------------------------------------------------------------------------------------------
// The thing both crates have to be
// -------------------------------------------------------------------------------------------

/// The read/write surface the daemon actually needs. Deliberately the minimum: if a criterion
/// cannot be expressed against this trait, it is not a criterion the product can rely on.
pub trait GridUnderTest {
    fn feed(&mut self, bytes: &[u8]);
    fn resize(&mut self, size: Size);
    /// Visible viewport, one row per string, trailing spaces trimmed.
    fn screen(&self) -> Vec<String>;
    /// `(row, col)`, 0-based, within the visible viewport.
    fn cursor(&self) -> (u16, u16);
    /// Viewport row indices changed since the last call to this method.
    fn damaged_rows(&mut self) -> Vec<usize>;
    fn label(&self) -> &'static str;
}

/// Drive a fixture through a grid. This is the ONLY driver — both crates get the identical
/// sequence of calls, which is what makes a difference in outcome a difference between crates.
pub fn run_fixture(grid: &mut dyn GridUnderTest, fixture: &Fixture) {
    for ev in &fixture.events {
        match ev {
            Ev::Output { .. } => grid.feed(&ev.bytes().expect("output bytes")),
            Ev::Resized { size, .. } => grid.resize(*size),
        }
    }
}

// -------------------------------------------------------------------------------------------
// Shared assertions
// -------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Outcome {
    pub failures: Vec<String>,
}

impl Outcome {
    pub fn ok(&self) -> bool {
        self.failures.is_empty()
    }
    fn check(&mut self, cond: bool, msg: String) {
        if !cond {
            self.failures.push(msg);
        }
    }
}

/// Apply a fixture's expectations to a grid that has already been fed it.
pub fn judge(grid: &dyn GridUnderTest, fixture: &Fixture) -> Outcome {
    let mut out = Outcome::default();
    let screen = grid.screen();

    out.check(
        screen.len() == fixture.expected.final_size.rows as usize,
        format!(
            "viewport has {} rows, fixture says {}",
            screen.len(),
            fixture.expected.final_size.rows
        ),
    );

    if let Some(want) = &fixture.expected.screen {
        for (i, w) in want.iter().enumerate() {
            let got = screen.get(i).map(String::as_str).unwrap_or("<missing>");
            out.check(
                got == w,
                format!("row {i}:\n    want |{w}|\n    got  |{got}|"),
            );
        }
    }

    if let Some([wr, wc]) = fixture.expected.cursor {
        let (gr, gc) = grid.cursor();
        out.check(
            (gr, gc) == (wr, wc),
            format!("cursor want ({wr},{wc}) got ({gr},{gc})"),
        );
    }

    if let Some(m) = &fixture.expected.markers {
        let mut order = Vec::new();
        for row in &screen {
            for name in &m.visible_in_order {
                let head = format!("{name}{}", m.head_suffix);
                if row.contains(&head) && !order.contains(name) {
                    order.push(name.clone());
                }
            }
        }
        out.check(
            &order == &m.visible_in_order,
            format!(
                "marker order:\n    want {:?}\n    got  {:?}",
                m.visible_in_order, order
            ),
        );
        for name in &m.visible_in_order {
            let head = format!("{name}{}", m.head_suffix);
            let n: usize = screen.iter().map(|r| count_occurrences(r, &head)).sum();
            out.check(
                n >= 1 && n <= m.max_occurrences,
                format!("marker {name} appears {n} time(s), allowed 1..={}", m.max_occurrences),
            );
        }
    }

    out
}

pub fn count_occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut n = 0;
    let mut at = 0;
    while let Some(i) = haystack[at..].find(needle) {
        n += 1;
        at += i + 1;
    }
    n
}

/// Escape a byte stream so it can be read in a terminal without executing it.
pub fn vis(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        match b {
            0x1b => s.push_str("<ESC>"),
            b'\r' => s.push_str("<CR>"),
            b'\n' => s.push_str("<LF>\n"),
            0x20..=0x7e => s.push(b as char),
            _ => {
                let _ = write!(s, "<{b:02x}>");
            }
        }
    }
    s
}

pub mod alacritty_grid;
pub mod wezterm_grid;
