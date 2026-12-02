---
type: patch
---

Stopping an agent's leftover processes no longer takes an unrelated process for one of them: on Windows a process whose own parent has exited could look like a child of whichever process now has that parent's PID
