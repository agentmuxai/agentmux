---
type: patch
---

The shared transcript store's write-ahead log no longer grows without limit while agents are busy: past 256 MB it is restarted, and a log that can't be restarted is logged with its size
