---
type: patch
---

The Windows firewall helper no longer crashes at its end when a change needed administrator permission: it released its firewall objects after COM was shut down, so a remove (or first set-up) died with an access violation after changing the rules
