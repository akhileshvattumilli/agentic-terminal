# Review gate — 2026-11-07 Mac foundation

Verdict: **APPROVE**, zero findings. Independent review covered implementation through `4ba045f28f4ef3e1e1c07f80a304f3226d4a1c30` in a separate committed checkout. No merge or push followed.

## Scope and observed evidence

- `fdb9d60`: external environment launcher and documentation. Reviewer independently checked actual external tempfile/socket creation, mount/path/symlink refusals, stdin, child exit status, installed-toolchain reuse, and managed cache routing.
- `0de71ff`: absolute replay-window origin, explicit evicted-mark outcome/wire reason, both monitor integrations, and discriminating regressions.
- `5bf0573`: per-checkout compiled-output isolation. Separate checkouts now select distinct targets; nested directories in one checkout retain its target. Escaping target symlinks are refused.
- `4ba045f`: two-line daemon test directory shortening and corrected verification evidence.

Independent final runtime results: diff 19/0, event bus 16/0, monitor integration 13/0, protocol 29/0, daemon 6/0 — **83 passed, 0 failed**. Clippy passed with only the existing `nonminimal_bool` allowance; strict-clean is not claimed.

Reviewer logs: `.storage/logs/review-replay-{diff,bus,integration,protocol,daemon,clippy}.log` relative to the external project root. Reviewer's isolated build target: `.storage/target/0bfbdbdc31cb/`. All commands ran sequentially; review source remained clean.

The implementer first reproduced the rollover regression on unfixed code. Eight independent mutations compiled and failed the intended assertions, then restored exactly. An earlier attempt that failed to compile because of cross-checkout cached artifacts was explicitly aborted and excluded from evidence. That discovery triggered the launcher isolation fix. Detailed mutation and baseline evidence is in [the replay brief](../briefs/2026-11-07-replay-window.md).

The broad workspace still has the platform/fixture failures recorded in [the current resume](../RESUME-2026-11-07.md). No change claims faithful reconstruction of discarded VT state, complete Mac PTY/MCP/UI support, or proven token savings.

## Storage checkpoint

Repository, Git metadata, active worktree, dependency caches, build outputs, logs, scratch clones, and test temporary data are beneath `/Volumes/External 256/Projects/Agentic Terminal/`. The final audit confirmed matching external Cargo target variables and about 208 GiB free. Installed tools were read/executed in place. No container/VM, internal temporary-path workaround, or new internal Obsidian note was created.
