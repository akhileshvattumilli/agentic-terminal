//! Claude Code hook entry points.
//!
//! `classify` decides whether a Bash command is shapeable; `pre` turns that decision into the
//! PreToolUse response document. `post` applies the L2 backstop (mechanical head/tail
//! truncation) to whatever passed through L1 untouched.

pub mod classify;
pub mod post;
pub mod pre;
