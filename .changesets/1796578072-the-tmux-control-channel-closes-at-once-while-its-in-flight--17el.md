---
type: patch
---

The tmux control channel closes at once while its in-flight limit is full, and flushes what it writes so a buffering writer cannot hold a command back
