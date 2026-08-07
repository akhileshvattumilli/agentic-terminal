//! Deriving the quiet band — task 2.9b round 2, decision **D5** and acceptance **A5**.
//!
//! Ruling R4 is *compute the band; do not pick a big number*, and 2.9b is forbidden from
//! inheriting either of 2.9a's two numbers. This file is the measurement that replaces them, and
//! it is committed as **a script plus its output** rather than as prose:
//!
//! - [`derive_the_quiet_band`] is the script. It is `#[ignore]`d because it spawns real shells and
//!   takes minutes; run it with
//!   `cargo test -p manifoldd --test quiet_band_derivation_2_9b -- --ignored derive`.
//! - Its output is committed at `tests/fixtures/input-state-2.9b/quiet-band/measurement.json`,
//!   with the rule and the reading written up beside it in `derivation.md`.
//! - [`the_committed_band_is_what_the_committed_measurement_implies`] is **not** ignored. It reads
//!   the committed JSON, re-applies the stated rule, and asserts the result equals
//!   [`input_state::QUIET_BAND`]. That is what stops the constant and its derivation from drifting
//!   apart: neither can be edited alone.
//!
//! # What quantity is being measured, and why it is not 2.9a's
//!
//! 2.9a's §7a reported *settle time* — how long after a spawn the last startup byte arrives — and
//! its review gate computed the real headroom at 891 ms against a claimed "~5x". Settle time is
//! the wrong quantity to size a band from. It bounds the answer only trivially, and it grows
//! without limit on a slow box (that section measured a single arm going 568 → 2050 → 4109 ms
//! *within one committed pass*, monotonically worsening).
//!
//! The quantity that actually decides whether a band is safe is the **largest gap between two
//! consecutive output events while the session was still going to produce more** — the longest
//! silence that is *not* quiescence. A band above that cannot mistake a pause inside a startup
//! burst for a settled session; a band below it can, and that is the false-wake failure. It is
//! also a quantity with a real distribution to sample rather than a single monotone drift.
//!
//! # What this measurement does NOT establish, stated rather than carried quietly
//!
//! One machine, one OS build, four arms, three runs each. The right tail of a startup-latency
//! distribution is unbounded — that is 2.9a §7a's finding and nothing here contradicts it — so
//! **no constant derived from any sample is safe on its own.** What makes the band safe is not its
//! size but the two structural rules around it, and decision D5's amendment says so explicitly:
//! rec 11.3(b) (never treat "not quiet" as evidence of `Running`) and rec 11.3(c) (a session is
//! unknown until it has been quiet once). Both are graded **argued** / **measured-once**, both are
//! load-bearing, and each has its own acceptance criterion and its own test in
//! `input_state_detect_2_9b.rs`. With both enforced, an under-sized band costs an `Unknown`, not a
//! false wake.

#![cfg(windows)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use manifoldd::input_state::{HEARTBEAT_MAX_AGE, QUIET_BAND};
use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
use manifoldd::spawn::SpawnSpec;
use protocol::daemon_msg::TermSize;

/// Where the committed measurement lives, relative to this crate.
const MEASUREMENT: &str = "tests/fixtures/input-state-2.9b/quiet-band/measurement.json";

/// The margin applied to the measured worst case.
///
/// **Direction: this multiplies a LOWER bound.** `max_gap` is the longest silence observed that was
/// *not* the end of output, so any band at or below it can classify mid-burst. The band must exceed
/// it, and the margin is how far.
///
/// Three, not two and not ten. Two leaves the band inside the spread a single arm showed *within
/// one pass* in 2.9a §7a (568 → 4109 ms, a 7x range); ten pushes the band past three seconds of
/// latency before a real wedge can be reported, which is the cost the other side pays. Three is
/// stated as a judgement between those two, not as a measurement — the measurement is the
/// distribution the margin is applied to.
const MARGIN: f64 = 3.0;

/// The band is rounded up to a multiple of this, so the committed constant is a number a human can
/// read and reason about against `HEARTBEAT_POLL`.
const ROUND_TO_MS: u64 = 500;

/// A floor, in units of [`HEARTBEAT_MAX_AGE`].
///
/// **Direction: a LOWER bound on the band, and it protects a claim made elsewhere.**
/// `HEARTBEAT_MAX_AGE`'s doc block states the band "will be at least an order of magnitude larger"
/// than it, because a verdict is read off an interval and the observer's staleness must be caught
/// far inside it. If a measurement ever implied a band below this, that paragraph would be false
/// and the safe reading is not "shrink the band" but "the two constants have collided" — so the
/// floor is applied and the collision is visible in the derivation output.
const FLOOR_IN_HEARTBEATS: u32 = 10;

/// One arm's one run.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Run {
    /// Longest silence between two output events that was **followed by more output**. The
    /// quantity the band is derived from.
    max_intra_gap_ms: u64,
    /// Milliseconds from subscribing to the last output event. 2.9a's *settle time*, recorded for
    /// comparability with §7a and **not** used by the rule.
    settle_ms: u64,
    output_events: u64,
    output_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Arm {
    program: String,
    args: Vec<String>,
    /// Whether the machine was deliberately loaded during this arm. Decision D5 requires at least
    /// one arm that is.
    loaded: bool,
    /// What this arm is here to catch, in one line.
    asserts: String,
    runs: Vec<Run>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Measurement {
    /// So a reader can tell a stale file from a fresh one without trusting a comment.
    measured_at_unix: u64,
    os_version: String,
    conpty_host: String,
    /// Busy threads the loaded arms ran, and where the number came from.
    load_threads: usize,
    /// The rule, spelled out in the artifact itself so the artifact is self-describing.
    rule: String,
    margin: f64,
    round_to_ms: u64,
    floor_in_heartbeats: u32,
    heartbeat_max_age_ms: u64,
    arms: BTreeMap<String, Arm>,
    /// The rule applied to `arms`, recomputed by the non-ignored test rather than trusted.
    derived_band_ms: u64,
}

impl Measurement {
    /// The rule, as code. **The single place it exists** — the regenerator and the checking test
    /// both call this, so "the constant matches its derivation" is a real comparison rather than
    /// two copies of the same arithmetic.
    fn apply_rule(&self) -> u64 {
        let worst = self
            .arms
            .values()
            .flat_map(|a| a.runs.iter())
            .map(|r| r.max_intra_gap_ms)
            .max()
            .unwrap_or(0);
        let scaled = (worst as f64 * self.margin).ceil() as u64;
        let rounded = scaled.div_ceil(self.round_to_ms) * self.round_to_ms;
        let floor = self.heartbeat_max_age_ms * u64::from(self.floor_in_heartbeats);
        rounded.max(floor)
    }

    fn worst_gap_ms(&self) -> u64 {
        self.arms
            .values()
            .flat_map(|a| a.runs.iter())
            .map(|r| r.max_intra_gap_ms)
            .max()
            .unwrap_or(0)
    }
}

// -------------------------------------------------------------------------------------------
// The check that ships — not ignored
// -------------------------------------------------------------------------------------------

/// **A5.** The band is not a number someone chose: it is the committed measurement put through the
/// committed rule, and this test is what says so on every run.
///
/// Three separate assertions, because they fail for three different reasons:
///
/// 1. The rule applied to the committed data equals [`QUIET_BAND`]. Editing either alone fails.
/// 2. The data is not empty and every arm ran. A rule applied to zero samples returns the floor,
///    and the floor is a plausible-looking number — so **the instrument check comes first**, or
///    "the band matches its derivation" would also be what an empty measurement file produces.
/// 3. At least one arm is marked `loaded`. Decision D5 requires a deliberately loaded sample and a
///    file without one satisfies the arithmetic just as well.
#[test]
fn the_committed_band_is_what_the_committed_measurement_implies() {
    let m = read_measurement();

    // (2) first: the instrument.
    assert!(
        !m.arms.is_empty(),
        "the committed measurement has no arms, so every number below is the rule applied to \
         nothing: {MEASUREMENT}"
    );
    let runs: usize = m.arms.values().map(|a| a.runs.len()).sum();
    assert!(
        runs >= m.arms.len(),
        "an arm in {MEASUREMENT} has no runs: {:?}",
        m.arms
    );
    assert!(
        m.worst_gap_ms() > 0,
        "every recorded intra-startup gap is zero, which means the harness recorded no gaps at \
         all rather than that the shells started instantly"
    );

    // (3) the loaded arm D5 requires.
    assert!(
        m.arms.values().any(|a| a.loaded),
        "no arm in {MEASUREMENT} was deliberately loaded; D5 requires one"
    );
    assert!(
        m.load_threads > 0,
        "the loaded arms ran zero busy threads, so they were not loaded: {}",
        m.load_threads
    );

    // (1) the band itself.
    let derived = m.apply_rule();
    assert_eq!(
        derived, m.derived_band_ms,
        "the committed `derived_band_ms` disagrees with the rule applied to the committed runs — \
         one of them was hand-edited"
    );
    assert_eq!(
        Duration::from_millis(derived),
        QUIET_BAND,
        "input_state::QUIET_BAND is not the rule applied to {MEASUREMENT}: worst intra-startup \
         gap {} ms x {} margin, rounded up to {} ms, floored at {} x HEARTBEAT_MAX_AGE",
        m.worst_gap_ms(),
        m.margin,
        m.round_to_ms,
        m.floor_in_heartbeats
    );

    // And the coupling `HEARTBEAT_MAX_AGE`'s docs assert in prose.
    assert!(
        QUIET_BAND >= HEARTBEAT_MAX_AGE * FLOOR_IN_HEARTBEATS,
        "the quiet band ({QUIET_BAND:?}) is not an order of magnitude above the observer's \
         staleness bound ({HEARTBEAT_MAX_AGE:?}); a verdict would be read off an interval inside \
         which a dead pump is not yet reported"
    );
    println!(
        "QUIET_BAND {QUIET_BAND:?} = ceil({} ms x {}) rounded to {} ms, floor {} x {:?}",
        m.worst_gap_ms(),
        m.margin,
        m.round_to_ms,
        m.floor_in_heartbeats,
        HEARTBEAT_MAX_AGE
    );
}

/// The measurement's own worst case, reported as a number and asserted to be *inside* the band.
///
/// Separate from the test above on purpose: that one checks the arithmetic, this one checks the
/// **margin is real** — that the band the arithmetic produced actually clears every sample the
/// harness took, with the achieved factor printed rather than claimed. 2.9a's §7a exists because a
/// margin was stated as "~5x" and was in fact 1.19x, and nothing in that leg would have noticed.
#[test]
fn the_band_clears_every_measured_gap_and_the_achieved_margin_is_reported() {
    let m = read_measurement();
    let worst = m.worst_gap_ms();
    let band = QUIET_BAND.as_millis() as u64;
    let achieved = band as f64 / worst as f64;
    println!(
        "worst measured intra-startup gap {worst} ms; band {band} ms; achieved margin {achieved:.2}x"
    );
    for (name, arm) in &m.arms {
        let arm_worst = arm.runs.iter().map(|r| r.max_intra_gap_ms).max().unwrap_or(0);
        let settles: Vec<u64> = arm.runs.iter().map(|r| r.settle_ms).collect();
        println!(
            "  {name}: loaded={} worst gap {arm_worst} ms, settle {settles:?} ms — {}",
            arm.loaded, arm.asserts
        );
    }
    assert!(
        worst < band,
        "the band does not clear its own measurement: worst gap {worst} ms, band {band} ms"
    );
    assert!(
        achieved >= MARGIN,
        "achieved margin {achieved:.2}x is below the stated {MARGIN}x — rounding cannot reduce it, \
         so the floor was applied and the stated rule no longer describes the constant"
    );
}

fn read_measurement() -> Measurement {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(MEASUREMENT);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the committed quiet-band measurement is missing ({}): {e} — A5 requires the \
             derivation be committed, and without it the constant is a chosen number",
            path.display()
        )
    });
    serde_json::from_str(&text).expect("the committed measurement is not valid JSON")
}

// -------------------------------------------------------------------------------------------
// The script — ignored, spawns real shells
// -------------------------------------------------------------------------------------------

/// How long a run waits for the session to stop producing output before it stops watching.
///
/// **Direction: an upper bound on what the run can observe.** A gap longer than this is recorded
/// as the end of output rather than as a gap, so the measurement *undercounts* `max_intra_gap_ms`
/// if a shell ever pauses longer than this and then speaks again. Set well above every settle
/// time 2.9a §7a recorded (worst 4109 ms) so that undercount cannot happen quietly at the scale
/// the evidence base knows about; if a run's `settle_ms` ever approaches this, the ceiling is what
/// to raise.
const OUTPUT_CEILING: Duration = Duration::from_secs(12);

/// Total cap per run, so a wedged shell cannot hang the harness.
const RUN_CAP: Duration = Duration::from_secs(45);

const RUNS_PER_ARM: usize = 3;

/// Regenerate `measurement.json`.
///
/// `cargo test -p manifoldd --test quiet_band_derivation_2_9b -- --ignored derive --nocapture`
#[test]
#[ignore = "spawns real shells and takes minutes; regenerates a committed artifact"]
fn derive_the_quiet_band() {
    let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the ConPTY host");
    println!("pinned host: {pinned}");

    let load_threads = std::thread::available_parallelism()
        .map(|n| n.get() * 2)
        .unwrap_or(8);

    let specs: Vec<(&str, &str, Vec<&str>, bool, &str)> = vec![
        (
            "cmd",
            "cmd.exe",
            vec![],
            false,
            "the default Windows shell; the shortest startup burst in the set",
        ),
        (
            "powershell",
            "powershell.exe",
            vec![],
            false,
            "profile loading, which is where 2.9a measured its 4109 ms outlier",
        ),
        (
            "powershell-noprofile",
            "powershell.exe",
            vec!["-NoProfile"],
            false,
            "the same host without profile work, to separate host startup from profile startup",
        ),
        (
            "powershell-loaded",
            "powershell.exe",
            vec![],
            true,
            "D5's deliberately loaded arm: the same startup with every core contended",
        ),
    ];

    let mut arms = BTreeMap::new();
    for (name, program, args, loaded, asserts) in specs {
        let mut runs = Vec::new();
        for run in 0..RUNS_PER_ARM {
            let load = loaded.then(|| Load::start(load_threads));
            let r = measure_one(&spawner, program, &args);
            drop(load);
            println!("{name} run {run}: {r:?}");
            runs.push(r);
        }
        arms.insert(
            name.to_string(),
            Arm {
                program: program.to_string(),
                args: args.iter().map(|s| s.to_string()).collect(),
                loaded,
                asserts: asserts.to_string(),
                runs,
            },
        );
    }

    let mut m = Measurement {
        measured_at_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_secs(),
        os_version: os_version(),
        conpty_host: pinned.to_string(),
        load_threads,
        rule: format!(
            "band = max(ceil_to_{ROUND_TO_MS}ms(max over all runs of max_intra_gap_ms x \
             {MARGIN}), {FLOOR_IN_HEARTBEATS} x HEARTBEAT_MAX_AGE)"
        ),
        margin: MARGIN,
        round_to_ms: ROUND_TO_MS,
        floor_in_heartbeats: FLOOR_IN_HEARTBEATS,
        heartbeat_max_age_ms: HEARTBEAT_MAX_AGE.as_millis() as u64,
        arms,
        derived_band_ms: 0,
    };
    m.derived_band_ms = m.apply_rule();

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(MEASUREMENT);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("creating the fixture dir");
    let json = serde_json::to_string_pretty(&m).expect("serializing");
    std::fs::write(&path, format!("{json}\n")).expect("writing the measurement");

    println!(
        "\nworst intra-startup gap {} ms across {} runs -> band {} ms\nwrote {}",
        m.worst_gap_ms(),
        m.arms.values().map(|a| a.runs.len()).sum::<usize>(),
        m.derived_band_ms,
        path.display()
    );
    println!(
        "**Set `input_state::QUIET_BAND` to {} ms.** The non-ignored test in this file fails \
         until you do.",
        m.derived_band_ms
    );
}

/// One spawn, watched through this file's **own** subscription.
///
/// Deliberately not through `InputState`: the module under test must not be the instrument that
/// sizes its own constant. `Terminal::subscribe()` supports independent subscribers, so this reads
/// the same event stream the module would and keeps its own timestamps.
fn measure_one(spawner: &PtySpawner, program: &str, args: &[&str]) -> Run {
    use manifoldd::registry::{teardown, Registry};
    use manifoldd::spawn::pty::PtyEvent;

    let registry = Registry::new();
    let info = registry
        .create(
            spawner,
            &SpawnSpec {
                program: program.into(),
                args: args.iter().map(|s| (*s).to_string()).collect(),
                cwd: None,
                size: TermSize::new(30, 120),
            },
        )
        .expect("spawning the session");
    let session = registry.get(info.id).expect("the session");
    let terminal = session.terminal().expect("a PTY-backed session").clone();
    let stream = terminal.subscribe();

    let started = Instant::now();
    let mut last_output: Option<Instant> = None;
    let mut gaps: Vec<Duration> = Vec::new();
    let mut output_events = 0u64;
    let mut output_bytes = 0u64;
    loop {
        if started.elapsed() > RUN_CAP {
            break;
        }
        match stream.recv_timeout(Duration::from_millis(50)) {
            Ok(PtyEvent::Output(bytes)) => {
                let now = Instant::now();
                if let Some(prev) = last_output {
                    // Every gap is pushed; the LAST one is the trailing quiet and is dropped
                    // below. That is what makes these gaps "silence followed by more output".
                    gaps.push(now.duration_since(prev));
                }
                last_output = Some(now);
                output_events += 1;
                output_bytes += bytes.len() as u64;
            }
            Ok(PtyEvent::Resized { .. }) => {}
            Err(_) => {
                if let Some(prev) = last_output {
                    if prev.elapsed() > OUTPUT_CEILING {
                        break;
                    }
                } else if started.elapsed() > OUTPUT_CEILING {
                    break;
                }
            }
        }
    }
    teardown(&session, None);

    Run {
        max_intra_gap_ms: gaps
            .iter()
            .map(|d| d.as_millis() as u64)
            .max()
            .unwrap_or(0),
        settle_ms: last_output
            .map(|t| t.duration_since(started).as_millis() as u64)
            .unwrap_or(0),
        output_events,
        output_bytes,
    }
}

/// Busy threads, so "loaded" is a thing that happened rather than a label.
struct Load {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Load {
    fn start(n: usize) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..n)
            .map(|_| {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    let mut x = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        for i in 0..200_000u64 {
                            x = x.wrapping_add(i).wrapping_mul(2_654_435_761);
                        }
                    }
                    std::hint::black_box(x);
                })
            })
            .collect();
        Load { stop, threads }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn os_version() -> String {
    std::process::Command::new("cmd")
        .args(["/c", "ver"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}
