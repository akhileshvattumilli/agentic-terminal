# External-drive work

Use a non-login shell (`login: false` in the command tool) to avoid startup hooks, then run inspected
project commands from this external checkout or one of its worktrees:

```sh
./scripts/external-env.sh cargo test --locked -p manifoldd --lib
```

The launcher requires the mounted `/Volumes/External 256` volume, the exact project root below,
an external working directory, at least 2 GiB free, safe managed paths, and a successful write probe.
It checks before creating directories and refuses existing managed symlinks that escape the root.
Check that the free space also covers the particular build or download; 2 GiB is only a startup floor.

All paths below are relative to `/Volumes/External 256/Projects/Agentic Terminal/`:

| Storage | Location |
| --- | --- |
| Repository and Git history | Project root, `.git/` |
| Implementation worktree | `.worktrees/mac-alpha/` |
| Rust dependencies and outputs | `.storage/cargo/`, `.storage/target/<checkout-hash>/` |
| Rustup-managed storage, if explicitly used | `.storage/rustup/` |
| Temporary files | `t/` |
| Node/package-manager caches and installs | `.storage/node/` |
| Python packages, environments, tool installs, caches | `.storage/python/` |
| Application state | `.storage/manifold/` |
| Zsh startup configuration and history | `.storage/shell/zsh/`, `.storage/shell/zsh/.zsh_history` |
| XDG cache, data, state, config, runtime | `.storage/xdg/` |
| Browser downloads | `.storage/browsers/` |
| Compiler caches | `.storage/compiler/` |
| Logs and reports | Choose paths beneath the project root explicitly |
| Container images, layers, volumes, VM disks | **Unverified; no engine started** |

Build outputs are isolated by the resolved nearest directory containing a `.git` marker. A stable
12-character SHA-256 prefix of that checkout path names the target directory; nested working
directories in the same checkout share it. Different clones/worktrees receive separate targets.
This prevents baseline or mutation checks from reusing another checkout’s incompatible artifacts.
The Cargo registry cache remains shared. Commands outside a checkout use the canonical project
root as their identity. Both Cargo target environment variables point at the same derived path.

Rust commands use already installed toolchain binaries directly. The launcher neither installs a
toolchain nor calls rustup. Its environment points rustup storage externally, while `RUSTC`,
`RUSTDOC`, and the first PATH entry select existing binaries for Cargo.

Inherited `ZDOTDIR` and `HISTFILE` values are replaced with external shell paths. Interactive zsh
sessions therefore start with project-owned configuration and history destinations.

Python bytecode is disabled. Plain pip installs target `.storage/python/packages/`; uv environments
and tools have external destinations. For a manually created venv, pass an explicit external path.
Browser profiles, recordings, test outputs, and tool-specific stores still need explicit external
paths when the tool does not use these environment variables. Do not start containers or VMs until
the engine’s underlying data location has been inspected and verified external.

The short `t/` prefix reduces macOS Unix-socket path failures. The socket pathname must still fit
macOS’s 104-byte address field (including its terminating zero); check unusually long test paths.

This launcher sets defaults and validates current storage paths; it is not a filesystem sandbox.
Inspect each new tool’s storage behavior and each command’s output paths before running it. Commands
can ignore environment variables or change them. If the drive disconnects, stop work immediately;
never create a replacement volume path. macOS and the chat application manage their own storage.
The preexisting internal historical checkout is untouched; all active work is external.
