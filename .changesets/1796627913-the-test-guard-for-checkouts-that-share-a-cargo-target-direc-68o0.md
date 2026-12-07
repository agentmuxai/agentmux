---
type: patch
---

The test guard for checkouts that share a cargo target directory now says how to recover: cargo clean -p for each workspace crate, since a plain rebuild changes nothing
