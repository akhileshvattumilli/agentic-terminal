//! Frozen shaping interface (task 1.3f).
//!
//! These types exist so Wave 2 can open at all. `crates/shape/src/stages/*` (SHAPE-A, SHAPE-B),
//! `crates/mfd/src/hook/profile.rs` (1.5) and the orchestrator (1.6) all need to agree on the
//! same three types, and without them frozen up front each of those sessions would discover it
//! needs to edit the same file.
//!
//! **After 1.3f, only the TRACK PROBE/CONTRACT owner edits this file.** Wave-2 tracks fill in
//! their own stage modules against these types; they do not extend them. If a stage genuinely
//! needs a new option, ask rather than adding it — a silently widened interface is how three
//! parallel sessions end up with three conflicting versions of it.
//!
//! `crates/shape` stays pure and syntax-agnostic: it never learns shell syntax. Classification
//! happens in `mfd`'s hook (which has `tool_input`) and arrives here as a [`ShapeProfile`].

/// The command class a payload belongs to, from the task-1.1 corpus taxonomy.
///
/// Selected in `mfd`'s hook by task 1.5 and passed in, so the shaping pipeline can vary
/// thresholds and per-stage behavior without knowing anything about commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeProfile {
    PackageManagerInstall,
    ContainerBuild,
    /// The class with the strictest retention requirement: truncation must not cut through the
    /// failure-summary region.
    TestRunnerFailure,
    VcsLog,
    CompilerBuildVerbose,
    GenericNoisyOther,
    /// Unrecognized. Deny-by-default carries over from the P0 classifier: an unknown command gets
    /// the most conservative treatment, not the most aggressive.
    #[default]
    Generic,
}

/// Everything the pipeline needs to know about how to shape one payload.
#[derive(Debug, Clone)]
pub struct ShapeOpts {
    pub profile: ShapeProfile,
    /// Line count above which a payload becomes eligible for truncation.
    pub line_threshold: usize,
    /// Byte count above which a payload becomes eligible, independent of line count.
    pub byte_threshold: usize,
    /// Hard ceiling on the shaped result.
    ///
    /// Probe P2 is why this exists and why the default is small. Once a command's output crosses
    /// Claude Code's ~30 KB persistence threshold, the model sees our replacement only as the
    /// first ~2 KB of a `<persisted-output>` preview — so a replacement larger than that is
    /// silently cut, and shaping that gets re-truncated is shaping nobody can reason about.
    pub max_shaped_bytes: usize,
}

impl Default for ShapeOpts {
    fn default() -> Self {
        // Thresholds carried over from the P0 backstop; 1.5 parameterizes them per profile and
        // 1.6 composes the stages under them. They are placeholders, not tuned values.
        ShapeOpts {
            profile: ShapeProfile::Generic,
            line_threshold: 200,
            byte_threshold: 16 * 1024,
            max_shaped_bytes: 2 * 1024,
        }
    }
}

/// The result of shaping one payload.
pub struct ShapedResult {
    pub output: Vec<u8>,
    /// Whether shaping changed anything. `false` means byte-identical passthrough — which is the
    /// default, and is what makes the kill-switch trustworthy.
    pub truncated: bool,
}
