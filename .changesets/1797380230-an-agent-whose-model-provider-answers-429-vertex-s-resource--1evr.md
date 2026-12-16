---
type: patch
---

An agent whose model provider answers 429 (Vertex's Resource exhausted) waits 30, 60 and 120 seconds and sends the turn again, instead of ending it
