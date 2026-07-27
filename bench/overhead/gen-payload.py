#!/usr/bin/env python3
"""Generate a realistic PreToolUse hook payload (~30 KB) for spawn benchmarks.

Field set mirrors a payload captured live from CC 2.1.220 on 2026-07-25
(see early-findings.md). Size is padded via the `description` field, which is
where real payloads carry bulk (long command strings / descriptions).
"""
import json
import sys

TARGET_BYTES = 30 * 1024

payload = {
    "session_id": "00000000-0000-4000-8000-000000000000",
    "transcript_path": "C:\\Users\\dev\\.claude\\projects\\scratch\\t.jsonl",
    "cwd": "C:\\Users\\dev\\repo",
    "prompt_id": "00000000-0000-4000-8000-000000000001",
    "permission_mode": "auto",
    "effort": {"level": "medium"},
    "hook_event_name": "PreToolUse",
    "tool_name": "Bash",
    "tool_input": {
        "command": "npm install",
        "description": "",
    },
    "tool_use_id": "toolu_bench000000000000000000",
}

base = len(json.dumps(payload).encode())
payload["tool_input"]["description"] = "x" * max(0, TARGET_BYTES - base)

out = json.dumps(payload)
sys.stdout.write(out)
sys.stderr.write(f"payload bytes: {len(out.encode())}\n")
