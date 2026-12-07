---
type: patch
---

The cache clean-up also runs after each push to main's CI, so a burst of merges cannot push the caches past 10 GB and evict the nightly's macOS cache
