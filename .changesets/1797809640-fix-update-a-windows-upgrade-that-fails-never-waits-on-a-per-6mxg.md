---
type: patch
---

fix(update): a Windows upgrade that fails never waits on a person: the hand-off script shows no message box, starts the version you had, and leaves a record that the update chip and version panel show as a notice with Try again and Dismiss. An upgrade from an older version still runs its own script, so the first upgrade from this version is the first that shows no message box.
