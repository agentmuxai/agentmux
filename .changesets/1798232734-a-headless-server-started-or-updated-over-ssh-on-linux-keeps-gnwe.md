---
type: patch
---

A headless server started or updated over ssh on Linux keeps running after you log out. Where agents have no memory limit because lingering is off, or a logout would stop the server, start and update say so in one line with the command that changes it, and `agentmux status` says it of a server that would stop. A server that an update from an earlier version started still stops at that logout: `agentmux restart` from the terminal keeps it running.
