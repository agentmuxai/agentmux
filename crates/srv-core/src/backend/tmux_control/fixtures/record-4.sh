#!/bin/sh
# Runs INSIDE a container with tmux (see the other record-*.sh). Sends, one by one, the exact
# lines the command builders of commands.rs make (commands_tests.rs asserts the same strings),
# and records the answers: every one must end in %end, none in %error.
set -u
OUT=${OUT:-/out}
export TERM=xterm-256color LANG=C.UTF-8
feed() { for c in "$@"; do printf '%s\n' "$c"; sleep 0.4; done; sleep 0.6; }

(
  feed \
    'send-keys -t %0 -l -- "echo \"hi\" \$HOME\012"' \
    'send-keys -t %0 -H 65 63 68 6f 20 68 65 78 0d' \
    'send-keys -t %0 -- "C-l" "Enter"' \
    'new-window -n "a##b" -c "/tmp"' \
    'split-window -t %1 -h -c "/tmp"' \
    'resize-pane -t %1 -x 30 -y 10' \
    'resize-pane -t %1 -Z' \
    'resize-pane -t %1 -Z' \
    'refresh-client -C 100x30' \
    'refresh-client -C @0:90x20' \
    'refresh-client -f pause-after=1' \
    'refresh-client -A "%0:pause"' \
    'refresh-client -A "%0:continue"' \
    'refresh-client -B "sub1:%0:#{pane_width}"' \
    'refresh-client -B "sub2::#{session_name}"' \
    'refresh-client -B "sub3:@*:#{window_name}"' \
    'refresh-client -B "sub1"' \
    'list-windows -a -F "#{window_id} #{window_name}"' \
    'list-panes -a -F "#{pane_id} #{pane_width}x#{pane_height}"' \
    'list-sessions -F "#{session_id} #{session_name}"' \
    'capture-pane -p -t %0 -e -J -S -50 -E -1' \
    'display-message -p -t %0 -- "#{pane_id} #{pane_width}"' \
    'select-pane -t %0' \
    'select-window -t @0' \
    'rename-window -t @1 -- "x ##y \"q\" \$z"' \
    'kill-pane -t %2' \
    'kill-window -t @1' \
    'switch-client -t $0' \
    'send-keys -t %0 -l -- "-t%9 -la --help"' \
    'send-keys -t %0 -- "-t%9"' \
    'capture-pane -p -t %0' \
    'rename-window -t @0 -- "-x"' \
    'display-message -p -t %0 -- "-la"' \
    'new-window -n "-x" -c "/tmp"' \
    'list-windows -F "-x #{window_id} #{window_name}"' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/builders-C.raw" 2>&1
tmux kill-server 2>/dev/null
grep -a -c '^%error' "$OUT/builders-C.raw" || true

# Why the builders put `--` before free text: tmux reads the arguments after its own quote
# handling, so a quoted word that starts with `-` is still a flag. Without `--` the first line
# aims the keys at another pane (an error here, no such pane), the others fail on unknown flags.
(
  feed \
    'send-keys -t %0 -l "-t%9"' \
    'send-keys -t %0 -l "-la"' \
    'rename-window -t @0 "-x"' \
    'send-keys -t %0 -l -- "-t%9"' \
    'detach-client'
) | tmux -C new-session -s fx -x 80 -y 24 > "$OUT/leading-dash-C.raw" 2>&1
tmux kill-server 2>/dev/null
