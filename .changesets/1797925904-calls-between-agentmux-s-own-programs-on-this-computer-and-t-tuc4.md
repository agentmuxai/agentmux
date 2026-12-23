---
type: patch
---

Calls between AgentMux's own programs on this computer, and to a dev server or model server on it, are always made directly: a proxy set in the environment (HTTP_PROXY, ALL_PROXY) is used only for other machines
