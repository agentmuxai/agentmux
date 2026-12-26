---
type: patch
---

An agent's request for a Vault entry now waits until you answer it, for up to 7 days, also when AgentMux restarts or updates. Before, it disappeared after an hour or at a restart. When you fill it in or dismiss it, the agent that asked is told and carries on; one that is stopped is told when it is started again
