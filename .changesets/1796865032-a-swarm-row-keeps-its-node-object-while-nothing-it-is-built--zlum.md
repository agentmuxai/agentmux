---
type: patch
---

A Swarm row keeps its node object when nothing it shows changed, so a fleet rebuild for one agent no longer re-runs every other row's memos and effects while panes stream (#49720).
