//! `mfd init` and `mfd uninstall` — registering and deregistering Manifold with Claude Code.
//!
//! # Everything in this file is user-scope. None of it is project-local.
//!
//! Task 1.0 found that an **untrusted workspace ignores `permissions.allow` but still executes
//! project-local hooks**. A project-local settings file is therefore a code-execution vector that
//! does not wait for the trust dialog, while the permission half of the same file does. Manifold
//! is a terminal *layer*; it has no business adding one more such file to the world, and no
//! business editing the repositories it observes. So the hook registration goes in
//! `<config>/settings.json` and the MCP registration in `~/.claude.json`, both user-scope, and
//! there is no code path here that writes a `.claude/settings.json` or `.mcp.json` under a
//! project. `init_never_writes_project_local_config` asserts it.
//!
//! # The registration shape is a probe result, not a preference
//!
//! `hooks/settings-example.json` is the frozen reference and every clause below has a probe behind
//! it. Four are load-bearing enough to restate:
//!
//! - **Both events.** `PostToolUse` is success-only; a non-zero exit fires `PostToolUseFailure`.
//!   Registering only the first silently loses every failing command.
//! - **`if` on the hook ENTRY, never on the matcher group.** On the group it is silently ignored,
//!   which is invisible from outside — hence [`the_if_predicate_is_on_the_hook_entry`].
//! - **N single-rule entries, one per prefix.** There is no multi-rule `if`. An array-valued `if`
//!   **silently invalidates the entire settings file** — every hook stops firing, nothing reports
//!   it, and it presents exactly as "Manifold isn't installed". A pipe-joined string parses and
//!   matches nothing. This is the most dangerous misconfiguration in the phase, so the emitted
//!   shape is asserted rather than trusted.
//! - **Forward slashes in `command`.** CC wraps every hook in `bash -c`, and an unquoted backslash
//!   path silently never fires. A path containing a space must additionally be quoted, and a
//!   quoted backslash path does fire — but the example emits unquoted, so forward slashes are the
//!   rule and quoting is layered on top for spaces.
//!
//! The success hook ships **with** `if` and the failure hook **without**. That asymmetry is
//! deliberate: the four prefixes measured 4/4 = 100% against the frozen corpus, clearing the
//! pre-committed 80% bar, while failures are rare enough that predicating them would buy no
//! latency and would silently drop failure telemetry for every unlisted command.
//!
//! **The allowlist is not widened here.** It cannot match `npx jest`, `./ci.sh`, `make` or
//! `pytest`, which is a known gap and open decision #1 in `docs/p1-open-decisions.md`. Widening it
//! costs latency on more commands and forces the coverage gate to be re-measured, so it belongs to
//! the owner.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// The four measured prefixes. **Do not extend** — see the module doc.
pub const IF_PREFIXES: &[&str] = &["Bash(cargo *)", "Bash(git *)", "Bash(docker *)", "Bash(npm *)"];

/// Seconds. Short enough that a hung hook cannot stall the user's command.
const HOOK_TIMEOUT: u64 = 10;

/// Frozen by the owner. The MCP server is registered under exactly this name.
pub const MCP_SERVER_NAME: &str = "manifold";

/// What a run of `init` or `uninstall` did, so the caller can print it and tests can assert it
/// without re-reading the filesystem.
#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<String>,
}

impl Report {
    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }
}

/// Claude Code's user-scope configuration directory.
///
/// `CLAUDE_CONFIG_DIR` wins when set, which is what lets every test in this file run against a
/// scratch directory instead of the developer's own configuration.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    home_dir().map(|h| h.join(".claude"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(PathBuf::from)
}

pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

/// Where `claude mcp add --scope user` records servers.
///
/// At the home root, not inside `.claude/` — except under `CLAUDE_CONFIG_DIR`, where Claude Code
/// relocates it alongside the rest of the configuration. **The relocated case is inferred from the
/// variable's purpose, not live-probed**, because probing it means writing to a real Claude Code
/// configuration. It is only ever read here (`mfd init` shells out to `claude mcp add` to write),
/// so the cost of being wrong is a missed detection and a duplicate-registration warning, not a
/// corrupted config.
pub fn claude_json_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join(".claude.json"));
        }
    }
    home_dir().map(|h| h.join(".claude.json"))
}

/// A path as a user should read it: forward slashes, whatever the platform.
///
/// `Path::display()` joins with the OS separator, so a `CLAUDE_CONFIG_DIR` written with forward
/// slashes prints as `C:/Users/me/config\settings.json` — which reads as corruption, and lands in
/// a `rm -rf` line this file tells the user to paste. Both binaries already normalize the hook
/// `command` for the same reason.
fn show(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Render a filesystem path for a hook `command` string.
///
/// Two rules, both from probe P4's write-up:
///
/// - **Forward slashes always.** CC runs hooks through `bash -c`, and bash eats a backslash before
///   an ordinary character, so `C:\Users\…\mfd.exe` silently resolves to nothing and the hook
///   never fires — with no error anywhere.
/// - **Quote when the path contains a space**, which is the ordinary case on Windows
///   (`C:/Program Files/…`). Without quoting bash splits the path into two arguments; with it, the
///   whole path survives.
pub fn hook_command(exe: &Path) -> String {
    let path = exe.to_string_lossy().replace('\\', "/");
    if path.contains(' ') {
        format!("\"{path}\" hook post")
    } else {
        format!("{path} hook post")
    }
}

/// Is this hook entry one of Manifold's?
///
/// Matched on the `command` string rather than on a marker key of our own. Claude Code's settings
/// schema is not documented as extensible, and probe P4c established that an unexpected shape in
/// this file can silently invalidate **the whole thing** — so adding a custom field to identify
/// our entries would risk the exact catastrophic, unreported failure the registration is careful
/// to avoid. A suffix match also recognizes a registration left by an *older install at a
/// different path*, which is what makes both re-init and uninstall clean up after a moved binary.
fn is_manifold_hook(entry: &Value) -> bool {
    let Some(cmd) = entry.get("command").and_then(Value::as_str) else {
        return false;
    };
    // Split the subcommand off FIRST, then unquote what remains. Unquoting the whole string does
    // not work: a quoted path leaves the closing quote in the middle
    // (`"C:/Program Files/m/mfd.exe" hook post`), and a trailing-quote trim never sees it.
    let Some(path) = cmd.trim().strip_suffix(" hook post") else {
        return false;
    };
    let path = path.trim().trim_matches('"').replace('\\', "/");
    // The final path component, so `/usr/bin/notmfd` is not mistaken for ours.
    let name = path.rsplit('/').next().unwrap_or(&path);
    name == "mfd" || name == "mfd.exe"
}

/// Build the `hooks` document Manifold registers, given the resolved command string.
///
/// Separated from any I/O so the emitted shape can be asserted directly. The shape is the part
/// that fails silently when it is wrong, so it is the part worth testing hardest.
pub fn hook_entries(command: &str) -> (Value, Value) {
    // N SINGLE-RULE entries. Never an array-valued `if`: that silently invalidates the entire
    // settings file. Never a pipe-joined one: it parses and matches nothing.
    let success: Vec<Value> = IF_PREFIXES
        .iter()
        .map(|rule| {
            json!({
                "type": "command",
                // On the ENTRY, not on the matcher group. On the group it is silently ignored.
                "if": rule,
                "command": command,
                "timeout": HOOK_TIMEOUT,
            })
        })
        .collect();

    // No `if`. Failures are rare, so predicating them buys no latency, and an allowlist here would
    // silently drop failure telemetry for every unlisted command.
    let failure = vec![json!({
        "type": "command",
        "command": command,
        "timeout": HOOK_TIMEOUT,
    })];

    (
        json!([{ "matcher": "Bash", "hooks": success }]),
        json!([{ "matcher": "Bash", "hooks": failure }]),
    )
}

/// Merge Manifold's entries into `doc`, removing any previous ones first.
///
/// Removing first is what supplies idempotence: a second `init` cannot append a duplicate, and a
/// re-init after the binary moved replaces the stale path rather than racing it.
///
/// Refuses rather than overwrites when the document's shape is not what the schema says. `hooks`
/// that is not an object, or an event key that is not an array, is configuration this code does
/// not understand — and the posture everywhere else in this file, and in the hook path, is that
/// anything unrecognized is left alone. Silently replacing it would discard whatever the user
/// meant by it, which is the same failure the empty-array bug above produced by a different
/// route.
fn merge_hooks(doc: &mut Value, command: &str) -> Result<(), String> {
    strip_hooks(doc);
    let (success, failure) = hook_entries(command);

    let root = doc.as_object_mut().expect("caller guarantees an object");
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    if !hooks.is_object() {
        return Err(format!(
            "`hooks` is {}, not an object; refusing to replace it",
            kind_of(hooks)
        ));
    }
    let hooks = hooks.as_object_mut().unwrap();

    for (event, ours) in [("PostToolUse", success), ("PostToolUseFailure", failure)] {
        let list = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        let Some(list) = list.as_array_mut() else {
            return Err(format!(
                "`hooks.{event}` is {}, not an array; refusing to replace it",
                kind_of(list)
            ));
        };
        // Adopt the user's existing `Bash` group — but only if it is NOT empty.
        //
        // # The asymmetry is the fix, and it is not arbitrary
        //
        // Adopting a NON-EMPTY group is what keeps a user's own Bash hook firing from the same
        // group as ours instead of being split across two, and uninstall gives it back untouched:
        // `strip_hooks` removes our entries, the group is left non-empty, and nothing else
        // happens to it.
        //
        // Adopting an EMPTY one is a trap, because it creates a third state that "emptied by us"
        // cannot see: the group *arrived* empty, we filled it, and on uninstall we empty it again
        // — at which point `took > 0 && entries.is_empty()` is true and we delete a group we did
        // not create. Reproduced: a settings file holding a `Read` group and an empty `Bash` group
        // lost the `Bash` group across an init/uninstall round trip, and a file whose only content
        // was an empty `Bash` group was DELETED. Same data-loss shape as the empty-array bug
        // `strip_hooks` was rewritten for, reached through a narrower door.
        //
        // So an empty group is left exactly as found and our entries go in a group of our own,
        // which uninstall then removes because it genuinely created it.
        //
        // **Cost, stated because it is an unprobed shape:** in that one case the file ends up with
        // two `matcher: "Bash"` groups under the event. The settings schema is a LIST of groups
        // and nothing documents matchers as unique — merging settings from several sources would
        // produce this naturally — but it was not exercised by any task-1.0 probe. The failure
        // direction if CC dislikes it is that hooks do not fire, i.e. Manifold looks uninstalled,
        // which is the fail-open direction. That is strictly better than the alternative on offer,
        // which is deleting the user's configuration. The user's group is empty and therefore
        // inert either way, so nothing of theirs stops working.
        let ours_group = ours.as_array().unwrap()[0].clone();
        let ours_hooks = ours_group["hooks"].as_array().unwrap().clone();
        let adoptable = list.iter_mut().find(|g| {
            g.get("matcher").and_then(Value::as_str) == Some("Bash")
                && g.get("hooks")
                    .and_then(Value::as_array)
                    .map(|h| !h.is_empty())
                    .unwrap_or(false)
        });
        match adoptable {
            Some(group) => {
                if let Some(entries) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    entries.extend(ours_hooks);
                }
            }
            None => list.push(ours_group),
        }
    }
    Ok(())
}

/// A JSON value's type name, for a refusal message that tells the user what we found.
fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Remove every Manifold hook entry from `doc`, plus **only the containers this call emptied**.
///
/// Returns the number of entries removed.
///
/// # "Emptied by us", not "empty"
///
/// The distinction is the whole function, and getting it wrong destroys user configuration.
///
/// An earlier revision purged every empty array under `hooks`, then removed `hooks` if that left
/// it bare — which is fine when the only empty arrays are ones we just created, and catastrophic
/// otherwise. A settings file containing nothing but `{"hooks": {"PreToolUse": [], "Stop": []}}`
/// has no Manifold entries at all, yet `mfd uninstall` reported "no Manifold hooks were
/// registered" and **deleted the file**: the purge dropped both of the user's keys, `hooks` went
/// empty, `hooks` was removed, the document became `{}`, and the empty-document rule then removed
/// it from disk. `mfd init` had the same bug in the other direction, silently dropping
/// `"PreToolUse": []` on the way in and never restoring it — a literal violation of the
/// diff-clean claim.
///
/// So every removal below is conditioned on this call having taken something out of that exact
/// container:
///
/// - a matcher group is dropped only if we removed an entry from it **and** that left it empty;
/// - an event key is dropped only if we removed something under it **and** that left it empty;
/// - `hooks` is dropped only if we removed something at all **and** that left it empty.
///
/// A user's empty array is left exactly where it was found. It is theirs, it costs nothing, and
/// an uninstaller does not get to tidy it.
fn strip_hooks(doc: &mut Value) -> usize {
    let Some(root) = doc.as_object_mut() else {
        return 0;
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return 0;
    };
    let mut removed = 0;
    let mut emptied_events: Vec<String> = Vec::new();

    for event in ["PostToolUse", "PostToolUseFailure"] {
        let Some(list) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut removed_here = 0;
        list.retain_mut(|group| {
            let Some(entries) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = entries.len();
            entries.retain(|e| !is_manifold_hook(e));
            let took = before - entries.len();
            removed_here += took;
            // Keep the group unless THIS call is what emptied it. A group that arrived empty
            // stays: we did not put it there and it is not ours to remove.
            !(took > 0 && entries.is_empty())
        });
        removed += removed_here;
        if removed_here > 0 && list.is_empty() {
            emptied_events.push(event.to_string());
        }
    }

    for event in emptied_events {
        hooks.remove(&event);
    }
    if removed > 0 && hooks.is_empty() {
        root.remove("hooks");
    }
    removed
}

/// Read a JSON document, treating "absent" and "empty" as an empty object.
///
/// A parse failure is an **error**, not an empty document: silently replacing a settings file we
/// could not understand would destroy configuration we were only asked to add one entry to.
fn read_doc(path: &Path) -> io::Result<Value> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Value::Object(Map::new())),
        Ok(text) => serde_json::from_str(&text).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not valid JSON ({e}); refusing to overwrite it", path.display()),
            )
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e),
    }
}

/// Write `doc` to `path`, but **only if it differs from what is already there**.
///
/// The no-op short-circuit is not an optimization. Re-running `init`, or running `uninstall` when
/// Manifold was never installed, must leave the file byte-identical — including its indentation
/// and any trailing newline, which a re-serialization would normalize even when the content is
/// unchanged. Returns whether anything was written.
fn write_if_changed(path: &Path, doc: &Value) -> io::Result<bool> {
    let rendered = format!("{}\n", serde_json::to_string_pretty(doc)?);
    if let Ok(existing) = fs::read_to_string(path) {
        // Compared semantically, not byte-wise. A byte comparison is strictly weaker — anything it
        // catches this catches too — and it would miss the case that matters most: a settings file
        // indented differently from our renderer, holding no Manifold entries, which `uninstall`
        // must leave alone rather than silently reformat. An earlier revision had both, and the
        // byte check was unreachable in every scenario a test could construct.
        if serde_json::from_str::<Value>(&existing).map(|v| &v == doc).unwrap_or(false) {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, rendered)?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// MCP registration
// ---------------------------------------------------------------------------------------------

/// What inspecting `~/.claude.json` found for our server name.
#[derive(Debug, PartialEq)]
pub enum McpState {
    Absent,
    /// Registered, and pointing where we would point it.
    Current,
    /// Registered under our name but running something else — an older path, most likely.
    Stale(String),
}

/// Read-only inspection of the user-scope MCP registry.
///
/// **Read-only on purpose.** `~/.claude.json` holds the user's entire Claude Code state, and a
/// full JSON round-trip through this process to add one key risks far more than it saves.
/// Detection here plus `claude mcp add` for the write means Claude Code stays the only writer of
/// its own registry — which also supplies the idempotence `claude mcp add` lacks on its own,
/// since we simply do not call it when the server is already there.
pub fn mcp_state(path: &Path, want_command: &str) -> McpState {
    let Ok(doc) = read_doc(path) else {
        return McpState::Absent;
    };
    let Some(entry) = doc.pointer(&format!("/mcpServers/{MCP_SERVER_NAME}")) else {
        return McpState::Absent;
    };
    let found = entry.get("command").and_then(Value::as_str).unwrap_or_default();
    if found == want_command {
        McpState::Current
    } else {
        McpState::Stale(found.to_string())
    }
}

/// The `mfd-mcp` binary that ships beside `mfd`.
pub fn mcp_binary(exe: &Path) -> PathBuf {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    exe.parent()
        .unwrap_or(Path::new("."))
        .join(format!("mfd-mcp{ext}"))
}

// ---------------------------------------------------------------------------------------------
// entry points
// ---------------------------------------------------------------------------------------------

/// Register the hooks, and report on the MCP server.
///
/// The hook half is performed; the MCP half is **detected and reported**, with the exact command
/// to run printed when a write is needed. Running `claude mcp add` from inside `mfd init` is a
/// reasonable next step and a deliberate non-goal for P1: it would make `init` depend on the
/// `claude` CLI being on PATH and on its argument grammar, both of which can change under us,
/// while printing the command costs the user one paste and cannot go wrong.
pub fn init(exe: &Path) -> io::Result<Report> {
    let mut report = Report::default();
    let settings = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))?;

    let command = hook_command(exe);
    let mut doc = read_doc(&settings)?;
    if !doc.is_object() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a JSON object; refusing to overwrite it", show(&settings)),
        ));
    }
    merge_hooks(&mut doc, &command).map_err(|why| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {why}", show(&settings)),
        )
    })?;
    let wrote = write_if_changed(&settings, &doc)?;
    report.say(format!(
        "{} {}",
        if wrote { "registered hooks in" } else { "hooks already registered in" },
        show(&settings)
    ));
    report.say(format!(
        "  PostToolUse: {} single-rule entries ({})",
        IF_PREFIXES.len(),
        IF_PREFIXES.join(", ")
    ));
    report.say("  PostToolUseFailure: 1 entry, no predicate (failures must never be filtered)");

    let mcp_bin = mcp_binary(exe);
    let mcp_cmd = mcp_bin.to_string_lossy().replace('\\', "/");
    if !mcp_bin.exists() {
        report.say(format!(
            "WARNING: {mcp_cmd} is missing. Without it the shaping hook still runs, but nothing \
             can recover what it elides. Both binaries ship together; install the pair."
        ));
    }
    match claude_json_path() {
        Some(p) => match mcp_state(&p, &mcp_cmd) {
            McpState::Current => report.say(format!("MCP server `{MCP_SERVER_NAME}` already registered")),
            McpState::Absent => report.say(format!(
                "MCP server `{MCP_SERVER_NAME}` is not registered. Run:\n  \
                 claude mcp add --scope user {MCP_SERVER_NAME} {mcp_cmd}"
            )),
            McpState::Stale(old) => report.say(format!(
                "MCP server `{MCP_SERVER_NAME}` points at {old}, not {mcp_cmd}. To repoint it:\n  \
                 claude mcp remove --scope user {MCP_SERVER_NAME}\n  \
                 claude mcp add --scope user {MCP_SERVER_NAME} {mcp_cmd}"
            )),
        },
        None => report.say("could not locate ~/.claude.json to check the MCP registration"),
    }

    report.say(String::new());
    report.say("Manifold shapes output only for the four command prefixes above. Set");
    report.say("MANIFOLD_DISABLE=1 to turn it off without uninstalling.");
    Ok(report)
}

/// Deregister the hooks and tell the user how to deregister the MCP server.
///
/// **The buffer store is never deleted.** `~/.manifold/buf` is the user's own local record of
/// their command output, and removing it is not a decision an uninstaller gets to make silently.
/// The path and the command are printed instead.
pub fn uninstall() -> io::Result<Report> {
    let mut report = Report::default();
    let settings = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))?;

    let mut doc = read_doc(&settings)?;
    let removed = strip_hooks(&mut doc);
    write_if_changed(&settings, &doc)?;

    if removed == 0 {
        report.say(format!("no Manifold hooks were registered in {}", show(&settings)));
    } else {
        report.say(format!(
            "removed {removed} hook {} from {}",
            if removed == 1 { "entry" } else { "entries" },
            show(&settings)
        ));
    }
    // Removed only when the file is PROVABLY all-Manifold: this call took something out, and what
    // it took out was everything there was. `removed > 0` is the load-bearing half and it is not
    // redundant with the emptiness check — a file that was already `{}`, or that held only the
    // user's own empty arrays, reaches this line with an empty document and **must survive**.
    // That is the shape of the bug this condition was added to fix: uninstall printed "no Manifold
    // hooks were registered" and then deleted the user's file.
    //
    // The no-fossil property is therefore scoped, deliberately: it applies to a file this install
    // created and nothing else. Leaving a user's near-empty file in place is a strictly better
    // error than deleting configuration we did not write.
    if removed > 0 && doc.as_object().map(Map::is_empty).unwrap_or(false) {
        fs::remove_file(&settings)?;
        report.say(format!("removed {} (it held nothing else)", show(&settings)));
    }

    report.say(format!(
        "to deregister the MCP server:\n  claude mcp remove --scope user {MCP_SERVER_NAME}"
    ));
    match protocol::buf::root() {
        Some(root) => report.say(format!(
            "your stored command output is LEFT IN PLACE at {}\n  \
             remove it yourself if you want it gone: rm -rf {}",
            show(&root),
            show(&root)
        )),
        None => report.say("no buffer store directory could be resolved"),
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_if_predicate_is_on_the_hook_entry_and_never_on_the_matcher_group() {
        let (success, _) = hook_entries("/x/mfd hook post");
        let group = &success[0];
        assert!(
            group.get("if").is_none(),
            "an `if` on the matcher GROUP is silently ignored — the hook would fire for every \
             Bash command and nothing would report it"
        );
        for entry in group["hooks"].as_array().unwrap() {
            assert!(entry.get("if").is_some(), "a hook entry lost its predicate: {entry}");
        }
    }

    /// The single most dangerous misconfiguration in the phase: an array-valued `if` silently
    /// invalidates the WHOLE settings file — every hook stops, nothing is reported, and it
    /// presents exactly as "Manifold isn't installed".
    #[test]
    fn every_if_is_a_single_rule_string() {
        let (success, _) = hook_entries("/x/mfd hook post");
        let entries = success[0]["hooks"].as_array().unwrap();
        assert_eq!(entries.len(), IF_PREFIXES.len(), "one entry per prefix");
        for entry in entries {
            let predicate = &entry["if"];
            assert!(
                predicate.is_string(),
                "`if` must be a single rule STRING, got {predicate}"
            );
            let s = predicate.as_str().unwrap();
            assert!(!s.contains('|'), "a pipe-joined `if` parses and matches nothing: {s:?}");
            assert!(IF_PREFIXES.contains(&s), "unexpected rule {s:?} — the allowlist is fixed");
        }
    }

    #[test]
    fn the_failure_hook_ships_without_a_predicate() {
        let (_, failure) = hook_entries("/x/mfd hook post");
        let entries = failure[0]["hooks"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(
            entries[0].get("if").is_none(),
            "an allowlist on the failure hook silently drops failure telemetry for every \
             unlisted command"
        );
    }

    #[test]
    fn the_command_path_uses_forward_slashes_and_quotes_only_when_it_must() {
        let plain = hook_command(Path::new(r"C:\Users\me\.local\bin\mfd.exe"));
        assert_eq!(plain, "C:/Users/me/.local/bin/mfd.exe hook post");
        assert!(!plain.contains('\\'), "a backslash path silently never fires");

        let spaced = hook_command(Path::new(r"C:\Program Files\manifold\mfd.exe"));
        assert_eq!(spaced, "\"C:/Program Files/manifold/mfd.exe\" hook post");
    }

    #[test]
    fn the_allowlist_is_exactly_the_four_measured_prefixes() {
        // Widening it is open decision #1 and belongs to the owner: it costs latency on more
        // commands and forces the >=80% coverage gate to be re-measured and re-committed.
        assert_eq!(
            IF_PREFIXES,
            ["Bash(cargo *)", "Bash(git *)", "Bash(docker *)", "Bash(npm *)"]
        );
    }

    #[test]
    fn merging_twice_yields_exactly_one_registration() {
        let mut doc = json!({});
        merge_hooks(&mut doc, "/x/mfd hook post").unwrap();
        let once = doc.clone();
        merge_hooks(&mut doc, "/x/mfd hook post").unwrap();
        assert_eq!(doc, once, "a second merge duplicated the registration");
    }

    #[test]
    fn merging_preserves_a_users_own_hooks_and_stripping_gives_them_back() {
        let original = json!({
            "permissions": { "allow": ["Bash(ls *)"] },
            "hooks": {
                "PostToolUse": [
                    { "matcher": "Bash", "hooks": [
                        { "type": "command", "command": "/usr/local/bin/their-logger" }
                    ]},
                    { "matcher": "Read", "hooks": [
                        { "type": "command", "command": "/usr/local/bin/read-audit" }
                    ]}
                ],
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": "/usr/local/bin/greet" }] }
                ]
            }
        });

        let mut doc = original.clone();
        merge_hooks(&mut doc, "/x/mfd hook post").unwrap();
        // Their hooks are still there, in the same group.
        let bash_group = &doc["hooks"]["PostToolUse"][0];
        assert_eq!(bash_group["hooks"][0]["command"], "/usr/local/bin/their-logger");
        assert_eq!(bash_group["hooks"].as_array().unwrap().len(), 1 + IF_PREFIXES.len());
        assert_eq!(doc["permissions"]["allow"][0], "Bash(ls *)");

        strip_hooks(&mut doc);
        assert_eq!(doc, original, "uninstall did not revert cleanly");
    }

    /// The fossil case: uninstalling from a file where Manifold was the only hook must leave no
    /// empty containers behind.
    #[test]
    fn stripping_the_only_hooks_removes_the_containers_too() {
        let mut doc = json!({ "model": "opus" });
        merge_hooks(&mut doc, "/x/mfd hook post").unwrap();
        assert!(doc.get("hooks").is_some());
        let removed = strip_hooks(&mut doc);
        assert_eq!(removed, IF_PREFIXES.len() + 1);
        assert_eq!(doc, json!({ "model": "opus" }), "an empty container survived: {doc}");
    }

    /// A registration left by an older install at a different path must be recognized, or re-init
    /// accumulates duplicates and uninstall leaves the stale one firing at a binary that may no
    /// longer exist.
    #[test]
    fn a_registration_from_a_moved_binary_is_still_recognized_as_ours() {
        let mut doc = json!({});
        merge_hooks(&mut doc, "/old/path/mfd hook post").unwrap();
        merge_hooks(&mut doc, "/new/path/mfd hook post").unwrap();
        let entries = doc["hooks"]["PostToolUse"][0]["hooks"].as_array().unwrap();
        assert_eq!(entries.len(), IF_PREFIXES.len(), "the stale path was left behind: {entries:#?}");
        assert_eq!(entries[0]["command"], "/new/path/mfd hook post");
        // Including the quoted form, which is what a spaced path produces.
        assert!(is_manifold_hook(&json!({ "command": "\"C:/Program Files/m/mfd.exe\" hook post" })));
        assert!(is_manifold_hook(&json!({ "command": r"C:\Users\me\mfd.exe hook post" })));
        assert!(!is_manifold_hook(&json!({ "command": "/usr/bin/something-else" })));
        // A different binary that merely ends in the same letters is not ours.
        assert!(!is_manifold_hook(&json!({ "command": "/usr/bin/notmfd hook post" })));
        // Nor is our binary invoked for something other than the hook.
        assert!(!is_manifold_hook(&json!({ "command": "/x/mfd shape" })));
    }

    #[test]
    fn mcp_state_distinguishes_absent_current_and_stale() {
        let dir = std::env::temp_dir().join(format!("mfd-init-mcp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".claude.json");

        assert_eq!(mcp_state(&path, "/x/mfd-mcp"), McpState::Absent);

        fs::write(&path, json!({ "mcpServers": { "other": { "command": "/y" } } }).to_string()).unwrap();
        assert_eq!(mcp_state(&path, "/x/mfd-mcp"), McpState::Absent);

        fs::write(
            &path,
            json!({ "mcpServers": { "manifold": { "command": "/x/mfd-mcp" } } }).to_string(),
        )
        .unwrap();
        assert_eq!(mcp_state(&path, "/x/mfd-mcp"), McpState::Current);

        fs::write(
            &path,
            json!({ "mcpServers": { "manifold": { "command": "/old/mfd-mcp" } } }).to_string(),
        )
        .unwrap();
        assert_eq!(mcp_state(&path, "/x/mfd-mcp"), McpState::Stale("/old/mfd-mcp".into()));

        fs::remove_dir_all(&dir).ok();
    }

    /// An unparseable settings file must abort, not be replaced. It is the user's configuration,
    /// and we were only asked to add an entry to it.
    #[test]
    fn an_unparseable_settings_file_is_refused_rather_than_overwritten() {
        let dir = std::env::temp_dir().join(format!("mfd-init-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, "{ this is not json").unwrap();

        let err = read_doc(&path).expect_err("must not be treated as empty");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ this is not json");

        fs::remove_dir_all(&dir).ok();
    }
}
