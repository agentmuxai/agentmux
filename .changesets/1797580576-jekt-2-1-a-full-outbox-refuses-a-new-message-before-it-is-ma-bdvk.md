---
type: patch
---

Jekt 2.1: a full outbox refuses a new message before it is made, a message that waited for its turn is not delivered past its expiry, and a message keeps its sequence number across interleaved sends
