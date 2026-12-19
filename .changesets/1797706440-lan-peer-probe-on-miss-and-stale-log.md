---
type: patch
---

LAN: when a lookup for an agent misses, the last-known address of the host that listed it is probed directly (at most once a minute per host), so a peer that stopped announcing is found again if it is still running; a peer is logged once when it goes stale.
