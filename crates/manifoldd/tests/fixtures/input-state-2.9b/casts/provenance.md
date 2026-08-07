# 2.9b round-2 replay casts — provenance

Regenerate with `cargo test -p manifoldd --test input_state_detect_2_9b -- --ignored regenerate --nocapture`.

**Which draw, and why.** Decision D7: a cast is a sample of size one that runs forever, so whichever draw is recorded silently becomes the specification. Each cast below is recorded deliberately and the property it asserts is named — in this file and, as the assertion itself, in `REPLAY_ARMS` in `tests/input_state_detect_2_9b.rs`.

**What a cast here CANNOT assert.** Replay reproduces the recorded inter-event timings, not the machine's, so no cast can exhibit the startup-latency quiescence flip. The replay test therefore declares quiescence and asserts only the sequence of screens; the quiescence layer's regression is the live slow-start arm (`a_slow_start_with_a_long_pause_inside_it_produces_no_verdict_until_it_settles`), per ruling R5.

Both casts are `cmd.exe`, which emits **zero** OSC 133 marks (measured, `daemon/spikes/osc133-powershell.md` and 2.9a §4a), so every verdict in them comes from the heuristic layer rather than from the authoritative short-circuit.

## `cmd-prompt-pause-prompt.cast`

- **Asserts:** a real cmd.exe session transitions at-prompt -> awaiting-input (press any key) -> at-prompt, and the middle state is reached from a program's own output rather than from a fixture
- **ConPTY host (the pin, spike 2.2 §2):** `os-kernel32` at `C:\WINDOWS\System32\KERNEL32.DLL`
- **Console host pid at capture:** Some(29772)
- **Program:** `cmd.exe`, no arguments, no cwd override.
- **Size:** 80x24 (cols x rows), no resize.
- **Driven input:** `pause\r\n`, ` `
- **Markers, in order:** `at-prompt-idle` -> `awaiting-press-any-key` -> `back-at-prompt`
- Recorded at unix timestamp 1786088840.

## `cmd-prompt-setp-prompt.cast`

- **Asserts:** the password recognizer fires on a prompt a real cmd.exe wrote (`set /p`), not only on a hand-written row, and the session returns to at-prompt afterwards
- **ConPTY host (the pin, spike 2.2 §2):** `os-kernel32` at `C:\WINDOWS\System32\KERNEL32.DLL`
- **Console host pid at capture:** Some(19812)
- **Program:** `cmd.exe`, no arguments, no cwd override.
- **Size:** 80x24 (cols x rows), no resize.
- **Driven input:** `set /p pw=Password:\r\n`, `hunter2\r\n`
- **Markers, in order:** `at-prompt-idle` -> `awaiting-password` -> `back-at-prompt`
- Recorded at unix timestamp 1786088848.

The recording starts at `Terminal::subscribe()`, which is a moment after the spawn, so the first bytes ConPTY emitted may not be in the file. That is a property of the seam, not of the recorder.
