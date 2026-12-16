---
type: patch
---

A shared Vault's sync key is kept sealed under the Vault key and never in the clear in the database file; a machine that has not read its Vault key yet tells a peer to ask again later.
