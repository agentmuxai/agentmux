---
type: patch
---

A Windows in-app upgrade no longer reports a failure when the root launcher is fine: the hand-off script reads the launcher's version resource instead of capturing its --version output
