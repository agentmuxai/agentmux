---
type: patch
---

A container agent cannot gain privileges inside its container; its container is made anew once at its next start: its workspace, sessions and caches stay, and a container AgentMux replaces on its own is kept, stopped, so that other files can be copied out of it
