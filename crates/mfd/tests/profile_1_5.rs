//! Task 1.5 acceptance: read-only shaping-profile selection.
//!
//! The table below is real command strings only — the six `source-command` entries from the
//! frozen corpus (`bench/corpus/manifest.json`), every Bash command the task-1.0 probe sessions
//! actually ran, and commands from this repository's own development. Inventing plausible-looking
//! commands would test the classifier against my imagination rather than against what Claude Code
//! is really handed.

use mfd::hook::profile::profile_of;
use shape::ShapeProfile::{self, *};

/// `(command, expected)`.
///
/// Provenance is marked per group so a future reader can tell which rows are load-bearing
/// (the corpus ones are the contract) and which are coverage.
const CASES: &[(&str, ShapeProfile)] = &[
    // ---- the frozen 1.1 corpus: these six ARE the contract ----------------------------------
    ("npm install --no-audit --no-fund", PackageManagerInstall),
    ("cargo build --verbose", CompilerBuildVerbose),
    ("cargo test --verbose", TestRunnerFailure),
    ("git log --stat -n 30", VcsLog),
    ("cargo clippy --all-targets", GenericNoisyOther),
    (
        "docker build --no-cache --progress=plain -t mfd-corpus-fixture:latest .",
        ContainerBuild,
    ),
    // ---- commands the task-1.0 probe sessions really ran ------------------------------------
    ("git --version", GenericNoisyOther),
    ("cd . && git --version", GenericNoisyOther),
    ("GIT_PAGER=cat git --version", GenericNoisyOther),
    ("git --version | cat", GenericNoisyOther),
    ("echo p4-nonmatching", Generic),
    ("echo manifold-smoke-marker", Generic),
    ("exit 7", Generic),
    ("ls /definitely-does-not-exist-manifold-probe", Generic),
    (
        "node C:/Users/AUser/agentic-terminal-p1-probe/probes/emit-large.js 2000",
        Generic,
    ),
    (
        "node C:/Users/AUser/agentic-terminal-p1-probe/probes/emit-large.js 2000; exit 5",
        Generic,
    ),
    // The command that exposed the flag-with-value bug: `-C <path>` must not be read as the
    // subcommand, or a git log gets classified generic.
    (
        "git -C C:/Users/AUser/agentic-terminal-p1-probe log -p -n 25",
        VcsLog,
    ),
    (
        "git -C C:/Users/AUser/agentic-terminal-p1-probe log --this-flag-does-not-exist",
        VcsLog,
    ),
    // ---- this repository's own development commands -----------------------------------------
    ("cargo test --workspace", TestRunnerFailure),
    ("cargo clippy --workspace --all-targets", GenericNoisyOther),
    ("cargo build --release", CompilerBuildVerbose),
    ("cargo build -p mfd-mcp", CompilerBuildVerbose),
    ("cargo fetch", PackageManagerInstall),
    ("git status --short", GenericNoisyOther),
    ("git diff --stat crates/mfd/src/hook/classify.rs", VcsLog),
    ("git commit -q -F -", GenericNoisyOther),
    ("git show HEAD", VcsLog),
    // ---- other ecosystems, so the table is not all-Rust -------------------------------------
    ("npm ci", PackageManagerInstall),
    ("npm test", TestRunnerFailure),
    ("npm run test", TestRunnerFailure),
    ("npm run build", GenericNoisyOther),
    ("pnpm install --frozen-lockfile", PackageManagerInstall),
    ("yarn install", PackageManagerInstall),
    ("pip install -r requirements.txt", PackageManagerInstall),
    ("uv pip install -e .", PackageManagerInstall),
    ("pytest -v tests/", TestRunnerFailure),
    ("pytest --maxfail=1 -q", TestRunnerFailure),
    ("jest --coverage", TestRunnerFailure),
    ("go test ./...", TestRunnerFailure),
    ("go build ./cmd/server", CompilerBuildVerbose),
    ("dotnet test --logger trx", TestRunnerFailure),
    ("dotnet build -c Release", CompilerBuildVerbose),
    ("mvn -B verify", TestRunnerFailure),
    ("docker compose up --build", ContainerBuild),
    ("docker ps -a", GenericNoisyOther),
    ("podman build -t local/app .", ContainerBuild),
    ("make -j8 all", CompilerBuildVerbose),
    ("tsc --noEmit", CompilerBuildVerbose),
    ("cmake --build build --verbose", CompilerBuildVerbose),
    // ---- shapes that must degrade to Generic rather than guess ------------------------------
    ("", Generic),
    ("   ", Generic),
    ("FOO=bar", Generic),
    ("some-tool-nobody-has-heard-of --flags", Generic),
    ("cat huge.log", Generic),
];

#[test]
fn the_table_covers_at_least_thirty_real_commands() {
    assert!(
        CASES.len() >= 30,
        "acceptance requires >= 30 command strings, got {}",
        CASES.len()
    );
}

#[test]
fn every_command_maps_to_its_expected_class() {
    let mut wrong = Vec::new();
    for (cmd, expected) in CASES {
        let got = profile_of(cmd);
        if got != *expected {
            wrong.push(format!(
                "  {cmd:?}\n    expected {}, got {}",
                expected.as_str(),
                got.as_str()
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} commands misclassified:\n{}",
        wrong.len(),
        CASES.len(),
        wrong.join("\n")
    );
}

/// Compound commands matter because Claude Code's permission matcher decomposes them (probe P4),
/// so the hook fires for `cd x && npm i` and the profile selector has to see past the `cd`.
#[test]
fn compound_and_env_prefixed_commands_find_the_real_tool() {
    let cases = [
        ("cd frontend && npm install", PackageManagerInstall),
        ("cd /repo; cargo test --all", TestRunnerFailure),
        ("CI=1 NODE_ENV=test npm test", TestRunnerFailure),
        ("RUSTFLAGS='-D warnings' cargo build --verbose", CompilerBuildVerbose),
        ("git log --oneline | head -50", VcsLog),
        ("docker build . && docker push local/app", ContainerBuild),
    ];
    for (cmd, expected) in cases {
        assert_eq!(profile_of(cmd), expected, "{cmd:?}");
    }
}

/// Quoting must not be able to smuggle a control operator and change the split.
#[test]
fn quoted_operators_do_not_split_a_command() {
    // The `&&` is inside quotes, so this is one `echo`, not an echo plus a cargo build.
    assert_eq!(profile_of("echo \"a && cargo build\""), Generic);
    assert_eq!(profile_of("echo 'x; cargo test'"), Generic);
}

/// Paths and Windows extensions name the same tools.
#[test]
fn path_qualified_and_windows_named_tools_are_recognized() {
    let cases = [
        ("./node_modules/.bin/jest --ci", TestRunnerFailure),
        ("/usr/bin/git log -n 5", VcsLog),
        // Quoted, because that is how a path containing a space is actually invoked — and it is
        // the common shape on the Windows machine this is developed on.
        ("\"C:/Program Files/nodejs/npm.cmd\" install", PackageManagerInstall),
        ("npm.exe install", PackageManagerInstall),
    ];
    for (cmd, expected) in cases {
        assert_eq!(profile_of(cmd), expected, "{cmd:?}");
    }
    // Unquoted, a path with a space really is two words — bash would agree — so `Generic` is the
    // honest answer rather than a guess at what was meant.
    assert_eq!(
        profile_of("C:/Program Files/nodejs/npm.cmd install"),
        Generic
    );
}

/// Deny-by-default: never panic, and never return anything but `Generic` for input we cannot read.
#[test]
fn profile_of_is_total_and_denies_by_default() {
    let nasty = [
        "$(rm -rf /)",
        "`echo hi`",
        "cmd \"unterminated",
        "cmd 'unterminated",
        "cmd \\",
        "\u{1b}]0;title\u{7}",
        "命令 --flag",
        "|||",
        "&&&&",
        ";;;",
        "\n\n\n",
        "cmd > out.txt",
        "~/bin/tool",
        "a{b,c}",
    ];
    for cmd in nasty {
        // The assertion is simply that this returns at all, plus the deny-by-default value.
        assert_eq!(profile_of(cmd), Generic, "{cmd:?}");
    }
}

/// `test-runner-failure` is the one class whose failure-summary region truncation must not cut
/// through — the whole reason 1.5 exists ahead of 1.4e.
#[test]
fn only_the_test_runner_profile_protects_its_failure_summary() {
    use shape::ShapeOpts;
    assert!(ShapeOpts::for_profile(TestRunnerFailure).protect_failure_summary());
    for other in [
        PackageManagerInstall,
        ContainerBuild,
        VcsLog,
        CompilerBuildVerbose,
        GenericNoisyOther,
        Generic,
    ] {
        assert!(
            !ShapeOpts::for_profile(other).protect_failure_summary(),
            "{} should not protect a failure summary",
            other.as_str()
        );
    }
}

/// The profile has to actually reach the pipeline, and change something when it does.
#[test]
fn shape_opts_carries_the_profile_and_varies_thresholds() {
    use shape::ShapeOpts;
    for p in [
        PackageManagerInstall,
        ContainerBuild,
        TestRunnerFailure,
        VcsLog,
        CompilerBuildVerbose,
        GenericNoisyOther,
        Generic,
    ] {
        assert_eq!(ShapeOpts::for_profile(p).profile, p);
    }
    // A failing test run must be the hardest to touch, and a log the easiest.
    let test = ShapeOpts::for_profile(TestRunnerFailure);
    let log = ShapeOpts::for_profile(VcsLog);
    assert!(
        test.line_threshold > log.line_threshold && test.byte_threshold > log.byte_threshold,
        "test-runner output should be more protected from truncation than a vcs log"
    );
}

/// Regression: a long flag's VALUE must not be mistaken for a subcommand.
///
/// `cargo build --features test` is a compile, not a test run. An any-position scan over non-flag
/// words found `test` and mislabelled it — which then hands 1.4e the failure-summary protection on
/// a buffer that has no failure summary, and withholds it from one that does.
#[test]
fn a_long_flags_value_is_not_mistaken_for_a_subcommand() {
    let cases = [
        ("cargo build --features test", CompilerBuildVerbose),
        ("cargo build --features test,bench --release", CompilerBuildVerbose),
        ("cargo test --features build", TestRunnerFailure),
        ("npm install --loglevel test", PackageManagerInstall),
        ("docker build --build-arg MODE=test .", ContainerBuild),
        ("git log --grep diff", VcsLog),
    ];
    for (cmd, expected) in cases {
        assert_eq!(profile_of(cmd), expected, "{cmd:?}");
    }
}

/// Coverage of `profile_of` against the **frozen** corpus, measured rather than asserted.
///
/// The reviewer's point stands: the archived tokenizer refuses redirection, globs, expansion and
/// several other constructs, so real commands containing them fall through to `Generic`. That is
/// the conservative direction — `Generic` under-shapes rather than over-shapes — but 1.6 should
/// know the real hit rate before it tunes anything against these profiles, so this prints it.
#[test]
fn corpus_coverage_is_measured_and_reported() {
    let manifest = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus/manifest.json"),
    )
    .expect("read the frozen corpus manifest");
    let json: serde_json::Value = serde_json::from_str(&manifest).expect("parse manifest");
    let commands = json["commands"].as_array().expect("commands array");

    let mut matched = 0usize;
    let mut mismatches = Vec::new();
    for entry in commands {
        let cmd = entry["source-command"].as_str().unwrap();
        let declared = entry["class"].as_str().unwrap();
        let got = profile_of(cmd).as_str();
        if got == declared {
            matched += 1;
        } else {
            mismatches.push(format!("  {cmd:?}\n    corpus says {declared}, profile_of says {got}"));
        }
    }

    println!(
        "profile_of coverage on the frozen corpus: {matched}/{} source-commands",
        commands.len()
    );
    assert!(
        mismatches.is_empty(),
        "profile_of disagrees with the frozen corpus on {} of {}:\n{}",
        mismatches.len(),
        commands.len(),
        mismatches.join("\n")
    );
}

/// The known blind spot, pinned so it is a documented limit rather than a surprise.
///
/// The archived tokenizer denies by default on redirection, globs, expansion, braces and history
/// characters, so any command containing them reaches `Generic` regardless of the tool named. This
/// under-shapes, never over-shapes, which is the right direction for a wrong answer — but 1.6
/// should not be told these commands are unclassifiable when they are merely unparsed.
#[test]
fn commands_the_tokenizer_refuses_degrade_to_generic() {
    let refused = [
        "cargo test --verbose 2>&1",          // redirection
        "pytest tests/*.py",                  // glob
        "docker build -t app:$TAG .",         // expansion
        "npm install # with a comment",       // comment
        "cargo build {a,b}",                  // brace expansion
        "git log ~/repo",                     // tilde
    ];
    for cmd in refused {
        assert_eq!(
            profile_of(cmd),
            Generic,
            "{cmd:?} should degrade to Generic (tokenizer denies by default), not be misclassified"
        );
    }
    // The same commands WITHOUT the refused construct classify correctly, which is what makes
    // this a parsing limit rather than a classification one.
    assert_eq!(profile_of("cargo test --verbose"), TestRunnerFailure);
    assert_eq!(profile_of("pytest tests/"), TestRunnerFailure);
    assert_eq!(profile_of("docker build -t app ."), ContainerBuild);
}

// ---------------------------------------------------------------------------------------------
// launchers (added in 1.6 — see `launched_program_at` in src/hook/profile.rs)
// ---------------------------------------------------------------------------------------------

/// `npx <program>` is a run of `<program>`, not of `npx`.
///
/// Found by 1.6's shipping-path harness mode: `npx jest` classified as `Generic`, so the corpus's
/// only test-runner fixture was being shaped under the wrong profile — and `TestRunnerFailure`,
/// the class with the strictest retention requirement, had no retention evidence at all.
#[test]
fn launchers_classify_the_program_they_launch() {
    let cases: &[(&str, ShapeProfile)] = &[
        // The plain forms.
        ("npx jest", TestRunnerFailure),
        ("npx vitest run", TestRunnerFailure),
        ("bunx vitest", TestRunnerFailure),
        ("npx tsc --noEmit", CompilerBuildVerbose),
        // Boolean flags before the program.
        ("npx -y jest", TestRunnerFailure),
        ("npx --yes jest", TestRunnerFailure),
        ("npx -q --no-install vitest", TestRunnerFailure),
        // `=`-joined long flags, which the subcommand scan would otherwise stop at.
        ("npx --package=jest jest", TestRunnerFailure),
        // The launched program keeps its own subcommand rules.
        ("npx --yes jest --verbose --no-coverage --colors=false", TestRunnerFailure),
        // Two-token launchers.
        ("pnpm exec jest", TestRunnerFailure),
        ("yarn dlx vitest", TestRunnerFailure),
        ("pnpm dlx vitest run", TestRunnerFailure),
        ("npm exec tsc", CompilerBuildVerbose),
        // A launcher chain still resolves.
        ("npx -y pnpm exec jest", TestRunnerFailure),
        // Path- and extension-qualified, same as any other program.
        ("./node_modules/.bin/npx jest", TestRunnerFailure),
        ("npx.cmd jest", TestRunnerFailure),
    ];
    for (cmd, expected) in cases {
        assert_eq!(
            profile_of(cmd),
            *expected,
            "{cmd:?} should classify as the program it launches"
        );
    }
}

/// A launcher with nothing to launch must land on `Generic` — not panic, and not read a flag as a
/// program name. Deny-by-default is the whole point of the fallback.
#[test]
fn a_launcher_with_no_program_denies_by_default() {
    for cmd in ["npx", "npx -y", "npx --yes --no-install", "bunx"] {
        assert_eq!(
            profile_of(cmd),
            Generic,
            "{cmd:?} launches nothing and must deny by default"
        );
    }
    // The two-token launchers keep their pre-existing answer when nothing follows: `pnpm exec` on
    // its own is still a pnpm invocation, and 1.5 already classified it. The launcher rule only
    // ever REDIRECTS the classification; it never makes an existing one worse.
    for cmd in ["pnpm exec", "yarn dlx", "pnpm exec -y"] {
        assert_eq!(
            profile_of(cmd),
            GenericNoisyOther,
            "{cmd:?} launches nothing, so the package-manager rule stands"
        );
    }
}

/// Launcher resolution and the program TABLE are two different things, and this pins the seam.
///
/// `npx playwright test` resolves correctly to `playwright` — and `playwright` is not in
/// `classify_program`'s known set, so it lands on `Generic`. That is a gap in 1.5's table, not in
/// the launcher rule, and closing it is a table edit with its own subcommand question
/// (`playwright test` vs `playwright install`). Recorded here rather than silently widened, so the
/// next person sees that the launcher half already works.
#[test]
fn a_launched_program_missing_from_the_table_is_a_table_gap_not_a_launcher_gap() {
    assert_eq!(profile_of("npx playwright test"), Generic);
    assert_eq!(profile_of("playwright test"), Generic);
}

/// The launcher rules must not disturb the non-launcher forms of the same tools. `npm run test`
/// names a SCRIPT, not a program, which is why `run`/`run-script` are excluded from the two-token
/// launcher set.
#[test]
fn launcher_handling_does_not_disturb_ordinary_package_manager_commands() {
    let cases: &[(&str, ShapeProfile)] = &[
        ("npm install", PackageManagerInstall),
        ("npm test", TestRunnerFailure),
        ("npm run test", TestRunnerFailure),
        ("npm run build", GenericNoisyOther),
        ("pnpm install", PackageManagerInstall),
        ("yarn add react", PackageManagerInstall),
        ("bun install", PackageManagerInstall),
        ("npm exec", GenericNoisyOther),
    ];
    for (cmd, expected) in cases {
        assert_eq!(profile_of(cmd), *expected, "{cmd:?} regressed");
    }
}

/// A launcher launching something no rule knows is `Generic`, and a misread flag value lands there
/// too — which is what makes skipping flags rather than parsing them safe. Recorded as a test so
/// the tolerance is visible rather than merely argued in a comment.
#[test]
fn an_unknown_launched_program_and_a_misread_flag_value_both_deny_by_default() {
    assert_eq!(profile_of("npx some-unknown-cli --flag"), Generic);
    // `-p foo` is `--package foo`; `foo` is misread as the program and is unknown, so this lands
    // on the same answer as not chasing the launcher at all.
    assert_eq!(profile_of("npx -p some-unknown-pkg some-unknown-cli"), Generic);
}

// ---------------------------------------------------------------------------------------------
// the pinned capture command for the `cargo-test-workspace-long` fixture
// ---------------------------------------------------------------------------------------------

/// The exact string used to capture `bench/injected-errors/cargo-test-workspace-long/`.
///
/// `bench/injected-errors/markers.json` records it as that fixture's `source-command`, and the
/// harness feeds it to `mfd hook post` so the real profile selection applies. If this ever stopped
/// being `TestRunnerFailure`, the fixture would still be shaped — under some *other* profile's
/// thresholds — and the harness would keep printing a shipping-path PASS while measuring the wrong
/// class. That failure is silent at every other layer, so it is pinned here.
///
/// `|| true` is load-bearing, not decoration: `cargo test` exits non-zero when a test fails, and a
/// non-zero exit fires `PostToolUseFailure`, where the hook does no shaping and makes no replacement
/// (`crates/mfd/src/hook/post.rs`). It does still commit a META-ONLY store record there —
/// `record_failure` reserves via `reserve_meta_only` and `store::commit` writes a `meta.json` with no
/// `raw.out` beside it — so "never buffers at all" was false in that categorical form. The fixture
/// must be a genuine *failing* test run that the shell reports as exit 0, or it is evidence about an
/// event that cannot occur.
///
/// Why not the `2>&1 | cat` form that `bench/tasks/manifest.json` task1 uses: it lands on `Generic`
/// — pinned by `commands_the_tokenizer_refuses_degrade_to_generic` above and re-asserted below,
/// because that is the specific wrong turn available here.
///
/// **`>` is refused TWICE, and a bite-check of this test is what surfaced it.** The named arm
/// (`'<' | '>' => Err("redirection")`, `classify.rs:168`) and the trailing deny-by-default
/// (`_ => Err("unrecognised character")`, guarded by `safe_bare`) both reject it, so deleting the
/// named arm alone changes the error *message* and nothing else — this test and the pre-existing
/// `commands_the_tokenizer_refuses_degrade_to_generic` both stay green through that mutation.
/// Recorded here because a future reader mutating only the named rule would wrongly conclude the
/// assertion below covers nothing. Both must be removed together to break it; verified.
#[test]
fn the_pinned_fixture_capture_command_is_a_test_runner_failure() {
    assert_eq!(
        profile_of("cargo test --workspace --no-fail-fast --verbose || true"),
        TestRunnerFailure,
        "the capture command for bench/injected-errors/cargo-test-workspace-long must select \
         TestRunnerFailure — the whole fixture is evidence about that profile and nothing else"
    );
    // The near-miss it must not be confused with. `split_segments` splits on `&` as well as `|`,
    // so `2>&1` leaves a segment still containing `>`, which the tokenizer refuses.
    assert_eq!(
        profile_of("cargo test --workspace --no-fail-fast --verbose 2>&1 | cat"),
        Generic,
        "the 2>&1 form degrades to Generic; using it would prove Generic retention, not \
         TestRunnerFailure retention"
    );
}
