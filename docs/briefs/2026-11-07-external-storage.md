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
