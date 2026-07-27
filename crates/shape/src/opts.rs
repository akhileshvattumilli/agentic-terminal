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

/// The largest output probe P1 observed Claude Code leave **inline**, and therefore a proven lower
/// bound on its persistence threshold.
///
/// No profile's `byte_threshold` may reach this. Above CC's threshold the model stops seeing the
/// output at all and gets a content-blind first-2 KB `<persisted-output>` preview instead, so a
/// profile that declines to shape in that band is declining precisely where the platform is about
/// to cut blindly — the worst of both. `no_profile_byte_threshold_reaches_the_persistence_floor`
/// enforces it.
///
/// **Why the proven bound rather than 30,000.** `docs/l2-payload-contract.md` (probe P1) brackets
/// the threshold instead of pinning it: 20,833 chars stayed inline, 41,634 persisted, and the doc
/// declines to equate it with the 30,000-char inline clamp — "plausibly but not provably the same
/// 30,000". A guard set at 30,000 is only sound if the true threshold is at least that; a guard at
/// the largest confirmed-inline size is sound wherever in the bracket it actually falls. P2v is
/// what makes the band worth defending at all: shaping above the threshold does still apply, and
/// the raw original is still persisted, so there is something real to be gained by shaping there.
pub const CC_PERSISTENCE_FLOOR_BYTES: usize = 20_833;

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
            // gets the highest bar for touching anything at all — but that bar has to stay under
            // CC_PERSISTENCE_FLOOR_BYTES. At the previous 32 KiB it did not: a 31 KB test-runner
            // failure was past CC's persistence threshold, so the model saw a content-blind 2 KB
            // preview, while Manifold read 31 KB as "not big enough to shape" and did nothing. The
            // profile with the strictest retention requirement was the one silently abandoning the
            // failing assertion. 20 KiB keeps it the most conservative profile of the seven while
            // closing that band.
            ShapeProfile::TestRunnerFailure => ShapeOpts {
                profile,
                line_threshold: 400,
                byte_threshold: 20 * 1024,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Every profile. The exhaustive match in `every_profile_is_listed` is what keeps this
    /// complete: adding a variant breaks that match, which is the prompt to extend this list so
    /// the threshold guard below covers the new class too.
    const ALL_PROFILES: &[ShapeProfile] = &[
        ShapeProfile::PackageManagerInstall,
        ShapeProfile::ContainerBuild,
        ShapeProfile::TestRunnerFailure,
        ShapeProfile::VcsLog,
        ShapeProfile::CompilerBuildVerbose,
        ShapeProfile::GenericNoisyOther,
        ShapeProfile::Generic,
    ];

    #[test]
    fn every_profile_is_listed() {
        for p in ALL_PROFILES {
            // Deliberately exhaustive and deliberately empty: this match exists only so that a new
            // variant stops compiling here rather than quietly escaping the guard below.
            match p {
                ShapeProfile::PackageManagerInstall
                | ShapeProfile::ContainerBuild
                | ShapeProfile::TestRunnerFailure
                | ShapeProfile::VcsLog
                | ShapeProfile::CompilerBuildVerbose
                | ShapeProfile::GenericNoisyOther
                | ShapeProfile::Generic => {}
            }
        }
        assert_eq!(
            ALL_PROFILES.len(),
            7,
            "a ShapeProfile variant was added without extending ALL_PROFILES"
        );
    }

    /// No profile may decline to shape a payload Claude Code is about to persist.
    ///
    /// `byte_threshold` is an *eligibility* bar, so a threshold above the persistence floor opens a
    /// dead band `[floor, byte_threshold]` where CC replaces the output with a content-blind 2 KB
    /// preview and Manifold, which exists to do better than that, does nothing at all.
    #[test]
    fn no_profile_byte_threshold_reaches_the_persistence_floor() {
        for &p in ALL_PROFILES {
            let opts = ShapeOpts::for_profile(p);
            assert!(
                opts.byte_threshold < CC_PERSISTENCE_FLOOR_BYTES,
                "profile {} has byte_threshold {} B, at or above the {} B persistence floor: an \
                 output between them is persisted by CC and shown to the model as a blind 2 KB \
                 preview, while Manifold declines to shape it — see probe P1 in \
                 docs/l2-payload-contract.md",
                p.as_str(),
                opts.byte_threshold,
                CC_PERSISTENCE_FLOOR_BYTES
            );
        }
        // `Generic` is built from the default, but a future edit could give the default its own
        // value, so check the source directly rather than only through the profile.
        assert!(
            ShapeOpts::default().byte_threshold < CC_PERSISTENCE_FLOOR_BYTES,
            "the default byte_threshold reaches the persistence floor"
        );
    }

    /// The reported regression, stated as the concrete case: a 31 KB test-runner failure.
    ///
    /// Past CC's persistence threshold, so the model gets a blind preview — and under the old
    /// 32 KiB bar, so Manifold skipped it. The class with the strictest retention requirement was
    /// the one abandoning the failing assertion.
    #[test]
    fn a_31_kb_test_runner_failure_is_eligible_for_shaping() {
        let opts = ShapeOpts::for_profile(ShapeProfile::TestRunnerFailure);
        for size in [21 * 1024, 31 * 1024, 32 * 1024] {
            assert!(
                size > opts.byte_threshold,
                "a {size} B test-runner failure is not eligible for shaping (threshold {} B), but \
                 CC has already persisted it and shown the model 2 KB of it",
                opts.byte_threshold
            );
        }
    }

    /// Closing the band must not be done by making the strictest-retention class the most eager to
    /// truncate. It stays the highest bar of the seven; it just sits under the floor now.
    #[test]
    fn test_runner_failure_keeps_the_highest_bar() {
        let strictest = ShapeOpts::for_profile(ShapeProfile::TestRunnerFailure);
        for &p in ALL_PROFILES {
            if p == ShapeProfile::TestRunnerFailure {
                continue;
            }
            let other = ShapeOpts::for_profile(p);
            assert!(
                strictest.byte_threshold >= other.byte_threshold,
                "test-runner-failure ({} B) now shapes more eagerly than {} ({} B); it is the \
                 class where over-eager truncation does the most damage",
                strictest.byte_threshold,
                p.as_str(),
                other.byte_threshold
            );
            assert!(strictest.line_threshold >= other.line_threshold);
        }
    }
}
