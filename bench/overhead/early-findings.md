# Early spawn-latency findings (day 0, informal — task 0.7 formalizes)

Date: 2026-07-25. Machine: the dev's Windows 11 laptop (corporate-managed, endpoint protection active). Method: direct `ProcessStartInfo` spawn + `WaitForExit`, stdout/stderr redirected, n=100, no shell — approximates what Claude Code pays for an exec-form hook. NOT hyperfine-grade; treat as a scout reading.

| Spawn target | median | min |
|---|---|---|
| `cmd.exe /c exit` (Microsoft-signed, trusted) | ~35 ms | ~32 ms |
| `mfd.exe --version` (fresh build, unsigned, 233 KB) | ~68 ms | ~41 ms |

## What this says

1. **This machine's process-spawn floor is ~35 ms** — endpoint protection taxes *every* CreateProcess, even Microsoft-signed system binaries. No language choice can go below the floor.
2. **`mfd` pays ~30 ms over the floor** — consistent with per-spawn AV scanning of an unknown unsigned binary (the research-predicted effect that signing/reputation reduces; Defender verdict caching may also close some of this naturally over days).
3. **Per-command hook cost today: 2 spawns × ~68 ms ≈ ~136 ms** — inside the 200 ms gate, but not comfortably. The `if` predicate (skip the spawn entirely for non-shapeable commands) is therefore not an optimization, it's load-bearing on this class of machine.
4. **The Rust decision is empirically validated on day 0:** a Node hook on this machine would pay the same ~35 ms floor PLUS ~50–120 ms V8 init per spawn → ~170–310 ms per command → would likely FAIL the P0 overhead gate outright.

## Live hook-registration findings (0.1 acceptance, CC 2.1.220, 2026-07-25)

Verified in a scratch CC project (`MFD_HOOK_LOG` trace):

1. **There is no true exec form on CC 2.1.220/Windows.** The `args` field on a hook entry is accepted and honored, but the hook is still executed via `/usr/bin/bash -c` (probe: `$0` inside a hook = `/usr/bin/bash`). A backslash `command` path + `args` never fires (bash eats the backslashes); a forward-slash path fires with or without `args`.
2. **Consequence for paths:** hook `command` MUST use forward slashes on Windows or the hook silently never fires (bash mangles `C:\Users\...` → `C:Users...`).
3. **Consequence for the overhead budget:** every hook invocation pays a **Git-Bash spawn + mfd spawn**, ×2 hooks per Bash command. The spec v1.1 assumption that exec-form registration avoids the shell spawn is FALSE on this CC version — 0.7 must measure the bash-wrapper component explicitly, and the §0.8 memo must weigh it. (The `if`-predicate skip documented in the spec was also not observed as a schema field; the cheap early-exit lives inside `mfd hook pre` instead.)

## What 0.7 must do properly

- hyperfine `-N` (no shell), warm vs cold, and the full `hook pre` path with a realistic ~30 KB JSON payload on stdin — not `--version`.
- Re-measure after: (a) a few days of Defender verdict caching, (b) a Defender exclusion for the repo/exe if corporate policy allows (dev-only mitigation, document it), (c) eventually a signed binary.
- Report the isolated Windows hook-spawn component in the §0.8 memo (gate axis c).
