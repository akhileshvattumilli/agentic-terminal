//! The text and geometry layer of input-state detection — task 2.9b, **round 2**.
//!
//! Everything here is a pure function of one screen row plus a cursor column. Nothing in this
//! module reads a clock, a session, a stream or a counter, which is deliberate: the layered
//! evaluator in [`crate::input_state`] owns every decision that depends on *when* something was
//! observed, and this module owns only the question *what does the cursor's row say*. That split
//! is what lets the recognizers be scored against a corpus offline (see
//! `tests/input_state_detect_2_9b.rs`) rather than only observed agreeing with a live session.
//!
//! # Why this layer exists at all, and what it does not get to decide
//!
//! 2.9a's headline finding, reproduced by its review gate: **nothing structural separates a
//! password prompt from a busy silent program — only the text does.** The negative fixture
//! `busyquiet` prints `Working: `, parks its cursor one past the colon, goes quiet for six
//! seconds and stays alive; a `password` wedge does all four of those things identically. Of the
//! nine signals the spike tabulated side by side, six are byte-identical between them
//! (`daemon/spikes/input-state-2.9a.md` §5). So a text recognizer is not a shortcut taken because
//! the structural work was hard — it is the only discriminator that was measured to exist.
//!
//! What follows from that is the rule every pattern below is written against: **a recognizer must
//! be argued against a partial line, not against a prompt.** The spike found this defect *in its
//! own detector*: the pager rule first carried a `:\s*$` alternative meant to catch `less`'s bare
//! colon prompt, and it matched `Working: ` — a false wake on the one arm the whole spike existed
//! to exclude. It was found by scoring the rule against the corpus, not by reading it. Every
//! recognizer here therefore carries [`its own negative test`](#tests) asserting it does not match
//! that line, one test per recognizer rather than one test for the set, because two guards that
//! each pass only because the other catches every fixture are only found by mutating each alone.
//!
//! # Anchoring, stated per recognizer
//!
//! The four wedge recognizers are the three the roadmap caps 2.9b at plus `press any key`, which
//! decision D2 ruled in: it is the Windows-native prompt (`cmd.exe /c pause`) the 2.9a brief
//! required be captured, and the spike scored it at +1 correct / 0 new errors (its detector D6).
//!
//! Each pattern is the one the spike **measured**, not a generalisation of it. Where a real prompt
//! shape is knowingly missed, it is named in that recognizer's docs as backlog rather than guessed
//! at — a widening no corpus scored is exactly how the `:\s*$` defect got in.
//!
//! # The prompt-tail recognizer is different in kind, and is treated differently
//!
//! [`matches_prompt_tail`] is the only thing that separates `AtPrompt` from `AwaitingInput`
//! **without** OSC 133, which is to say on the default uninstrumented Windows box — a bare
//! `powershell.exe` emits zero OSC 133 marks, measured (`daemon/spikes/osc133-powershell.md` arm
//! 1). Decision D3 ruled it ships, and ruled that it ships **only** with a real non-prompt corpus
//! scored against it, because a recognizer whose input is arbitrary program output and whose
//! false-positive rate is unmeasured is the `:\s*$` defect one size up.
//!
//! That corpus is `tests/fixtures/input-state-2.9b/non-prompt-corpus/`, and **the rejections in
//! this recognizer were derived from scoring it, not from taste.** The scores before and after each
//! rejection are committed in that directory's `scores.md`; the test that reproduces them asserts
//! exact counts in both directions, so widening the rule fails it as loudly as narrowing it.

/// A named wedge — something inside the session that is waiting for the user to type.
///
/// Named rather than boolean because 2.10 decides whether to notify and 2.12 may decide whether to
/// answer, and *what* is being asked for is the whole of that decision. Deliberately
/// `manifoldd`-internal for now: making these variants matchable by an external MCP client is the
/// A11/A16 obligation round 1 deferred with an owner, task 2.12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wedge {
    /// A no-echo secret prompt. `daemon/spikes/input-state-2.9a.md` §3, arms `password` and
    /// `ps-securestring`.
    Password,
    /// A yes/no confirmation. Spike arm `confirm`.
    ConfirmYesNo,
    /// A pager waiting for a keypress to show the next screenful. Spike arm `pager-more`.
    Pager,
    /// `cmd.exe`'s `pause`, and everything that copies its wording. Spike arm `cmd-pause`;
    /// decision D2.
    PressAnyKey,
}

impl Wedge {
    /// Every recognizer, in the order [`first_wedge`] consults them.
    ///
    /// A named constant rather than a literal at each call site so that a fifth recognizer cannot
    /// be added to the module and silently left out of the corpus scoring, which walks this.
    pub const ALL: [Wedge; 4] = [
        Wedge::Password,
        Wedge::ConfirmYesNo,
        Wedge::Pager,
        Wedge::PressAnyKey,
    ];

    /// A stable name for reports and test failure messages.
    pub fn name(self) -> &'static str {
        match self {
            Wedge::Password => "password",
            Wedge::ConfirmYesNo => "confirm-yes-no",
            Wedge::Pager => "pager",
            Wedge::PressAnyKey => "press-any-key",
        }
    }

    /// This wedge's recognizer, as a function.
    ///
    /// Exists so the corpus scoring can walk [`Wedge::ALL`] and score **each recognizer
    /// separately**. A scorer that only called [`first_wedge`] would report the set's
    /// false-positive rate, and a set is exactly where two loose patterns hide behind each other.
    pub fn matches(self, row: &str) -> bool {
        match self {
            Wedge::Password => matches_password(row),
            Wedge::ConfirmYesNo => matches_confirm_yes_no(row),
            Wedge::Pager => matches_pager(row),
            Wedge::PressAnyKey => matches_press_any_key(row),
        }
    }
}

/// The first wedge whose recognizer claims `row`, or `None`.
///
/// Order is fixed by [`Wedge::ALL`] and is **not** a precedence claim: no two of these four
/// patterns can match the same line, which
/// `no_two_wedge_recognizers_claim_the_same_corpus_line` asserts over the whole corpus rather
/// than by inspection. If a fifth recognizer ever overlaps an existing one, that test fails and
/// the order becomes a decision someone has to make on purpose.
pub fn first_wedge(row: &str) -> Option<Wedge> {
    Wedge::ALL.into_iter().find(|w| w.matches(row))
}

// -------------------------------------------------------------------------------------------
// The four wedge recognizers
// -------------------------------------------------------------------------------------------

/// `password:` / `passphrase:`, case-insensitively, with optional spaces before the colon.
///
/// The spike's measured pattern (`/pass(word|phrase)\s*:/i`), which scored zero errors across its
/// fourteen arms and matched both the bare-Rust `password` fixture and PowerShell's
/// `Read-Host -AsSecureString`, whose rendering is `Password: `.
///
/// **Anchored on the literal word plus the colon**, which is what keeps it away from a partial
/// line: `Working: ` has the colon and not the word. The colon is required because "password" on
/// its own appears in ordinary output constantly — every `--help` text that documents a
/// `--password` flag, every log line about a rejected one.
///
/// **Knowingly missed, and left as backlog rather than guessed at:** `sudo`'s
/// `[sudo] password for alice:` puts a word between "password" and the colon, so this returns
/// false for it. Widening to "the word, then anything, then a colon at end of line" was not
/// scored against the corpus and is therefore not shipped; `sudo` is not a Windows prompt and no
/// arm in the spike produced this shape.
pub fn matches_password(row: &str) -> bool {
    let lower = row.to_ascii_lowercase();
    for word in ["password", "passphrase"] {
        let mut from = 0;
        while let Some(at) = lower[from..].find(word) {
            let after = from + at + word.len();
            let rest = lower[after..].trim_start_matches(' ');
            if rest.starts_with(':') {
                return true;
            }
            from = after;
        }
    }
    false
}

/// `[y/n]`, case-insensitively, in brackets.
///
/// The spike's measured pattern (`/\[y\/n\]/i`), which covers `[y/N]`, `[Y/n]` and `[y/n]`. The
/// brackets are the anchor and they are doing real work: `y/n` unbracketed appears in prose
/// (`answer y/n at the prompt`) and in `--help` output.
///
/// **Knowingly missed, named as backlog:** the parenthesised form `(y/n)`, `[yes/no]`, and the
/// single-letter `[Y]` / `[N]` default-marked forms. None of them appeared in any spike arm, so
/// none of them has a measured false-positive rate, and D3's whole point is that an unmeasured
/// widening is not shippable.
pub fn matches_confirm_yes_no(row: &str) -> bool {
    row.to_ascii_lowercase().contains("[y/n]")
}

/// `--` then optional spaces then `More` on a word boundary, case-insensitively.
///
/// The spike's measured pattern (`/--\s*More\b/i`), which claims `more.com`'s
/// `-- More (14%) --`.
///
/// # The alternative that is deliberately absent
///
/// An earlier version of this rule in the spike carried a `:\s*$` alternative, meaning to catch
/// `less`'s bare-colon prompt. **It matched the negative fixture's `Working: ` and scored a busy
/// program as a pager wedge** — a false wake on the one arm the spike existed to exclude
/// (`daemon/spikes/input-state-2.9a.md` §8). A bare trailing colon is the shape of half the
/// partial lines any program ever writes. It is not here, and `less` is in the documented backlog
/// with docker, ssh host keys, git credentials and REPLs.
pub fn matches_pager(row: &str) -> bool {
    let lower = row.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("--") {
        let after = from + at + 2;
        let rest = lower[after..].trim_start_matches(' ');
        if let Some(tail) = rest.strip_prefix("more") {
            // Word boundary, so `--moreover` is not a pager.
            if !tail.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                return true;
            }
        }
        from = after;
    }
    false
}

/// `press any key`, case-insensitively.
///
/// Decision D2's fourth recognizer. `cmd.exe`'s `pause` renders
/// `Press any key to continue . . .`; the three-word phrase is the anchor and it is specific
/// enough that no corpus line claims it (scored, see `scores.md`).
pub fn matches_press_any_key(row: &str) -> bool {
    row.to_ascii_lowercase().contains("press any key")
}

// -------------------------------------------------------------------------------------------
// The prompt-tail recognizer, and the rejections the corpus bought
// -------------------------------------------------------------------------------------------

/// Characters a shell prompt is allowed to end in. The spike's D7 set.
const PROMPT_TERMINATORS: [char; 4] = ['>', '$', '#', '%'];

/// Does `row` look like a shell sitting at a prompt?
///
/// True when the row's last non-blank character is one of [`PROMPT_TERMINATORS`] **and** none of
/// the three rejections below fires. This is 2.9a's detector D7, the best-scoring of its seven
/// (12 correct / 0 wrong / 2 unknown across fourteen arms) and the only rule that reaches
/// `AtPrompt` on an uninstrumented shell.
///
/// # The three rejections, each bought with a measured false-positive count
///
/// The naive rule — "last non-blank character is a terminator" — was scored against the
/// non-prompt corpus first, and its false positives are committed in
/// `tests/fixtures/input-state-2.9b/non-prompt-corpus/scores.md` alongside the score after each
/// rejection. Every rejection below exists because a real corpus line matched, and each one is
/// tight enough to name what it excludes:
///
/// 1. **A row containing `<` is markup, not a prompt.** `</project>`, `<Reference Include="x" />`
///    and every closing tag in an MSBuild log ends in `>`. No shell prompt contains `<`: it is an
///    illegal character in a Windows path, and a redirection typed at a prompt leaves the cursor
///    after the redirect target rather than after the `>`.
/// 2. **A terminator that is the tail of an arrow or a shift is not a prompt.** `->`, `=>` and
///    `>>` end log lines, diff headers and progress output. Only the character immediately before
///    the terminator is consulted, so a prompt whose path happens to contain a dash is unaffected.
/// 3. **A `%` immediately preceded by a digit is a percentage, not a prompt.** `45%`, `100%` —
///    build, test and download output is full of them, and this is the single largest
///    false-positive family the corpus produced. A `zsh` `%` prompt is preceded by a space or by a
///    path character, never by a digit.
///
/// # What is NOT rejected, stated so the gap is visible — and one rejection that was measured WRONG
///
/// Rejection 3 covers `%` only. **It was first written to cover `$` as well, on the currency
/// argument (`100$`), and that broke a measured arm:** the spike's `osc133-bare` prompt renders
/// `pty29$`, a digit immediately before a `$` terminator, and detector D7 claimed it correctly on
/// all three runs. The symmetric-looking generalisation would have silently un-claimed a prompt
/// the evidence base contains. It was caught by this module's own
/// `the_measured_idle_shell_prompts_are_claimed` test before anything was committed, and the
/// asymmetry is deliberate rather than an oversight: `%` after a digit is a shape the corpus
/// produces in bulk and no measured prompt exhibits, `$` after a digit is the reverse.
///
/// A `#` after a digit is likewise left alone: `#` is the root prompt and `12#` is not a shape any
/// corpus file produced. A row consisting of nothing but a terminator matches, because `$` alone is
/// a real prompt.
///
/// **This function does not decide anything on its own.** [`crate::input_state`] consults it only
/// after the cursor has been proven parked on this row ([`parking`]) and the session has been
/// proven quiet, and even then it yields `Confidence::Heuristic`. The corpus measures how often
/// the *text* is wrong; the parking and quiet gates are what make a wrong text reading cost an
/// `Unknown` rather than a false verdict.
pub fn matches_prompt_tail(row: &str) -> bool {
    prompt_tail_verdict(row) == PromptTail::Match
}

/// Why [`matches_prompt_tail`] answered the way it did.
///
/// **This exists so the corpus scoring can attribute each refusal to the rejection that produced
/// it, from the shipped rule rather than from a second copy of it.** A scorer that reimplemented
/// the three rejections in order to count them would be measuring its own reimplementation — the
/// exact shape `agent-workflow.md` §7 warns about, where the instrument is downstream of the thing
/// under test. With this, the committed per-rejection counts in `scores.md` are produced by the
/// function that ships, and deleting any one rejection changes its own count and fails its own
/// assertion. That is what "prove each guard alone" requires when the guards are in one function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptTail {
    /// Reads as a shell prompt.
    Match,
    /// The row is blank, or its last non-blank character is not one of [`PROMPT_TERMINATORS`]. Not
    /// a refusal — the rule was never in play.
    NotATerminator,
    /// Rejection 1: the row contains `<`, so it is markup.
    RefusedMarkup,
    /// Rejection 2: the terminator is the tail of `->`, `=>` or `>>`.
    RefusedArrow,
    /// Rejection 3: a `%` immediately after a digit, so it is a percentage.
    RefusedPercentage,
}

/// [`matches_prompt_tail`], with the reason. See [`PromptTail`].
pub fn prompt_tail_verdict(row: &str) -> PromptTail {
    let trimmed = trim_blanks(row);
    let mut chars = trimmed.chars().rev();
    let Some(last) = chars.next() else {
        return PromptTail::NotATerminator;
    };
    if !PROMPT_TERMINATORS.contains(&last) {
        return PromptTail::NotATerminator;
    }
    // Rejection 1: markup.
    if trimmed.contains('<') {
        return PromptTail::RefusedMarkup;
    }
    let before = chars.next();
    // Rejection 2: arrows and shifts.
    if matches!(before, Some('-') | Some('=') | Some('>')) {
        return PromptTail::RefusedArrow;
    }
    // Rejection 3: percentages. `%` only — see the docs above for the `$` variant that was tried
    // and measured wrong against the `pty29$` arm.
    if last == '%' && before.is_some_and(|c| c.is_ascii_digit()) {
        return PromptTail::RefusedPercentage;
    }
    PromptTail::Match
}

// -------------------------------------------------------------------------------------------
// Cursor parking, in column space
// -------------------------------------------------------------------------------------------

/// Where the cursor sits relative to the end of its row's text.
///
/// See [`parking`] for how it is computed and why the gap is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parking {
    /// `cursor_col - text_cols`: how far past the last written column the cursor is. Negative
    /// means the cursor is *inside* the text, which is a program repainting rather than a program
    /// waiting.
    pub gap: i64,
    /// Columns of the row up to and including the last non-blank one. **A column count, not a
    /// character count** — that distinction is the whole reason this takes an untrimmed row.
    pub text_cols: u16,
    /// The row has text and the cursor is at its end or one cell past it.
    pub parked: bool,
}

/// Is the cursor parked at the end of a partial line?
///
/// # Why the row must be untrimmed, and why the gap is signed — 2.9a rec 11.7
///
/// This is the recommendation the gate graded *measured and reproduced*, and it is the one that
/// makes the obvious implementation wrong. `GridCore::screen()` trims trailing spaces **by
/// documented decision** and additionally skips `WIDE_CHAR_SPACER` cells, so the length of a row
/// it returns is a **character count, not a column count** — off by one per wide character. A
/// cursor-versus-end-of-text comparison reconstructed from it is therefore wrong on any row
/// containing CJK text, invisibly to every happy-path fixture. `GridCore::row_untrimmed` exists
/// for exactly this comparison (decision D9(ii), an explicitly granted additive exception) and
/// returns one entry per column with the spacer cell included.
///
/// The gap is signed and accepted in `{0, 1}` rather than required to be zero because **a gap of
/// one is the normal prompt shape, not an anomaly**: prompts end in a space, and ConPTY renders
/// that trailing space as `ESC[1C` (cursor-forward) rather than as a space character, so the cell
/// is genuinely unwritten. The spike measured `gap == 1` on nine of its fourteen arms, including
/// every wedge. A detector requiring equality would miss almost every real prompt.
///
/// # Parking is a NECESSARY GATE and never sufficient — rec 11.3, *measured and reproduced*
///
/// Every quiet arm in the spike had a parked cursor, including the negative fixture, and adding
/// parking to bare quiescence bought **nothing**: detectors D2 and D3 scored identically, 8
/// correct and 6 wrong. What parking is good for is the other direction — it eliminates
/// `running-noisy` (cursor at column 0 of a blank row, mid-scroll) and `exited`. It is consulted
/// here for that, and it is never the last thing consulted before a verdict.
///
/// A blank row is **never** parked, whatever the cursor column. `running-noisy` sat at (29, 0) on
/// a blank row and the spike's own `parked` column reads `no` for it; a rule that called that
/// parked would classify a program mid-scroll as a program waiting.
pub fn parking(row_untrimmed: &[char], cursor_col: u16) -> Parking {
    let text_cols = row_untrimmed
        .iter()
        .rposition(|c| !is_blank(*c))
        .map(|i| i as u16 + 1)
        .unwrap_or(0);
    let gap = cursor_col as i64 - text_cols as i64;
    Parking {
        gap,
        text_cols,
        parked: text_cols > 0 && (gap == 0 || gap == 1),
    }
}

/// The row as text, with trailing blanks removed — what every recognizer above is given.
///
/// Takes the untrimmed column vector and produces a string. **Not the same as
/// `GridCore::screen()`'s row**: this keeps interior blanks and the spacer cell in place, so the
/// column arithmetic in [`parking`] and the text in the recognizers describe the same row.
pub fn row_text(row_untrimmed: &[char]) -> String {
    let end = row_untrimmed
        .iter()
        .rposition(|c| !is_blank(*c))
        .map_or(0, |i| i + 1);
    row_untrimmed[..end].iter().collect()
}

/// A cell with nothing in it. `alacritty_terminal` fills erased cells with `' '`; `'\0'` is
/// included because a grid built from a stream that never touched a column can report it, and a
/// NUL counted as text would make every blank row look written.
fn is_blank(c: char) -> bool {
    c == ' ' || c == '\0'
}

fn trim_blanks(row: &str) -> &str {
    row.trim_end_matches(is_blank)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The negative fixture, verbatim from `daemon/spikes/input-state-2.9a.md` §5: the cursor row
    /// of a program that is doing real CPU work and printing nothing.
    const BUSY_QUIET: &str = "Working: ";

    /// One test per recognizer, asserting it does not claim the negative fixture — A9, and
    /// `agent-workflow.md` §6's mutually-masking-guards rule. Four separate tests rather than one
    /// loop, so that deleting any single recognizer's anchor fails a test that names it.
    mod does_not_claim_the_negative_fixture {
        use super::*;

        #[test]
        fn password_does_not() {
            assert!(!matches_password(BUSY_QUIET), "{BUSY_QUIET:?}");
        }

        #[test]
        fn confirm_yes_no_does_not() {
            assert!(!matches_confirm_yes_no(BUSY_QUIET), "{BUSY_QUIET:?}");
        }

        /// The regression for the spike's own defect: the `:\s*$` alternative this rule no longer
        /// carries matched exactly this line.
        #[test]
        fn pager_does_not() {
            assert!(!matches_pager(BUSY_QUIET), "{BUSY_QUIET:?}");
        }

        #[test]
        fn press_any_key_does_not() {
            assert!(!matches_press_any_key(BUSY_QUIET), "{BUSY_QUIET:?}");
        }

        #[test]
        fn prompt_tail_does_not() {
            assert!(!matches_prompt_tail(BUSY_QUIET), "{BUSY_QUIET:?}");
        }

        /// And the set, so a fifth recognizer added later cannot claim it either.
        #[test]
        fn no_recognizer_at_all_does() {
            assert_eq!(first_wedge(BUSY_QUIET), None);
        }
    }

    /// Each recognizer claims the line the spike measured it against. Without these the negative
    /// tests above pass for a function that returns `false` unconditionally.
    #[test]
    fn each_recognizer_claims_its_own_measured_arm() {
        assert_eq!(first_wedge("Password:"), Some(Wedge::Password), "password arm");
        assert_eq!(
            first_wedge("Password: "),
            Some(Wedge::Password),
            "ps-securestring arm renders with a trailing space"
        );
        assert_eq!(
            first_wedge("Enter passphrase: "),
            Some(Wedge::Password),
            "passphrase spelling"
        );
        // The documented backlog miss, asserted as a miss so the gap is a pinned fact rather than
        // a sentence in a doc comment: a word between the noun and the colon defeats the anchor.
        assert_eq!(
            first_wedge("Enter passphrase for key '/c/id_rsa': "),
            None,
            "the openssh shape is knowingly missed; see matches_password's backlog note"
        );
        assert_eq!(
            first_wedge("[sudo] password for alice:"),
            None,
            "the sudo shape is knowingly missed for the same reason"
        );
        assert_eq!(
            first_wedge("Proceed? [y/N]"),
            Some(Wedge::ConfirmYesNo),
            "confirm arm"
        );
        assert_eq!(
            first_wedge("-- More (14%) --"),
            Some(Wedge::Pager),
            "pager-more arm"
        );
        assert_eq!(
            first_wedge("Press any key to continue . . ."),
            Some(Wedge::PressAnyKey),
            "cmd-pause arm"
        );
    }

    /// The two prompts the roadmap's bare-prompt acceptance is about, as the spike recorded their
    /// cursor rows.
    #[test]
    fn the_measured_idle_shell_prompts_are_claimed() {
        assert!(matches_prompt_tail("C:\\dev\\manifold>"), "cmd-idle arm");
        assert!(
            matches_prompt_tail("PS C:\\dev\\manifold>"),
            "ps-idle arm"
        );
        assert!(matches_prompt_tail("pty29$"), "osc133-bare arm");
        assert!(matches_prompt_tail("$"), "a bare sh prompt");
        assert!(matches_prompt_tail("#"), "a root prompt");
    }

    /// `ps-readhost` is the arm the spike says **no recognizer may claim** without claiming every
    /// partial line in existence. It must read as no match, which is what makes the module's
    /// `Unknown` honest rather than a gap.
    #[test]
    fn the_unclaimable_arm_is_left_unclaimed() {
        assert_eq!(first_wedge("Name: "), None);
        assert!(!matches_prompt_tail("Name: "));
    }

    /// The three rejections, one assertion each, **asserting WHICH rejection fired** rather than
    /// only that the row was refused. Three refusals that all returned `false` would be
    /// indistinguishable from one rejection doing all the work.
    #[test]
    fn the_prompt_tail_rejections_each_fire_on_their_own_shape() {
        use PromptTail::*;
        assert_eq!(prompt_tail_verdict("</Project>"), RefusedMarkup);
        assert_eq!(
            prompt_tail_verdict("  <Reference Include=\"System\" />"),
            RefusedMarkup,
            "markup with an interior >"
        );
        assert_eq!(prompt_tail_verdict("value ->"), RefusedArrow);
        // **`"a => b"` was here first, and it was never testing rejection 2.** It ends in `b`, so
        // the naive rule never fired and the row was `NotATerminator` — but the assertion was
        // `!matches_prompt_tail(...)`, which is true for that reason and reads exactly like a
        // rejection firing. Asserting the *verdict* rather than the boolean is what surfaced it.
        assert_eq!(prompt_tail_verdict("cfg =>"), RefusedArrow, "fat arrow");
        assert_eq!(prompt_tail_verdict("cat file >>"), RefusedArrow, "shift");
        assert_eq!(prompt_tail_verdict("Progress: 45%"), RefusedPercentage);
        assert_eq!(
            prompt_tail_verdict("Working: "),
            NotATerminator,
            "a refusal is not the same as never being in play"
        );
        // And the shapes the rejections must NOT swallow.
        assert!(matches_prompt_tail("C:\\my-dir>"), "a dash in the path");
        assert!(matches_prompt_tail("100 %"), "a space before the terminator");
        // **The symmetric rejection that was measured wrong, pinned as a match.** `$` after a
        // digit is the `pty29$` arm; extending rejection 3 to `$` un-claims it, and this assertion
        // is what fails if someone re-adds the generalisation on the currency argument.
        assert!(
            matches_prompt_tail("cost 100$"),
            "a digit before a `$` is NOT rejected — see the docs' measured-wrong note"
        );
    }

    /// Blank rows and interior cursors — the `running-noisy` and repaint shapes.
    #[test]
    fn parking_needs_text_and_a_gap_of_zero_or_one() {
        let blank: Vec<char> = vec![' '; 80];
        let p = parking(&blank, 0);
        assert_eq!(p.text_cols, 0);
        assert!(!p.parked, "a blank row is never parked: {p:?}");

        let mut row: Vec<char> = "Password: ".chars().collect();
        row.resize(80, ' ');
        // **`text_cols` is 9, not 10**, and that is the ConPTY shape rec 11.7 is about: the
        // prompt's trailing space is an unwritten cell, indistinguishable here from the erased
        // rest of the row, so the last *written* column is the colon. The cursor sits one past it.
        let p = parking(&row, 9);
        assert_eq!(p.text_cols, 9, "the trailing space is not a written cell: {p:?}");
        assert_eq!(p.gap, 0);
        assert!(p.parked);

        let p = parking(&row, 10);
        assert_eq!(p.gap, 1, "one past the end is the normal prompt shape: {p:?}");
        assert!(p.parked);

        let p = parking(&row, 11);
        assert_eq!(p.gap, 2);
        assert!(!p.parked, "two past is not parked: {p:?}");

        let p = parking(&row, 4);
        assert_eq!(p.gap, -5, "a signed gap, so a repaint is visible: {p:?}");
        assert!(!p.parked);
    }

    /// **Rec 11.7's actual content**, and the reason `screen()` could not be used: a wide
    /// character occupies two columns and contributes one character. A parked cursor after a CJK
    /// prompt is therefore at a column the trimmed row's length cannot produce.
    #[test]
    fn a_wide_character_makes_column_space_differ_from_character_space() {
        // What `row_untrimmed` hands back for `名前:` — the spacer cell is a real column.
        let row: Vec<char> = vec!['名', ' ', '前', ' ', ':', ' ', ' ', ' '];
        let p = parking(&row, 5);
        assert_eq!(
            p.text_cols, 5,
            "five columns of text: two wide characters and a colon: {p:?}"
        );
        assert_eq!(p.gap, 0);
        assert!(p.parked);
        // The character count is three. A comparison built on it would read gap == 2 and refuse
        // to call this parked, which is the off-by-N rec 11.7 is about.
        assert_eq!(row_text(&row).chars().filter(|c| *c != ' ').count(), 3);
    }

    /// `row_text` keeps interior blanks, because the recognizers' anchors span them.
    #[test]
    fn row_text_keeps_interior_blanks_and_drops_trailing_ones() {
        let mut row: Vec<char> = "-- More (14%) --".chars().collect();
        row.resize(80, ' ');
        assert_eq!(row_text(&row), "-- More (14%) --");
        assert!(matches_pager(&row_text(&row)));
    }

    /// A NUL cell is blank, not text. Without this a row that was never written reads as parked
    /// text at column one.
    #[test]
    fn a_nul_cell_is_blank() {
        let row: Vec<char> = vec!['\0'; 40];
        let p = parking(&row, 0);
        assert_eq!(p.text_cols, 0);
        assert!(!p.parked);
        assert_eq!(row_text(&row), "");
    }
}
