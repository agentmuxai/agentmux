#!/bin/sh
# Runs INSIDE a container with tmux (see record-1.sh). Records pause-subscribe-C.raw,
# two-clients-C.raw and config-error-C.raw: pause and subscriptions (each argument quoted, `%`
# and `#` are special to tmux's own parser), a second client attaching and detaching, and a
# configuration file with a bad line.
set -u
OUT=${OUT:-/out}
export TERM=xterm-256color LANG=C.UTF-8
feed() { for c in "$@"; do printf '%s\n' "$c"; sleep 0.4; done; sleep 0.6; }

(
  feed \
    'refresh-client -B "sub1:%0:#{pane_width}"' \
    'refresh-client -B "sub2:@0:#{window_name}"' \
    'refresh-client -f pause-after=1' \
    'send-keys -t %0 "seq 1 3000" Enter' \
    'refresh-client -A "%0:pause"' \
    'refresh-client -A "%0:continue"' \
    'display-message "hello from tmux"' \
    'set-buffer -b b1 data' \
    'delete-buffer -b b1' \
    'refresh-client -B sub1' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/pause-subscribe-C.raw" 2>&1
tmux kill-server 2>/dev/null

tmux new-session -d -s fx -x 80 -y 24 'sleep 60'
(
  sleep 0.5
  printf 'list-clients\n'; sleep 3
  printf 'detach-client\n'; sleep 0.5
) | tmux -C attach -t fx > "$OUT/two-clients-C.raw" 2>&1 &
sleep 1.5
tmux new-session -d -s second 'sleep 60'
( sleep 0.5; printf 'detach-client\n'; sleep 0.3 ) | tmux -C attach -t second > /dev/null 2>&1
tmux kill-session -t second
wait
tmux kill-server 2>/dev/null

printf 'bogus-command\nset -g @x 1\n' > /tmp/bad.conf
( sleep 1; printf 'detach-client\n'; sleep 0.5 ) | tmux -C -f /tmp/bad.conf new-session -s fx > "$OUT/config-error-C.raw" 2>&1
tmux kill-server 2>/dev/null
