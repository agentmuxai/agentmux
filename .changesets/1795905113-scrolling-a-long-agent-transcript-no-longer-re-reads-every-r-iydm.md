---
type: patch
---

Scrolling a long agent transcript no longer re-reads every row's position on each scroll batch, and each observation reads the rows once, which cuts forced layout while agents stream
