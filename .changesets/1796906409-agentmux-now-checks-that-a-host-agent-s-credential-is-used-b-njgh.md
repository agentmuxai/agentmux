---
type: patch
---

AgentMux now checks that a host agent's credential is used by a process it was given to, and reports (without refusing) any that is not; agentmux-mcp doctor shows the count
