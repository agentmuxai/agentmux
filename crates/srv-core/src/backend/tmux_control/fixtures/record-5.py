#!/usr/bin/env python3
"""Record tmux control-mode (-CC) sessions as raw bytes: what tmux writes to the client, nothing else.

usage: record-5.py <tmux binary> <out dir> <label>      (e.g. ... /path/to/tmux fixtures v3.5a)

The sibling of record-1.sh .. record-4.sh for a tmux that is not in the container (here a 3.5a unpacked
from its Debian package): each scenario starts a fresh server on its own socket, runs `tmux -CC` on a pty,
sends command lines, and saves the bytes tmux wrote (`<label>-<name>-CC.raw`) and the lines that were sent
(`<label>-<name>.in`). The pty adds a carriage return before each newline, as a terminal does; the parser
accepts both. Times and ids in the output are the recording's own. `v3_5a_tests.rs` reads the result.
"""
import fcntl, os, pty, select, shutil, signal, struct, subprocess, sys, tempfile, termios, time

tmux, outdir, label = sys.argv[1], sys.argv[2], sys.argv[3]
os.makedirs(outdir, exist_ok=True)


def run(name, steps, size=(24, 80)):
    sock = tempfile.mkdtemp(prefix="pt-")
    env = dict(os.environ, TERM="xterm-256color", LANG="C.UTF-8", LC_ALL="C.UTF-8", TMUX_TMPDIR=sock, SHELL="/bin/sh")
    env.pop("TMUX", None)
    cfg = os.path.join(sock, "tmux.conf")
    open(cfg, "w").write("set -g default-shell /bin/sh\nset -g status off\n")
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", size[0], size[1], 0, 0))
    args = [tmux, "-f", cfg, "-CC", "new-session", "-s", "rec", "-x", str(size[1]), "-y", str(size[0])]
    p = subprocess.Popen(args, stdin=slave, stdout=slave, stderr=slave, env=env, preexec_fn=os.setsid, close_fds=True)
    os.close(slave)
    got, sent = b"", b""

    def drain(t):
        nonlocal got
        end = time.time() + t
        while time.time() < end:
            r, _, _ = select.select([master], [], [], 0.05)
            if r:
                try:
                    d = os.read(master, 65536)
                except OSError:
                    return
                if not d:
                    return
                got += d

    drain(1.0)
    for step in steps:
        if isinstance(step, (int, float)):
            drain(step)
            continue
        if isinstance(step, tuple):  # ("hold", seconds): do not read, so tmux's output to us ages
            time.sleep(step[1])
            continue
        data = step if isinstance(step, bytes) else (step + "\n").encode()
        sent += data
        os.write(master, data)
        drain(0.4)
    drain(0.8)
    try:
        p.wait(timeout=3)
    except subprocess.TimeoutExpired:
        os.killpg(os.getpgid(p.pid), signal.SIGTERM)
        p.wait(timeout=3)
    drain(0.3)
    open(os.path.join(outdir, f"{label}-{name}-CC.raw"), "wb").write(got)
    open(os.path.join(outdir, f"{label}-{name}.in"), "wb").write(sent)
    subprocess.run([tmux, "-f", cfg, "kill-server"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    shutil.rmtree(sock, ignore_errors=True)
    print(f"{label}-{name}: {len(got)} bytes out, {len(sent)} sent")


run("attach-detach", ["detach-client"])

run("windows", [
    "new-window -n second",
    "rename-window renamed",
    "list-windows",
    "list-windows -F '#{window_id} #{window_index} #{window_name} #{window_layout}'",
    "select-window -t :0",
    "kill-window -t :1",
    "list-windows",
    "detach-client",
])

run("panes", [
    "split-window -h",
    "split-window -v",
    "list-panes -F '#{pane_id} #{pane_width}x#{pane_height}'",
    "resize-pane -t %1 -x 20",
    "refresh-client -C 100x30",
    "refresh-client -C 120,40",
    "list-windows -F '#{window_layout}'",
    "kill-pane -t %2",
    "detach-client",
])

run("output", [
    "send-keys -t %0 -l \"printf 'plain\\n'\"",
    "send-keys -t %0 Enter",
    "send-keys -t %0 -l \"printf '\\033[31mred\\033[0m back\\\\\\\\slash\\n'\"",
    "send-keys -t %0 Enter",
    "send-keys -t %0 -l \"printf 'caf\\303\\251 \\342\\202\\254 \\360\\237\\230\\200\\n'\"",
    "send-keys -t %0 Enter",
    "send-keys -t %0 -l \"printf '\\001\\002\\177 ctrl\\n'\"",
    "send-keys -t %0 Enter",
    1.0,
    "capture-pane -p -t %0",
    "capture-pane -p -e -t %0",
    "send-keys -t %0 -l \"head -c 3000 /dev/zero | tr '\\\\0' 'x'; echo\"",
    "send-keys -t %0 Enter",
    1.0,
    "detach-client",
])

run("errors", [
    "no-such-command",
    "select-window -t :9",
    "send-keys -t %9 x",
    "",
    "list-windows -F '#{window_id}'",
    "detach-client",
])

run("sessions", [
    "copy-mode -t %0",
    "send-keys -t %0 -X cancel",
    "new-session -d -s other",
    "rename-session -t rec renamed",
    "switch-client -t other",
    "list-sessions -F '#{session_id} #{session_name}'",
    "switch-client -t renamed",
    "kill-session -t other",
    "detach-client",
])

run("exit", ["send-keys -t %0 -l exit", "send-keys -t %0 Enter", 1.5])
run("kill-server", ["kill-server", 1.0])

run("size-small", ["list-windows -F '#{window_layout}'", "split-window -h", "detach-client"], size=(10, 30))
run("size-wide", ["list-windows -F '#{window_layout}'", "split-window -v", "detach-client"], size=(50, 200))

# keys: hex mode, a quote inside a literal, a newline sent as a hex byte
run("keys", [
    "send-keys -t %0 -H 65 63 68 6f 20 68 69 0a",
    "send-keys -t %0 -l 'echo it'\\''s a test'",
    "send-keys -t %0 Enter",
    1.0,
    "capture-pane -p -J -t %0 -S -5",
    "detach-client",
])

# flow control: pause-after, output nobody reads for longer than the limit (tmux pauses the pane), continue
run("flow", [
    "refresh-client -f pause-after=1",
    "send-keys -t %0 -l 'i=0; while [ $i -lt 1500 ]; do echo line $i; i=$((i+1)); done'",
    "send-keys -t %0 Enter",
    ("hold", 3.0),
    1.0,
    "refresh-client -A '%0:continue'",
    1.0,
    "refresh-client -A '%0:pause'",
    "refresh-client -A '%0:continue'",
    "refresh-client -f pause-after=0",
    "detach-client",
])

# subscriptions, messages, buffers
run("subscribe", [
    "refresh-client -B 'title:%0:#{pane_title}'",
    "select-pane -t %0 -T hello",
    "refresh-client -B 'names:@*:#{window_name}'",
    "rename-window -t @0 other",
    "refresh-client -B title",
    "display-message hello-message",
    "display-message -p '#{pane_id}'",
    "set-buffer -b b1 data",
    "delete-buffer -b b1",
    "detach-client",
])
