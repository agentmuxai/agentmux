---
type: patch
---

An agent-token seal pass that seals new rows clears the earlier rewrite marker, and a busy WAL checkpoint no longer counts as a completed rewrite, so the database scrub that removes the plaintext is retried instead of skipped
