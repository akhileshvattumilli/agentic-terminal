# External storage setup — 2026-11-07

Scope: a process-scoped launcher, storage documentation, and generated-directory ignores.
Product behavior is outside this change.

1. Validate the mounted external root and every managed destination before writing.
   Verify: launcher refuses an escaping generated-directory symlink and an outside working directory.
2. Redirect temporary files, Rust outputs, package caches, and application state beneath the root.
   Verify: print the child environment and execute installed Rust tools without rustup.
3. Document the storage map and limits; commit only this leg’s files.
   Verify: shell syntax, a real temporary-file write, Unix socket path length, and a narrow Git diff.

Use the existing installed toolchain; install nothing. Container and VM storage remain unverified,
so no container or VM operation is part of this task. See `docs/agent-workflow.md` §6 for the
per-file line-ending and test mutation rules.

## Followup: isolate build outputs by checkout

Observed during replay verification: baseline and mutation clones shared the launcher’s target
folder. Cargo reused an incompatible baseline protocol artifact; the mutation run stopped at a
compile error and was discarded as evidence. Before changing the launcher, canonical-root and
implementation-checkout invocations both positively reported the same `.storage/target` path.

Derive a stable short hash from the resolved nearest Git checkout root, and use
`.storage/target/<checkout-hash>/` for both Cargo target variables. Keep registry downloads shared.
Verify different checkout roots get distinct targets, nested working directories keep the same
target, and the derived target still passes the existing symlink-escape guard. No builds required.

## Followup: external interactive shell storage

The native Mac PTY backend now launches real zsh. The launcher previously inherited `ZDOTDIR` and
`HISTFILE`, which could point at internal configuration/history. Add both to the existing guarded
path map, with history treated as a file. Verify hostile inherited values are replaced, real zsh
runs with external destinations, and an escaping shell-directory symlink is refused before mkdir.
No Rust builds or dependency changes are needed for this storage followup.

The installed `/etc/zshrc` and Apple Terminal session helpers use `${ZDOTDIR:-$HOME}` for shell
storage. The default history basename matches macOS’s `.zsh_history` convention.
