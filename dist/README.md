# Distribution

Everything needed to cut a Manifold release, plus an honest account of what has and has not been
exercised.

## What ships

**Two binaries, always.**

| Binary | Lifetime | Profile | Why it exists |
|---|---|---|---|
| `mfd` | spawned twice per Bash tool call | `opt-level = "z"`, no tokio | the PostToolUse hook: stores raw output, shapes it, returns a pointer |
| `mfd-mcp` | one long-lived stdio child per session | `opt-level = 3` | the four recovery tools that give back what shaping elided |

Shipping only `mfd` is the worst possible half-install: output is silently reduced and nothing can
recover it. `crates/mfd/tests/dist_1_8.rs` asserts both names appear in this directory's config and
in `npm/`, so the pair cannot be broken up by an edit that looks like tidying.

## Channels, from one config

`dist/dist-workspace.toml` emits all three:

- `curl` one-liner (shell installer, macOS + Linux)
- `irm` one-liner (PowerShell installer, Windows)
- npm wrapper (`npm/`)

### Placement

**cargo-dist reads its config from the repository root.** This file lives under `dist/` because
task 1.8 assigns that directory to the distribution layer and the workspace manifest belongs to
another owner. The release step copies it up:

```bash
cp dist/dist-workspace.toml ./dist-workspace.toml
dist plan
```

That copy is a wart. The alternative — `[workspace.metadata.dist]` in the root `Cargo.toml` — is
the placement cargo-dist expects with no copy step, and is worth taking if the owner is happy for
the root manifest to carry it.

## What is unverified

**The config has never been run.** cargo-dist is not installed on the machine it was written on,
and `https://crates.io/api/v1/…` returns **403** from there, so it could not be installed either.
Every key is written from the documented schema and **checked against nothing**.

Before trusting it:

```bash
cargo install cargo-dist --locked   # or: cargo binstall cargo-dist
cp dist/dist-workspace.toml ./dist-workspace.toml
dist plan                            # must list BOTH mfd and mfd-mcp for every target
dist build --artifacts=local
```

`dist plan` is the cheap check and it is the one that matters: if `mfd-mcp` is missing from its
output, the `[dist.bin]` table above is not doing what it says.

Specific things to expect to have to fix: the `cargo-dist-version` pin, whether `[dist.bin]` is
the right table name in the pinned version (older releases used a `bin` array under
`[workspace.metadata.dist]`), and whether `npm-scope = ""` is accepted or must be omitted.

### The npm wrapper is partly unrun too

`npm/` is hand-written JavaScript that downloads an archive, unpacks it, marks it executable and
wires it into the user's shell hooks. It has a supply-chain role, so what has and has not been
exercised is worth being precise about.

**Exercised, on Windows:**

- The `bin/` shims, both directions — resolving a real vendored binary (`mfd 0.0.1`) and, with it
  removed, exiting 1 with a message naming the `npm/cli#4828` fix.
- The verify-then-install step, against real locally built `.tar.gz` fixtures, by
  `npm/test/install-fallback.mjs` — a correct digest (control), a tampered one, and an archive
  missing `mfd-mcp`. `cargo test` runs it, so a regression fails the build. **That test found a
  real bug on its first run**: `extract` passed the archive as an absolute path, and GNU tar
  (which Git for Windows puts on PATH ahead of Windows' own bsdtar) reads a `-f` argument
  containing a colon as `host:path`, so every Windows absolute path made it fail with `Cannot
  connect to C: resolve failed`.

**NOT exercised, and it should be before a release:**

- **A real `npm install` of this package has never been run** — not from a registry, not from a
  local tarball, not with `npm pack`. `files`, `bin` shim registration on PATH, and the postinstall
  actually firing under npm's lifecycle are all unverified.
- **The HTTP path has never run.** `get()` — TLS, the redirect chain, the non-200 handling — is
  unreachable without a release host, so only its inputs and outputs are reasoned about.
- **The `optionalDependencies` route has never resolved**, because the per-platform packages do not
  exist yet. Only the `vendor/` fallback branch of `resolveBinary` has executed.
- **Nothing has been run on macOS or Linux**, including the `chmod 0755` branch, which is skipped
  on Windows.

`npm pack` followed by a `npm install -g <tarball>` on each platform is the cheap check, and it is
the one to do first.

## Setup time

The acceptance bar is **under 5 minutes on macOS, Linux and Windows-PowerShell, three runs each.**

**Only Windows was measured.** The machine this was written on runs Windows 11 and has no access to
the other two. **The macOS and Linux figures are UNRUN — not estimated, not extrapolated.** There is
no number for them below, deliberately: an extrapolated setup time is exactly the kind of figure
that gets quoted later as a measurement.

Windows 11 Pro 26200, release binaries, three runs each, wall clock:

| Step | run 1 | run 2 | run 3 |
|---|---|---|---|
| `mfd init` | 449 ms | 238 ms | 248 ms |
| `mfd uninstall` | 213 ms | 198 ms | 266 ms |

Run 1's `init` is roughly double the others — first-touch of a cold binary, which is the Defender
scan the signing section below is about, and is itself an argument for signing.

Binary sizes as built: `mfd.exe` 1,385,984 B (size profile), `mfd-mcp.exe` 2,435,584 B
(`opt-level = 3`).

**What this does and does not cover.** It covers the configuration step end to end, which is the
part this task built. It does **not** cover binary acquisition: the one-line installers cannot be
run because no release has been cut and cargo-dist could not be installed here, so download and
extraction time is unmeasured. A from-source `cargo build --release` of both binaries took **1 m
47 s** on this machine, which is the only acquisition number available and is an upper bound — the
installers exist precisely so nobody pays it.

So: the *measured* Windows portion is ~0.5 s against a 5-minute bar, with the acquisition step
outstanding on all three platforms.

## Windows code signing

Not attempted. It needs credentials this repository does not have, and fabricating a signing step
that cannot run is worse than an unsigned release that says so.

**Why it is wanted before dogfood, in one sentence:** `mfd` is spawned twice per Bash tool call,
and per-spawn Microsoft Defender latency is the largest controllable component of the only
remaining overhead hook — an unsigned binary with no reputation is precisely the profile Defender's
cloud-lookup path treats most expensively.

A signing run requires, in order:

1. An **Azure subscription** with the `Microsoft.CodeSigning` resource provider registered.
2. A **Trusted Signing account**, and the region endpoint that goes with it (e.g.
   `https://eus.codesigning.azure.net`).
3. **Identity validation** for the publishing organization. This is a human review by Microsoft and
   is the long pole — allow days, not minutes. A public-trust certificate cannot be issued without
   it.
4. A **certificate profile** under that account.
5. A **service principal** (or a GitHub OIDC federated credential, which avoids a stored secret)
   holding the `Trusted Signing Certificate Profile Signer` role on the profile.
6. Those values as repository secrets, and the `[dist.windows]` block in the config uncommented.

Two consequences worth stating before anyone starts: Trusted Signing certificates are **short-lived
by design** and re-issued per signing operation, so there is no long-lived `.pfx` to leak or to let
expire; and the identity-validation step means signing cannot be scheduled as a same-day task.

## Blocked on signing: the overhead re-measurement

Task 1.0-oh arm 3 measures per-spawn overhead. It was recorded against an **unsigned** binary, and
the number is expected to move once Defender sees a signed one. Re-running it and committing the
delta is blocked on everything above and has **not** been done. Do not quote the existing arm-3
figure as a signed-binary number.
