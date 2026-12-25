---
type: patch
---

fix(spend): a container DeepSeek Harness agent's day is read log by log, only what changed, so it no longer stops being counted past 64 MB; every pane and container of an agent is counted, and the spend chip says "at least" when some of a day could not be
