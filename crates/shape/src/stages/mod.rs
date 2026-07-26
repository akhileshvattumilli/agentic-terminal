//! Shaping stages, declared in dependency order (task 1.3f freeze).
//!
//! All five modules are declared here **against empty stubs** so that no Wave-2 session has to
//! touch this file. SHAPE-A owns `ansi` + `progress`, SHAPE-B owns `dedup` + `monotonic`, and
//! `truncate` is deliberately excluded from the fan-out: it is the hardest stage, it is gated on
//! task 1.2's red harness, and it runs last and alone.
//!
//! Ordering is risk order, mechanical first: strip escapes, resolve cursor redraws, collapse
//! repetition, compress monotonic runs, and only then drop anything on the basis of what it
//! appears to mean.

/// 1.4a — ANSI/OSC strip via `vte`'s `Perform`, dual-purpose shaping and sanitization.
pub mod ansi;
/// 1.4c — collapse runs of identical lines to one plus a count, recoverably.
pub mod dedup;
/// 1.4e — the error/failure-signal classifier `truncate` biases against dropping.
pub mod detector;
/// 1.4d — compress monotonically increasing runs to first/last/step; non-monotonic must survive.
pub mod monotonic;
/// 1.4b — resolve CR/progress redraws by feeding the region through `avt` and reading back the
/// visible text. Never hand-reimplement cursor semantics.
pub mod progress;
/// 1.4e — error-biased truncation plus its detector. Hardest, last, and gated on 1.2.
pub mod truncate;
