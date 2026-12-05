#!/bin/sh
# Runs INSIDE the container. Records tmux control-mode sessions into /out.
# Client stdin is fed by a paced command list so the server answers in between.
set -u
OUT=/out
mkdir -p "$OUT"
tmux -V > "$OUT/tmux-version.txt"
export TERM=xterm-256color LANG=C.UTF-8

# feed: print each argument as one control-mode command line, pausing between them.
feed() {
  for c in "$@"; do
    printf '%s\n' "$c"
    sleep 0.4
  done
  sleep 0.6
}

# ---- 1: basics, -C over plain pipes (no DCS wrapper) ----
(
  feed \
    'list-windows' \
    'send-keys -t %0 "echo hello" Enter' \
    'send-keys -t %0 "printf \"caf\\303\\251 \\001 \\\\ end\\n\"" Enter' \
    'new-window' \
    'rename-window -t @1 renamed' \
    'split-window -h -t @1' \
    'resize-pane -t %1 -x 20' \
    'refresh-client -C 100x30' \
    'capture-pane -p -t %0' \
    'list-panes -a' \
    'display-message -p "#{session_name}:#{window_id}"' \
    'no-such-command' \
    'select-window -t @0' \
    'kill-window -t @1' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/basic-C.raw" 2>"$OUT/basic-C.err"
tmux kill-server 2>/dev/null

# ---- 2: output stress: long line, binary bytes, a lot of lines ----
(
  feed \
    'send-keys -t %0 "head -c 30000 /dev/zero | tr \"\\0\" x; echo" Enter' \
    'send-keys -t %0 "printf \"\\000\\001\\037\\177\\200\\377 \\\\ ~\\n\"" Enter' \
    'send-keys -t %0 "seq 1 60" Enter' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/output-C.raw" 2>"$OUT/output-C.err"
tmux kill-server 2>/dev/null

# ---- 3: copy mode, window/session notifications, zoom, pause mode ----
(
  feed \
    'copy-mode -t %0' \
    'send-keys -t %0 -X cancel' \
    'new-session -d -s other' \
    'switch-client -t other' \
    'switch-client -t fx' \
    'rename-session -t fx fx2' \
    'new-window -t fx2' \
    'move-window -t fx2:2 -d' \
    'swap-pane -s %0 -t %0' \
    'resize-pane -Z -t %0' \
    'resize-pane -Z -t %0' \
    'set-option -g @probe 1' \
    'set-buffer hello' \
    'refresh-client -f pause-after=1' \
    'send-keys -t %0 "seq 1 3000" Enter' \
    'refresh-client -A %0:continue' \
    'kill-session -t other' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/notifications-C.raw" 2>"$OUT/notifications-C.err"
tmux kill-server 2>/dev/null

# ---- 4: -CC on a pty: DCS prefix and ST suffix; client killed by the server exit ----
(
  feed \
    'list-windows' \
    'send-keys -t %0 "echo cc" Enter' \
    'detach-client'
) | script -qfc 'tmux -CC new-session -s fx -x 80 -y 24' "$OUT/basic-CC.raw" >/dev/null 2>&1
tmux kill-server 2>/dev/null

# ---- 5: server exit paths ----
( feed 'kill-server' ) | tmux -C new-session -s fx > "$OUT/exit-kill-server.raw" 2>&1
( sleep 0.5; printf 'kill-session\n'; sleep 0.5 ) | tmux -C new-session -s fx > "$OUT/exit-kill-session.raw" 2>&1
tmux kill-server 2>/dev/null

ls -l "$OUT"
