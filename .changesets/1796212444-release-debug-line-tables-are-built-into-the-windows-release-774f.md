---
type: patch
---

Release debug line tables are built into the Windows release only, so the macOS and Linux release builds no longer carry debug info through a full LTO link (the macOS build had gone from about 90 minutes to 5 hours)
