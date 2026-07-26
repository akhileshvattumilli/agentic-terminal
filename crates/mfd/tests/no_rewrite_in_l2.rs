//! Task 1.5 acceptance: **no code path in the shipped L2 pipeline constructs a
//! `classify::Decision::Rewrite`.**
//!
//! Why this is a source scan rather than a runtime assertion: `Decision::Rewrite` is the L1
//! artifact that P0 killed. CC 2.1.220 re-matches Bash permission rules against the post-hook
//! command, so a `PreToolUse` rewrite is a live permission-deny bypass. The L2 path never returns
//! a `Decision` at all, so there is no value to assert on at runtime — the only way to state "this
//! cannot happen" is to show the shipped modules never mention it.
//!
//! Task 1.5 reuses the archived tokenizer read-only, which is exactly the change that makes this
//! test worth having: `hook::profile` now imports from `hook::classify`, and this is what keeps
//! that import honest.

use std::fs;
use std::path::{Path, PathBuf};

/// The two archived L1 modules. They are allowed to mention `Rewrite`; they simply may not be
/// *reached* from the shipped path.
///
/// **Path-anchored, not bare filenames.** The glob below walks four crate source trees, so
/// matching on `"pre.rs"` alone would exempt a future `crates/shape/src/pre.rs` from the guard
/// purely because of what it was named — a hole of exactly the kind this test exists to close,
/// and a silent one. Only these two specific paths are archived.
const ARCHIVED_L1: &[&str] = &["crates/mfd/src/hook/classify.rs", "crates/mfd/src/hook/pre.rs"];

/// Whether `path` is one of the archived L1 modules, compared on a separator-normalized suffix so
/// the check reads the same on Windows and Unix.
fn is_archived_l1(path: &Path) -> bool {
    let norm = path.to_string_lossy().replace('\\', "/");
    ARCHIVED_L1.iter().any(|archived| norm.ends_with(archived))
}

/// Every source file reachable from the shipped L2 path.
///
/// `crates/mfd/src` is **globbed**, not enumerated. A hand-written list silently stops covering
/// the thing it guards the moment someone adds a file: drop in a `hook/rewrite.rs` and the guard
/// keeps passing while the very code it exists to forbid walks back in. Excluding the archived
/// modules by name is safe in a way that including files by name is not — a missed exclusion
/// fails loudly, a missed inclusion fails silently.
fn shipped_l2_sources() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in [
        root.join("crates/mfd/src"),
        root.join("crates/shape/src"),
        root.join("crates/protocol/src"),
        root.join("crates/mfd-mcp/src"),
    ] {
        collect_rs(&dir, &mut files);
    }
    let before = files.len();
    files.retain(|p| !is_archived_l1(p));
    assert_eq!(
        before - files.len(),
        ARCHIVED_L1.len(),
        "the archived-module exclusion matched {} files, not {}; the anchored paths have gone \
         stale and the guard is either scanning the archive or exempting the wrong file",
        before - files.len(),
        ARCHIVED_L1.len()
    );
    assert!(
        files.len() >= 10,
        "the source glob found only {} files; it is probably pointed at the wrong directory and \
         would pass vacuously",
        files.len()
    );
    files
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Strip `//` and `/* */` so a comment explaining why we do NOT construct a `Rewrite` cannot fail
/// the very test it is explaining.
///
/// String-literal aware, which matters in both directions: a `"//"` inside a literal must not
/// start a comment (that would blind the scan to everything after it on the line), and a `"/*"`
/// inside a literal must not open a block comment (that would blind it to whole files). This test
/// scans its own test suite's neighbours, and several of them contain URLs and path strings.
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_block = false;
    let mut in_string: Option<char> = None;

    while let Some(c) = chars.next() {
        if in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        if let Some(quote) = in_string {
            out.push(c);
            if c == '\\' {
                // Escapes are kept verbatim; only their "does not close the literal" effect matters.
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == quote {
                in_string = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                in_string = Some(c);
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block = true;
            }
            _ => out.push(c),
        }
    }
    out
}

/// A call to `classify(` that is not the tail of a longer identifier such as `reclassify(`.
fn calls_classify(code: &str) -> bool {
    code.match_indices("classify(").any(|(i, _)| {
        i == 0
            || !code[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

#[test]
fn the_classify_call_check_does_not_fire_on_similarly_named_functions() {
    assert!(calls_classify("let d = classify(cmd);"));
    assert!(calls_classify("classify(cmd)"));
    assert!(!calls_classify("let d = reclassify(cmd);"));
    assert!(!calls_classify("preclassify(cmd)"));
}

/// The exclusion must name a path, not a filename. Excluding `"pre.rs"` across four crate source
/// trees would hand any future file that happened to share the name a permanent exemption from
/// the guard, without anyone choosing that.
#[test]
fn the_archive_exclusion_is_anchored_to_the_archive_directory() {
    assert!(is_archived_l1(Path::new("/repo/crates/mfd/src/hook/classify.rs")));
    assert!(is_archived_l1(Path::new(r"C:\repo\crates\mfd\src\hook\pre.rs")));
    // Same basename, different crate: still guarded.
    assert!(!is_archived_l1(Path::new("/repo/crates/shape/src/pre.rs")));
    assert!(!is_archived_l1(Path::new("/repo/crates/mfd-mcp/src/classify.rs")));
    // Same basename, same crate, different module: still guarded.
    assert!(!is_archived_l1(Path::new("/repo/crates/mfd/src/pre.rs")));
}

/// The comment stripper must not be fooled by a literal, in either direction.
#[test]
fn strip_comments_is_string_literal_aware() {
    // A `//` inside a literal must not blind the scan to the rest of the line.
    let src = r#"let url = "https://example.com/x"; let d = Decision::Rewrite;"#;
    assert!(strip_comments(src).contains("Decision::Rewrite"));
    // A `/*` inside a literal must not swallow the remainder of the file.
    let src2 = r#"let glob = "/*"; let d = Decision::Rewrite;"#;
    assert!(strip_comments(src2).contains("Decision::Rewrite"));
    // And real comments are still removed.
    assert!(!strip_comments("// Decision::Rewrite\nok").contains("Rewrite"));
    assert!(!strip_comments("/* Decision::Rewrite */ ok").contains("Rewrite"));
}

#[test]
fn the_shipped_l2_path_never_constructs_a_rewrite() {
    let mut offenders = Vec::new();
    for file in shipped_l2_sources() {
        let Ok(src) = fs::read_to_string(&file) else {
            continue;
        };
        let code = strip_comments(&src);
        for needle in ["Decision::Rewrite", "Decision :: Rewrite"] {
            if code.contains(needle) {
                offenders.push(format!("{} mentions {needle}", file.display()));
            }
        }
        // Calling the classifier at all would mean the L1 decision logic is back in the path, even
        // if the `Rewrite` variant is never named directly. The check requires a non-identifier
        // character before `classify(` so it does not fire on `reclassify(` or `preclassify(`,
        // which are different functions and would be a false positive nobody could act on.
        if code.contains("classify::classify") || calls_classify(&code) {
            offenders.push(format!("{} calls the L1 classifier", file.display()));
        }
    }
    assert!(
        offenders.is_empty(),
        "L1's rewrite path has re-entered the shipped L2 pipeline:\n  {}",
        offenders.join("\n  ")
    );
}

/// The read-only reuse must stay read-only: `profile.rs` may import the tokenizing half and
/// nothing else.
#[test]
fn profile_imports_only_the_tokenizing_half_of_the_classifier() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook/profile.rs");
    let src = fs::read_to_string(&path).expect("read profile.rs");
    let code = strip_comments(&src);

    assert!(
        code.contains("use super::classify::{tokenize, Word}"),
        "profile.rs should import exactly `tokenize` and `Word` from the archived classifier"
    );
    for forbidden in ["Decision", "RESERVED", "is_detach_flag"] {
        assert!(
            !code.contains(forbidden),
            "profile.rs reaches into the classifier's decision machinery via `{forbidden}`; only \
             the tokenizing half may be reused"
        );
    }
}

/// The archived module is still expected to exist, with its suite intact. This test would
/// otherwise pass trivially if someone deleted `classify.rs` outright — which the roadmap
/// explicitly forbids ("delete nothing, resurrect nothing").
#[test]
fn the_archived_classifier_still_exists() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook/classify.rs");
    let src = fs::read_to_string(&path).expect("classify.rs must not be deleted");
    assert!(src.contains("Decision::Rewrite"), "the archived L1 path should still be intact");
}
