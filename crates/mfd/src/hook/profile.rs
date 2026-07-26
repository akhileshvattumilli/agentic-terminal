//! Task 1.5 — read-only shaping-profile selection.
//!
//! Maps `tool_input.command` to one of the six task-1.1 corpus classes, so the pipeline can pick
//! thresholds and per-stage behavior without `crates/shape` ever learning shell syntax.
//!
//! # Reading a command is allowed; rewriting one is not
//!
//! A PostToolUse hook **reads** `tool_input.command`. That is inspection, not rewriting, and it
//! carries none of the permission-rebinding risk that killed L1 — permissions were evaluated long
//! ago and the command has already run. So this module reuses the archived P0 tokenizer
//! (`classify::tokenize`), which is the best artifact of that phase: quoting, escapes and
//! assignment prefixes are all already handled, and correctly. The `Decision::Rewrite` half stays
//! archived and unreferenced; `tests/no_rewrite_in_l2.rs` asserts the shipped path never builds
//! one.
//!
//! # Deny-by-default
//!
//! Anything unrecognized is [`ShapeProfile::Generic`], which gets the most conservative treatment
//! rather than the most aggressive. A misclassification here costs a suboptimal threshold; the
//! opposite default would cost dropped output.

use shape::ShapeProfile;

use super::classify::{tokenize, Word};

/// Classify a command string into a shaping profile.
///
/// Total: every input returns a profile and none panics.
pub fn profile_of(command: &str) -> ShapeProfile {
    // Claude Code's own permission matcher decomposes compound commands (probe P4), so the hook
    // fires for `cd x && npm i` — which means profile selection has to look past the leading
    // segment or it would classify half the corpus as `cd`.
    for segment in split_segments(command) {
        let profile = profile_of_simple(segment);
        if profile != ShapeProfile::Generic {
            // First recognized tool wins. In a pipeline the interesting output is usually the
            // producer's, and in `a && b` the later command's failure is what matters — but
            // guessing between them is worse than a stable, explainable rule.
            return profile;
        }
    }
    ShapeProfile::Generic
}

/// How many launcher hops `classify_words` will follow before giving up.
///
/// Termination does not depend on this — every hop advances the word slice by at least one — but a
/// stated bound is cheaper to verify than an argument about it, and nothing real nests deeper than
/// `npx -y pnpm exec jest`.
const MAX_LAUNCHER_DEPTH: usize = 4;

/// Classify one segment that contains no shell control operators.
fn profile_of_simple(segment: &str) -> ShapeProfile {
    // The archived tokenizer, used only for its tokenizing half. It bails on anything it does not
    // fully understand, and a bail here simply means `Generic`.
    let Ok(words) = tokenize(segment) else {
        return ShapeProfile::Generic;
    };
    classify_words(skip_assignments(&words), 0)
}

/// The index of the program a launcher invocation actually runs, if `words` starts with one.
///
/// `npx jest` is a jest run; classifying it as `npx` — a program no rule knows — sent it to
/// `Generic`, which is how the corpus's only test-runner fixture came to be shaped under the wrong
/// profile. `npx`, `bunx` and the two-token `pnpm exec` / `yarn dlx` family are all launchers: the
/// interesting output belongs to what they launch.
///
/// **Flags are skipped rather than parsed, and a flag's value can therefore be misread as the
/// program** — `npx -p foo bar` reads `foo`. That is deliberate, not overlooked: resolving it needs
/// a per-flag table of which options take a value, which is exactly what the subcommand scan below
/// was designed to avoid.
///
/// The misread is *usually* harmless, because [`classify_program`] matches against a known set and
/// an unrecognized guess lands on `Generic` — the same answer as not chasing the launcher at all
/// (`npx -p some-unknown-pkg some-cli` → `generic`, measured). **But "usually" is the honest word,
/// and an earlier revision of this comment claimed "always".** When the flag's value is itself a
/// known program AND a recognized subcommand follows it, the misread produces a wrong
/// *non-`Generic`* class. Measured:
///
/// ```text
/// npx -p git log jest          -> vcs-log          (should be test-runner-failure)
/// npx -p docker build jest     -> container-build  (should be test-runner-failure)
/// pnpm exec -p git log jest    -> vcs-log          (should be test-runner-failure)
/// ```
///
/// That is the harmful direction: `vcs-log`'s 120-line / 8 KiB thresholds applied to a test run,
/// with `protect_failure_summary()` off. The benign direction is fine — `npx -p jest git` reads
/// `jest` and yields `test-runner-failure`, which is the conservative class.
///
/// Left as-is by ruling, and it is the right call: nobody writes
/// `-p <known-tool> <known-subcommand> <real-program>`, 1.4e's detector still funds the failure
/// lines whatever the profile, and a three-entry table for `-p`/`--package`/`-c` would half-close
/// the class while *looking* closed — `--node-arg`, `--userconfig`, `--registry` and `--shell` all
/// take values too. A partial table is worse than a documented limit.
///
/// Known gap, recorded rather than guessed at: `bun x jest` (a space, not `bunx`) is not handled;
/// no fixture uses it and `bun`'s own subcommand rules would need reworking to tell `x` apart from
/// a script name.
///
/// # This fix does not make `npx jest` work end to end — the hook never sees it
///
/// **Not this module's defect, and deliberately not fixed here.** The shipped hook registration
/// matches `Bash(cargo *)`, `Bash(docker *)`, `Bash(git *)` and `Bash(npm *)`. `Bash(npm *)` does
/// **not** match `npx jest`, so on the shipping path that command never fires the hook at all and
/// the profile below is never consulted. The harness's hook mode only observes the improvement
/// because it invokes `mfd hook post` directly, bypassing the predicate.
///
/// So there are two independent defects and this is only the second one. The first — that the
/// allowlist predicate cannot see the commands the detector exists for — is an open decision
/// carried in the §12 gate memo, and `npx jest` / `npx vitest` / `npx playwright test` are its most
/// concrete instance. Fixing the classification is still right on its own: the allowlist will
/// eventually be widened or replaced, and when it is, this must already be correct.
fn launched_program_at(words: &[Word]) -> Option<usize> {
    let program = leaf_name(&words.first()?.value);
    match program {
        "npx" | "bunx" => next_non_flag(words, 1),
        // Two-token launchers. `run`/`run-script` are deliberately NOT here: `npm run test` names
        // a SCRIPT, not a program, and the existing rule already reads it correctly.
        "npm" | "pnpm" | "yarn" | "bun" => {
            let sub = next_non_flag(words, 1)?;
            if matches!(words[sub].value.as_str(), "exec" | "dlx") {
                next_non_flag(words, sub + 1)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The first word at or after `from` that is not an unquoted flag. A quoted word is never a flag —
/// same reasoning as the subcommand scan, where quoting marks something as data.
fn next_non_flag(words: &[Word], from: usize) -> Option<usize> {
    (from..words.len())
        .find(|&i| !(words[i].first_quoted.is_none() && words[i].value.starts_with('-')))
}

/// Classify a tokenized command, following launchers up to [`MAX_LAUNCHER_DEPTH`].
fn classify_words(rest: &[Word], depth: usize) -> ShapeProfile {
    let Some(head) = rest.first() else {
        return ShapeProfile::Generic;
    };
    if depth < MAX_LAUNCHER_DEPTH {
        if let Some(i) = launched_program_at(rest) {
            return classify_words(&rest[i..], depth + 1);
        }
    }
    // A quoted program name is fine here, unlike in the archived classifier. That module refused
    // one because it was deciding whether to REWRITE the command, where a quoted name is a real
    // hazard. This module only picks thresholds, and on Windows the quoted form is how you
    // actually invoke a tool under `C:/Program Files/...` — refusing it would send a common case
    // to `Generic` for no benefit. The tokenizer has already removed the quotes.
    let program = leaf_name(&head.value);
    // Candidate subcommands: non-flag words appearing BEFORE the first long (`--`) flag.
    //
    // Two failure modes bound this, and the rule is the narrowest thing that avoids both. Taking
    // only the first non-flag word misreads a short flag's value — `git -C /repo log` puts
    // `/repo` there. Scanning every non-flag word instead picks up long-flag VALUES:
    // `cargo build --features test` would find `test` and call a compile a test run.
    //
    // In every tool here the subcommand precedes any long flag, so stopping at the first `--`
    // excludes flag values without needing a per-tool table of which flags take one. Short-flag
    // values survive the scan but are harmless, because each rule matches against a known
    // subcommand set that a path or a tag will not collide with.
    let mut args: Vec<&str> = Vec::new();
    for w in rest.iter().skip(1) {
        if w.first_quoted.is_none() && w.value.starts_with("--") {
            break;
        }
        if !w.value.starts_with('-') {
            // Quoted args are kept: `npm "install"` is still an install, and matching against a
            // known set means a quoted string that is not a subcommand simply never matches.
            args.push(w.value.as_str());
        }
    }

    classify_program(program, &args)
}

/// The table. Kept as one function so the whole mapping is readable at once, rather than
/// scattered across per-tool helpers that hide how few rules there really are.
fn classify_program(program: &str, args: &[&str]) -> ShapeProfile {
    use ShapeProfile::*;
    // Does any non-flag argument name one of these subcommands?
    let has = |set: &[&str]| args.iter().any(|a| set.contains(a));

    match program {
        // Cargo is the reason subcommands matter at all: the corpus classifies `cargo build` as a
        // verbose compile, `cargo test` as a test runner, and `cargo clippy` as neither.
        // Test is checked first — for a command naming both, the failure output is what matters.
        "cargo" => {
            if has(&["test", "bench", "nextest"]) {
                TestRunnerFailure
            } else if has(&["build", "check", "rustc", "doc"]) {
                CompilerBuildVerbose
            } else if has(&["install", "add", "fetch", "update"]) {
                PackageManagerInstall
            } else {
                GenericNoisyOther
            }
        }

        // Package managers. `npm test` and `npm run test` are test runs, not installs.
        "npm" | "pnpm" | "yarn" | "bun" => {
            if has(&["test", "t"]) {
                TestRunnerFailure
            } else if has(&["run", "run-script", "exec", "dlx"]) {
                GenericNoisyOther
            } else {
                PackageManagerInstall
            }
        }
        "pip" | "pip3" | "uv" | "poetry" | "pipenv" => PackageManagerInstall,
        "apt" | "apt-get" | "brew" | "dnf" | "yum" | "apk" | "choco" | "winget" => {
            PackageManagerInstall
        }
        "go" => {
            if has(&["test"]) {
                TestRunnerFailure
            } else if has(&["build", "vet", "install"]) {
                CompilerBuildVerbose
            } else {
                GenericNoisyOther
            }
        }

        // Container builds.
        "docker" | "podman" | "buildah" | "nerdctl" => {
            if has(&["build", "buildx", "compose"]) {
                ContainerBuild
            } else {
                GenericNoisyOther
            }
        }
        "docker-compose" => ContainerBuild,

        // Test runners.
        "pytest" | "jest" | "vitest" | "mocha" | "phpunit" | "rspec" | "tox" | "nose2" => {
            TestRunnerFailure
        }
        "dotnet" => {
            if has(&["test"]) {
                TestRunnerFailure
            } else if has(&["build", "publish", "restore"]) {
                CompilerBuildVerbose
            } else {
                GenericNoisyOther
            }
        }
        "gradle" | "gradlew" => {
            if has(&["test", "check"]) {
                TestRunnerFailure
            } else {
                CompilerBuildVerbose
            }
        }
        "mvn" | "maven" => {
            if has(&["test", "verify"]) {
                TestRunnerFailure
            } else {
                CompilerBuildVerbose
            }
        }

        // Version control. Only the genuinely log-shaped subcommands: `git status` is small, and
        // `git commit` is not something anyone needs shaped.
        "git" => {
            if has(&["log", "diff", "show", "blame", "reflog"]) {
                VcsLog
            } else {
                GenericNoisyOther
            }
        }
        "hg" | "svn" => {
            if has(&["log", "diff"]) {
                VcsLog
            } else {
                GenericNoisyOther
            }
        }

        // Compilers and build drivers.
        "make" | "cmake" | "ninja" | "bazel" | "tsc" | "webpack" | "rollup" | "vite" | "esbuild"
        | "gcc" | "g++" | "clang" | "clang++" | "rustc" | "javac" | "msbuild" | "swc" => {
            CompilerBuildVerbose
        }

        _ => Generic,
    }
}

/// Strip a directory prefix and a Windows executable extension.
///
/// `./node_modules/.bin/jest` and `C:/Program Files/nodejs/npm.cmd` are the same tools as `jest`
/// and `npm`, and a profile selector that missed them would silently degrade to `Generic` on
/// exactly the machines Manifold is being built on.
fn leaf_name(raw: &str) -> &str {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    for ext in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stripped) = leaf
            .len()
            .checked_sub(ext.len())
            .filter(|_| leaf.to_ascii_lowercase().ends_with(ext))
            .map(|cut| &leaf[..cut])
        {
            return stripped;
        }
    }
    leaf
}

/// Skip a leading `FOO=bar` run, matching the archived classifier's own rule so the two cannot
/// disagree about where a command actually begins.
fn skip_assignments(words: &[Word]) -> &[Word] {
    let mut idx = 0;
    while idx < words.len() {
        let w = &words[idx];
        let Some(eq) = w.unquoted_eq else { break };
        let name = &w.value[..eq];
        let name_is_clean = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && w.first_quoted.is_none_or(|q| q >= eq);
        if !name_is_clean {
            break;
        }
        idx += 1;
    }
    &words[idx..]
}

/// Split on unquoted shell control operators, quote-aware.
///
/// The archived tokenizer deliberately refuses compound commands — it was built to decide whether
/// something was safe to *rewrite*, and a compound never was. Profile selection has a weaker job,
/// so it does the segmentation itself and then hands each simple segment to that tokenizer. Only
/// quoting needs respecting here, so that `echo "a && b"` stays one segment.
fn split_segments(command: &str) -> Vec<&str> {
    let bytes = command.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                // Inside single quotes bash honours no escapes at all.
                if c == b'\\' && q == b'"' {
                    i += 2;
                    continue;
                }
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                b'\'' | b'"' => quote = Some(c),
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'|' | b'&' | b';' | b'\n' => {
                    segments.push(&command[start..i]);
                    // Step over a two-character operator so `&&` does not yield an empty segment.
                    let width = if i + 1 < bytes.len() && bytes[i + 1] == c { 2 } else { 1 };
                    i += width;
                    start = i;
                    continue;
                }
                _ => {}
            },
        }
        i += 1;
    }
    segments.push(&command[start..]);
    segments
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
