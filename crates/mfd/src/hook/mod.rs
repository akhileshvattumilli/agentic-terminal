//! Claude Code hook entry points.
//!
//! `classify` decides whether a Bash command is shapeable; `pre` turns that decision into the
//! PreToolUse response document. `post` (task 0.5) is still a no-op living in `main.rs`.

pub mod classify;
pub mod pre;
