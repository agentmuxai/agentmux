---
type: patch
---

Linux agents get the same per-agent memory limit as Windows, through cgroup v2 memory.max, falling back with one log line where the cgroup memory controller is unavailable.
