---
type: patch
---

fix(secrets): the file store's writes and sealing pass take an OS lock on the secrets folder, so two srv processes sharing it cannot overwrite each other
