---
type: patch
---

The macOS DMG step tries hdiutil again when it fails for a reason that clears (a busy volume, a resource temporarily unavailable), forces the detach on the last try, and still fails when the last try does
