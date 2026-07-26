//! Claude Code hook entry points.
//!
//! `post` is the live L2 surface: it stores the raw output, shapes it, and returns the
//! replacement plus a pointer header. `store` is the buffer write it depends on.
//!
//! `classify` and `pre` are the archived L1 path. P0 found that CC 2.1.220 re-matches Bash
//! permission rules against the post-hook command, making a `PreToolUse` rewrite a live
//! permission-deny bypass, so L1 ships nowhere. They stay in-tree with their test suite because
//! the tokenizer is reused read-only for shaping-profile selection (task 1.5) and would serve any
//! future revival — but nothing in the L2 path may construct a `classify::Decision::Rewrite`.

pub mod classify;
pub mod post;
pub mod profile;
pub mod pre;
pub mod prune;
pub mod store;
