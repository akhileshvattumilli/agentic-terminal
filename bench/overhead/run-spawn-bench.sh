#!/usr/bin/env bash
# Task 0.7 — isolated hook-spawn benchmark (Git Bash).
#
# Measures the per-hook cost components on Windows, per the 0.1 live finding
# that CC 2.1.220 wraps EVERY hook in `/usr/bin/bash -c` (no true exec form):
#   1. spawn floor        — cmd /c exit (Microsoft-signed, trusted)
#   2. mfd --version      — bare binary spawn (AV tax visible here)
#   3. mfd hook pre       — full hook path, ~30 KB JSON on stdin (direct spawn)
#   4. bash -c mfd hook pre — the ACTUAL path CC takes (bash wrapper included)
#
# Usage: bash run-spawn-bench.sh [runs]   (default 50; use >=20 per the gate)
set -euo pipefail
cd "$(dirname "$0")"

RUNS="${1:-50}"
MFD="../../target/release/mfd.exe"
PAYLOAD="payload-30k.json"

command -v hyperfine >/dev/null || { echo "hyperfine not on PATH"; exit 1; }
[ -f "$MFD" ] || { echo "build first: cargo build --release"; exit 1; }
python gen-payload.py > "$PAYLOAD"

# Direct spawns, no shell (-N), 30 KB payload fed to stdin via --input.
hyperfine -N --warmup 5 --runs "$RUNS" --input "$PAYLOAD" \
  --export-markdown spawn-bench-results.md \
  --command-name "floor: cmd /c exit"    "cmd //c exit" \
  --command-name "mfd --version"         "$MFD --version" \
  --command-name "mfd hook pre (direct)" "$MFD hook pre"

# The CC-realistic path: bash wrapper in the loop (hyperfine's default shell
# here IS bash, matching how CC 2.1.220 actually invokes hooks on Windows).
hyperfine --warmup 5 --runs "$RUNS" \
  --export-markdown spawn-bench-wrapped-results.md \
  --command-name "mfd hook pre < 30k (bash-wrapped, CC-realistic)" \
  "$MFD hook pre < $PAYLOAD"

echo "results: spawn-bench-results.md + spawn-bench-wrapped-results.md"
