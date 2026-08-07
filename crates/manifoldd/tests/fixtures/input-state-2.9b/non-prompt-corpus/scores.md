# The non-prompt corpus, and the prompt-tail recognizer scored against it

Task 2.9b round 2, decision **D3**, which is a **hard acceptance item**: the shell-prompt-tail
recognizer ships **only** with a real non-prompt corpus scored against it. The reason is in the
ruling — *"a recognizer whose false-positive rate is unmeasured, whose input is arbitrary program
output, is the `:\s*$` defect the spike caught in itself, one size up."*

That defect is worth restating because it is the whole reason this directory exists. 2.9a's pager
recognizer carried a `:\s*$` alternative meant to catch `less`'s bare-colon prompt. It matched
`Working: ` — the negative fixture — and scored a busy program as a pager wedge. **It was found by
scoring the rule against a corpus, not by reading it.**

The scorer is
`crates/manifoldd/tests/input_state_detect_2_9b.rs::the_prompt_tail_recognizer_is_scored_against_the_non_prompt_corpus`,
and it is **not** ignored: every number below is asserted as an **exact equality** on every test run.

## What is in the corpus, and where each file came from

Ten files, 12 093 lines. **Nine of the ten are captured output of a real program**; the tenth is real
repository text streamed to a terminal. Nothing here was hand-written to be easy or hard.

| file | lines | provenance |
|---|---|---|
| `cargo-clippy.txt` | 81 | captured — `cargo clippy --workspace --all-targets` at the leg tip |
| `cargo-test-workspace.txt` | 853 | captured — the leg's own baseline `cargo test --workspace` run |
| `cargo-tree.txt` | 215 | captured — `cargo tree --workspace` |
| `cmd-dir-listing.txt` | 311 | captured — `cmd.exe /c dir /s /-c` over `crates/` |
| `git-log-patch.txt` | 2 676 | captured — `git log -p -n 12 -- crates/manifoldd/src` |
| `git-log-stat.txt` | 2 031 | captured — `git log --stat --date=iso -n 60` |
| `powershell-convertto-xml.txt` | 244 | captured — `Get-Process | … | ConvertTo-Xml`, real XML from live process data |
| `repo-markdown-catted.txt` | 680 | captured — two review documents concatenated: the `type` / `cat` / pager case, which is where a wrong `AtPrompt` actually costs something |
| `windows-cbs-log.txt` | 2 501 | captured — head of `C:\Windows\Logs\CBS\CBS.log` |
| `windows-dism-log.txt` | 2 501 | captured — head of `C:\Windows\Logs\DISM\dism.log` |

**One line that was deliberately kept out.** A first attempt at `cmd-dir-listing.txt` captured
`cmd.exe`'s interactive banner instead of a directory listing, and its last line was a genuine
`C:\Users\…>` prompt. A real prompt belongs nowhere near a corpus of things that must **not** read as
prompts, so the capture was redone.

## Scoring is the WORST CASE, on purpose

Every line of every file is offered to the recognizer **as if the cursor were parked at the end of
it**. In a real session only the final partial line is ever the cursor's row: a line terminated by a
newline leaves the cursor on the row below, where there is no text to be at the end of. So these
numbers overstate the real exposure by a wide margin. A recognizer that is safe under this scoring is
safe.

## The scores

The **naive rule** is *"the row's last non-blank character is `>`, `$`, `#` or `%`"* — the before
state, spelled out in the scorer rather than borrowed from the shipped function, so the comparison is
not circular. The three rejections are the shipped rule's, and each line's refusal is attributed by
`wedge_detectors::prompt_tail_verdict`, which is the function that ships.

| file | lines | naive | ref. markup | ref. arrow | ref. pct | **CLAIMED** | wedge matches |
|---|---|---|---|---|---|---|---|
| `cargo-clippy.txt` | 81 | 0 | 0 | 0 | 0 | 0 | 0 |
| `cargo-test-workspace.txt` | 853 | 0 | 0 | 0 | 0 | 0 | 0 |
| `cargo-tree.txt` | 215 | 0 | 0 | 0 | 0 | 0 | 0 |
| `cmd-dir-listing.txt` | 311 | 0 | 0 | 0 | 0 | 0 | 0 |
| `git-log-patch.txt` | 2 676 | 12 | 12 | 0 | 0 | 0 | 0 |
| `git-log-stat.txt` | 2 031 | 68 | 67 | 1 | 0 | 0 | 0 |
| `powershell-convertto-xml.txt` | 244 | 243 | 243 | 0 | 0 | 0 | 0 |
| `repo-markdown-catted.txt` | 680 | 2 | 0 | 0 | 2 | 0 | **1** |
| `windows-cbs-log.txt` | 2 501 | 0 | 0 | 0 | 0 | 0 | 0 |
| `windows-dism-log.txt` | 2 501 | 2 | 2 | 0 | 0 | 0 | 0 |
| **total** | **12 093** | **327** | **324** | **1** | **2** | **0** | **1** |

### Reading it

- **The naive rule fires on 327 lines, 2.7% of the corpus.** That is the number that makes every
  other number here mean something: a corpus replaced by something inert would satisfy "zero false
  positives" trivially, so `lines` and `naive` are asserted as exact equalities too, ahead of the
  result.
- **Rejection 1 (markup) is the whole result: 324 of 327.** Three families produce it — real XML
  (`<Objects>`, `<Property Name="Id">…</Property>`), git's `Author: … <email>` header, and DISM's
  `<----- Starting Dism.exe session ----->` banner. The rejection is *"the row contains `<`"*, and it
  is tight because no shell prompt contains `<`: it is an illegal Windows path character, and a
  redirection typed at a prompt leaves the cursor after the redirect target rather than after the `>`.
- **Rejections 2 and 3 are each bought by one and two lines. That is thin evidence and is recorded as
  thin.** Rejection 2 (`->`, `=>`, `>>`) catches one line of quoted prose in a commit message;
  rejection 3 (`%` after a digit) catches two lines of a review document ending in `73%` and `22%`.
  Both rejections are motivated by families that are common in output this corpus happens to be
  light on — progress meters, diff and log arrows — and both would be removable on the strength of
  these numbers alone. They are kept because the shapes are real and the rejections are narrow, and
  each is pinned by its own asserted count so a future widening of the rule cannot hide behind the
  markup rejection's bulk.
- **Zero surviving false positives**, and the assertion is an equality rather than an upper bound. An
  upper bound would be satisfied by a recognizer that matched nothing at all.

### The one wedge false positive, kept rather than removed

`repo-markdown-catted.txt` contains a line that quotes `[y/N]` while *discussing* a confirm prompt.
The confirm recognizer claims it, correctly by its own rule. Someone paging a document that talks
about prompts is a real scenario; the cost is one `AwaitingInput` at `Confidence::Heuristic` on a
paged document. **Deleting the file to reach zero would be tuning the corpus to the rule**, so the
number is 1 and it is asserted as 1.

## A rejection that was tried and measured WRONG

Rejection 3 was first written to cover `$` as well as `%`, on the currency argument (`100$`). It
broke a measured arm: 2.9a's `osc133-bare` prompt renders **`pty29$`** — a digit immediately before a
`$` terminator — and detector D7 claimed it correctly on all three runs. The symmetric-looking
generalisation would have silently un-claimed a prompt the evidence base contains.

It was caught by `wedge_detectors`' own `the_measured_idle_shell_prompts_are_claimed` test before
anything was committed, and both directions are now pinned: `Progress: 45%` must be refused, and
`cost 100$` must be **claimed**, with a comment saying why.

## Regenerating

The corpus files are captured artifacts and are **not** regenerated by any test — re-capturing them
would change every number above. If a file is replaced deliberately, re-run

```
cargo test -p manifoldd --test input_state_detect_2_9b -- corpus --nocapture
```

and update this file **and** the five `CORPUS_*` constants in the scorer together. The directory is
pinned to LF by `crates/manifoldd/tests/fixtures/input-state-2.9b/.gitattributes` because these are
byte evidence; see `docs/agent-workflow.md` §6.
