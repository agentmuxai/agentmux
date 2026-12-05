---
type: patch
---

A Headless upgrade no longer stops at a server that hangs in its shutdown: the helper ends it and goes on, the server ends itself after a deadline and gives up its place among the writers of the shared folder, and each shutdown step is logged
