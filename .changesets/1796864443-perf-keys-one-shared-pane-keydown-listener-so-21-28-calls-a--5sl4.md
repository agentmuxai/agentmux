---
type: patch
---

One shared keydown listener for the panes: a key is looked up once instead of once per pane, so the 21 to 28 listener calls a key becomes two (#49721).
