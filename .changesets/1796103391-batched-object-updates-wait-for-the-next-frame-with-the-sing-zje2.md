---
type: patch
---

Batched object updates wait for the next frame with the single ones and are applied together, instead of in the message task with a flush of their own
