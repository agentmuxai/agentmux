---
type: patch
---

Less memory when idle: AgentMux keeps one spare window ready instead of two. A second new window or tear-off within a few seconds of the first opens more slowly.

Spec: docs/specs/SPEC_IDLE_MEMORY_SPARE_WINDOWS_2026_12_31.md
