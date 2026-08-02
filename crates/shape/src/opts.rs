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

/// How much of our replacement the model actually sees once Claude Code has persisted the original
/// (probe P2, `docs/l2-payload-contract.md`): the first ~2 KB of a `<persisted-output>` wrapper.
///
/// Above [`CC_PERSISTENCE_FLOOR_BYTES`] this is a hard ceiling imposed by the platform, not a
/// preference of ours, so [`ShapeOpts::effective_max_shaped_bytes`] clamps the profile's budget to
/// it. Measured, not chosen: the live `git log -p` run in `probes/results/e2e-1-3-live-validation.
/// json` emitted `bytes_shaped = 9,642` while the model received ~2 KB — about 79% of what the
/// shaper produced was discarded downstream, and the shaper did not know it.
pub const CC_PREVIEW_BYTES: usize = 2 * 1024;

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

    /// The budget genuinely available for a payload of `raw_len` bytes.
    ///
    /// Two bands, and the difference between them is the platform's, not ours. Below
    /// [`CC_PERSISTENCE_FLOOR_BYTES`] the model receives whatever we return, so the budget is
    /// simply [`ShapeOpts::max_shaped_bytes`]. At or above it Claude Code has already persisted the
    /// original and re-cuts our reply to a [`CC_PREVIEW_BYTES`] head preview — so a budget larger
    /// than that describes bytes the model never receives, and shaping to it produces exactly the
    /// discrepancy probe P2 measured. Clamping here makes the budget mean the same thing in both
    /// bands: *what the model gets*.
    ///
    /// A no-op for every profile shipped today, since all seven default to a 2 KiB
    /// `max_shaped_bytes` — which is the point. 1.9b tunes these numbers against the corpus, and
    /// this is what keeps a tuned-upward budget from silently re-opening the gap.
    ///
    /// Expressed as a method rather than a field for the reason given on
    /// [`ShapeOpts::for_profile`]: the struct was frozen at task 1.3f and methods cannot break a
    /// struct literal built without `..Default::default()`.
    pub fn effective_max_shaped_bytes(&self, raw_len: usize) -> usize {
        if raw_len >= CC_PERSISTENCE_FLOOR_BYTES {
            self.max_shaped_bytes.min(CC_PREVIEW_BYTES)
        } else {
            self.max_shaped_bytes
        }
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

    /// Every profile — **generated** from [`next_profile`] rather than maintained beside it.
    ///
    /// The previous revision was a hand-written array guarded by `assert_eq!(ALL_PROFILES.len(),
    /// 7)`, which compared two hardcoded 7s and therefore enforced nothing: a new variant added to
    /// the exhaustive match and given its own `for_profile` arm, but forgotten here, escaped the
    /// byte-threshold guard below in silence. Deriving the list from the chain removes the second
    /// place a variant has to be remembered.
    fn all_profiles() -> Vec<ShapeProfile> {
        let mut v = vec![FIRST_PROFILE];
        while let Some(next) = next_profile(*v.last().unwrap()) {
            assert!(
                !v.contains(&next),
                "next_profile() cycles at {}; the chain must be a line, not a loop",
                next.as_str()
            );
            v.push(next);
        }
        v
    }

    /// Head of the chain [`all_profiles`] walks.
    const FIRST_PROFILE: ShapeProfile = ShapeProfile::PackageManagerInstall;

    /// The successor of `p` in canonical order, or `None` at the end of the chain.
    ///
    /// Exhaustive on purpose: a new `ShapeProfile` variant fails to compile here, and the arm the
    /// author is forced to write is the same edit that splices it into [`all_profiles`]. That is
    /// strictly stronger than the old array-plus-length-assert, though not airtight — Rust has no
    /// variant enumeration without a macro or a `strum`-class dependency, and `crates/shape`'s
    /// manifest was frozen at 1.3f. The residual hole is an author who writes `NewVariant => None`
    /// without pointing anything *at* `NewVariant`, leaving it unreachable; `no_profile_is_
    /// unreachable_from_the_chain` below is what makes even that loud.
    fn next_profile(p: ShapeProfile) -> Option<ShapeProfile> {
        use ShapeProfile::*;
        match p {
            PackageManagerInstall => Some(ContainerBuild),
            ContainerBuild => Some(TestRunnerFailure),
            TestRunnerFailure => Some(VcsLog),
            VcsLog => Some(CompilerBuildVerbose),
            CompilerBuildVerbose => Some(GenericNoisyOther),
            GenericNoisyOther => Some(Generic),
            Generic => None,
        }
    }

    #[test]
    fn every_profile_is_listed() {
        let all = all_profiles();
        // Each entry must round-trip through `for_profile`, which is what catches a copy-paste in
        // that match ("ContainerBuild => ShapeOpts { profile: VcsLog, .. }") — a bug the old
        // length-only assertion could not see either.
        for &p in &all {
            assert_eq!(
                ShapeOpts::for_profile(p).profile,
                p,
                "for_profile({}) returned a different profile than it was asked for",
                p.as_str()
            );
        }
        // Every profile must also name itself distinctly, since `as_str` is what the corpus
        // manifest and every report key off. Two variants sharing a name is the other way a new
        // class can hide inside an existing one's numbers.
        let mut names: Vec<&str> = all.iter().map(|p| p.as_str()).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "two profiles share an as_str() name");
    }

    /// The residual hole in [`next_profile`], made loud — the test its doc comment promises.
    ///
    /// It was described there and never written, which is the worse of the two failure modes: a
    /// doc naming a guard that does not exist stops the next reader looking for one. The hole is
    /// real. Give a new variant the arm `NewVariant => None` without pointing anything at it and
    /// the compiler is satisfied, `all_profiles()` never yields it, and
    /// `no_profile_byte_threshold_reaches_the_persistence_floor` passes over a `byte_threshold` of
    /// 32 KiB — silently reopening the exact 31 KB dead band that guard exists to close.
    ///
    /// The literal list below is deliberate duplication, and it is the only mechanism available:
    /// Rust cannot enumerate an enum's variants without a macro or a `strum`-class dependency, and
    /// `crates/shape`'s manifest was frozen at 1.3f. Naming each variant once here is what turns
    /// "unreachable from the chain" from silent into a failure.
    #[test]
    fn no_profile_is_unreachable_from_the_chain() {
        let all = all_profiles();
        for p in [
            ShapeProfile::PackageManagerInstall,
            ShapeProfile::ContainerBuild,
            ShapeProfile::TestRunnerFailure,
            ShapeProfile::VcsLog,
            ShapeProfile::CompilerBuildVerbose,
            ShapeProfile::GenericNoisyOther,
            ShapeProfile::Generic,
        ] {
            assert!(
                all.contains(&p),
                "{} is not reachable from FIRST_PROFILE by walking next_profile(), so every guard \
                 in this file steps over it — including the persistence-floor check",
                p.as_str()
            );
        }
    }

    /// No profile may decline to shape a payload Claude Code is about to persist.
    ///
    /// `byte_threshold` is an *eligibility* bar, so a threshold above the persistence floor opens a
    /// dead band `[floor, byte_threshold]` where CC replaces the output with a content-blind 2 KB
    /// preview and Manifold, which exists to do better than that, does nothing at all.
    #[test]
    fn no_profile_byte_threshold_reaches_the_persistence_floor() {
        for &p in &all_profiles() {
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

    /// The same floor from the other end: no profile may PRODUCE a reply CC will persist.
    ///
    /// RESUME-2026-07-29 §5 prerequisite 4, pinned the way its sibling above is — a per-profile
    /// assert against the product's own values, plus the default, in the profile-invariants module.
    ///
    /// The two guard opposite halves of one contract and neither implies the other. The sibling is
    /// about what Manifold DECLINES: a `byte_threshold` above the floor leaves a band where CC gives
    /// the model a blind preview and Manifold does nothing. This one is about what Manifold EMITS: a
    /// `max_shaped_bytes` at or above the floor means the replacement is itself persisted and shown
    /// as a content-blind 2 KB preview, so shaping ran, spent the header, and handed the model the
    /// same blind preview it would have got by doing nothing. [`ShapeOpts::effective_max_shaped_bytes`]
    /// clamps to [`CC_PREVIEW_BYTES`] above the floor and therefore hides the consequence at runtime
    /// while leaving the configured number wrong — which is why the *configured* value is what gets
    /// asserted here.
    ///
    /// **Why this needs its own assert rather than the coverage it already had.** The harness's
    /// `PROFILE_THRESHOLDS` pin reaches every profile's `max_shaped_bytes` transitively, but that
    /// test's subject is the harness table, and its failure message tells the reader to fix the
    /// number IN THE HARNESS. Task 1.9b exists to retune `max_shaped_bytes`; an editor who pushes it
    /// past the floor and then follows that instruction has silenced the only thing that noticed.
    /// The message below names the invariant instead, and there is nothing else to edit.
    #[test]
    fn no_profile_max_shaped_bytes_reaches_the_persistence_floor() {
        for &p in &all_profiles() {
            let opts = ShapeOpts::for_profile(p);
            assert!(
                opts.max_shaped_bytes < CC_PERSISTENCE_FLOOR_BYTES,
                "profile {} has max_shaped_bytes {} B, at or above the {} B persistence floor: the \
                 replacement Manifold emits would itself be persisted by CC and shown to the model \
                 as a blind {} B preview, so shaping would spend a pointer header to deliver the \
                 same preview doing nothing delivers — see probe P1 in docs/l2-payload-contract.md",
                p.as_str(),
                opts.max_shaped_bytes,
                CC_PERSISTENCE_FLOOR_BYTES,
                CC_PREVIEW_BYTES
            );
        }
        // Same reason as the sibling's: `Generic` inherits this field from the default, and 1.9b
        // retunes the default. Checked at the source as well as through the profile.
        assert!(
            ShapeOpts::default().max_shaped_bytes < CC_PERSISTENCE_FLOOR_BYTES,
            "the default max_shaped_bytes reaches the persistence floor"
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

    /// The two budget bands, on a profile whose budget is deliberately larger than CC's preview so
    /// the clamp has something to do.
    ///
    /// Every shipped profile sits at 2 KiB, where the clamp is a no-op — a test built only on those
    /// would pass with `effective_max_shaped_bytes` returning `self.max_shaped_bytes` unconditionally
    /// and would therefore be testing nothing.
    #[test]
    fn the_budget_is_clamped_only_above_the_persistence_floor() {
        let generous = ShapeOpts {
            max_shaped_bytes: 8 * 1024,
            ..ShapeOpts::default()
        };
        assert_eq!(
            generous.effective_max_shaped_bytes(CC_PERSISTENCE_FLOOR_BYTES - 1),
            8 * 1024,
            "below the floor the model receives what we return, so the budget stands"
        );
        assert_eq!(
            generous.effective_max_shaped_bytes(CC_PERSISTENCE_FLOOR_BYTES),
            CC_PREVIEW_BYTES,
            "at the floor CC re-cuts to a preview, so a larger budget is bytes nobody receives"
        );
        // A budget already under the preview width is never raised to it.
        let tight = ShapeOpts {
            max_shaped_bytes: 512,
            ..ShapeOpts::default()
        };
        assert_eq!(tight.effective_max_shaped_bytes(1_000_000), 512);
    }

    /// Closing the band must not be done by making the strictest-retention class the most eager to
    /// truncate. It stays the highest bar of the seven; it just sits under the floor now.
    #[test]
    fn test_runner_failure_keeps_the_highest_bar() {
        let strictest = ShapeOpts::for_profile(ShapeProfile::TestRunnerFailure);
        for &p in &all_profiles() {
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
