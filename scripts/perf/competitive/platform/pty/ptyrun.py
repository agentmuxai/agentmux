#!/usr/bin/env python3
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Runs a command-line product inside a pseudo-terminal, the way a person's terminal does, and reports what it does as one JSON
# line per event on standard output, each with the system clock in epoch milliseconds:
#
#   {"event": "started", "t": ms, "pid": <the command's pid>}      right after the command was forked
#   {"event": "output",  "t": ms, "data": "<text>"}                  what the command wrote to its terminal, as it arrived
#   {"event": "exit",    "t": ms, "code": n}                         the command ended (a negative number: ended by that signal)
#
# Standard input takes one JSON object per line: {"write": "text"} types that text into the terminal (a person's keystrokes, so
# "\r" is Enter), {"resize": [rows, cols]} changes its size, {"quit": true} ends the command with a hangup.
# The command, its working folder and its environment are given on the command line: ptyrun.py --cwd D --rows 40 --cols 120 -- cmd args...
# The environment is the one this program was started with. macOS and Linux only (Windows has no pty module).
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
import argparse
import codecs
import fcntl
import json
import os
import pty
import select
import signal
import struct
import sys
import termios
import time


def now_ms():
    return int(time.time() * 1000)


def say(event, **extra):
    o = {"event": event, "t": now_ms()}
    o.update(extra)
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()


def set_size(fd, rows, cols):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cwd", default=None)
    p.add_argument("--rows", type=int, default=40)
    p.add_argument("--cols", type=int, default=120)
    p.add_argument("command", nargs=argparse.REMAINDER)
    args = p.parse_args()
    cmd = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not cmd:
        sys.stderr.write("no command\n")
        sys.exit(2)
    env = dict(os.environ)
    env.setdefault("TERM", "xterm-256color")
    env["LINES"], env["COLUMNS"] = str(args.rows), str(args.cols)
    child, fd = pty.fork()
    if child == 0:
        try:
            if args.cwd:
                os.chdir(args.cwd)
            os.execvpe(cmd[0], cmd, env)
        except Exception as e:  # the command could not be started
            sys.stderr.write("cannot start %s: %s\n" % (cmd[0], e))
            os._exit(127)
    set_size(fd, args.rows, args.cols)
    say("started", pid=child)
    decoder = codecs.getincrementaldecoder("utf-8")(errors="replace")
    stdin_buf = b""
    stdin_open = True
    code = None
    while True:
        watch = [fd] + ([sys.stdin.fileno()] if stdin_open else [])
        try:
            ready, _, _ = select.select(watch, [], [], 0.1)
        except InterruptedError:
            continue
        if fd in ready:
            try:
                data = os.read(fd, 65536)
            except OSError:
                data = b""
            if not data:
                break
            text = decoder.decode(data)
            if text:
                say("output", data=text)
        if stdin_open and sys.stdin.fileno() in ready:
            chunk = os.read(sys.stdin.fileno(), 65536)
            if not chunk:
                stdin_open = False
            stdin_buf += chunk
            while b"\n" in stdin_buf:
                line, stdin_buf = stdin_buf.split(b"\n", 1)
                try:
                    msg = json.loads(line)
                except ValueError:
                    continue
                if "write" in msg:
                    os.write(fd, msg["write"].encode("utf-8"))
                elif "resize" in msg:
                    set_size(fd, int(msg["resize"][0]), int(msg["resize"][1]))
                elif msg.get("quit"):
                    try:
                        os.kill(child, signal.SIGHUP)
                    except OSError:
                        pass
        # the command ended and its output is read to the end
        done, status = os.waitpid(child, os.WNOHANG)
        if done:
            code = os.waitstatus_to_exitcode(status)
            # read what is left
            while True:
                r, _, _ = select.select([fd], [], [], 0.05)
                if not r:
                    break
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    break
                if not data:
                    break
                text = decoder.decode(data)
                if text:
                    say("output", data=text)
            break
    if code is None:
        try:
            _, status = os.waitpid(child, 0)
            code = os.waitstatus_to_exitcode(status)
        except ChildProcessError:
            code = 0
    say("exit", code=code)


if __name__ == "__main__":
    main()
