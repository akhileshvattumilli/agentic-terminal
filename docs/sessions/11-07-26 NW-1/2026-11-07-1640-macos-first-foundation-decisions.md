---
project: Agentic Terminal
date: 2026-11-07
time: '16:40'
type: decision-log
topic: macos-first-foundation
tags: [decisions, agentic-terminal]
---

# Decisions — macOS-first foundation (2026-11-07 16:40 CST)

Session: [[2026-11-07-1640-macos-first-foundation-session]]

### Decision: Keep all project storage external

- **Context:** The MacBook has limited internal storage.
- **Options considered:** Internal project/build/container storage versus the specified external project root.
- **Choice:** All project files, Git, dependencies, builds, caches, temporary files, logs, and supporting storage must stay beneath `/Volumes/External 256/Projects/Agentic Terminal/`; verify the drive and stop rather than fall back internally.
- **Why:** The owner explicitly wants to avoid additional internal project storage.
- **Led to:** A guarded process environment, external worktree and caches, shell-history routing, and no container work before its underlying storage is verified. New context notes remain external because the connected Obsidian vault is internal.

### Decision: macOS is the sole current delivery target

- **Context:** The prior checkpoint discussed Windows-specific failures alongside Mac implementation gaps.
- **Options considered:** Work on Windows now or defer it while delivering Mac support.
- **Choice:** Focus on making the project work on macOS; Windows is a later problem.
- **Why:** The owner said they need it on macOS first.
- **Led to:** Native Mac PTY implementation and Mac-only acceptance checks. Windows implementation, fixes, packaging, and validation are deferred and do not gate the Mac milestone.

### Decision: Pause and document

- **Context:** Implementation and final native verification were in progress.
- **Options considered:** Continue now or save progress for a later session.
- **Choice:** Pause, document progress, and continue later.
- **Why:** The owner explicitly requested a pause and later continuation; additional reasoning was not captured.
- **Led to:** No new tests or mutations started, no background work remains, and this checkpoint records pending verification without claiming final approval.
