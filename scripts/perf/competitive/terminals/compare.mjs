// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Terminal apps side by side on one computer: size, start, memory, idle processor use and printing, the products taking turns.
// It needs no person after the welcome screens and writes every run as it ends, so it can run detached and be continued.
//
//   node compare.mjs first --out <folder> --host <name> [--agentmux P] [--wave P] [--warp P]     sizes and the one first start of each
//   (pass Warp's welcome once by hand, without an account; Wave's is answered by the script)
//   node compare.mjs all   (same options) [--warm 10] [--print 5] [--memory 3] [--idle-seconds 300] [--size 1400x860] [--rows like]
//   node compare.mjs tables --out <folder>
//
// P is the installed folder (Windows), the .app (macOS) or the AppImage (Linux). A run that is already in <folder>/runs is not made again, unless it failed.

import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, loadavg, tmpdir, totalmem } from "node:os";
import { dirname, join, resolve } from "node:path";
import { median, summarize } from "../core/stats.mjs";
import { settleSteady } from "../core/memory.mjs";
import { baselineOf, members } from "../core/tree.mjs";
import { createDriver } from "../platform/index.mjs";
import { Watch } from "./eyes.mjs";
import { brightShare, changeAt, firstEcho, firstTyped, mainContent, png } from "./marks.mjs";
import { productsOn } from "./products.mjs";

const OS = { win32: "windows", darwin: "macos", linux: "linux" }[process.platform];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const SHELLS = /^(powershell|pwsh|bash|zsh|fish|sh|nu)(\.exe)?$/i;

const opts = { warm: "10", print: "5", memory: "3", "idle-seconds": "300", size: "1400x860", host: "host" };
for (let i = 3; i < process.argv.length; i += 2) opts[process.argv[i].replace(/^--/, "")] = process.argv[i + 1];
if (!opts.out) throw new Error("--out is required");
// Typed into other shells and matched against process paths: whole, and with no separator at the end.
for (const k of ["out", "agentmux", "wave", "warp"]) if (opts[k]) opts[k] = resolve(opts[k]);
const RUNS = join(opts.out, "runs");
const PICS = join(opts.out, "pictures");
for (const d of [RUNS, PICS]) mkdirSync(d, { recursive: true });
const log = (s) => {
    const line = `${new Date().toISOString().slice(11, 19)} ${s}`;
    console.log(line);
    appendFileSync(join(opts.out, "log.txt"), `${line}\n`);
};

const system = await createDriver(OS);
const driver = Object.create(system);
/** Reading the process list fails now and then on a busy computer: asked again, so that one failure does not end a night's run. */
driver.processSnapshot = async (o) => {
    for (let i = 1; ; i++) {
        try { return await system.processSnapshot(o); } catch (e) { if (i === 4) throw e; await sleep(1000); }
    }
};
const products = productsOn(OS, opts, opts.out);

/** Bytes and files under a path; a link is not followed. */
function du(path) {
    let bytes = 0, files = 0;
    const walk = (p) => {
        let s;
        try { s = lstatSync(p); } catch { return; }
        if (s.isDirectory()) { let names = []; try { names = readdirSync(p); } catch { /* not ours to read */ } for (const n of names) walk(join(p, n)); }
        else { bytes += s.size; files++; }
    };
    walk(path);
    return { bytes, files };
}
const dataSize = (p) => p.data.map(du).reduce((a, b) => ({ bytes: a.bytes + b.bytes, files: a.files + b.files }), { bytes: 0, files: 0 });

/** Processor seconds each process has used so far. */
async function cpuSeconds(pids) {
    if (OS === "linux") return new Map(pids.flatMap((pid) => { try { const f = readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1].split(" "); return [[pid, (Number(f[11]) + Number(f[12])) / 100]]; } catch { return []; } }));
    if (OS === "macos") {
        const text = execFileSync("ps", ["-axo", "pid=,time="], { encoding: "utf8" });
        const all = new Map(text.trim().split("\n").map((l) => { const [pid, t] = l.trim().split(/\s+/); return [Number(pid), t.split(":").reduce((a, b) => a * 60 + Number(b), 0)]; }));
        return new Map(pids.filter((p) => all.has(p)).map((p) => [p, all.get(p)]));
    }
    const text = execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", 'Get-CimInstance Win32_Process | % { "$($_.ProcessId) $($_.KernelModeTime + $_.UserModeTime)" }'], { encoding: "utf8", windowsHide: true });
    const all = new Map(text.trim().split(/\r?\n/).map((l) => { const [pid, t] = l.trim().split(" "); return [Number(pid), Number(t) / 1e7]; }));
    return new Map(pids.filter((p) => all.has(p)).map((p) => [p, all.get(p)]));
}

/** The whole computer's busy share over `seconds`, in percent. */
async function busy(seconds) {
    const read = () => cpus().reduce((a, c) => { const t = Object.values(c.times).reduce((x, y) => x + y, 0); return [a[0] + t, a[1] + c.times.idle]; }, [0, 0]);
    const a = read();
    await sleep(seconds * 1000);
    const b = read();
    return Math.round((1 - (b[1] - a[1]) / (b[0] - a[0])) * 1000) / 10;
}

/** Waits (up to two minutes) until the computer is under `limit` percent busy, and says how busy it was. */
async function quiet(limit = 12) {
    let b = await busy(4);
    for (const end = Date.now() + 120000; b > limit && Date.now() < end; ) b = await busy(4);
    return b;
}

const norm = (x) => String(x ?? "").replace(/\\/g, "/").toLowerCase();
const runningFrom = async (folder) => (await driver.processSnapshot()).filter((m) => norm(m.exe).startsWith(`${norm(folder)}/`));

/** A copy running before the first run may be the one a person works in: `start` would end it as a leftover of our own. */
async function refuseRunning() {
    if (OS === "linux") return;
    for (const p of products) {
        if ((await runningFrom(p.folder)).length) throw new Error(`${p.name} is already running from ${p.folder}: give a copy of its own, or close it`);
    }
}

/** Starts a product, watched from before the start. `port` opens its page for setting the scene, never in a measured start. */
async function start(p, { port = null, picture = true } = {}) {
    for (const d of p.folders ?? p.data) if (p.id !== "warp") mkdirSync(d, { recursive: true });
    // A copy left from before would lend this start its window.
    const old = OS === "linux" ? [] : await runningFrom(p.folder);
    if (old.length) { log(`${p.id}: ${old.length} process(es) left from before were ended`); await driver.terminate(old.map((m) => m.pid)); await sleep(3000); }
    const watch = picture ? new Watch(OS) : null;
    // A helper left watching would take processor time from the runs that follow.
    try { return await launch(p, port, watch); } catch (e) { watch?.stop(); throw e; }
}

async function launch(p, port, watch) {
    if (watch) {
        await watch.ready();
        watch.send(`app ${p.folder}`);
        await sleep(300);
        if (watch.frames.length) throw new Error(`${p.name} already shows a window: close it first`);
    }
    const baseline = baselineOf(await driver.processSnapshot());
    const { pid, startedAt } = await driver.spawn({ exe: p.exe, args: p.args(port), env: { ...p.env, ...(port ? p.portEnv(port) : {}) }, cwd: OS === "windows" ? p.folder : tmpdir() });
    const rule = { roots: [pid], installPath: OS === "linux" ? [] : [p.folder], rootKeys: new Set() };
    const tree = async (o) => {
        const snap = await driver.processSnapshot(o);
        const list = members(snap, rule, startedAt, baseline);
        // an AppImage runs from a mounted folder of its own, and what leaves the tree still runs from there
        for (const m of list) { const at = /^\/tmp\/\.mount_[^/]+/.exec(m.exe ?? "")?.[0]; if (at && !rule.installPath.includes(at)) rule.installPath.push(at); }
        return list;
    };
    const run = { p, watch, rule, baseline, startedAt, tree };
    if (OS === "linux" && watch) {
        run.follow = setInterval(async () => watch.send(`pids ${(await tree()).map((m) => m.pid).join(",")}`), 100);
        run.follow.unref();
    } else await tree();
    return run;
}

/** Quits the product: its window is asked to close, and what is still there is ended. Resolves with how many had to be ended. */
async function stop(run, waitMs = 6000) {
    clearInterval(run.follow);
    const pids = (await run.tree()).map((m) => m.pid);
    if (pids.length) await driver.quit(pids, waitMs);
    const left = (await run.tree()).map((m) => m.pid);
    if (left.length) await driver.terminate(left);
    run.watch?.stop();
    await sleep(1500);
    return left.length;
}

const save = (id, r) => (writeFileSync(join(RUNS, `${id}.json`), JSON.stringify(r, null, 1)), log(`${id}: ${JSON.stringify(r.result)}`));
/** Whether a run is done: a failed one is made again. */
const has = (id) => existsSync(join(RUNS, `${id}.json`)) && !JSON.parse(readFileSync(join(RUNS, `${id}.json`), "utf8")).result.error;
const picture = (id, name, f) => f?.px && writeFileSync(join(PICS, `${id}-${name}.png`), png(f));

/** Waits for the first window of a watched start; resolves with its first frame, or null. */
async function firstWindow(run) {
    const w = run.watch;
    await w.until(() => w.frames.length > 0, 90000);
    return w.frames[0] ?? null;
}

/** The two window times of a start that has settled, in ms after it: the first window of any kind, and the content of the one that stays. */
function windowTimes(run, id) {
    const first = run.watch.frames[0];
    const content = mainContent(run.watch.frames);
    picture(id, "window", first);
    picture(id, "content", content);
    return { windowMs: first ? first.seen - run.startedAt : null, contentMs: content ? content.t - run.startedAt : null, splashMs: run.watch.events.splash ? run.watch.events.splash.t - run.startedAt : null };
}

/** Types x into the window every 100 ms (after 60 of them every 400, so that they stay in one row) until the letters show in a row; the time the first of them was on the screen. */
async function typed(run, id) {
    const w = run.watch;
    let on = true, keys = 0, fronts = 0;
    const typing = (async () => {
        while (on) {
            const f = await w.ask("front", "front", 2000);
            if (f?.ok) { w.send("key x"); keys++; } else fronts++;
            await sleep(keys < 60 ? 100 : 400);
        }
    })();
    const end = Date.now() + 90000;
    let found = null;
    while (!found && Date.now() < end) { await sleep(300); found = firstTyped(w.frames); }
    on = false;
    await typing;
    // What changed when, for whoever has to find out why no letter was found.
    const boxes = w.frames.map((f, i) => ({ t: f.t - run.startedAt, win: f.win, size: `${f.w}x${f.h}`, box: i ? changeAt(w.frames, i) : null }));
    writeFileSync(join(PICS, `${id}-changes.txt`), boxes.map(({ t, win, size, box: b }) => `${t} win ${win} ${size} ${b ? `x ${b.x0}-${b.x1} y ${b.y0}-${b.y1}` : "-"}`).join("\n"));
    if (process.env.BENCH_FRAMES) writeFileSync(join(PICS, `${id}.frames`), Buffer.concat(w.frames.flatMap((f) => [Buffer.from(`${JSON.stringify({ t: f.t, seen: f.seen, win: f.win, over: f.over, w: f.w, h: f.h })}\n`), Buffer.from(f.px)]))); // for tuning the rule
    if (!found) { picture(id, "no-letter", w.last); return { typedMs: null, keys, fronts }; }
    picture(id, "first-letter", found.frame);
    const typedAtPromptMs = found.frame.t - run.startedAt;
    const typedMs = firstEcho(boxes.filter((r) => r.box).map((r) => ({ t: r.t, win: r.win, ...r.box })), Math.max(3, found.cell / 2), typedAtPromptMs);
    return { typedMs, typedAtPromptMs, keys, fronts, letters: found.letters, cellPx: Math.round(found.cell * 10) / 10 };
}

/** The fixed text: 10,000 lines of 100 characters (1 MB), then 90 white lines that say it is all on the screen. */
function textFile() {
    const file = OS === "windows" ? "C:\\bench\\f.txt" : "/tmp/bench-f.txt";
    const line = (i) => `${String(i).padStart(6, "0")} the quick brown fox jumps over the lazy dog while the five boxing wizards jump quickly 0123456789 `.padEnd(99, ".").slice(0, 99);
    const nl = OS === "windows" ? "\r\n" : "\n";
    mkdirSync(dirname(file), { recursive: true });
    if (!existsSync(file)) writeFileSync(file, Array.from({ length: 10000 }, (_, i) => line(i)).join(nl) + nl + `\x1b[107m${" ".repeat(110)}\x1b[0m${nl}`.repeat(90));
    return file;
}

/** Keys go to whatever window is in front: none is sent unless it is ours. */
async function front(w) {
    for (let i = 0; i < 5; i++) {
        if ((await w.ask("front", "front", 2000))?.ok) return;
        await sleep(500);
    }
    throw new Error("the app's window could not be brought to the front");
}

/** One command typed into the terminal and entered; resolves with the time of the Enter key. */
async function command(w, text, pause = 500) {
    await front(w);
    await w.ask(`key ${text}`, "typed", 15000);
    await sleep(pause);
    return (await w.ask("enter", "entered"))?.t;
}

/** Prints the text file once: from the Enter key to the first picture whose window is over a third white. */
async function print(run, id) {
    const w = run.watch;
    const file = textFile();
    const sizeFile = join(opts.out, `size-${id}.txt`);
    const answered = () => existsSync(sizeFile) && readFileSync(sizeFile).length > 4;
    rmSync(sizeFile, { force: true });
    // Warp takes letters before its shell runs, and drops the Enter: the shell is ready once it has answered one command.
    for (let i = 0; i < 15 && !answered(); i++) {
        await front(w);
        await w.ask("combo ctrl+c", "combo"); // drops what stands in the line, the letters typed before first
        await sleep(700);
        await command(w, OS === "windows" ? `"$($Host.UI.RawUI.WindowSize)" > "${sizeFile}"` : `stty size > "${sizeFile}"`);
        for (let k = 0; k < 10 && !answered(); k++) await sleep(300);
    }
    if (!answered()) { picture(id, "no-answer", w.last); return { error: "the shell answered no command" }; }
    await command(w, OS === "windows" ? "cls" : "clear");
    await sleep(2000);
    w.clear();
    w.send("pace 50"); // the watching itself takes processor time from the app
    const before = w.last ? brightShare(w.last) : null;
    const t0 = await command(w, OS === "windows" ? `cmd /c type ${file}` : `cat ${file}`);
    // The text can be on screen before the Enter is acknowledged: look at the frames already held too, each once.
    let next = 0;
    const done = await w.until(() => {
        while (next < w.frames.length) { const f = w.frames[next++]; if (f.px && f.t > t0 && brightShare(f) >= 0.33) return f; }
        return null;
    }, 240000);
    w.send("pace 0");
    picture(id, "printed", done ?? w.last);
    let grid = null;
    try { grid = readFileSync(sizeFile).toString(OS === "windows" ? "utf16le" : "utf8").replace(/[^\d, x]/g, "").trim(); } catch { /* reported as missing */ }
    return { printMs: done ? done.t - t0 : null, whiteBefore: before, grid, ...(done ? {} : { error: "the printed text was not seen" }) };
}

/** Warp on Windows runs many short helper shells beside its terminals, but one OpenConsole.exe per terminal: count those where there are any. */
const shellsIn = (list) => list.filter((m) => /^OpenConsole\.exe$/i.test(m.name)).length || list.filter((m) => SHELLS.test(m.name)).length;

async function warmRun(p, seq) {
    const id = `warm-${String(seq).padStart(2, "0")}-${p.id}`;
    if (has(id)) return;
    const load = await quiet();
    const run = await start(p);
    let result = {};
    try {
        await firstWindow(run);
        const t = await typed(run, id);
        result = { ...windowTimes(run, id), ...t };
        if (t.typedMs == null) result.error = "no typed letter was seen";
        const last = run.watch.last;
        result.windowPx = last ? [last.w * 2, last.h * 2] : null;
        result.pictures = run.watch.pictures;
        result.shells = shellsIn(await run.tree());
    } catch (e) { result.error = String(e.message); }
    result.ended = await stop(run, 3000);
    save(id, { id, kind: "warm", product: p.id, seq, load, result });
}

/** One printing of the text file, in a start of its own: an app may bring the old text back at the next start, so these come last. */
async function printRun(p, seq) {
    const id = `print-${seq}-${p.id}`;
    if (has(id)) return;
    const load = await quiet();
    const run = await start(p);
    let result = {};
    try {
        await firstWindow(run);
        const t = await typed(run, id);
        result = t.typedMs == null ? { error: "no typed letter was seen" } : await print(run, id);
        result.shells = shellsIn(await run.tree());
    } catch (e) { result.error = String(e.message); }
    result.ended = await stop(run, 3000);
    save(id, { id, kind: "print", product: p.id, seq, load, result });
}

/** Whether a Linux process has ended and only waits for its parent to notice: it holds no memory. */
function ended(pid) {
    if (OS !== "linux") return false;
    try { return readFileSync(`/proc/${pid}/stat`, "utf8").split(") ").at(-1)[0] === "Z"; } catch { return true; }
}

/** One memory run in the scene `state`, and with `idle` the processor time over the seconds after it. */
async function memoryRun(p, state, seq, idle) {
    const id = `memory-${state}-${seq}-${p.id}`;
    if (has(id)) return;
    const load = await quiet();
    const run = await start(p);
    let result = {};
    try {
        await firstWindow(run);
        await sleep(15000);
        picture(id, "shown", run.watch.last);
        run.watch.send("quiet 1");
        const at = Date.now();
        const steady = await settleSteady(driver, { rule: run.rule, launchedAt: run.startedAt, baseline: run.baseline, minSeconds: 60, maxSeconds: 300, windowSeconds: 30, tolerance: 0.02, intervalMs: 5000 });
        const main = [], second = [], swap = [], count = [], missed = new Map();
        let list = [];
        for (let i = 0; i < 6; i++) {
            list = await run.tree({ memory: true });
            const sum = (k) => (list.every((m) => typeof m[k] === "number") ? list.reduce((a, m) => a + m[k], 0) : null);
            main.push(list.reduce((a, m) => a + (m.privateBytes ?? 0), 0));
            if (sum("workingSetBytes") != null) second.push(sum("workingSetBytes"));
            if (list.some((m) => typeof m.swapBytes === "number")) swap.push(list.reduce((a, m) => a + (m.swapBytes ?? 0), 0));
            count.push(list.length);
            for (const m of list) if (m.privateBytes == null && !ended(m.pid)) missed.set(`${m.name} (${m.pid})`, (missed.get(`${m.name} (${m.pid})`) ?? 0) + 1);
            await sleep(3000);
        }
        result = { metric: driver.metric, bytes: median(main), workingSetBytes: median(second), swapBytes: median(swap), processes: median(count), shells: shellsIn(list), settledSeconds: steady.seconds, steady: steady.steady, sinceStartSeconds: Math.round((at - run.startedAt) / 1000) + steady.seconds };
        const names = {};
        for (const m of list) { const n = (names[m.name] ??= { count: 0, bytes: 0 }); n.count++; n.bytes += m.privateBytes ?? 0; }
        result.tree = names;
        // A process whose memory the system does not show would count as nothing: the figure is not whole, so the run fails.
        const unread = [...missed].filter(([, times]) => times >= 3).map(([name]) => name);
        if (unread.length) { result.unread = unread; throw new Error(`the memory of ${unread.join(", ")} can not be read, so the sum is too low`); }
        // An app that ended, or lost a terminal, would count as a small figure.
        const terminals = { one: 1, five: 5 }[state];
        if (count.includes(0) || (terminals && result.shells !== terminals)) throw new Error(`the app ended or lost its layout: ${result.processes} processes, ${result.shells} terminals`);
        if (idle) {
            const a = await cpuSeconds((await run.tree()).map((m) => m.pid));
            const t0 = Date.now();
            await sleep(Number(opts["idle-seconds"]) * 1000);
            const b = await cpuSeconds((await run.tree()).map((m) => m.pid));
            if (!b.size) throw new Error("the app ended during the idle measurement");
            const secs = (Date.now() - t0) / 1000;
            let used = 0;
            for (const [pid, t] of b) used += t - (a.get(pid) ?? 0);
            result.idle = { seconds: Math.round(secs), cpuSeconds: Math.round(used * 100) / 100, percentOfOneCore: Math.round((used / secs) * 10000) / 100, endedMeanwhile: [...a.keys()].filter((x) => !b.has(x)).length };
        }
    } catch (e) { result.error = String(e.message); }
    result.ended = await stop(run, 3000);
    save(id, { id, kind: "memory", state, product: p.id, seq, load, result });
}

/** Lays out `n` terminals (0: as it opens by default) in every product and says what a new start then shows. Every time: a command run again must not measure the layout the last one left. */
async function scene(n, name = n === 0 ? "default" : n === 1 ? "one" : "five") {
    for (const p of products) {
        const id = `scene-${name}-${p.id}`;
        const [w, h] = opts.size.split("x").map(Number);
        let run = null, shells = 0;
        try {
            const { blocks } = await p.scene(n, async (o) => (run = await start(p, o)), async (r) => shellsIn(await r.tree()));
            const sized = await run.watch.ask(`size ${w} ${h}`, "sized");
            await sleep(3000);
            picture(id, "laid-out", run.watch.last);
            shells = shellsIn(await run.tree());
            const ended = await stop(run, 8000);
            save(id, { id, kind: "scene", product: p.id, result: { blocks, shells, size: sized?.size ?? null, ended } });
        } catch (e) {
            if (run) await stop(run, 3000);
            throw e;
        }
        // The runs after it would be saved under a terminal count they did not have.
        if (n && shells !== n) throw new Error(`${p.name} shows ${shells} terminals, not ${n}: run the command again`);
    }
}

/** Which computer the folder's runs are from. */
const saveHost = async () => save("host", { id: "host", kind: "host", result: { ...(await driver.hostInfo({ id: opts.host })), totalMemory: totalmem(), node: process.version, loadavg: loadavg() } });

async function first() {
    await saveHost();
    for (const p of products) {
        const id = `first-${p.id}`;
        if (has(id)) continue;
        const installed = du(OS === "linux" ? p.exe : p.folder);
        const load = await quiet();
        const run = await start(p);
        await firstWindow(run);
        await sleep(60000);
        const times = windowTimes(run, id);
        picture(id, "after-60s", run.watch.last);
        const data = dataSize(p);
        const ended = await stop(run, 8000);
        save(id, { id, kind: "first", product: p.id, load, result: { ...times, installed, dataAfter60s: data, ended } });
    }
}

/** One run whose failure is written down and does not stop the ones after it: the same command makes it later. */
const tryRun = async (name, run) => { try { await run(); } catch (e) { log(`${name} FAILED: ${String(e.message).slice(0, 300)}`); } };

async function all() {
    const N = Number(opts.memory);
    await saveHost();
    await scene(0);
    // `--rows like` leaves out what does not compare like with like: the apps do not open with the same scene.
    for (let i = 1; opts.rows !== "like" && i <= N; i++) for (const p of products) await tryRun(`memoryRun ${p.id}`, () => memoryRun(p, "default", i, false));
    await scene(1);
    for (const p of products) await tryRun(`warmRun ${p.id}`, () => warmRun(p, 0)); // one start to warm up, not counted
    for (let i = 1; i <= Number(opts.warm); i++) for (const p of products) await tryRun(`warmRun ${p.id}`, () => warmRun(p, i));
    for (let i = 1; i <= N; i++) for (const p of products) await tryRun(`memoryRun ${p.id}`, () => memoryRun(p, "one", i, true));
    await scene(5);
    for (let i = 1; i <= N; i++) for (const p of products) await tryRun(`memoryRun ${p.id}`, () => memoryRun(p, "five", i, false));
    await scene(1, "print");
    for (let i = 1; i <= Number(opts.print); i++) for (const p of products) await tryRun(`printRun ${p.id}`, () => printRun(p, i));
}

function tables() {
    const runs = readdirSync(RUNS).filter((f) => f.endsWith(".json")).map((f) => JSON.parse(readFileSync(join(RUNS, f), "utf8")));
    const ids = ["agentmux", "wave", "warp"].filter((id) => runs.some((r) => r.product === id));
    const show = (s, d, unit) => (s.n ? `${(s.median / d).toFixed(d === 1000 ? 2 : d === 1 ? 2 : 0)} ${unit} (${(s.min / d).toFixed(d === 1000 ? 2 : d === 1 ? 2 : 0)} to ${(s.max / d).toFixed(d === 1000 ? 2 : d === 1 ? 2 : 0)}, n=${s.n})` : "not measured");
    const row = (name, pick, d, unit, get) => `| ${name} | ${ids.map((id) => show(summarize(runs.filter((r) => r.product === id && pick(r) && !r.result.error).map((r) => get(r.result)).filter((v) => v != null)), d, unit)).join(" | ")} |`;
    const warm = (r) => r.kind === "warm" && r.seq > 0;
    const mem = (s) => (r) => r.kind === "memory" && r.state === s;
    const MB = 1024 * 1024;
    const out = [`| | ${ids.join(" | ")} |`, `|---|${ids.map(() => "---|").join("")}`];
    const firstRow = (name, get, d, unit) => row(name, (r) => r.kind === "first", d, unit, get);
    out.push(firstRow("Installed size", (r) => r.installed.bytes, MB, "MB"), firstRow("Installed files", (r) => r.installed.files, 1, ""), firstRow("Data folder after the first start", (r) => r.dataAfter60s.bytes, MB, "MB"));
    out.push(firstRow("First start: window", (r) => r.windowMs, 1000, "s"), firstRow("First start: content", (r) => r.contentMs, 1000, "s"));
    out.push(row("Warm start: window", warm, 1000, "s", (r) => r.windowMs), row("Warm start: content", warm, 1000, "s", (r) => r.contentMs), row("Warm start: first typed letter shown", warm, 1000, "s", (r) => r.typedMs));
    for (const [s, n] of [["default", "as it opens"], ["one", "1 terminal"], ["five", "5 terminals"]]) {
        out.push(row(`Memory, ${n}`, mem(s), MB, "MB", (r) => r.bytes), row(`Memory held in RAM by itself (Windows: private working set), ${n}`, mem(s), MB, "MB", (r) => r.workingSetBytes), row(`Swapped out, ${n}`, mem(s), MB, "MB", (r) => r.swapBytes), row(`Processes, ${n}`, mem(s), 1, "", (r) => r.processes));
    }
    out.push(row("Idle processor, 1 terminal, % of one core", mem("one"), 1, "%", (r) => r.idle?.percentOfOneCore), row("Printing 1 MB of text", (r) => r.kind === "print", 1000, "s", (r) => r.printMs));
    const text = out.filter((l) => !/^\| [^|]+(\| not measured )+\|$/.test(l)).join("\n");
    writeFileSync(join(opts.out, "tables.md"), `${text}\n`);
    console.log(text);
}

const what = process.argv[2];
if (what !== "tables") await refuseRunning();
if (what === "first") await first();
else if (what === "all") await all();
else if (what === "scene") await scene(Number(opts.n));
else if (what === "warm") for (const p of products) await warmRun(p, Number(opts.seq ?? 1));
else if (what === "print") for (const p of products) await printRun(p, Number(opts.seq ?? 1));
else if (what === "tables") tables();
else throw new Error("first | all | tables");
log(`${what} DONE`);
process.exit(0);
