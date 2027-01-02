// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The eyes and hands of the terminal comparison: pictures of the product's window as they change, and typing into it.
// Windows and macOS have a small helper program that streams frames (eyes.ps1, eyes.swift, compiled once). On Linux this file
// drives Hyprland's own tools (hyprctl, grim) and ydotool, because the apps draw native Wayland windows there.

import { execFile, execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Splits a helper's output into its messages: JSON lines, and after a changed frame its `w*h` bytes. */
export function messageReader(onMessage) {
    let buf = Buffer.alloc(0);
    let head = null;
    return (chunk) => {
        buf = buf.length ? Buffer.concat([buf, chunk]) : chunk;
        for (;;) {
            if (head) {
                const need = head.w * head.h;
                if (buf.length < need) return;
                onMessage({ ...head, px: new Uint8Array(buf.subarray(0, need)) });
                buf = buf.subarray(need);
                head = null;
                continue;
            }
            const i = buf.indexOf(10);
            if (i < 0) return;
            const line = buf.subarray(0, i).toString("utf8").trim();
            buf = buf.subarray(i + 1);
            if (!line.startsWith("{")) continue;
            const m = JSON.parse(line);
            if (m.event === "frame" && !m.same) head = m;
            else onMessage(m);
        }
    };
}

function macHelper() {
    const source = join(here, "eyes.swift");
    const dir = join(tmpdir(), `terminal-eyes-${createHash("sha1").update(readFileSync(source)).digest("hex").slice(0, 10)}`);
    const out = join(dir, "eyes");
    if (!existsSync(out)) {
        mkdirSync(dir, { recursive: true });
        execFileSync("xcrun", ["swiftc", "-O", "-o", out, source], { stdio: "inherit" });
    }
    return out;
}

/** The helper program of Windows or macOS behind the interface `Watch` uses. */
function helperBackend(os, onMessage) {
    const [file, args] = os === "windows" ? ["powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", join(here, "eyes.ps1")]] : [macHelper(), []];
    const child = spawn(file, args, { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    let err = "";
    child.stderr.on("data", (d) => (err += d));
    child.stdin.on("error", () => {});
    child.stdout.on("data", messageReader(onMessage));
    child.on("close", () => onMessage({ event: "exit", t: Date.now(), error: err.trim().slice(0, 800) }));
    return { send: (line) => child.stdin.write(`${line}\n`), stop: () => (child.stdin.end("bye\n"), setTimeout(() => child.kill(), 500).unref()) };
}

/** Hyprland: the window from `hyprctl clients`, its picture from `grim` (half size), typing with `ydotool`. */
function hyprlandBackend(onMessage) {
    const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { encoding: "buffer", maxBuffer: 1 << 28 }, (e, out) => (e ? reject(e) : resolve(out))));
    let pids = new Set();
    let cur = null;
    let quiet = false;
    let pace = 0;
    let stopped = false;
    const dispatch = (lua) => run("hyprctl", ["dispatch", lua]); // Hyprland 0.55+ takes Lua
    const loop = async () => {
        onMessage({ event: "ready", t: Date.now() });
        let last = null;
        let lastSent = 0;
        while (!stopped) {
            if (quiet || pids.size === 0) { await sleep(20); continue; }
            if (pace) await sleep(pace);
            const seen = Date.now();
            try {
                const list = JSON.parse((await run("hyprctl", ["clients", "-j"])).toString("utf8")).filter((c) => pids.has(c.pid) && c.mapped && !c.hidden && c.size[0] > 32 && c.size[1] > 32);
                const c = list.sort((a, b) => a.focusHistoryID - b.focusHistoryID)[0];
                if (!c) { if (cur) onMessage({ event: "gone", t: seen }); cur = null; last = null; await sleep(3); continue; }
                cur = c;
                const ppm = await run("grim", ["-g", `${c.at[0]},${c.at[1]} ${c.size[0]}x${c.size[1]}`, "-s", "0.5", "-t", "ppm", "-"]);
                const t = Date.now();
                const m = /^P6\s+(\d+)\s+(\d+)\s+255\s/.exec(ppm.subarray(0, 40).toString("latin1"));
                const w = +m[1], h = +m[2];
                const px = new Uint8Array(w * h);
                for (let i = 0, p = m[0].length; i < px.length; i++, p += 3) px[i] = (ppm[p] * 77 + ppm[p + 1] * 150 + ppm[p + 2] * 29) >> 8;
                const same = last && last.w === w && last.h === h && last.win === c.address && Buffer.compare(last.px, px) === 0;
                if (!same || t - lastSent >= 250) {
                    onMessage({ event: "frame", t, seen, win: c.address, w, h, same: Boolean(same), ...(same ? {} : { px }) });
                    lastSent = t;
                }
                last = { w, h, win: c.address, px };
            } catch (e) {
                onMessage({ event: "trouble", t: seen, error: String(e.message).slice(0, 200) });
                await sleep(20);
            }
        }
    };
    loop();
    // wtype makes up its own key codes, and apps that read the key code get the wrong keys: ydotool sends a real keyboard's.
    const CODE = { ctrl: 29, shift: 42, alt: 56, cmd: 125, c: 46, d: 32 };
    const chord = (codes) => run("ydotool", ["key", ...codes.map((c) => `${c}:1`), ...[...codes].reverse().map((c) => `${c}:0`)]);
    const focus = () => cur && dispatch(`hl.dsp.focus({ window = "address:${cur.address}" })`);
    const send = async (line) => {
        const [c, ...rest] = line.split(" ");
        const a = rest.join(" ");
        const t = Date.now();
        if (c === "pids") pids = new Set(a.split(",").map(Number));
        else if (c === "key") { await run("ydotool", ["type", "-d", "4", "-H", "4", "--", a]); onMessage({ event: "typed", t }); }
        else if (c === "esc") await chord([1]);
        else if (c === "combo") {
            const k = a.split("+");
            await chord(k.map((n) => CODE[n]));
            onMessage({ event: "combo", t });
        }
        else if (c === "enter") { await chord([28]); onMessage({ event: "entered", t }); }
        else if (c === "front") {
            const win = cur?.address;
            await focus();
            // ydotool types into whatever has the focus, so a window that exists is not enough.
            const active = JSON.parse((await run("hyprctl", ["activewindow", "-j"])).toString("utf8")).address;
            onMessage({ event: "front", t: Date.now(), ok: Boolean(win) && active === win });
        }
        else if (c === "quiet") quiet = a === "1";
        else if (c === "pace") pace = Number(a);
        else if (c === "size" && cur) {
            const [w, h] = rest;
            const id = `address:${cur.address}`;
            await dispatch(`hl.dsp.window.float({ action = "on", window = "${id}" })`);
            await dispatch(`hl.dsp.window.resize({ x = ${Number(w)}, y = ${Number(h)}, relative = false, window = "${id}" })`);
            await dispatch(`hl.dsp.window.move({ x = 20, y = 20, relative = false, window = "${id}" })`);
            await sleep(100);
            const now = JSON.parse((await run("hyprctl", ["clients", "-j"])).toString("utf8")).find((x) => x.address === cur.address);
            onMessage({ event: "sized", t: Date.now(), size: now?.size ?? null });
        }
    };
    // one command after the other: a key must not overtake the focus before it
    let queue = Promise.resolve();
    return { send: (line) => (queue = queue.then(() => send(line)).catch((e) => onMessage({ event: "trouble", t: Date.now(), error: String(e.message).slice(0, 200) }))), stop: () => (stopped = true) };
}

/** Watches one product start: `frames` holds every changed picture since the last `clear()`, `events` the last message of each kind. */
export class Watch {
    constructor(os) {
        this.frames = [];
        this.events = {};
        this.last = null;
        this.pictures = 0;
        this.waiters = new Set();
        this.back = (os === "linux" ? hyprlandBackend : (cb) => helperBackend(os, cb))((m) => this.#take(m));
    }
    #take(m) {
        this.events[m.event] = m;
        if (m.event === "frame") {
            this.pictures++;
            if (!m.same) {
                this.last = m;
                this.frames.push(m);
            }
        }
        for (const w of [...this.waiters]) w(m);
    }
    /** Resolves with the first truthy answer of `test(message)`, asked at every message, or null after `ms`. */
    until(test, ms) {
        return new Promise((resolve) => {
            const done = (v) => (this.waiters.delete(w), clearTimeout(timer), resolve(v));
            const w = (m) => {
                const v = test(m);
                if (v) done(v);
                else if (m.event === "exit") done(null);
            };
            const timer = setTimeout(() => done(null), ms);
            this.waiters.add(w);
            const now = test({ event: "none" });
            if (now) done(now);
        });
    }
    async ready() {
        await this.until(() => this.events.ready || this.events.exit, 120000);
        if (!this.events.ready || this.events.ready.error) throw new Error(`the window watcher did not start: ${this.events.ready?.error ?? this.events.exit?.error ?? "no answer"}`);
        return this.events.ready;
    }
    send(line) {
        this.back.send(line);
    }
    /** Sends a command and waits for the message that answers it. */
    async ask(line, event, ms = 5000) {
        delete this.events[event];
        this.send(line);
        return this.until(() => this.events[event], ms);
    }
    clear() {
        this.frames = this.last ? [this.last] : [];
    }
    stop() {
        this.back.stop();
    }
}
