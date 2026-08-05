# `cmd-short-session.cast` — provenance

Regenerate with `cargo test -p manifoldd --test recorder_2_11 -- --ignored regenerate`.

- Format: asciicast **v3**, spec revision 2025-10-20.
- Captured through the task 2.4 ConPTY machinery on Windows 11.
- **ConPTY host (the pin, spike 2.2 §2):** `os-kernel32` at `C:\WINDOWS\System32\KERNEL32.DLL`
- **Console host pid at capture:** Some(17860)
- **Program and flags:** `cmd.exe`, no arguments, no cwd override.
- **Initial size:** 80x24 (cols x rows); **resized to** 100x30 mid-session.
- **Driven input:** `echo hello from manifoldd 2.11`, `ver`, `exit`.
- **Markers:** `prompt`, `resize`, `exit`.
- Recorded at unix timestamp 1785840558.

The recording starts at `Terminal::subscribe()`, which is a moment after the spawn, so
the first bytes ConPTY emitted may not be in the file. That is a property of the seam,
not of the recorder.
