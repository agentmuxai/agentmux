---
type: patch
---

A headless srv with no registered host and no sign-in no longer admits the instance key on the app's own socket and service route. A reverse proxy that only forwards srv's key is now refused there: start srv with --external-host-key-file (a registered host) or --frontend-dir (srv's own browser sign-in) instead
