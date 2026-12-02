---
type: patch
---

MuxAPI memory calls answer a caller's mistake as one: a bad filename or two versions of different files is a 400, a missing file a 404, another agent's version a 403, and a write that cannot be verified yet a 409 (they were 500)
