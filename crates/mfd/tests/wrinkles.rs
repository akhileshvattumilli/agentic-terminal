//! Task 0.4 acceptance: the 0.2 wrinkle contract plus the 0.3 adversarial probes.
//!
//! Run with `cargo test -p mfd --test wrinkles` (the phase-0 "Done / runnable" line).
//!
//! Two sources of truth, deliberately kept separate:
//!   * `wrinkle-suite/cases.json` — the 0.2 contract, read from disk at test time so the fixtures
//!     stay the authority and cannot silently drift from a hardcoded copy. Tier A is statically
//!     checkable here; Tier B needs a live CC session and is reported as skipped.
//!   * `probes` below — the 26 adversarial probes from `crates/mfd/spikes/parser-eval.md`, which
//!     are what caught three of the four candidate parser crates. Not part of the 0.2 contract,
//!     but required by 0.3 to live in the permanent suite.

use mfd::hook::classify::{classify, Decision};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn cases_json() -> serde_json::Value {
    // CARGO_MANIFEST_DIR = crates/mfd → repo root is two levels up.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../wrinkle-suite/cases.json")
        .canonicalize()
        .expect("locate wrinkle-suite/cases.json");
    let raw = std::fs::read_to_string(&path).expect("read cases.json");
    serde_json::from_str(&raw).expect("parse cases.json")
}

/// Env as a sorted map, so a fixture's JSON object can be compared without ordering assumptions.
fn env_map(env: &[(String, String)]) -> BTreeMap<&str, &str> {
    env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

#[test]
fn tier_a_fixtures_match_the_0_2_contract() {
    let doc = cases_json();
    let cases = doc["cases"].as_array().expect("cases array");

    let mut checked = 0usize;
    let mut skipped: Vec<&str> = Vec::new();

    for case in cases {
        let id = case["id"].as_str().expect("id");
        if case["tier"].as_str() != Some("A") {
            skipped.push(id);
            continue;
        }
        let command = case["command"].as_str().expect("command");
        let expect = case["expect"].as_str().expect("expect");
        let rationale = case["rationale"].as_str().unwrap_or("");
        let got = classify(command);

        match expect {
            "passthrough" => assert!(
                !got.is_rewrite(),
                "{id}: expected passthrough for `{command}` but classifier returned {got:?}\n  \
                 rationale: {rationale}"
            ),
            "rewrite" => {
                let Decision::Rewrite { env, argv } = &got else {
                    panic!(
                        "{id}: expected rewrite for `{command}` but classifier returned {got:?}\n  \
                         rationale: {rationale}"
                    );
                };
                let want = &case["expected_argv"];
                let want_argv: Vec<&str> = want["argv"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{id}: rewrite fixture needs expected_argv.argv"))
                    .iter()
                    .map(|v| v.as_str().expect("argv token is a string"))
                    .collect();
                assert_eq!(
                    argv.iter().map(String::as_str).collect::<Vec<_>>(),
                    want_argv,
                    "{id}: argv mismatch for `{command}`"
                );

                let want_env: BTreeMap<&str, &str> = match want.get("env") {
                    Some(obj) => obj
                        .as_object()
                        .expect("env is an object")
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str().expect("env value is a string")))
                        .collect(),
                    None => BTreeMap::new(),
                };
                assert_eq!(env_map(env), want_env, "{id}: env mismatch for `{command}`");
            }
            other => panic!("{id}: unknown expect value `{other}`"),
        }
        checked += 1;
    }

    // Tier B cases are live-session oracles (cwd/env persistence across the hook boundary);
    // they are verified in the 0.4 scratch-CC run, not here.
    assert_eq!(checked, 15, "expected 15 Tier-A fixtures, found {checked}");
    assert_eq!(
        skipped,
        vec!["W1-b1", "W2-b1", "W2-b2"],
        "Tier-B set changed — re-run the live oracles in a scratch CC session"
    );
    eprintln!("tier A: {checked} checked; tier B skipped (live-session oracles): {skipped:?}");
}

/// The hard rule from `wrinkle-suite/known-gaps.md` must be total, not best-effort: every one of
/// these tokens forces passthrough no matter which leaf command carries it.
#[test]
fn cut_rule_pipe_bg_detach_is_total() {
    for command in [
        "foo | bar",
        "npm start &",
        "docker run -d img",
        "docker run --detach img",
        "docker run --detach=true img",
        "docker run -itd img",
        "nohup npm start",
        "disown",
        "npm test | tee log",
        "cargo build && npm test &",
    ] {
        assert!(
            !classify(command).is_rewrite(),
            "CUT rule breached: `{command}` was rewritten"
        );
    }
}

/// The 26 adversarial probes from the 0.3 spike, plus the handful of extra shapes its
/// out-of-scope list names. Each is (id, command, expectation).
mod probes {
    use super::*;

    enum Want {
        Pass,
        /// Rewrite with this exact argv and no env prefix.
        Argv(&'static [&'static str]),
    }
    use Want::{Argv, Pass};

    /// (id, command, want). Ids match the spike's probe names where it gave them.
    const PROBES: &[(&str, &str, Want)] = &[
        // --- shell EXPANSION: the class every candidate parser crate got wrong ---
        ("P-glob-star", "rm *.tmp", Pass),
        ("P-glob-question", "ls file?.txt", Pass),
        ("P-glob-bracket", "ls file[0-9].txt", Pass),
        ("P-brace", "mkdir -p a/{b,c}", Pass),
        ("P-tilde", "ls ~/src", Pass),
        // --- runtime shell EVALUATION ---
        ("P-var", "echo $HOME", Pass),
        ("P-var-braced", "echo ${HOME}", Pass),
        ("P-var-in-dq", "echo \"home is $HOME\"", Pass),
        ("P-arith", "echo $((1+2))", Pass),
        ("P-ansi-c-quote", "printf $'a\\tb'", Pass),
        ("P-procsub", "diff <(a) <(b)", Pass),
        // --- redirection ---
        ("P-redir-out", "echo hi > out.txt", Pass),
        ("P-redir-append", "echo hi >> out.txt", Pass),
        ("P-redir-in", "sort < in.txt", Pass),
        ("P-fd-dup", "make 2>&1", Pass),
        // --- compound / control structure ---
        ("P-semicolon", "ls; ls", Pass),
        ("P-or", "cargo build || echo failed", Pass),
        ("P-subshell", "(cd sub && ls)", Pass),
        ("P-group", "{ ls; }", Pass),
        ("P-negate", "! test -f x", Pass),
        ("P-newline", "ls\nls", Pass),
        ("P-for", "for f in a b; do echo $f; done", Pass),
        ("P-comment", "ls # list", Pass),
        ("P-history", "!!", Pass),
        // --- malformed / degenerate input: must not panic, must not rewrite ---
        ("P-unterm-single", "echo 'abc", Pass),
        ("P-unterm-double", "echo \"abc", Pass),
        ("P-dangling-backslash", "echo abc\\", Pass),
        ("P-empty", "", Pass),
        ("P-whitespace-only", "   \t ", Pass),
        // --- state mutation / shell-only heads ---
        ("P-assignonly", "FOO=bar", Pass),
        ("P-eval", "eval ls", Pass),
        ("P-source", "source env.sh", Pass),
        ("P-dot-source", ". env.sh", Pass),
        ("P-quoted-cmd", "'npm' install", Pass),
        // --- deliberate over-trigger of the greedy detach heuristic (spike: accepted cost) ---
        ("P-cut-d-separate", "cut -d , -f1 file.csv", Pass),
        ("P-ls-ld", "ls -ld dir", Pass),
        // --- POSITIVE cases: these must survive the gauntlet and still rewrite ---
        (
            "P-features-eq",
            "cargo build --features=x",
            Argv(&["cargo", "build", "--features=x"]),
        ),
        // `FOO\=1` is bash for "run the command literally named FOO=1", NOT an assignment. The
        // escape sets `first_quoted`, which keeps it out of the env prefix (the spike's note) and
        // then trips the quoted-command-name gate. Passthrough is the safe, correct outcome.
        ("P-escaped-eq", "FOO\\=1 npm test", Pass),
        (
            "P-grep-dashdash-d",
            "grep -- '-d' file",
            Argv(&["grep", "--", "-d", "file"]),
        ),
        ("P-utf8", "echo café-日本", Argv(&["echo", "café-日本"])),
        ("P-escaped-space", "echo a\\ b", Argv(&["echo", "a b"])),
        (
            "P-quoted-operators",
            "git commit -m 'a; b | c && d'",
            Argv(&["git", "commit", "-m", "a; b | c && d"]),
        ),
        (
            "P-bare-punct",
            "curl http://x.y/a,b@c+d%e^f:1",
            Argv(&["curl", "http://x.y/a,b@c+d%e^f:1"]),
        ),
        (
            "P-cut-d-attached",
            // Narrower than the spike PROSE claimed (§"-d over-triggering" lists `cut -d,` as
            // passthrough). The reference CODE's cluster test requires every char after the dash
            // to be alphanumeric, so `-d,` does not match and this rewrites. The code is right and
            // the prose was loose: `-d,` cannot be a detach flag, and rewriting it is safe.
            "cut -d, -f1 file.csv",
            Argv(&["cut", "-d,", "-f1", "file.csv"]),
        ),
    ];

    #[test]
    fn adversarial_probes() {
        let mut pass = 0;
        let mut rewrite = 0;
        for (id, command, want) in PROBES {
            let got = classify(command);
            match want {
                Pass => {
                    assert!(
                        !got.is_rewrite(),
                        "{id}: `{command}` must passthrough, got {got:?}"
                    );
                    pass += 1;
                }
                Argv(expected) => {
                    let Decision::Rewrite { env, argv } = &got else {
                        panic!("{id}: `{command}` must rewrite, got {got:?}");
                    };
                    assert!(env.is_empty(), "{id}: unexpected env prefix {env:?}");
                    assert_eq!(
                        argv.iter().map(String::as_str).collect::<Vec<_>>(),
                        expected.to_vec(),
                        "{id}: argv mismatch for `{command}`"
                    );
                    rewrite += 1;
                }
            }
        }
        eprintln!(
            "probes: {} total ({pass} passthrough, {rewrite} rewrite)",
            PROBES.len()
        );
    }
}

/// `classify` is documented as total: every input yields a Decision and nothing panics.
/// Sweep every single byte-ish char in a couple of positions to keep that honest.
#[test]
fn classify_is_total_and_never_panics() {
    for c in (0u8..=127).map(char::from).chain("é日\u{7f}\u{1}".chars()) {
        for shape in [
            format!("{c}"),
            format!("echo {c}"),
            format!("echo a{c}b"),
            format!("{c}npm i"),
        ] {
            let _ = classify(&shape); // must not panic
        }
    }
}
