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

/// Every source file reachable from the shipped L2 path. `classify.rs` and `pre.rs` are the
/// archived L1 modules and are deliberately excluded — they are allowed to mention `Rewrite`,
/// they simply may not be *reached*.
fn shipped_l2_sources() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![
        root.join("crates/mfd/src/main.rs"),
        root.join("crates/mfd/src/lib.rs"),
        root.join("crates/mfd/src/hook/mod.rs"),
        root.join("crates/mfd/src/hook/post.rs"),
        root.join("crates/mfd/src/hook/store.rs"),
        root.join("crates/mfd/src/hook/profile.rs"),
    ];
    for dir in [
        root.join("crates/shape/src"),
        root.join("crates/protocol/src"),
        root.join("crates/mfd-mcp/src"),
    ] {
        collect_rs(&dir, &mut files);
    }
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
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_block = false;
    while let Some(c) = chars.next() {
        if in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        match c {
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
        // Calling the classifier at all would mean the L1 decision logic is back in the path,
        // even if the `Rewrite` variant is never named directly.
        if code.contains("classify::classify") || code.contains("classify(") {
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
