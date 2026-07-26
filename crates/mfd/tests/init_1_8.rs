//! Task 1.7 item 4 and task 1.8 item 3: `mfd init` and `mfd uninstall`, driven as the user runs
//! them.
//!
//! **Every test here points `CLAUDE_CONFIG_DIR` and `MANIFOLD_HOME` at a scratch directory.**
//! These subcommands exist to edit the real Claude Code configuration, so a test that forgot would
//! not merely be dirty — it would register a hook in the developer's own session. `Scratch` makes
//! that the only way to construct one.
//!
//! The emitted *shape* is asserted in `crates/mfd/src/init.rs`'s unit tests, where the JSON can be
//! inspected directly. What is asserted here is what a user experiences: run it, run it again, and
//! run the inverse.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "mfd-1-8-init-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(dir.join("config")).expect("create scratch");
        Scratch(dir)
    }

    fn config(&self) -> PathBuf {
        self.0.join("config")
    }

    fn settings(&self) -> PathBuf {
        self.config().join("settings.json")
    }

    fn run(&self, subcommand: &str) -> (Option<i32>, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_mfd"))
            .arg(subcommand)
            .env("CLAUDE_CONFIG_DIR", self.config())
            .env("MANIFOLD_HOME", self.0.join("manifold"))
            .output()
            .expect("run mfd");
        (
            out.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn settings_json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.settings()).expect("settings.json"))
            .expect("settings.json parses")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Manifold's hook entries under `event`, flattened across matcher groups.
fn manifold_entries(doc: &Value, event: &str) -> Vec<Value> {
    doc["hooks"][event]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .filter_map(|g| g["hooks"].as_array())
                .flatten()
                .filter(|e| {
                    e["command"]
                        .as_str()
                        .map(|c| c.contains("mfd"))
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// 1.8 item 3: registration
// ---------------------------------------------------------------------------------------------

/// The acceptance test named in the brief: run `mfd init` twice, assert exactly one registration.
///
/// `claude mcp add` is not idempotent and neither is a naive settings merge, so the second run is
/// the one that matters. The assertion is on the *count* of entries, not on "it did not error" —
/// a duplicate registration errors nowhere and fires the hook twice per command.
#[test]
fn init_run_twice_leaves_exactly_one_registration() {
    let s = Scratch::new("twice");

    let (code, out) = s.run("init");
    assert_eq!(code, Some(0), "first init failed: {out}");
    let after_first = s.settings_json();

    let (code, out) = s.run("init");
    assert_eq!(code, Some(0), "second init failed: {out}");
    let after_second = s.settings_json();

    assert_eq!(
        after_first, after_second,
        "the second init changed the settings file"
    );
    assert_eq!(
        manifold_entries(&after_second, "PostToolUse").len(),
        4,
        "expected 4 single-rule PostToolUse entries, got {:#?}",
        manifold_entries(&after_second, "PostToolUse")
    );
    assert_eq!(
        manifold_entries(&after_second, "PostToolUseFailure").len(),
        1,
        "expected exactly 1 PostToolUseFailure entry"
    );
    // The second run must also say so rather than silently re-writing.
    assert!(
        out.contains("already registered"),
        "the second init did not report the registration as already present: {out}"
    );
}

/// Both events, or every failing command is silently lost: `PostToolUse` is success-only.
#[test]
fn init_registers_both_events_with_the_ruled_asymmetry() {
    let s = Scratch::new("events");
    s.run("init");
    let doc = s.settings_json();

    let success = manifold_entries(&doc, "PostToolUse");
    let failure = manifold_entries(&doc, "PostToolUseFailure");
    assert_eq!(success.len(), 4);
    assert_eq!(failure.len(), 1);

    // Each success entry carries a single-rule string predicate on the ENTRY.
    let mut rules: Vec<&str> = success.iter().map(|e| e["if"].as_str().expect("a string `if`")).collect();
    rules.sort();
    assert_eq!(rules, ["Bash(cargo *)", "Bash(docker *)", "Bash(git *)", "Bash(npm *)"]);
    // And no `if` anywhere is an array — the shape that silently invalidates the whole file.
    for group in doc["hooks"]["PostToolUse"].as_array().unwrap() {
        assert!(group.get("if").is_none(), "an `if` on the matcher group is silently ignored");
        for entry in group["hooks"].as_array().unwrap() {
            assert!(!entry["if"].is_array(), "an array `if` invalidates the entire settings file");
        }
    }
    // The failure hook has none, deliberately.
    assert!(failure[0].get("if").is_none());

    // Matcher is `Bash` only: `TaskOutput` and `KillShell` are out of scope for P1.
    for event in ["PostToolUse", "PostToolUseFailure"] {
        for group in doc["hooks"][event].as_array().unwrap() {
            assert_eq!(group["matcher"], "Bash", "unexpected matcher under {event}");
        }
    }
}

/// A backslash path unquoted silently never fires, because CC wraps hooks in `bash -c`.
#[test]
fn the_registered_command_has_no_backslashes() {
    let s = Scratch::new("slashes");
    s.run("init");
    let doc = s.settings_json();
    for entry in manifold_entries(&doc, "PostToolUse") {
        let cmd = entry["command"].as_str().unwrap();
        assert!(!cmd.contains('\\'), "a backslash path never fires: {cmd:?}");
        assert!(cmd.ends_with(" hook post"), "unexpected command form: {cmd:?}");
    }
}

/// `mfd init` must never create a project-local settings file or `.mcp.json`.
///
/// An untrusted workspace ignores `permissions.allow` but STILL EXECUTES project-local hooks, so
/// such a file is a code-execution vector that does not wait for the trust dialog. Manifold does
/// not add one, and does not put an entry in the user's repositories where it shows up in their
/// diffs.
#[test]
fn init_never_writes_project_local_config() {
    let s = Scratch::new("projectlocal");
    let project = s.0.join("someproject");
    fs::create_dir_all(&project).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .arg("init")
        .current_dir(&project)
        .env("CLAUDE_CONFIG_DIR", s.config())
        .env("MANIFOLD_HOME", s.0.join("manifold"))
        .output()
        .expect("run mfd");
    assert!(out.status.success());

    // The control: the user-scope file WAS written, so "nothing appeared in the project" is a
    // statement about placement rather than about `init` having done nothing.
    assert!(s.settings().is_file(), "init wrote no user-scope settings at all");

    let mut found: Vec<PathBuf> = Vec::new();
    for entry in walkdir(&project) {
        found.push(entry);
    }
    assert!(
        found.is_empty(),
        "init wrote project-local configuration: {found:?}"
    );
}

fn walkdir(dir: &PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walkdir(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// 1.7 item 4: uninstall
// ---------------------------------------------------------------------------------------------

/// Install into a settings file that already has content, uninstall, and require the file back
/// exactly as it was — byte for byte, not merely semantically.
///
/// **The limit of that claim, stated rather than implied.** The fixture is written with
/// `to_string_pretty` plus a trailing newline, which is the same rendering `init` uses, so
/// byte-identity here also covers formatting. A user whose settings file uses four-space indent,
/// tabs, or no trailing newline gets *semantic* identity and normalized whitespace instead:
/// `serde_json` cannot round-trip a document's layout, and a whitespace-preserving JSON editor is
/// not a dependency worth taking for this. Key order IS preserved (`serde_json`'s `preserve_order`
/// feature), which is the part a reader would actually notice in a diff.
#[test]
fn uninstall_reverts_a_populated_settings_file_byte_for_byte() {
    let s = Scratch::new("revert");
    // Written as a literal, with the keys in a DELIBERATELY non-alphabetical order. Building this
    // fixture with `to_string_pretty` instead would make the test pass without `preserve_order`,
    // because both the fixture and the rewrite would come out sorted — the assertion would hold
    // while the property it names (a user's file comes back as they wrote it) was false.
    let original = concat!(
        "{\n",
        "  \"model\": \"opus\",\n",
        "  \"permissions\": {\n",
        "    \"allow\": [\n",
        "      \"Bash(ls *)\"\n",
        "    ]\n",
        "  },\n",
        "  \"hooks\": {\n",
        "    \"PostToolUse\": [\n",
        "      {\n",
        "        \"matcher\": \"Bash\",\n",
        "        \"hooks\": [\n",
        "          {\n",
        "            \"type\": \"command\",\n",
        "            \"command\": \"/usr/local/bin/their-logger\"\n",
        "          }\n",
        "        ]\n",
        "      }\n",
        "    ]\n",
        "  }\n",
        "}\n",
    );
    fs::write(s.settings(), original).unwrap();

    s.run("init");
    let installed = s.settings_json();
    assert_eq!(manifold_entries(&installed, "PostToolUse").len(), 4, "init did nothing to revert");

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0), "uninstall failed: {out}");
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        original,
        "uninstall did not revert the settings file"
    );
    assert!(
        out.contains("removed 5 hook entries"),
        "uninstall did not report what it removed: {out}"
    );
}

/// Uninstall must not delete the user's stored output, and must say where it is.
#[test]
fn uninstall_leaves_the_buffer_store_alone_and_prints_the_path() {
    let s = Scratch::new("store");
    let store = s.0.join("manifold").join("buf").join("toolu_keepme");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("raw.out"), b"the user's own record").unwrap();

    s.run("init");
    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));

    assert!(
        store.join("raw.out").is_file(),
        "uninstall deleted the user's buffer store"
    );
    assert!(
        out.contains("LEFT IN PLACE"),
        "uninstall did not tell the user their output is still on disk: {out}"
    );
    assert!(
        out.contains("buf"),
        "uninstall did not print the store path: {out}"
    );
    // And the command to remove it, so the user is not left guessing.
    assert!(out.contains("rm -rf"), "uninstall printed no removal command: {out}");
}

/// Uninstalling when Manifold was never installed must be a no-op, not a rewrite.
#[test]
fn uninstall_without_an_install_touches_nothing() {
    let s = Scratch::new("noop");
    let original = "{\n  \"model\": \"opus\"\n}\n";
    fs::write(s.settings(), original).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        original,
        "uninstall rewrote a file it had nothing to remove from"
    );
    assert!(out.contains("no Manifold hooks"), "{out}");
}

/// The sibling of the test above, and the one that proves the SECOND no-op guard.
///
/// `write_if_changed` short-circuits twice: on a byte comparison and, failing that, on a semantic
/// one. `uninstall_without_an_install_touches_nothing` uses a file whose formatting already
/// matches what we would render, so the byte comparison catches it and the semantic one is never
/// consulted — removing either guard alone left that test green. This file uses four-space
/// indentation, which only the semantic guard can recognize as unchanged. Without it, uninstall
/// reformats every settings file it is pointed at, whether or not Manifold was ever installed.
#[test]
fn uninstall_does_not_reformat_a_differently_indented_file() {
    let s = Scratch::new("indent");
    let original = "{\n    \"model\": \"opus\",\n    \"env\": {\n        \"FOO\": \"bar\"\n    }\n}\n";
    fs::write(s.settings(), original).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        original,
        "uninstall reformatted a file it had nothing to remove from: {out}"
    );
}

// ---------------------------------------------------------------------------------------------
// the empty-array regression: a user's own empty containers are not ours to tidy
// ---------------------------------------------------------------------------------------------
//
// Reproduced before it was fixed. A settings file holding nothing but
// `{"hooks": {"PreToolUse": [], "Stop": []}}` has no Manifold entries at all, yet `mfd uninstall`
// printed "no Manifold hooks were registered in …" and then DELETED the file: an empty-array purge
// dropped both of the user's keys, `hooks` went empty, `hooks` was removed, the document became
// `{}`, and the empty-document rule removed it from disk. `mfd init` had the mirror bug, silently
// dropping `"PreToolUse": []` on the way in and never restoring it.
//
// No fixture in the suite carried a pre-existing empty array, which is exactly why the bug was
// invisible: every empty container the tests had ever seen was one Manifold had just created.

/// The fixture with two empty user arrays and nothing else — the reproduction case.
const USER_EMPTY_ARRAYS: &str =
    "{\n  \"hooks\": {\n    \"PreToolUse\": [],\n    \"Stop\": []\n  }\n}\n";

#[test]
fn uninstall_does_not_delete_a_file_whose_only_content_is_the_users_empty_arrays() {
    let s = Scratch::new("emptyarrays-un");
    fs::write(s.settings(), USER_EMPTY_ARRAYS).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(
        s.settings().exists(),
        "uninstall DELETED a settings file containing no Manifold entries at all. Output was:\n{out}"
    );
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        USER_EMPTY_ARRAYS,
        "uninstall modified a file it had nothing to remove from"
    );
    // And it correctly reported having found nothing — which is what made the deletion so wrong.
    assert!(out.contains("no Manifold hooks"), "{out}");
}

#[test]
fn init_preserves_a_users_empty_arrays_and_uninstall_gives_the_file_back() {
    let s = Scratch::new("emptyarrays-init");
    fs::write(s.settings(), USER_EMPTY_ARRAYS).unwrap();

    s.run("init");
    let doc = s.settings_json();
    let keys: Vec<&str> = doc["hooks"].as_object().unwrap().keys().map(String::as_str).collect();
    for user_key in ["PreToolUse", "Stop"] {
        assert!(
            keys.contains(&user_key),
            "init dropped the user's `{user_key}` key; hooks now holds {keys:?}"
        );
    }
    // Control: init did do its job, so the assertion above is about preservation and not about
    // init having been a no-op.
    assert_eq!(manifold_entries(&doc, "PostToolUse").len(), 4);

    let (code, _) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        USER_EMPTY_ARRAYS,
        "the round trip did not return the user's file"
    );
}

/// Isolates the EVENT-level half of the rule, which the fixtures above cannot reach.
///
/// `USER_EMPTY_ARRAYS` uses `PreToolUse` and `Stop` — keys `strip_hooks` never iterates, so its
/// event-level condition is never consulted and stays green when deleted. The discriminating case
/// is a pre-existing empty array under a key Manifold DOES manage: `PostToolUse: []`, which a user
/// can plausibly have from a hook they added and later removed.
#[test]
fn uninstall_leaves_a_users_empty_post_tool_use_array_alone() {
    let s = Scratch::new("emptyevent");
    let original = "{\n  \"hooks\": {\n    \"PostToolUse\": []\n  }\n}\n";
    fs::write(s.settings(), original).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(s.settings().exists(), "uninstall deleted the file: {out}");
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        original,
        "uninstall removed a `PostToolUse: []` key it did not empty"
    );
}

/// Isolates the FILE-DELETION half, which every fixture above masks.
///
/// With the container guards intact, none of them ever produces an empty document, so the
/// `removed > 0` condition on the deletion is never the thing doing the work. A settings file that
/// is literally `{}` reaches that line with an empty document and nothing removed — and must
/// survive, because we did not create it.
#[test]
fn uninstall_does_not_delete_an_empty_settings_file_it_did_not_create() {
    let s = Scratch::new("literalempty");
    let original = "{}\n";
    fs::write(s.settings(), original).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(
        s.settings().exists(),
        "uninstall deleted an empty settings file it did not create: {out}"
    );
    assert_eq!(fs::read_to_string(s.settings()).unwrap(), original);
    assert!(out.contains("no Manifold hooks"), "{out}");
}

/// The degenerate sibling: `{"hooks": {}}`. Nothing of ours, nothing to remove, file survives.
#[test]
fn uninstall_leaves_an_empty_hooks_object_alone() {
    let s = Scratch::new("emptyhooks");
    let original = "{\n  \"hooks\": {}\n}\n";
    fs::write(s.settings(), original).unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(s.settings().exists(), "uninstall deleted a file it did not create: {out}");
    assert_eq!(fs::read_to_string(s.settings()).unwrap(), original);
}

/// A matcher group the user left empty survives an uninstall that empties a *different* group.
///
/// The group-level half of the same rule: `strip_hooks` may drop only containers it emptied
/// itself. Without this, an uninstall that legitimately removes Manifold's group would take the
/// user's empty one with it.
#[test]
fn uninstall_removes_only_the_matcher_group_it_emptied() {
    let s = Scratch::new("groups");
    fs::write(
        s.settings(),
        serde_json::json!({
            "hooks": { "PostToolUse": [
                { "matcher": "Read", "hooks": [] },
                { "matcher": "Bash", "hooks": [
                    { "type": "command", "if": "Bash(cargo *)",
                      "command": "/x/mfd hook post", "timeout": 10 }
                ]}
            ]}
        })
        .to_string(),
    )
    .unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(out.contains("removed 1 hook entry"), "{out}");

    let doc = s.settings_json();
    let groups = doc["hooks"]["PostToolUse"].as_array().expect("PostToolUse survives");
    assert_eq!(groups.len(), 1, "expected the user's empty Read group to survive: {groups:#?}");
    assert_eq!(groups[0]["matcher"], "Read");
}

// ---------------------------------------------------------------------------------------------
// the empty-Bash-GROUP residual: the third state "emptied by us" cannot see
// ---------------------------------------------------------------------------------------------
//
// `merge_hooks` used to adopt any existing `matcher: "Bash"` group as the carrier for our entries.
// When that group arrived EMPTY, the round trip destroyed it: it arrived empty, we filled it, and
// on uninstall `took > 0 && entries.is_empty()` was true — so we deleted a group we did not
// create, then the event key, then the file. The same data-loss shape as the empty-ARRAY bug,
// reached through a narrower door, and invisible to the "emptied by us" rule because we really
// had emptied it.
//
// Both reproduced against the release binary before the fix.

/// A user's empty `Bash` group must survive an init/uninstall round trip, byte for byte.
#[test]
fn a_users_empty_bash_group_survives_a_round_trip() {
    let s = Scratch::new("emptybash");
    let original = concat!(
        "{\n",
        "  \"hooks\": {\n",
        "    \"PostToolUse\": [\n",
        "      {\n",
        "        \"matcher\": \"Read\",\n",
        "        \"hooks\": []\n",
        "      },\n",
        "      {\n",
        "        \"matcher\": \"Bash\",\n",
        "        \"hooks\": []\n",
        "      }\n",
        "    ]\n",
        "  },\n",
        "  \"model\": \"o\"\n",
        "}\n",
    );
    fs::write(s.settings(), original).unwrap();

    s.run("init");
    // Control: init did register, so the round-trip assertion is not about init doing nothing.
    let installed = s.settings_json();
    assert_eq!(manifold_entries(&installed, "PostToolUse").len(), 4);
    // Our entries went into a group of OUR own, leaving the user's empty one untouched.
    let groups = installed["hooks"]["PostToolUse"].as_array().unwrap();
    let user_bash = groups.iter().find(|g| {
        g["matcher"] == "Bash" && g["hooks"].as_array().map(Vec::is_empty).unwrap_or(false)
    });
    assert!(
        user_bash.is_some(),
        "init consumed the user's empty Bash group instead of adding its own: {groups:#?}"
    );

    s.run("uninstall");
    assert_eq!(
        fs::read_to_string(s.settings()).unwrap(),
        original,
        "the round trip lost the user's empty Bash group"
    );
}

/// The file-deletion shape of the same bug: a settings file whose only content is an empty `Bash`
/// group was DELETED by the round trip.
#[test]
fn a_file_holding_only_an_empty_bash_group_survives_a_round_trip() {
    let s = Scratch::new("onlyemptybash");
    let original = concat!(
        "{\n",
        "  \"hooks\": {\n",
        "    \"PostToolUse\": [\n",
        "      {\n",
        "        \"matcher\": \"Bash\",\n",
        "        \"hooks\": []\n",
        "      }\n",
        "    ]\n",
        "  }\n",
        "}\n",
    );
    fs::write(s.settings(), original).unwrap();

    s.run("init");
    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(
        s.settings().exists(),
        "the round trip DELETED a file whose only content was the user's own empty group: {out}"
    );
    assert_eq!(fs::read_to_string(s.settings()).unwrap(), original);
}

/// The other half of the asymmetry, and the reason adoption is kept at all: a NON-empty `Bash`
/// group is still adopted, so a user's own Bash hook keeps firing from the same group rather than
/// being split across two.
///
/// Without this, "never adopt" would be indistinguishable from "never adopt anything", and the
/// behaviour that keeps their-logger in place would be untested.
#[test]
fn a_users_non_empty_bash_group_is_still_adopted() {
    let s = Scratch::new("adoptnonempty");
    fs::write(
        s.settings(),
        serde_json::json!({
            "hooks": { "PostToolUse": [
                { "matcher": "Bash", "hooks": [
                    { "type": "command", "command": "/usr/local/bin/their-logger" }
                ]}
            ]}
        })
        .to_string(),
    )
    .unwrap();

    s.run("init");
    let doc = s.settings_json();
    let groups = doc["hooks"]["PostToolUse"].as_array().unwrap();
    assert_eq!(
        groups.len(),
        1,
        "a non-empty Bash group should have been adopted, not duplicated: {groups:#?}"
    );
    let entries = groups[0]["hooks"].as_array().unwrap();
    assert_eq!(entries.len(), 1 + 4, "expected their hook plus our four");
    assert_eq!(entries[0]["command"], "/usr/local/bin/their-logger");
}

/// Shape we do not understand is refused, not replaced — the same posture as an unparseable file.
#[test]
fn init_refuses_a_settings_file_whose_hook_keys_are_the_wrong_type() {
    for (tag, body) in [
        ("hooks is a string", r#"{"hooks": "please don't"}"#),
        ("event key is an object", r#"{"hooks": {"PostToolUse": {"oops": true}}}"#),
    ] {
        let s = Scratch::new("wrongtype");
        fs::write(s.settings(), body).unwrap();

        let (code, out) = s.run("init");
        assert_eq!(code, Some(1), "{tag}: init should have refused; output was {out}");
        assert!(out.contains("refusing to replace it"), "{tag}: unhelpful message: {out}");
        // The refusal names a path the user is expected to go and look at, so it goes through
        // `show()` like every other path this binary prints. `Path::display()` joins with the OS
        // separator and produced `C:/Users/me/scratch\settings.json` — mixed separators, which
        // read as corruption in the one message whose whole job is to point somewhere.
        assert!(
            !out.contains('\\'),
            "{tag}: the refusal printed a mixed-separator path: {out}"
        );
        assert_eq!(
            fs::read_to_string(s.settings()).unwrap(),
            body,
            "{tag}: init overwrote configuration it did not understand"
        );
    }
}

/// A settings file that `init` created, and that holds nothing else, is removed rather than left
/// behind as an empty `{}`.
#[test]
fn uninstall_removes_a_settings_file_it_created() {
    let s = Scratch::new("created");
    assert!(!s.settings().exists());

    s.run("init");
    assert!(s.settings().is_file(), "init created no settings file");

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(
        !s.settings().exists(),
        "an empty settings file was left behind: {}",
        fs::read_to_string(s.settings()).unwrap_or_default()
    );
    assert!(out.contains("it held nothing else"), "{out}");
}

/// Uninstall must also remove a registration left by an install at a different path — otherwise a
/// moved or reinstalled binary leaves a hook firing at something that no longer exists.
#[test]
fn uninstall_removes_a_registration_from_a_moved_binary() {
    let s = Scratch::new("moved");
    fs::write(
        s.settings(),
        serde_json::json!({
            "hooks": { "PostToolUse": [
                { "matcher": "Bash", "hooks": [
                    { "type": "command", "if": "Bash(cargo *)",
                      "command": "/some/old/location/mfd hook post", "timeout": 10 }
                ]}
            ]}
        })
        .to_string(),
    )
    .unwrap();

    let (code, out) = s.run("uninstall");
    assert_eq!(code, Some(0));
    assert!(out.contains("removed 1 hook entry"), "{out}");
    assert!(!s.settings().exists(), "the emptied file should have been removed");
}
