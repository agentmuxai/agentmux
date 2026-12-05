---
type: patch
---

fix(terminal): a pane started with no locale gets a UTF-8 character set (LC_CTYPE), so tmux in it draws non-ASCII text instead of underscores
