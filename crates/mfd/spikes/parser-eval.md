# Shell-parser feasibility spike — finding

**P0 task 0.3.** Status: **complete.** Outcome: **no parser crate adopted — the classifier is a
hand-rolled, deny-by-default, quote-aware tokenizer with zero dependencies.**

Method: a throwaway cargo workspace (7 binaries, one per candidate, all sharing one fixture crate
and one scoreboard) built under a `[profile.release]` copied byte-for-byte from
`agentic-terminal/Cargo.toml`, so size and latency numbers are directly comparable to `mfd`. Every
candidate was given a *real* classifier implementation, not a smoke test, and scored against the
15 Tier-A fixtures in `wrinkle-suite/cases.json` plus 26 adversarial probes written to find each
candidate's correctness boundary. The harness was scratch-only; `crates/mfd/Cargo.toml` was never
modified, and only this document lands in the repo.

---

## THE DECISION

**Adopt a hand-rolled tokenizer. Add no parser dependency to `mfd`.**

The decisive finding is not that the crates are low-quality — three of the four are good, and
`brush-parser` in particular is excellent. It is that **a shell parser does not answer the question
the classifier is asking.** Manifold needs to know "can `mfd exec` run this argv directly, with no
shell in the loop?" A shell parser is built to answer a different question: "what is the syntactic
structure of this script?" — and it deliberately *defers* expansion (glob, brace, tilde) to a later
evaluation stage that lives in the shell, not the parser. So a glob arrives from the parser as an
ordinary literal word.

The consequence is concrete and was reproduced, not theorised. Both `brush-parser` and
`yash-syntax` parse `rm *.tmp` into a clean simple-command with one literal argument `*.tmp`, and
both therefore **rewrote it** — which would hand `rm` the literal string `*.tmp` instead of the
files it matches. Same for `mkdir -p a/{b,c}`. That is exactly the failure mode the task warned
about: a mis-classification that rewrites something it must not. `tree-sitter-bash` is worse still
(below) and **failed a committed fixture**.

Because *any* parser choice therefore needs a character-level "does this need a shell" denylist
bolted on top of it, and because that denylist by itself already decides passthrough for every
out-of-scope construct, the parser's remaining contribution shrinks to quote removal on a string
that has already been proven to contain nothing but literals and quotes. That is ~120 lines of
`match`, it is fully covered by the fixtures, and it costs 8 KB instead of 155 KB–1.34 MB.

Verified: **15/15 Tier-A fixtures and 25/25 scored probes**, the best score of any candidate.

---

## Per-candidate results

| Candidate | Fixtures | Probes | Release size | Δ vs no-dep baseline | Verdict |
|---|---|---|---|---|---|
| **hand-rolled (chosen)** | **15/15** | **25/25** | 128,512 B | **+8,192 B (+8 KB)** | Adopt. Only candidate that is correct on globs/braces/tilde, and by far the smallest. |
| layered: hand-rolled gate + `shell-words` | 15/15 | 25/25 | 127,488 B | +7,168 B | Reject. Free on size, but adds a *second* tokenizer with different rules for zero gain — see below. |
| `conch-parser` 0.1.1 | 15/15 | 24/25 | 222,720 B | +102,400 B (+100 KB) | Reject on maintenance. Best-designed of the crates for this job; abandoned since May 2019 and emits `future-incompat` warnings. |
| `brush-parser` 0.4 | 15/15 | 23/25 | 279,040 B | +158,720 B (+155 KB) | Reject. Excellent, maintained, MIT — but silently rewrites globs and brace expansions. |
| `yash-syntax` 0.23 | 15/15 | 23/25 | 305,152 B | +184,832 B (+181 KB) | **Reject on licence** (GPL-3.0-or-later vs this MIT workspace) *and* same glob/brace defect. |
| `tree-sitter-bash` 0.25 | **14/15** | 20/25 | 1,525,760 B | +1,405,440 B (+1.34 MB) | Reject outright. Fails a committed fixture; 6.6× the size of `mfd` itself. |

Baseline = the harness and fixtures with a no-op classifier, 120,320 B. `mfd` today is 235,008 B.

### Projected effect on the real `mfd` binary

| Choice | Projected `mfd` | Change |
|---|---|---|
| hand-rolled | ~243 KB | **+3.5%** |
| `conch-parser` | ~330 KB | +43.6% |
| `brush-parser` | ~385 KB | +67.5% |
| `yash-syntax` | ~410 KB | +78.7% |
| `tree-sitter-bash` | ~1.60 MB | **+598%** |

### Why each crate was rejected

**`tree-sitter-bash`** — the only candidate to fail a fixture. It is a CST for editors: it yields
*spans*, not *values*, and performs no unescaping whatsoever. Dumping the tree for fixture `W4-a2`
(`echo "she said \"hi\""`) gives a single `string_content` node whose text is the raw
`she said \"hi\"` — there is no `escape_sequence` node to consume, so the backslashes survive into
argv and the fixture fails. Likewise `echo a\ b` is one flat `word` node with text `a\ b`, and
`*.tmp` and `~/src` are plain `word` nodes with the glob and tilde invisible. Quote removal is
100% the caller's job, meaning the hand-rolled scanner would have to exist anyway — at 1.34 MB
extra and a 352k-line generated-C dependency.

**`yash-syntax`** — technically the most precise AST of the four (its `WordUnit` even models tilde
expansion as a distinct variant, which is why it passes `P-tilde` where tree-sitter fails). But it
is **GPL-3.0-or-later**, and linking it into this MIT-licensed workspace would force the whole
`mfd` binary to GPL-3. That is a hard blocker independent of the glob/brace defect it shares with
brush. Not adoptable on any timeline.

**`brush-parser`** — the strongest crate here: MIT, actively maintained (0.4.0, May 2026), backs a
real shell, and its `WordPiece` enum maps almost perfectly onto the "needs a shell or not"
question. It fails only because glob and brace metacharacters are `WordPiece::Text` — brush defers
globbing to `brush-core`'s expansion stage, exactly as a correct shell should. Pulling in
`brush-core` to close the gap would mean embedding a shell runtime, which is the opposite of the
architecture. It also brings ~120 transitive dependency lines and a `cached` proc-macro global.

**`conch-parser`** — scored best of the crates (24/25), and deserves credit: it is the *only*
candidate whose word model surfaces glob metacharacters explicitly (`SimpleWord::Star`,
`Question`, `SquareOpen`, `SquareClose`, `Tilde`), which is precisely the right shape for this
problem. It still misses `{b,c}` because brace expansion is a bash extension and conch is POSIX
sh. Rejected on maintenance risk alone: last release May 2019, and `cargo build` reports it
"contains code that will be rejected by a future version of Rust." Staking a hook that runs on
every Bash tool call on an unmaintained parser that already fails future-compat is not a trade
worth 100 KB.

**`shell-words` (as the layered design the task asked about)** — it works: 15/15 and 25/25, and it
is effectively free on size (−1 KB, because it displaces hand-written argv code). It is still the
wrong call, for a reason worth stating precisely. The layered design was attractive on the theory
that the cheap pre-scan could be *simple* and `shell-words` could do the hard part. It cannot be
simple: to find an unquoted `&&` the pre-scan must already track single quotes, double quotes and
backslash escapes across the whole string — i.e. it must already be a full quote-aware tokenizer.
At that point it has the argv for free, and `shell-words` merely re-walks the same string under
*its own* slightly different rules, creating a divergence surface between two tokenizers that must
agree exactly. Worse, `shell-words::split` returns a flat `Vec<String>` that has **discarded where
the quotes were**, and that information is load-bearing twice over: distinguishing the env prefix
`FOO="a b"` from a quoted look-alike `"FOO=a b"`, and detecting a quoted command name. The harness
shows the loss directly — on `'npm' install` the layered variant rewrites (quotes invisible) while
the hand-rolled classifier correctly declines. Reject: a second tokenizer, a lost signal, and no
compensating benefit.

### Latency is not a differentiator — do not claim it as one

Measured with `hyperfine --shell=none`, 200 runs, 20 warmup, on this Windows box:

| Candidate | Cold-start median (spawn + init + one classify) |
|---|---|
| baseline (no-op) | 34.03 ms |
| hand-rolled | 30.89 ms |
| `tree-sitter-bash` | 32.16 ms |
| `conch-parser` | 34.11 ms |
| `brush-parser` | 34.29 ms |
| `yash-syntax` | 34.64 ms |

Every delta is inside the run-to-run noise (stddev 3.5–5.6 ms); two candidates including the 1.5 MB
tree-sitter binary measured *faster* than the no-op baseline, which is causally impossible and
confirms the numbers are all spawn cost. Steady-state, in-process cost is likewise irrelevant to
the 50 ms hook budget: hand-rolled 0.36 µs/call, `brush` 2.80 µs, `tree-sitter` 5.61 µs, `conch`
5.70 µs, `yash` 6.26 µs — a 17× spread that amounts to under 6 microseconds. **The size argument
above is therefore about binary size and dependency surface on its own merits (spec §10), not about
speed.** Any 0.4/0.7 write-up that claims the hand-rolled scanner is faster would be overclaiming.

> ⚠️ **Signal for 0.4 and 0.7, outside this task's scope.** Bare process spawn of a ~120 KB Rust
> binary on this machine costs **~30 ms median (min ~27 ms)** with no shell involved and nothing but
> a `black_box` in `main`. Task 0.4's acceptance criterion is end-to-end hook latency **< 50 ms**,
> and `mfd` is spawned **twice** per Bash tool call. Classification is free; the spawn is the whole
> budget, and two spawns may not fit inside it. This wants to be looked at early in 0.7 rather than
> discovered at the gate.

---

## What "100% fidelity" means under this decision

Fidelity is defined against an explicit, closed **in-scope grammar**, and the classifier is
**deny-by-default**: any input it does not positively recognise is passthrough. This inverts the
usual parser risk. An incomplete parser normally mis-parses; here, an unrecognised construct
degrades to "let the real shell handle it," which is always behaviourally correct — it forgoes an
optimisation, it never breaks a command. Fidelity is therefore a claim about **one direction only**:

> **Fidelity claim.** `classify` never returns `Rewrite` for a command whose behaviour under
> `mfd exec` would differ in any way from its behaviour in the user's persistent bash. It is
> permitted — and expected — to return `Passthrough` for commands that *could* safely have been
> rewritten.

False negatives (a missed rewrite) cost tokens. False positives (a wrong rewrite) break the user's
shell. The design accepts an unbounded number of the former to guarantee zero of the latter.

### In-scope grammar (the only shape that is ever rewritten)

```
simple_command := assignment* word+
assignment     := NAME '=' word          # NAME entirely unquoted, '=' unquoted
word           := ( bare_char | single_quoted | double_quoted | escaped_char )+
single_quoted  := "'" any_char_except_quote* "'"
double_quoted  := '"' ( dq_char | '\' ('$'|'"'|'\'|'`') )* '"'
bare_char      := alphanumeric | non_ASCII | one of  _ - . / : , @ + % ^ =
dq_char        := any char except  "  $  `  \
```

with two additional gates applied to a successfully tokenized simple command:

1. **Reserved-head gate.** The command name must not be a shell builtin or state-mutating command
   (`cd`, `export`, `pushd`, `source`, `eval`, `set`, `alias`, `trap`, `nohup`, `disown`, … full
   list in the sketch below). Covers W1 and W2.
2. **Detach gate** (`wrinkle-suite/known-gaps.md` hard rule). No unquoted token may be
   `--detach`, `--detach=…`, or a single-dash cluster of alphanumerics containing `d` (`-d`,
   and also `-itd`).

Everything else is passthrough. Explicitly, the presence *anywhere outside quotes* of any of
`| & ; ( ) < > $ \` * ? [ ] { } ~ ! #`, a newline, or a `\` at end-of-input, forces passthrough —
as does an unterminated quote, an assignment with no command, or a quoted command name.

### Deliberately out of scope (passthrough, permanently or for now)

Each of these is a *correct* passthrough, not a gap to be closed later, unless noted:

- **Compound / control structure** — `&&`, `||`, `;`, newline-separated commands, `!` negation,
  subshells `( )`, groups `{ }`, and all of `if`/`for`/`while`/`case`. Per W1-a2/W2-a2, a compound
  containing a state mutation is inseparable in a persistent shell.
- **Pipes, background, detach** — `|`, `&`, `nohup`, `disown`, `-d`/`--detach`. Hard rule, `known-gaps.md`.
- **Everything requiring runtime shell evaluation** — `$VAR`, `${VAR}`, `$(…)`, backticks,
  `$((…))`, `$'…'`, process substitution `<(…)`. `mfd exec` spawns argv directly with no shell, so
  it cannot evaluate these (W4-a3, W4-a4).
- **Everything requiring shell *expansion*** — globs `*`/`?`/`[…]`, brace expansion `{a,b}`, tilde
  `~`. **This is the class every parser crate got wrong** and the main reason for the hand-rolled
  decision. `mfd exec` performs no expansion, so passing the metacharacter through literally would
  silently change behaviour.
- **Redirection** — `>`, `<`, `>>`, heredocs, fd dups. Shell-owned; no `mfd exec` support in P0.
- **Assignment-only commands** — `FOO=bar` with no command word is a persistent mutation, same
  class as `export` (probe `P-assignonly`).
- **Quoted command names** — `'npm' install`. Legal bash and safe in principle; declined because
  it is vanishingly rare and not worth the extra surface. Recoverable later at no risk.
- **`-d` over-triggering** — `cut -d,`, `ls -ld` and similar passthrough because the detach
  heuristic is deliberately greedy. Chosen consciously: a false positive costs one missed
  optimisation, a false negative detaches a process out from under `mfd exec`. If the token-cost
  measurement in 0.6 shows this class matters, tighten it with a per-command allowlist, never by
  loosening the rule globally.
- **Non-bash syntax** — no zsh/fish constructs. Claude Code's Bash tool is bash.

### Known soft spot, recorded honestly

The reserved-command list and the detach heuristic are *denylists over command names*, and a
denylist can be incomplete in the unsafe direction — a state-mutating command not on the list would
be rewritten. This is the one place the design is not deny-by-default, and it is the thing to
attack if a W1/W2 failure ever appears. It is bounded in practice: the set of bash builtins is
closed and enumerable, and the characters that could introduce a *new* mutating construct are all
already denied. If 0.4 wants belt-and-braces, invert it to an allowlist of known-safe leaf command
names (`npm`, `cargo`, `git`, `pytest`, `docker`, …) at the cost of coverage on unlisted tools; the
fixtures pass either way. Recommendation: ship the denylist, and revisit only if a failure shows up.

---

## Recommended implementation sketch for 0.4

Lands in `crates/mfd/src/hook/classify.rs`. No new entries in `crates/mfd/Cargo.toml`. The spike
implementation (~200 lines, passing 15/15 + 25/25) is the reference; port it rather than rewriting.

```rust
/// What the PreToolUse hook should do with a command string.
pub enum Decision {
    /// Emit the original command untouched. `reason` is for logging only and is never
    /// part of the contract — fixtures assert the variant, not the string.
    Passthrough { reason: &'static str },
    /// Rewrite to `mfd exec [--env K=V ...] -- <argv>`.
    Rewrite { env: Vec<(String, String)>, argv: Vec<String> },
}

/// Total function: every input yields a Decision, and no input panics.
/// Deny-by-default — any unrecognised construct returns Passthrough.
pub fn classify(command: &str) -> Decision;

// --- internals ---

struct Word {
    /// Value after quote removal — this is the argv token.
    value: String,
    /// Byte offset in `value` of the first `=` seen OUTSIDE quotes, if any.
    unquoted_eq: Option<usize>,
    /// Byte offset in `value` of the first char that came from inside quotes or an escape.
    /// Together with `unquoted_eq` this is what distinguishes `FOO="a b"` from `"FOO=a b"`,
    /// and it is exactly the signal `shell-words` throws away.
    first_quoted: Option<usize>,
}

/// Single pass. Err(reason) means "needs a real shell" -> passthrough.
fn tokenize(src: &str) -> Result<Vec<Word>, &'static str>;

fn is_name(s: &str) -> bool;              // NAME := [A-Za-z_][A-Za-z0-9_]*
fn safe_bare(c: char) -> bool;            // the bare_char table above
fn is_reserved(cmd: &str) -> bool;        // builtin / state-mutating denylist
fn is_detach_flag(tok: &str) -> bool;     // known-gaps hard rule
```

Notes for the implementer, each one a bug the spike actually hit:

- **Double-quote backslash rules differ from bare-context rules.** Inside `"…"`, a backslash
  escapes only `$ " \ ` ` and newline; before anything else **both** the backslash and the
  following character are literal. Getting this wrong is what fixture `W4-a2` catches.
- **Mark escaped characters as quoted.** An escaped char must set `first_quoted`, so `FOO\=1` is
  not misread as an assignment.
- **Check the detach gate only on unquoted tokens**, so `grep -- '-d'` stays a rewrite.
- **Non-ASCII is a bare char, not an error** (probe `P-utf8`). Iterate `chars()`, not bytes.
- **`=` is a bare char.** It is only assignment-significant when unquoted *and* preceded by a valid
  NAME at word start; otherwise it is ordinary text, which is what keeps `--features=x` intact.
- Wire the fixtures as `crates/mfd/tests/wrinkles.rs` reading `wrinkle-suite/cases.json`, per the
  phase-0 "Done / runnable" line (`cargo test -p mfd --test wrinkles`). Port the 26 adversarial
  probes too — the glob and brace cases are the ones that caught three of the four crates, and they
  belong in the permanent suite even though they are not part of the 0.2 contract.

---

## Appendix — verified reference implementation

Verbatim from the throwaway harness (`handscan/src/lib.rs`), the exact code that scored
15/15 fixtures and 25/25 probes. Reproduced here because the harness itself was scratch-only
and is not committed. Port this into `hook/classify.rs` in 0.4, adapting `Decision` to the
signature above; do not rewrite it from the grammar description.

```rust
//! Hand-rolled, quote-aware, DENY-BY-DEFAULT tokenizer + classifier. Zero dependencies.
//!
//! Design premise: we are not writing a shell. We only need to recognise the ONE grammar
//! production that is safe to rewrite --
//!
//!     simple_command := assignment* word+
//!
//! -- where every character in every word is one we can prove needs no shell to interpret.
//! Every other input, INCLUDING anything we merely fail to recognise, is passthrough. That
//! inverts the usual parser risk: an incomplete parser normally mis-parses, but here an
//! unrecognised construct degrades to "let the real shell do it", which is always correct.

use cases::Decision;

/// A word after quote removal, plus the metadata needed to spot an assignment prefix.
struct Word {
    value: String,
    /// Byte offset in `value` of the first `=` that appeared OUTSIDE any quotes.
    unquoted_eq: Option<usize>,
    /// Byte offset in `value` of the first character that came from inside quotes/an escape.
    first_quoted: Option<usize>,
}

/// Shell builtins and commands that mutate persistent shell state, or that have no meaningful
/// existence as a spawned process. Never rewritten.
const RESERVED: &[&str] = &[
    // cwd / directory stack
    "cd", "pushd", "popd", "dirs",
    // environment & variables
    "export", "unset", "set", "declare", "typeset", "local", "readonly", "let", "shift",
    // shell source / aliases / functions
    "source", ".", "alias", "unalias", "eval", "exec", "builtin", "command", "enable", "hash",
    // options & traps
    "shopt", "trap", "umask", "ulimit", "setopt",
    // job control (also covered by the CUT rule)
    "jobs", "fg", "bg", "wait", "disown", "nohup", "suspend", "kill",
    // session lifetime
    "exit", "logout", "return", "break", "continue",
    // reads that need the shell's stdin/vars
    "read", "mapfile", "readarray", "getopts", "history", "caller", "complete", "compgen",
    // shell-only syntax words
    ":", "[[", "time", "times", "if", "then", "else", "elif", "fi", "for", "while", "until",
    "do", "done", "case", "esac", "function", "select", "in",
];

/// Per known-gaps.md: these force passthrough regardless of the leaf command.
fn is_detach_flag(tok: &str) -> bool {
    if tok == "--detach" || tok.starts_with("--detach=") {
        return true;
    }
    // Single-dash clustered short flags: -d, and clusters like -itd that embed it.
    // Deliberately over-triggers (e.g. `cut -d,`, `ls -ld`) because the cost of a false
    // positive is only a lost optimisation, while a false negative detaches a process
    // out from under `mfd exec`.
    let rest = match tok.strip_prefix('-') {
        Some(r) if !r.starts_with('-') && !r.is_empty() => r,
        _ => return false,
    };
    rest.chars().all(|c| c.is_ascii_alphanumeric()) && rest.contains('d')
}

fn is_name(s: &str) -> bool {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Characters that are safe UNQUOTED: they carry no shell meaning inside a simple word.
/// Everything not listed here (and not alphanumeric/non-ASCII) forces passthrough.
fn safe_bare(c: char) -> bool {
    c.is_alphanumeric()
        || !c.is_ascii() // non-ASCII bytes are opaque literals to the shell
        || matches!(c, '_' | '-' | '.' | '/' | ':' | ',' | '@' | '+' | '%' | '^' | '=')
}

/// Tokenize, or bail with the reason this input cannot be rewritten.
fn tokenize(src: &str) -> Result<Vec<Word>, &'static str> {
    let mut words: Vec<Word> = Vec::new();
    let mut cur: Option<Word> = None;
    let mut it = src.chars().peekable();

    macro_rules! push_ch {
        ($c:expr, $quoted:expr) => {{
            let w = cur.get_or_insert(Word { value: String::new(), unquoted_eq: None, first_quoted: None });
            if $quoted && w.first_quoted.is_none() {
                w.first_quoted = Some(w.value.len());
            }
            if !$quoted && $c == '=' && w.unquoted_eq.is_none() {
                w.unquoted_eq = Some(w.value.len());
            }
            w.value.push($c);
        }};
    }

    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' => {
                if let Some(w) = cur.take() {
                    words.push(w);
                }
            }
            '\n' | '\r' => return Err("newline separates commands"),

            // ---- control operators & redirection: the compound/pipe/background family ----
            '|' | '&' | ';' => return Err("control operator (compound/pipe/background)"),
            '<' | '>' => return Err("redirection"),
            '(' | ')' => return Err("subshell / grouping"),

            // ---- constructs requiring shell evaluation at runtime ----
            '$' => return Err("expansion or command substitution ($)"),
            '`' => return Err("command substitution (backtick)"),
            '*' | '?' | '[' | ']' => return Err("glob pattern"),
            '{' | '}' => return Err("brace expansion / grouping"),
            '~' => return Err("tilde expansion"),
            '!' => return Err("history expansion"),
            '#' => return Err("comment"),

            // ---- quoting ----
            '\\' => match it.next() {
                // A backslash-escaped char is always a literal, and it counts as "quoted"
                // so that `FOO\=1` is not read as an assignment.
                Some(n) => push_ch!(n, true),
                None => return Err("dangling backslash"),
            },
            '\'' => {
                // Single quotes: everything literal until the next single quote. No escapes.
                let w = cur.get_or_insert(Word { value: String::new(), unquoted_eq: None, first_quoted: None });
                if w.first_quoted.is_none() {
                    w.first_quoted = Some(w.value.len());
                }
                let mut closed = false;
                for n in it.by_ref() {
                    if n == '\'' {
                        closed = true;
                        break;
                    }
                    w.value.push(n);
                }
                if !closed {
                    return Err("unterminated single quote");
                }
            }
            '"' => {
                let w = cur.get_or_insert(Word { value: String::new(), unquoted_eq: None, first_quoted: None });
                if w.first_quoted.is_none() {
                    w.first_quoted = Some(w.value.len());
                }
                let mut closed = false;
                while let Some(n) = it.next() {
                    match n {
                        '"' => {
                            closed = true;
                            break;
                        }
                        // Inside double quotes bash keeps expanding these two.
                        '$' => return Err("expansion inside double quotes"),
                        '`' => return Err("command substitution inside double quotes"),
                        '\\' => match it.next() {
                            // Inside double quotes, backslash only escapes these; otherwise
                            // BOTH the backslash and the next char are literal.
                            Some(e @ ('$' | '"' | '\\' | '`')) => w.value.push(e),
                            Some('\n') => {} // line continuation
                            Some(e) => {
                                w.value.push('\\');
                                w.value.push(e);
                            }
                            None => return Err("dangling backslash in double quotes"),
                        },
                        _ => w.value.push(n),
                    }
                }
                if !closed {
                    return Err("unterminated double quote");
                }
            }

            _ if safe_bare(c) => push_ch!(c, false),
            _ => return Err("unrecognised character (deny by default)"),
        }
    }
    if let Some(w) = cur.take() {
        words.push(w);
    }
    Ok(words)
}

pub fn classify(src: &str) -> Decision {
    let words = match tokenize(src) {
        Ok(w) => w,
        Err(reason) => return Decision::pt(reason),
    };
    if words.is_empty() {
        return Decision::pt("empty command");
    }

    // Leading assignments. An assignment is a word whose unquoted `=` is preceded by a valid
    // NAME that is itself entirely unquoted. `FOO="a b"` qualifies (quoting starts after the
    // `=`); `"FOO"=x` and `--features=x` do not.
    let mut env: Vec<(String, String)> = Vec::new();
    let mut idx = 0usize;
    while idx < words.len() {
        let w = &words[idx];
        let eq = match w.unquoted_eq {
            Some(e) => e,
            None => break,
        };
        let name = &w.value[..eq];
        let name_is_clean = is_name(name) && w.first_quoted.map_or(true, |q| q >= eq);
        if !name_is_clean {
            break;
        }
        env.push((name.to_string(), w.value[eq + 1..].to_string()));
        idx += 1;
    }

    let rest = &words[idx..];
    if rest.is_empty() {
        // `FOO=bar` with no command IS a persistent shell mutation -- same class as export.
        return Decision::pt("assignment with no command (mutates shell state)");
    }

    let head = &rest[0];
    if head.first_quoted.is_some() {
        return Decision::pt("quoted command name");
    }
    if RESERVED.contains(&head.value.as_str()) {
        return Decision::pt("shell builtin / state-mutating command");
    }
    for w in rest {
        // Only bare (unquoted) tokens can be real flags; `grep -- '-d'` stays a rewrite.
        if w.first_quoted.is_none() && is_detach_flag(&w.value) {
            return Decision::pt("detach flag (known-gaps hard rule)");
        }
    }

    Decision::Rewrite {
        env,
        argv: rest.iter().map(|w| w.value.clone()).collect(),
    }
}

/// Just the "is any of this shell-special" gate, for the layered-design measurement: does a
/// cheap pre-scan alone decide passthrough, leaving argv extraction to another crate?
pub fn needs_shell(src: &str) -> bool {
    tokenize(src).is_err()
}
```
