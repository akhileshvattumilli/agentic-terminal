//! Task 2.7's PowerShell spike: what does Windows PowerShell actually put on the wire?
//!
//! `#[ignore]` by design. These spawn a real `powershell.exe` behind a real ConPTY, type into it,
//! and read back its raw bytes — they take seconds, they depend on what is installed on the
//! machine, and their output is *evidence for a decision*, not a regression gate. The decision
//! and the captured bytes are recorded in `daemon/spikes/osc133-powershell.md`; this file is the
//! instrument that produced them, kept in-tree so the numbers can be re-taken rather than
//! believed.
//!
//! Run with:
//!
//! ```text
//! cargo test -p manifoldd --test osc133_powershell_spike -- --ignored --nocapture
//! ```
//!
//! **The instrument is checked before anything concludes from it.** Every arm asserts that the
//! session produced output at all and that the tap dropped nothing, *before* reading anything
//! into an absence of OSC 133 marks. A wedged shell and a shell with no integration produce the
//! same empty mark count, and only the byte count tells them apart.

#![cfg(windows)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use manifoldd::osc133::{Anomaly, CommandEnvelope, Osc133Scanner, Outcome};
use manifoldd::registry::{teardown, Registry};
use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
use manifoldd::spawn::SpawnSpec;
use protocol::daemon_msg::TermSize;

/// 30x120 — the same narrow-viewport geometry task 2.6's re-validation used, so a capture taken
/// here is comparable with that record.
const SIZE: TermSize = TermSize {
    rows: 30,
    cols: 120,
};

/// How long to wait for the shell to go quiet after each command before typing the next one.
const QUIET: Duration = Duration::from_millis(900);
const OVERALL: Duration = Duration::from_secs(45);

// -------------------------------------------------------------------------------------------
// The three profiles under test
// -------------------------------------------------------------------------------------------

/// Verbatim from the Windows Terminal shell-integration tutorial's PowerShell section
/// (learn.microsoft.com/windows/terminal/tutorials/shell-integration, `ms.date` 2023-05-23).
///
/// **Including the `OSC 9;9;<cwd>` CWD report, deliberately.** An earlier version of this arm
/// dropped it as noise. That was wrong: `9;9` lands *between* `A` and the prompt text on every
/// healthy PowerShell prompt, so a scanner that mishandled a foreign OSC string would corrupt the
/// prompt span of every real session while passing a fixture that omitted it. It is in the
/// capture, and therefore in `tests/fixtures/osc133/powershell-wt-profile.json`.
///
/// **Note what it does NOT contain: any `C`.** The recipe emits `D` (for the previous command),
/// `A` and `B` from the `prompt` function, and PowerShell has no `PS0` equivalent — no hook that
/// runs after the line is submitted and before the command runs. That absence is the spike's
/// central finding, not an omission here.
const WT_DOCUMENTED_PROFILE: &str = r#"
$Global:__LastHistoryId = -1
function Global:__Terminal-Get-LastExitCode {
  if ($? -eq $True) { return 0 }
  $LastHistoryEntry = $(Get-History -Count 1)
  $IsPowerShellError = $Error[0].InvocationInfo.HistoryId -eq $LastHistoryEntry.Id
  if ($IsPowerShellError) { return -1 }
  return $LastExitCode
}
function Global:prompt {
  $gle = $(__Terminal-Get-LastExitCode);
  $LastHistoryEntry = $(Get-History -Count 1)
  if ($Global:__LastHistoryId -ne -1) {
    if ($LastHistoryEntry.Id -eq $Global:__LastHistoryId) {
      $out += "$([char]27)]133;D$([char]7)"
    } else {
      $out += "$([char]27)]133;D;$gle$([char]7)"
    }
  }
  $loc = $($executionContext.SessionState.Path.CurrentLocation);
  $out += "$([char]27)]133;A$([char]7)";
  $out += "$([char]27)]9;9;`"$loc`"$([char]7)";
  $out += "PS> ";
  $out += "$([char]27)]133;B$([char]7)";
  $Global:__LastHistoryId = $LastHistoryEntry.Id
  return $out
}
"#;

/// The documented profile plus the missing `C`, synthesised for this spike.
///
/// PSReadLine owns the Enter key, so the place a `PS0` would go is a key handler that emits
/// `OSC 133;C` and then delegates to `AcceptLine`. This is the arm that answers "*could* we have
/// full fidelity on PowerShell", separately from "does the documented recipe give it to us".
const WT_PROFILE_PLUS_C: &str = r#"
Set-PSReadLineKeyHandler -Chord Enter -ScriptBlock {
  [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
  [Console]::Write("$([char]27)]133;C$([char]7)")
}
"#;

// -------------------------------------------------------------------------------------------
// Capture
// -------------------------------------------------------------------------------------------

struct Capture {
    /// Raw bytes exactly as the pseudoconsole produced them.
    bytes: Vec<u8>,
    pinned: String,
    console_host_pid: u32,
    dropped: u64,
}

/// Spawn `powershell.exe`, optionally dot-source `setup` into it, type `commands`, and return
/// everything it printed.
///
/// `inherit_cursor` is off (the daemon's default, per the 2.4 amendment in `spawn/mod.rs`) and
/// `answer_dsr` is on. Both are recorded in the spike document: spike 2.2 §2's rule is that a
/// capture which does not name its host and flags is measuring the developer's machine.
fn capture(tag: &str, setup: &[&str], commands: &[&str]) -> Capture {
    let spawner = PtySpawner::new(ConPtyHost::System).expect("pinning the OS ConPTY host");
    let pinned = spawner.1.to_string();
    let spawner = spawner.0;

    let mut args: Vec<String> = vec!["-NoLogo".into(), "-NoProfile".into()];
    let mut script_path: Option<PathBuf> = None;
    if !setup.is_empty() {
        let path = std::env::temp_dir().join(format!(
            "pty27-{tag}-{}-{}.ps1",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros()
        ));
        std::fs::write(&path, setup.join("\n")).expect("writing the setup script");
        args.push("-NoExit".into());
        args.push("-Command".into());
        args.push(format!(". '{}'", path.display()));
        script_path = Some(path);
    }

    let spec = SpawnSpec {
        program: "powershell.exe".into(),
        args: args.clone(),
        cwd: None,
        size: SIZE,
    };

    let registry = Registry::new();
    let info = registry
        .create(&spawner, &spec)
        .expect("spawning powershell");
    let session = registry.get(info.id).expect("the session");
    let terminal = session.terminal().expect("a PTY session").clone();
    let console_host_pid = terminal.info().console_host_pid.unwrap_or(0);

    let deadline = Instant::now() + OVERALL;
    settle(&terminal, deadline);
    for c in commands {
        session
            .write_input(format!("{c}\r\n").as_bytes())
            .expect("typing into the session");
        settle(&terminal, deadline);
    }
    // Ask it to leave, then tear down whatever is left regardless.
    let _ = session.write_input(b"exit\r\n");
    settle(&terminal, deadline);

    let bytes = terminal.output().snapshot();
    let dropped = terminal.output().dropped_bytes();
    teardown(&session, None);
    if let Some(p) = script_path {
        let _ = std::fs::remove_file(p);
    }

    // Set `MANIFOLD_OSC133_DUMP=<dir>` to write each arm's raw capture there. This is how
    // `tests/fixtures/osc133/powershell-wt-profile.json` was built: the fixture is a real
    // capture, not a synthesis, and this is the button that re-takes it.
    if let Ok(dir) = std::env::var("MANIFOLD_OSC133_DUMP") {
        let out = PathBuf::from(dir).join(format!("{tag}.bin"));
        if let Err(e) = std::fs::write(&out, &bytes) {
            println!("dump to {} failed: {e}", out.display());
        } else {
            println!("dumped {} bytes to {}", bytes.len(), out.display());
        }
    }

    println!("--- {tag} ---");
    println!("program: powershell.exe {}", args.join(" "));
    println!("pinned host: {pinned}");
    println!("console host pid: {console_host_pid}");
    println!("inherit_cursor: false   answer_dsr: true   size: {SIZE}");
    println!("captured {} bytes, tap dropped {dropped}", bytes.len());

    Capture {
        bytes,
        pinned,
        console_host_pid,
        dropped,
    }
}

/// Wait until the session stops producing bytes for [`QUIET`].
fn settle(terminal: &Arc<dyn manifoldd::spawn::Terminal>, deadline: Instant) {
    let mut last = terminal.output().snapshot().len();
    let mut quiet_since = Instant::now();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(75));
        let now = terminal.output().snapshot().len();
        if now != last {
            last = now;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= QUIET {
            return;
        }
    }
}

/// Everything the scanner made of a capture, printed in a form that can be pasted into the spike
/// document without editing.
fn report(
    cap: &Capture,
) -> (
    Vec<CommandEnvelope>,
    Vec<Anomaly>,
    manifoldd::osc133::Osc133Stats,
) {
    // The instrument check, before any absence is interpreted. A wedged shell that printed
    // nothing and a shell with no OSC 133 integration both yield `marks: 0`.
    assert!(
        !cap.bytes.is_empty(),
        "the session produced no output at all — nothing can be concluded from its mark count"
    );
    assert_eq!(
        cap.dropped, 0,
        "the output tap dropped {} bytes; this capture has a hole in it",
        cap.dropped
    );
    assert!(!cap.pinned.is_empty());
    assert_ne!(cap.console_host_pid, 0, "no console host was recorded");

    let mut s = Osc133Scanner::new();
    s.feed(&cap.bytes);
    s.finish();
    let envelopes = s.drain_envelopes();
    let anomalies = s.drain_anomalies();
    let stats = s.stats();

    println!("stats: {stats:?}");
    println!("envelopes: {}", envelopes.len());
    for e in &envelopes {
        let show = |label: &str, span: Option<manifoldd::osc133::Span>| match span {
            Some(sp) => {
                let text = String::from_utf8_lossy(
                    &cap.bytes[sp.start as usize..(sp.end as usize).min(cap.bytes.len())],
                );
                let text: String = text.chars().take(160).collect();
                format!("{label}={:?}", text)
            }
            None => format!("{label}=<absent>"),
        };
        println!(
            "  #{} {:?} exit={:?} {} {} {}",
            e.id,
            e.outcome,
            e.exit,
            show("prompt", e.prompt),
            show("command", e.command),
            show("output", e.output),
        );
    }
    println!("anomalies: {anomalies:?}");
    // The raw bytes of every OSC 133 sequence, so the document can quote what was on the wire.
    for w in find_osc133(&cap.bytes) {
        println!("  wire: {w:?}");
    }
    (envelopes, anomalies, stats)
}

/// Every `ESC ] 133 ; ... <terminator>` in the capture, rendered readably. Independent of the
/// scanner on purpose — a scanner bug that dropped marks would otherwise be invisible in a report
/// produced by the scanner.
fn find_osc133(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let needle = b"\x1b]133;";
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            let mut end = None;
            while j < bytes.len() && j < i + 64 {
                if bytes[j] == 0x07 {
                    end = Some((j + 1, "BEL"));
                    break;
                }
                if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                    end = Some((j + 2, "ST"));
                    break;
                }
                j += 1;
            }
            match end {
                Some((e, term)) => {
                    let payload = String::from_utf8_lossy(
                        &bytes[i + 2..e - if term == "BEL" { 1 } else { 2 }],
                    );
                    out.push(format!("OSC {payload} {term} @{i}"));
                    i = e;
                }
                None => {
                    out.push(format!("OSC 133 UNTERMINATED @{i}"));
                    i += needle.len();
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

// -------------------------------------------------------------------------------------------
// Arm 1: what this machine's PowerShell does with no help
// -------------------------------------------------------------------------------------------

#[test]
#[ignore = "spike: spawns a real powershell.exe; run with --ignored --nocapture"]
fn arm1_bare_powershell_emits_no_osc133() {
    let cap = capture(
        "arm1-bare",
        &[],
        &["echo one", "cmd /c exit 3", "Write-Host two"],
    );
    let (envelopes, _, stats) = report(&cap);

    // The instrument ran (asserted in `report`), so this zero means something.
    assert_eq!(
        stats.marks, 0,
        "bare PowerShell emitted OSC 133 on its own — that would change the decision"
    );
    assert!(envelopes.is_empty());
    println!(
        "VERDICT arm1: {} bytes of real session output, {} OSC strings of any kind, 0 of them 133.",
        stats.bytes, stats.osc_strings
    );
}

// -------------------------------------------------------------------------------------------
// Arm 2: the documented Windows Terminal recipe
// -------------------------------------------------------------------------------------------

#[test]
#[ignore = "spike: spawns a real powershell.exe; run with --ignored --nocapture"]
fn arm2_the_documented_wt_profile_emits_a_b_and_d_but_never_c() {
    let cap = capture(
        "arm2-wt-profile",
        &[WT_DOCUMENTED_PROFILE],
        &["echo one", "cmd /c exit 3", "Write-Host two"],
    );
    let (envelopes, anomalies, stats) = report(&cap);

    assert!(stats.marks > 0, "the profile emitted nothing");
    let wire = find_osc133(&cap.bytes);
    assert!(
        wire.iter().any(|w| w.contains("133;A")),
        "no A on the wire: {wire:?}"
    );
    assert!(
        wire.iter().any(|w| w.contains("133;B")),
        "no B on the wire: {wire:?}"
    );
    assert!(
        wire.iter().any(|w| w.contains("133;D")),
        "no D on the wire: {wire:?}"
    );
    // The finding. Asserted, so that a future PowerShell or PSReadLine that DID emit `C` would
    // fail this test loudly instead of quietly making the spike document wrong.
    assert!(
        !wire.iter().any(|w| w.contains("133;C")),
        "a C appeared — the documented-profile caveat in the spike document is now stale: {wire:?}"
    );
    // Every envelope therefore closes out of `Editing`, which the scanner reports rather than
    // hides.
    assert!(
        anomalies
            .iter()
            .any(|a| matches!(a, Anomaly::FinishWithoutExecute { .. })),
        "the missing C was not reported: {anomalies:?}"
    );
    println!(
        "VERDICT arm2: {} marks, {} finished envelopes, {} FinishWithoutExecute anomalies.",
        stats.marks,
        envelopes
            .iter()
            .filter(|e| e.outcome == Outcome::Finished)
            .count(),
        anomalies
            .iter()
            .filter(|a| matches!(a, Anomaly::FinishWithoutExecute { .. }))
            .count()
    );
}

// -------------------------------------------------------------------------------------------
// Arm 3: the recipe plus a synthesised C
// -------------------------------------------------------------------------------------------

#[test]
#[ignore = "spike: spawns a real powershell.exe; run with --ignored --nocapture"]
fn arm3_a_psreadline_enter_handler_supplies_the_missing_c() {
    let cap = capture(
        "arm3-wt-profile-plus-c",
        &[WT_DOCUMENTED_PROFILE, WT_PROFILE_PLUS_C],
        &[
            "echo one",
            "cmd /c exit 3",
            "Write-Host two",
            // A PowerShell-level error rather than a child's exit code. The documented
            // `__Terminal-Get-LastExitCode` reports `-1` for these, which is the only reason
            // `ExitStatus::Code` is signed — measured here rather than assumed from the doc.
            "Get-Item nosuchfile-pty27",
        ],
    );
    let (envelopes, anomalies, stats) = report(&cap);

    let wire = find_osc133(&cap.bytes);
    assert!(
        wire.iter().any(|w| w.contains("133;C")),
        "the Enter handler did not fire: {wire:?}"
    );
    assert!(
        wire.iter().any(|w| w.contains("133;D;-1")),
        "no negative exit code was emitted; ExitStatus::Code's signedness is unmeasured: {wire:?}"
    );
    assert!(
        envelopes
            .iter()
            .any(|e| e.exit == manifoldd::osc133::ExitStatus::Code(-1)),
        "the scanner did not parse the negative code"
    );
    println!(
        "VERDICT arm3: {} marks, {} finished envelopes, anomalies {:?}",
        stats.marks,
        envelopes
            .iter()
            .filter(|e| e.outcome == Outcome::Finished)
            .count(),
        anomalies
    );
}
