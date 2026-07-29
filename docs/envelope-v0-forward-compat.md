---
title: "Envelope v0 forward-compatibility check (task 1.3b)"
type: design-note
task: 1.3b
status: paper design, no code
tags: [manifold, phase-1, envelope]
---

# Envelope v0 forward-compatibility (task 1.3b)

A paper exercise with one job: confirm that Phase 2's needs can be met by **adding** fields to
envelope v0, never by renaming or repurposing one — and that the ratified `exit` widening was the
last break. No code changes here.

## The v0 field set as shipped in 1.3

Required (`Envelope::FIELDS`): `v`, `id`, `cmd`, `cwd`, `exit`, `exit_source`, `duration_ms`,
`bytes_raw`, `bytes_shaped`, `truncated`, `shaped_output`, `full_ref`, `persisted_source`,
`source_truncated_upstream`, `buffer_truncated`.

Optional, omitted when they do not apply (`Envelope::OPTIONAL_FIELDS`): `persisted_output_size`;
`decline_reason` (present only when the hook made no replacement, carrying which refusal it took);
and, on failure records only, `error_summary` and `is_interrupt`.

The failure-record fields were added at the end of 1.3f, deliberately while the freeze owner still
held the freeze, rather than being left for the MCP track to bolt on. **After that commit the
freeze is final**: both lists live on the type, the conformance test rejects anything in neither,
and adding a field is a ratified schema decision rather than a consequence of adding a struct
member.

## What Phase 2 will need, checked one at a time

| P2 need | Fits how | Rename required? |
|---|---|---|
| `session_id` | **new optional field.** Deliberately absent from v0: under L2 a buffer is keyed by `tool_use_id`, and the payload's `session_id` describes the CC session, not the buffer. P2 owns real sessions and will want it; adding it then costs nothing. | no |
| `seq` (ordering within a session) | **new optional field.** v0 has no ordering concept at all — `list_recent` sorts by directory mtime, which is a store property rather than an envelope one. P2's monotonic sequence is additive. | no |
| byte offsets into the buffer | **new optional field**, e.g. `chunks: [{offset, len, …}]`. `bytes_raw` already states the buffer's total length, and offsets are a finer index over the same bytes rather than a redefinition of them. | no |
| a **real** child exit code | **already fits.** `exit` is `Option<i64>` and `exit_source` gains nothing new — a PTY child's wait status is `Observed`, the variant that already exists and that P1 never emits on the L2 path. This is exactly the case the widening was ratified for. | no |
| a **real** child duration | **new field**, e.g. `child_duration_ms`. `duration_ms` must NOT be repurposed: it means CC's tool-call duration, it is documented as such in `envelope.rs`, and quietly changing what an existing field measures is worse than a rename because nothing breaks loudly. | no — but this is the one field with a live temptation to reuse |
| separate stdout/stderr streams | **new file in the buffer layout** (`raw.err`), plus an optional envelope field naming the streams present. v0's single `raw.out` stays what it is. Probe P1 found CC folds the streams today, so `raw.out` is honest about what exists now; PTY children may not fold them. | no |

## Two things that would be breaks, and are therefore ruled out now

1. **Repurposing `duration_ms`.** Covered above. If P2 wants a child duration it adds a field.
2. **Changing `full_ref`'s scheme or shape.** `mfd://buf/<id>` is a protocol string the MCP tools
   resolve and the pointer header prints to the model. If P2 introduces session-scoped refs they
   are a *second* scheme alongside this one, not a redefinition.

## Conclusion

Every identified Phase 2 need is additive. The `exit` widening ratified in ruling (a) — `exit`
becoming `integer | null` plus `exit_source` — stands as the **last** break to envelope v0.
Extend-never-break resumes with no further exceptions.

One note on what "no further exceptions" costs: the field set is now pinned by a conformance test
that rejects unknown fields (`crates/mfd/tests/store_1_3.rs`). Adding a P2 field means updating
that test in the same commit, which is the intended friction — it makes a schema change a visible
decision rather than an accident.
