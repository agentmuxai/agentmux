---
type: patch
---

Agents no longer wait tens of seconds on the machine-wide history store: the background rewrite of saved conversations stopped rebuilding the same large file on every pass, stands back for other work, exchanges large files only while no agent is writing, and tool permission requests are answered without waiting for the store.
