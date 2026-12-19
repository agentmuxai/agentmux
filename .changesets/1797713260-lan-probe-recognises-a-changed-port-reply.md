---
type: patch
---

LAN: a directed probe that finds a peer which restarted on a different port now counts as found, so the lookup that triggered the probe retries against the peer's new endpoint instead of reporting a miss.
