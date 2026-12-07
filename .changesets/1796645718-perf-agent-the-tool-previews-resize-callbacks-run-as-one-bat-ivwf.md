---
type: patch
---

perf(agent): the tool previews' resize callbacks run as one batch (all reads, then all pins, then all overflow reports), so one preview's page update no longer makes the next one's reads lay the page out again
