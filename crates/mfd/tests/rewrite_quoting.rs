//! Task 0.4: the rewrite string must survive bash.
//!
//! `hook pre` does not hand Claude Code an argv — it hands it a COMMAND STRING, and CC runs that
//! string through `/usr/bin/bash -c` (see `bench/overhead/early-findings.md`). So the quoting in
//! `mfd_exec_command` is load-bearing: if bash re-splits or re-expands a token, the rewrite is
//! silently wrong in exactly the way the fidelity claim forbids. These tests close the loop by
//! actually running the generated string through bash and reading the argv back out.

use mfd::hook::classify::{classify, Decision};
use mfd::hook::pre::mfd_exec_command;
use std::process::Command;

fn mfd_fwd() -> String {
    env!("CARGO_BIN_EXE_mfd").replace('\\', "/")
}

/// The bash that matters is the one Claude Code uses: Git Bash's `/usr/bin/bash`
/// (`bench/overhead/early-findings.md`). A bare `Command::new("bash")` on Windows resolves to
/// `C:\WINDOWS\System32\bash.exe` — the WSL launcher — which is a different shell with different
/// filesystem semantics and is not what we need to prove anything about.
fn bash_exe() -> String {
    if let Some(p) = std::env::var_os("MFD_TEST_BASH") {
        return p.to_string_lossy().into_owned();
    }
    for cand in [
        "C:/Program Files/Git/usr/bin/bash.exe",
        "C:/Program Files/Git/bin/bash.exe",
    ] {
        if std::path::Path::new(cand).exists() {
            return cand.to_string();
        }
    }
    "bash".to_string()
}

/// Run the generated command string through bash and return the argv the child observed.
/// `None` if bash is not on PATH (the string-level assertions below still run).
fn argv_through_bash(env: &[(String, String)], argv: &[String]) -> Option<Vec<String>> {
    let mfd = mfd_fwd();
    // The child of `mfd exec` is mfd itself in `__echo-argv` mode, which prints one arg per line.
    let mut full = vec![mfd.clone(), "__echo-argv".to_string()];
    full.extend(argv.iter().cloned());
    let cmdline = mfd_exec_command(&mfd, env, &full);

    let out = Command::new(bash_exe())
        .arg("-c")
        .arg(&cmdline)
        .output()
        .ok()?;
    assert!(
        out.status.success(),
        "bash failed for `{cmdline}`: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("utf8 argv");
    // Trailing newline after the last arg produces one empty tail element; drop it.
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    lines.pop();
    Some(lines)
}

fn bash_available() -> bool {
    Command::new(bash_exe())
        .args(["-c", "exit 0"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn nasty_argv_arrives_byte_exact() {
    let cases: &[&[&str]] = &[
        &["plain", "args"],
        &["with spaces inside"],
        &["it's got a single quote"],
        &["'fully single quoted'"],
        &["\"double quoted\""],
        &["she said \"hi\""],
        &["a && b ; c | d"],
        &["$HOME", "${NOPE}", "$(date)", "`date`"],
        &["*.tmp", "a/{b,c}", "~/src", "file[0-9].txt"],
        &["back\\slash", "trailing\\"],
        &["café-日本-🜁"],
        &[""],
        &["-d", "--detach", "--"],
        &["a'b'c", "''", "'"],
    ];
    if !bash_available() {
        eprintln!("SKIP nasty_argv_arrives_byte_exact: bash not on PATH");
        return;
    }
    for case in cases {
        let want = s(case);
        let got = argv_through_bash(&[], &want).expect("bash");
        assert_eq!(got, want, "argv corrupted in transit for {case:?}");
    }
}

#[test]
fn env_prefix_reaches_the_child_and_nothing_else() {
    if !bash_available() {
        eprintln!("SKIP env_prefix_reaches_the_child_and_nothing_else: bash not on PATH");
        return;
    }
    let mfd = mfd_fwd();
    let env = vec![
        ("FOO".to_string(), "a b".to_string()),
        ("Q".to_string(), "it's".to_string()),
    ];
    // Ask bash to print the child's view of the vars, then the parent's view afterwards.
    let cmdline = format!(
        "{} ; echo \"parent=${{FOO:-unset}}\"",
        mfd_exec_command(
            &mfd,
            &env,
            &[bash_exe(), "-c".into(), "echo child=$FOO/$Q".into()]
        )
    );
    let out = Command::new(bash_exe())
        .arg("-c")
        .arg(&cmdline)
        .output()
        .expect("bash");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("child=a b/it's"), "child env wrong: {text}");
    // W2-b2's oracle in miniature: `--env` is child-scoped, it must not leak to the parent shell.
    assert!(
        text.contains("parent=unset"),
        "env leaked to parent: {text}"
    );
}

/// The end-to-end shape: a real fixture command → classify → rewrite string → bash → argv.
/// This is the composition the hook actually performs, asserted in one place.
#[test]
fn fixture_commands_round_trip_through_bash() {
    if !bash_available() {
        eprintln!("SKIP fixture_commands_round_trip_through_bash: bash not on PATH");
        return;
    }
    for command in [
        "git commit -m 'a && b'",
        "echo \"she said \\\"hi\\\"\"",
        "npm install",
        "echo café-日本",
    ] {
        let Decision::Rewrite { env, argv } = classify(command) else {
            panic!("`{command}` should be a rewrite");
        };
        let got = argv_through_bash(&env, &argv).expect("bash");
        assert_eq!(got, argv, "`{command}` did not round-trip through bash");
    }
}

/// The literal shape of the generated string, so a regression is legible in the diff rather than
/// only showing up as a bash-level failure.
#[test]
fn generated_string_shape() {
    let env = vec![("FOO".to_string(), "a b".to_string())];
    let argv = s(&["npm", "test", "it's"]);
    assert_eq!(
        mfd_exec_command("C:/m/mfd.exe", &env, &argv),
        "'C:/m/mfd.exe' exec --env 'FOO=a b' -- 'npm' 'test' 'it'\\''s'"
    );
    assert_eq!(
        mfd_exec_command("C:/m/mfd.exe", &[], &s(&["ls"])),
        "'C:/m/mfd.exe' exec -- 'ls'"
    );
}
