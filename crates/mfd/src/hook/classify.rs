//! Hand-rolled, quote-aware, DENY-BY-DEFAULT tokenizer + classifier. Zero dependencies.
//!
//! Ported verbatim (modulo the `Decision` type) from the verified reference implementation
//! in `crates/mfd/spikes/parser-eval.md` (task 0.3), which scored 15/15 Tier-A fixtures and
//! 25/25 adversarial probes. Do not rewrite this from the grammar description — the double-quote
//! backslash rules and the `first_quoted` bookkeeping are each a bug the spike actually hit.
//!
//! Design premise: we are not writing a shell. We only need to recognise the ONE grammar
//! production that is safe to rewrite -- `simple_command := assignment* word+`
//! -- where every character in every word is one we can prove needs no shell to interpret.
//! Every other input, INCLUDING anything we merely fail to recognise, is passthrough. That
//! inverts the usual parser risk: an incomplete parser normally mis-parses, but here an
//! unrecognised construct degrades to "let the real shell do it", which is always correct.
//!
//! Fidelity claim (spike §"What 100% fidelity means"): `classify` never returns `Rewrite` for a
//! command whose behaviour under `mfd exec` would differ from its behaviour in the user's
//! persistent bash. It is permitted — and expected — to return `Passthrough` for commands that
//! *could* safely have been rewritten.

/// What the PreToolUse hook should do with a command string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Emit the original command untouched. `reason` is for logging only and is never
    /// part of the contract — fixtures assert the variant, not the string.
    Passthrough { reason: &'static str },
    /// Rewrite to `mfd exec [--env K=V ...] -- <argv>`.
    Rewrite {
        env: Vec<(String, String)>,
        argv: Vec<String>,
    },
}

impl Decision {
    fn pt(reason: &'static str) -> Self {
        Decision::Passthrough { reason }
    }

    pub fn is_rewrite(&self) -> bool {
        matches!(self, Decision::Rewrite { .. })
    }
}

/// A word after quote removal, plus the metadata needed to spot an assignment prefix.
///
/// `pub(super)` so task 1.5's `profile::profile_of` can reuse the tokenizer READ-ONLY to find a
/// command's leaf program name (ruling (f)). Reading `tool_input.command` is inspection, not
/// rewriting, and carries none of the permission-rebinding risk that killed L1. Nothing about the
/// `Decision::Rewrite` half is exposed, and `tests/no_rewrite_in_l2.rs` asserts the shipped L2
/// path never constructs one.
pub(super) struct Word {
    pub(super) value: String,
    /// Byte offset in `value` of the first `=` that appeared OUTSIDE any quotes.
    pub(super) unquoted_eq: Option<usize>,
    /// Byte offset in `value` of the first character that came from inside quotes/an escape.
    /// Together with `unquoted_eq` this distinguishes `FOO="a b"` from `"FOO=a b"`.
    pub(super) first_quoted: Option<usize>,
}

impl Word {
    fn new() -> Self {
        Word {
            value: String::new(),
            unquoted_eq: None,
            first_quoted: None,
        }
    }
}

/// Shell builtins and commands that mutate persistent shell state, or that have no meaningful
/// existence as a spawned process. Never rewritten.
///
/// Deliberately **private**. It was briefly widened to `pub(super)` in anticipation of task 1.5
/// reusing it; 1.5's `profile.rs` never did, and `tests/no_rewrite_in_l2.rs` actively forbids it
/// from doing so. This is archived L1 decision machinery — the module boundary around it is the
/// fence, so it stays as narrow as the code actually requires.
///
/// Known soft spot (spike §"Known soft spot"): this is a denylist over command names, so it can
/// be incomplete in the unsafe direction. It is the first thing to attack if a W1/W2 failure ever
/// appears; the fallback is inverting to an allowlist of known-safe leaf commands.
#[rustfmt::skip]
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

/// Per `wrinkle-suite/known-gaps.md`: these force passthrough regardless of the leaf command.
fn is_detach_flag(tok: &str) -> bool {
    if tok == "--detach" || tok.starts_with("--detach=") {
        return true;
    }
    // Single-dash clustered short flags: -d, and clusters like -itd that embed it.
    // Deliberately over-triggers (e.g. `ls -ld`) because the cost of a false positive is only a
    // lost optimisation, while a false negative detaches a process out from under `mfd exec`.
    let rest = match tok.strip_prefix('-') {
        Some(r) if !r.starts_with('-') && !r.is_empty() => r,
        _ => return false,
    };
    rest.chars().all(|c| c.is_ascii_alphanumeric()) && rest.contains('d')
}

/// NAME := [A-Za-z_][A-Za-z0-9_]*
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
///
/// `pub(super)` for task 1.5 — see [`Word`]. Unchanged otherwise: this is the P0 artifact that
/// scored 15/15 Tier-A plus 25/25 adversarial probes, and 1.5 reuses it rather than growing a
/// second, less-tested shell parser beside it.
pub(super) fn tokenize(src: &str) -> Result<Vec<Word>, &'static str> {
    let mut words: Vec<Word> = Vec::new();
    let mut cur: Option<Word> = None;
    let mut it = src.chars().peekable();

    macro_rules! push_ch {
        ($c:expr, $quoted:expr) => {{
            let w = cur.get_or_insert_with(Word::new);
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
                let w = cur.get_or_insert_with(Word::new);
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
                let w = cur.get_or_insert_with(Word::new);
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

/// Total function: every input yields a `Decision`, and no input panics.
/// Deny-by-default — any unrecognised construct returns `Passthrough`.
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
        let name_is_clean = is_name(name) && w.first_quoted.is_none_or(|q| q >= eq);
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
