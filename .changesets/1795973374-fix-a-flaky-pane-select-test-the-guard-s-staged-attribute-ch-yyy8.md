---
type: patch
---

Fix a flaky pane-select test: the guard's staged attribute changes depend on a 6 ms time budget, so the test now holds the clock
