---
type: patch
---

Closing a tmux pane no longer hangs on macOS when its output is still unread: the pane's pty is released before waiting for the tmux client to exit.
