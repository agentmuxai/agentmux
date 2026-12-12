---
type: patch
---

A single failed ping no longer makes the New Agent form say Docker is not detected: the runtime is asked once more before it is forgotten, and both failures are logged
