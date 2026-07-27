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

impl ShapeProfile {
    /// Whether truncation must not cut through this class's failure-summary region.
    ///
    /// Only `test-runner-failure` says yes, and it is the reason 1.5 exists: a test runner puts
    /// the one line the agent needs — which assertion failed, and where — in a summary block that
    /// generic head/tail truncation is perfectly capable of eliding. Task 1.4e reads this.
    pub fn protects_failure_summary(self) -> bool {
        matches!(self, ShapeProfile::TestRunnerFailure)
    }

    /// The class's stable string name, matching `bench/corpus/manifest.json`.
    ///
    /// Named here so the corpus, the profile selector and any report all use one spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ShapeProfile::PackageManagerInstall => "package-manager-install",
            ShapeProfile::ContainerBuild => "container-build",
            ShapeProfile::TestRunnerFailure => "test-runner-failure",
            ShapeProfile::VcsLog => "vcs-log",
            ShapeProfile::CompilerBuildVerbose => "compiler-build-verbose",
            ShapeProfile::GenericNoisyOther => "generic-noisy-other",
            ShapeProfile::Generic => "generic",
        }
    }
}

impl ShapeOpts {
    /// Options tuned for one command class.
    ///
    /// Everything is expressed as a method over the frozen fields rather than as new fields:
    /// `ShapeOpts` was frozen at task 1.3f so three Wave-2 tracks could compile against one
    /// definition, and adding a member now would break any struct literal built without
    /// `..Default::default()`. Methods cannot.
    ///
    /// The numbers are deliberately conservative and are not tuned — tuning belongs to 1.6 and
    /// 1.9b, against the frozen corpus, where a change can be measured instead of asserted.
    pub fn for_profile(profile: ShapeProfile) -> Self {
        let base = ShapeOpts::default();
        match profile {
            // A failing test run is the case where over-eager truncation does real damage, so it
            // gets the highest bar for touching anything at all.
            ShapeProfile::TestRunnerFailure => ShapeOpts {
                profile,
                line_threshold: 400,
                byte_threshold: 32 * 1024,
                ..base
            },
            // Logs and container builds are the genuinely repetitive classes, and the ones where
            // tail-dropping costs least.
            ShapeProfile::VcsLog | ShapeProfile::ContainerBuild => ShapeOpts {
                profile,
                line_threshold: 120,
                byte_threshold: 8 * 1024,
                ..base
            },
            ShapeProfile::PackageManagerInstall
            | ShapeProfile::CompilerBuildVerbose
            | ShapeProfile::GenericNoisyOther => ShapeOpts {
                profile,
                line_threshold: 200,
                byte_threshold: 16 * 1024,
                ..base
            },
            // Deny-by-default: an unrecognized command gets the most conservative treatment, not
            // the most aggressive.
            ShapeProfile::Generic => ShapeOpts { profile, ..base },
        }
    }

    /// Convenience for 1.4e: does this run have a failure-summary region to protect?
    pub fn protect_failure_summary(&self) -> bool {
        self.profile.protects_failure_summary()
    }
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
