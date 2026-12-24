---
type: patch
---

fix(sensitive): a request waiting for approval no longer disappears in silence when AgentMux restarts; it ends, nothing is run, and the agent that asked is told
