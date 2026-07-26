//! Task 1.8 item 1 + 2: the distribution config ships **both** binaries, through every channel.
//!
//! # Why a Rust test reads TOML and JSON
//!
//! Because the thing being guarded is not Rust and has no other guard. `cargo-dist` is not
//! installed on this machine and crates.io is unreachable from it, so the config below has never
//! been executed — `dist plan` is the real verification and it is outstanding (see
//! `dist/README.md`). What CAN be checked here, today, is the one property whose violation is
//! silent and expensive: that `mfd-mcp` is still in the shipping set.
//!
//! An install with `mfd` and without `mfd-mcp` shapes output down and then cannot recover any of
//! it. That is strictly worse than no install: text is removed, a pointer header promises it is
//! recoverable, and the tool that would recover it is absent. Nothing at build time notices, and
//! nothing at run time notices until a model calls `manifold_fetch_full` and finds no server.
//!
//! These tests are deliberately dumb string checks. A parser for cargo-dist's schema would be a
//! second implementation of a format this repository does not own, and it would fail differently
//! from the tool rather than the same way.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    // `crates/mfd` -> repo root.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

/// Drop whole-line `//`, `/*`, `*/` and `*` comments, leaving the code.
fn strip_comment_lines(source: &str) -> String {
    source
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !(t.starts_with("//") || t.starts_with("/*") || t.starts_with('*'))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Both binaries in the cargo-dist config, and the comment saying why, still present.
#[test]
fn the_dist_config_ships_both_binaries() {
    let config = read("dist/dist-workspace.toml");

    // Uncommented lines only: a `[dist.bin]` table that someone commented out would otherwise
    // satisfy a naive `contains`.
    let live: String = config
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(live.contains("[dist.bin]"), "no [dist.bin] table:\n{live}");
    assert!(live.contains("mfd = true"), "`mfd` is not in the shipping set");
    assert!(
        live.contains("mfd-mcp = true"),
        "`mfd-mcp` is not in the shipping set. An install that shapes output and cannot recover \
         it is worse than no install at all.\n{live}"
    );
}

/// One config, three channels: the two one-liners and the npm wrapper.
#[test]
fn the_dist_config_emits_all_three_installers() {
    let config = read("dist/dist-workspace.toml");
    let installers = config
        .lines()
        .find(|l| l.trim_start().starts_with("installers"))
        .unwrap_or_else(|| panic!("no `installers` key:\n{config}"));
    for channel in ["shell", "powershell", "npm"] {
        assert!(
            installers.contains(&format!("\"{channel}\"")),
            "the {channel} installer is not emitted: {installers}"
        );
    }
}

/// The npm wrapper exposes both binaries too, and keeps both install routes.
#[test]
fn the_npm_wrapper_ships_both_binaries_by_both_routes() {
    let manifest: serde_json::Value =
        serde_json::from_str(&read("npm/package.json")).expect("npm/package.json parses");

    let bins = manifest["bin"].as_object().expect("a `bin` map");
    assert!(bins.contains_key("mfd"), "npm wrapper does not expose `mfd`");
    assert!(
        bins.contains_key("mfd-mcp"),
        "npm wrapper does not expose `mfd-mcp`; recovery would be unreachable for npm installs"
    );

    // Route 1: optionalDependencies, one per supported platform.
    let optional = manifest["optionalDependencies"]
        .as_object()
        .expect("optionalDependencies");
    assert!(
        optional.len() >= 5,
        "expected a platform package per target, got {}",
        optional.len()
    );

    // Route 2: the postinstall fallback. `optionalDependencies` alone is not reliable — npm can
    // silently skip them when a lockfile came from another platform (npm/cli#4828) — so the
    // absence of this script is a real regression, not a simplification.
    assert_eq!(
        manifest["scripts"]["postinstall"], "node postinstall.js",
        "the postinstall fallback is gone; optionalDependencies alone is not reliable"
    );
    assert!(
        repo_root().join("npm/postinstall.js").is_file(),
        "package.json declares a postinstall script that does not exist"
    );
}

/// Run the fallback's verify-then-install step FOR REAL, and fail the build if it misbehaves.
///
/// This is the guard the string checks below cannot be. A grep for `createHash("sha256")` and
/// `throw` cannot distinguish a `throw` from a `console.warn` on the same line — flip one to the
/// other and every assertion in `the_postinstall_fallback_verifies_what_it_downloads` still
/// passes while a tampered archive installs cleanly. `npm/test/install-fallback.mjs` builds real
/// `.tar.gz` fixtures in a scratch directory and drives `installArchive` against them: a correct
/// digest (the control, which stops the other cases passing vacuously), a tampered one, and an
/// archive missing `mfd-mcp`.
///
/// Offline and hermetic — no network, no global state, scratch dirs only. The script exits
/// non-zero with a description if any case misbehaves, so its exit code is the assertion.
///
/// **This found a real bug on its first run.** `extract` passed the archive as an absolute path,
/// and GNU tar — which Git for Windows puts on PATH ahead of Windows' own bsdtar — reads a `-f`
/// argument containing a colon as `host:path`. Every Windows absolute path has one, so the
/// fallback died with `Cannot connect to C: resolve failed` on the platform it most needs to work
/// on. The string checks had been green over that code the whole time.
#[test]
fn the_postinstall_fallback_actually_refuses_a_tampered_archive() {
    let script = repo_root().join("npm/test/install-fallback.mjs");
    assert!(script.is_file(), "missing {}", script.display());

    let out = std::process::Command::new("node")
        .arg(&script)
        .output()
        .expect("run node; it is a documented build-env dependency of this repo");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "npm/test/install-fallback.mjs failed:\n{stdout}\n{stderr}"
    );
    // Exit 0 alone would also be what a script that silently skipped every case produces, so the
    // completion line is checked too.
    assert!(
        stdout.contains("all install-fallback checks passed"),
        "the script exited 0 without running its checks:\n{stdout}\n{stderr}"
    );
}

/// The fallback downloader must not be talked into an insecure fetch.
///
/// It runs on a rare path, which makes it a *better* target rather than a less important one: it
/// downloads an archive, unpacks it, marks it executable, and wires it into the user's shell
/// hooks.
#[test]
fn the_postinstall_fallback_verifies_what_it_downloads() {
    // Both files, because the property belongs to the package rather than to one module: the
    // fetch and its TLS posture are in `postinstall.js`, the digest comparison and the
    // half-install refusal moved to `lib/install.js` so they could be executed by the test above.
    // Reading only one would let a property pass by being relocated.
    //
    // Comment lines are stripped first. Those headers *discuss* `rejectUnauthorized` in order to
    // say it is never touched, and a check that read the prose would report the documentation of
    // a safeguard as a violation of it. Whole-line comments only, because trimming at `//` would
    // also cut every `https://` URL in half.
    let script = format!(
        "{}\n{}",
        strip_comment_lines(&read("npm/postinstall.js")),
        strip_comment_lines(&read("npm/lib/install.js"))
    );
    let script = script.as_str();

    assert!(
        script.contains("createHash(\"sha256\")"),
        "the downloaded archive is not checksummed"
    );
    assert!(
        script.contains("checksum mismatch"),
        "a checksum is computed but nothing refuses a mismatch"
    );
    // Weak digests are not acceptable for an integrity check on an executable.
    for weak in ["\"md5\"", "\"sha1\""] {
        assert!(!script.contains(weak), "a weak digest ({weak}) is used");
    }
    // TLS verification must never be turned off, by either spelling.
    for disable in ["rejectUnauthorized", "NODE_TLS_REJECT_UNAUTHORIZED"] {
        assert!(
            !script.contains(disable),
            "the downloader touches {disable}; certificate verification must stay on"
        );
    }
    assert!(
        script.contains("https is required"),
        "the downloader does not refuse a non-https URL"
    );
    // A half install is refused rather than shipped.
    assert!(
        script.contains("refusing a half install"),
        "the fallback would accept an archive missing one of the two binaries"
    );
}
