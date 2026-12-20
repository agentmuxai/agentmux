---
type: patch
---

A sign-in that finishes after its watcher's last poll no longer leaves the account signed out: the in-app login waits 20 s for a credential written after its process exits, and a signed-out Codex, Grok, Muse or Antigravity agent whose sign-in file was written after its turn failed clears itself
