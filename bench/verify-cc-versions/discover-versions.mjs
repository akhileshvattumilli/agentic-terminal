#!/usr/bin/env node
// Task 1.10 — find the Claude Code binaries cached on this machine.
//
// The acceptance criterion is "≥2 pinned CC binaries cached locally, no hosted CI". Nothing needs
// to be downloaded to satisfy it: the native installer leaves every superseded binary behind, so a
// machine that has been updating for a few weeks already has a version cache. Two places hold them
// on this platform, and both are read-only to this script:
//
//   ~/.local/bin/claude.exe              the current one
//   ~/.local/bin/claude.exe.old.<epoch>  each superseded one, kept by the self-updater
//   ~/.local/share/claude/versions/<v>   the installer's own version store, named by version
//
// Version is never inferred from a filename. Each candidate is executed with `--version` and the
// string it prints is what gets recorded, because a filename is a claim and the binary's own
// answer is an observation. Running `--version` costs no model quota.
import { existsSync, readdirSync, statSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { join } from "node:path";

const WIN = process.platform === "win32";

function candidatePaths() {
  const out = [];
  const bin = join(homedir(), ".local", "bin");
  const exe = WIN ? "claude.exe" : "claude";
  if (existsSync(bin)) {
    for (const name of readdirSync(bin)) {
      // `claude.exe`, `claude.exe.old.<epoch>`, and the POSIX equivalents.
      if (name === exe || name.startsWith(`${exe}.old.`)) out.push(join(bin, name));
    }
  }
  const store = join(homedir(), ".local", "share", "claude", "versions");
  if (existsSync(store)) {
    for (const name of readdirSync(store)) {
      const p = join(store, name);
      // Entries here are the binaries themselves on this platform, but a future layout could make
      // them directories; handle both rather than assuming.
      if (statSync(p).isDirectory()) {
        const inner = join(p, exe);
        if (existsSync(inner)) out.push(inner);
      } else {
        out.push(p);
      }
    }
  }
  return out;
}

/// Returns `[{version, path, mtime, size}]`, newest version first, one entry per DISTINCT version.
/// Duplicate paths reporting the same version collapse to the newest file — the installer's store
/// and the `.old.` cache overlap, and counting one version twice would let a single binary satisfy
/// the "≥2 versions" criterion.
export function discoverVersions({ timeoutMs = 30000 } = {}) {
  const byVersion = new Map();
  const unusable = [];
  for (const path of candidatePaths()) {
    const r = spawnSync(path, ["--version"], { encoding: "utf8", timeout: timeoutMs });
    const line = (r.stdout ?? "").trim().split("\n")[0] ?? "";
    const m = line.match(/(\d+\.\d+\.\d+)/);
    if (r.status !== 0 || !m) {
      unusable.push({ path, status: r.status, stdout: line, error: r.error?.message ?? null });
      continue;
    }
    const version = m[1];
    const st = statSync(path);
    const entry = { version, version_string: line, path, mtime: st.mtimeMs, size: st.size };
    const prior = byVersion.get(version);
    if (!prior || entry.mtime > prior.mtime) byVersion.set(version, entry);
  }
  const cmp = (a, b) => {
    const pa = a.version.split(".").map(Number);
    const pb = b.version.split(".").map(Number);
    for (let i = 0; i < 3; i++) if (pa[i] !== pb[i]) return pb[i] - pa[i];
    return 0;
  };
  return { versions: [...byVersion.values()].sort(cmp), unusable };
}

/// The roadmap's version policy (F1): the gate is *the installed version + ≥1 prior pinned
/// version*. This picks exactly that, so the default run is the policy rather than "everything
/// cached", which would multiply the cost by however many updates the machine happens to have seen.
export function defaultVersionSet(discovered) {
  return discovered.slice(0, 2);
}

if (process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href) {
  const { versions, unusable } = discoverVersions();
  console.log(`cached Claude Code versions: ${versions.length}`);
  for (const v of versions) console.log(`  ${v.version.padEnd(10)} ${new Date(v.mtime).toISOString().slice(0, 10)}  ${v.path}`);
  if (unusable.length) {
    console.log(`\nunusable candidates (recorded, not hidden):`);
    for (const u of unusable) console.log(`  ${u.path} — status ${u.status} ${u.error ?? ""}`);
  }
  const def = defaultVersionSet(versions);
  console.log(`\ndefault run set (installed + 1 prior, per roadmap version policy F1): ${def.map((v) => v.version).join(", ")}`);
  if (def.length < 2) {
    console.log(`\nACCEPTANCE NOT MET: the >=2-version criterion needs a second cached binary. Do not fake one.`);
    process.exit(1);
  }
}
