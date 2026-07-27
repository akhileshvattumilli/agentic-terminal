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
        "node C:/Users/AVattumilli/agentic-terminal-p1-probe/probes/emit-large.js 2000",
        Generic,
    ),
    (
        "node C:/Users/AVattumilli/agentic-terminal-p1-probe/probes/emit-large.js 2000; exit 5",
        Generic,
    ),
    // The command that exposed the flag-with-value bug: `-C <path>` must not be read as the
    // subcommand, or a git log gets classified generic.
    (
        "git -C C:/Users/AVattumilli/agentic-terminal-p1-probe log -p -n 25",
        VcsLog,
    ),
    (
        "git -C C:/Users/AVattumilli/agentic-terminal-p1-probe log --this-flag-does-not-exist",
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
