---
type: patch
---

Compact the transcript store in place: the hourly pass rewrites only the appends since its last pass, with the line index and receive times kept for the prefix
