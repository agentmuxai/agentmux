#!/bin/sh
# Runs INSIDE a container with tmux (see record-1.sh). Records lookalike-body-C.raw: a pane's text
# that looks like protocol lines (%output, %end, %exit) comes back inside a command's reply,
# where every line is body.
set -u
OUT=${OUT:-/out}
export TERM=xterm-256color LANG=C.UTF-8
feed() { for c in "$@"; do printf '%s\n' "$c"; sleep 0.4; done; sleep 0.6; }

(
  feed \
    'send-keys -t %0 "echo %output-fake; echo %end-fake 1 2 3; echo %exit" Enter' \
    'capture-pane -p -t %0' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/lookalike-body-C.raw" 2>&1
tmux kill-server 2>/dev/null
