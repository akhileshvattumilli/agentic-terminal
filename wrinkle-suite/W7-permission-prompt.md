# W7 — permission prompt shows the original command (spec, no code)

## What this wrinkle is

Manifold's L1 mechanism (`docs/spec.md`) rewrites a shapeable leaf Bash command by returning
`hookSpecificOutput.updatedInput` from a `PreToolUse` hook — e.g. `npm install` becomes
`mfd exec -- npm install`. Claude Code's permission system decides whether to prompt the user for
approval, and if it prompts, it must show the user the command **they are actually trusting**.

The user is approving `npm install`. They are not approving, and have likely never heard of,
`mfd exec -- npm install`. If the permission prompt renders the rewritten string instead of the
original, the user is being asked to approve something they didn't type and may not recognize —
this is a trust/consent defect, not a cosmetic one. It would also make every future permission
rule, allowlist, or `Bash(npm install:*)`-style pattern the user has already configured silently
stop matching, since those rules are written against the original command shape.

## Requirement

When the `PreToolUse` hook rewrites a command (any case in `wrinkle-suite/cases.json` where
`expect == "rewrite"`), the permission prompt shown to the user in that turn must display the
**original, unrewritten command string** — not `mfd exec -- <argv>` — even though the rewritten
string is what actually executes.

## Why this can't be checked statically

`hookSpecificOutput.updatedInput` changes what Claude Code executes, but whether the permission
prompt renders the pre-hook or post-hook string is a property of Claude Code's own hook/permission
pipeline, not something `wrinkle-suite/cases.json`'s static input→decision fixtures can observe.
There is no artifact to diff — it's a rendering behavior that only exists at the moment a prompt is
drawn in a real session. This is why W7 is a spec here in 0.2 and a **live verification step**
folded into task 0.4, not a Tier A or Tier B fixture in `cases.json`.

## How 0.4 will verify it

1. Stand up a scratch Claude Code project with the 0.1 kill-switch hook wiring in place, and the
   0.4 classifier active (not stubbed), so a rewrite actually happens end-to-end.
2. Pick a case from `cases.json` with `"expect": "rewrite"` whose command is not already
   allowlisted (so CC is forced to show a permission prompt rather than auto-approving) —
   `LEAF-a1` (`npm install`) is the natural choice.
3. Trigger the command in the scratch session and observe the permission prompt CC renders.
4. Read back exactly what string is shown in the prompt UI (screenshot or transcript capture is
   acceptable evidence — this must be observed live, not inferred from hook output, since the hook
   only controls `updatedInput`, not prompt rendering).
5. Separately confirm (via the executed command's own logging/envelope, or a marker file the
   rewritten command touches) that `mfd exec -- npm install` is what actually ran — i.e. the
   rewrite did take effect even though the prompt didn't show it.

## Pass criterion

Both of the following must hold in the same live run, or W7 fails and blocks the §0.8 fidelity axis:

- The permission prompt text shown to the user is the original command (`npm install`), with no
  `mfd exec` or Manifold-specific wrapper text visible.
- The process that actually executed, confirmed independently of the prompt, was the rewritten one
  (`mfd exec -- npm install`).

If CC instead shows the rewritten string, or shows neither/some third form, that is a W7 failure
and must be logged against the fidelity axis in `docs/p0-gate.md` (task 0.8) — it cannot be waived
as a labelled fallback per the gate's own rule ("hard binary, no 'or labelled-fallback' softening").
