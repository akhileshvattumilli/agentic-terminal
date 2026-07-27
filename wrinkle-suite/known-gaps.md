# Known gaps — cut wrinkles (P0 task 0.2)

Two wrinkles named in the phase-0 roadmap (`docs/roadmap/phase-0-steering-shaping-spike.md`, task 0.2) were
explicitly CUT from scope rather than fixture-tested individually: **W3 (pipes)** and **W6 (timeouts)**.
Instead of building classification logic for them, they collapse into one hard rule enforced before any other
classification step runs:

> **Hard rule:** any command containing a pipe (`|`), a background operator (`&`), `nohup`, `disown`, `-d`, or
> `--detach` is **always passthrough** — never rewritten to `mfd exec`, regardless of what leaf command it
> otherwise contains.

## Why each token forces passthrough

| Token | Reason |
|---|---|
| `\|` (pipe) | `mfd exec` (task 0.1 stub) is a pipe-based single-child spawn with no support for wiring stdout of one child into stdin of another in P0. Piping across `mfd exec` processes is unimplemented, so any pipe must stay in the real shell. |
| `&` (background) | Backgrounding is job control owned by the persistent shell (job table, `$!`, `fg`/`bg`, signal delivery). `mfd exec` runs and waits on one foreground child; it has no job-control model. |
| `nohup` | Explicitly requests the process survive shell/session hangup — a job-control lifetime guarantee `mfd exec` does not provide or track. |
| `disown` | Removes a job from the shell's job table so it isn't SIGHUP'd on shell exit — meaningless without a real shell job table underneath. |
| `-d` / `--detach` | Tool-specific detach flags (e.g. `docker run -d`) are backgrounding-by-convention: the flag tells the launched process to fork away from the invoking process. Same lifetime/ownership problem as bare `&`. |

## Fixture ids that pin the rule

- `CUT-a1` — `foo | bar` → passthrough (pipe)
- `CUT-a2` — `npm start &` → passthrough (background operator)
- `CUT-a3` — `docker run -d img` → passthrough (detach flag on an otherwise-leaf command)

`nohup` and `disown` are not given dedicated fixtures (three examples were judged sufficient per the task's
"include 2-3" scope), but they are covered by the same textual rule above and MUST be treated identically by
the classifier (task 0.4) when it is written: token-match on the command string for any of `|`, `&`, `nohup`,
`disown`, `-d`, `--detach` and short-circuit to passthrough before attempting any leaf/compound/quoting analysis.

## Consequence for "100% fidelity"

Because this is a hard, unconditional rule rather than a probabilistic one, these wrinkles do not count against
the fidelity axis (§0.8a of the gate) as long as the classifier's short-circuit check is total — i.e. it never
misses one of these tokens and attempts a rewrite. Any future work that wants pipe/background support back in
scope (e.g. wiring `mfd exec` to support `|` between two rewritten children) is out of scope for Phase 0 and
would need its own roadmap item, not a fixture update here.
