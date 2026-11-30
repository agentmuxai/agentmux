---
type: patch
---

A history store that is not incremental asks for the one-time rewrite that gives free space back by itself; the next start that finds no other AgentMux running does it, so that one start takes longer (tens of seconds on a large store)
