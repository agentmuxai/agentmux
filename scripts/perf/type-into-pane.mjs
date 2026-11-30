#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Types into one agent pane's composer at a steady pace (default five keys a second) in a `task dev` build, and prints the
// window it typed in (epoch ms) so the app's own telemetry lines in the host log can be read for exactly that stretch.
// It does nothing else: it starts no agent, sends no message and measures nothing. Whoever runs it keeps the panes busy
// and checks they are (Agents status says working, before, every 10 s during, after).
//
//   node scripts/perf/type-into-pane.mjs --home <dev home> --block <block id> [--secs 150] [--keys-per-sec 5]
//   node scripts/perf/type-into-pane.mjs --home <dev home> --block <block id> --hold [--secs 120] [--hold-secs 20] [--rest-secs 5] [--hz 30]
//       a HELD KEY instead of a typist: the key goes down, the OS's auto-repeat starts after 500 ms and repeats at --hz (30) for
//       --hold-secs, the key is released, the person rests --rest-secs, and again, for --secs in all. The repeats are sent on the
//       clock, not when the page has answered the last one, so a page that cannot keep up queues them as the real keyboard does.
//       It reports keys sent against characters shown in the composer every second, and how long after the last key the
//       composer took to show them all (the catch-up).
//   node scripts/perf/type-into-pane.mjs --home <dev home> --block <block id> --probe 30,60,120,240
//       10 s at each key rate (no rest): keys sent, and how long the composer took to show every one (null: never within 15 s).
//   node scripts/perf/type-into-pane.mjs --home <dev home> --list      (the agent panes in the window, to pick --block from)
//
// A lab: it types for real into the window and takes its focus. The window must be visible. Not for narko without the operator's yes.

import { pathToFileURL } from "node:url";
import { findInstancePort } from "../dev-seed.mjs";
import { CdpSession, findMainTarget } from "../ui-screenshots/lib/session.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * The default typing pace for every run: 100 keys a second, a key every 10 ms. A fast rate is used because it exposes the bottleneck:
 * at five keys a second the page has time to finish each key's work before the next, so a slow path hides; at 100 it cannot, and what
 * is slow shows. A slower pace is for a run that asks for it by name (--keys-per-sec).
 */
export const DEFAULT_KEYS_PER_SEC = 100;

/** Keys due by `elapsedMs` at `hz` keys a second, the first at 0 ms. */
export const keysDue = (elapsedMs, hz) => Math.floor((Math.max(0, elapsedMs) * hz) / 1000) + 1;

/**
 * Types `hz` keys a second into a composer (a textarea picked by `sel`) for `secs`, on the clock: each key goes out as soon as it is
 * due, without waiting for the page to answer the last, and a turn of the loop that is late sends every key that came due meanwhile (a
 * timer tick is coarser than 10 ms on Windows), as a keyboard's queue would. `io` is { send(method, params), evaluate(expr) }, a CDP
 * session's own. `guard` (async, given { sent, chars }) is called once a second and may throw to stop the typing. Returns { keys, acked,
 * samples: [{ t, sent, chars }], finalChars, catchUpMs }: `chars` is the composer's text length, which equals `sent` when the page keeps
 * up; `catchUpMs` is how long after the last key the composer showed every key (null: not within 15 s).
 */
export async function typeAtRate(io, { sel, secs, hz, guard }) {
    const q = JSON.stringify(sel);
    const readChars = () => io.evaluate(`(document.querySelector(${q}) ?? {}).value?.length ?? -1`).catch(() => -1);
    await io.evaluate(`(() => { const el = document.querySelector(${q}); el.focus(); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`);
    const t0 = Date.now();
    const end = t0 + secs * 1000;
    let sent = 0;
    let acked = 0;
    let nextSample = t0 + 1000;
    const samples = [];
    while (Date.now() < end) {
        const now = Date.now();
        for (let burst = 0; sent < keysDue(now - t0, hz) && burst < 100; burst++) {
            const key = "abcdefghij"[sent++ % 10];
            const base = { key, code: `Key${key.toUpperCase()}`, windowsVirtualKeyCode: key.toUpperCase().charCodeAt(0), nativeVirtualKeyCode: key.toUpperCase().charCodeAt(0) };
            io.send("Input.dispatchKeyEvent", { type: "keyDown", ...base, text: key, unmodifiedText: key }).then(() => void acked++, () => {});
            io.send("Input.dispatchKeyEvent", { type: "keyUp", ...base }).catch(() => {});
        }
        if (now >= nextSample) {
            nextSample += 1000;
            const sample = { t: now - t0, sent, chars: await readChars() };
            samples.push(sample);
            await guard?.(sample);
        }
        await sleep(1);
    }
    const lastKeyAt = Date.now();
    let catchUpMs = null;
    for (let waited = 0; waited <= 15000; waited += 50) {
        if ((await readChars()) >= sent) {
            catchUpMs = Date.now() - lastKeyAt;
            break;
        }
        await sleep(50);
    }
    const finalChars = await readChars();
    await io.evaluate(`(() => { const el = document.querySelector(${q}); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`).catch(() => {});
    return { keys: sent, acked, samples, finalChars, catchUpMs };
}

export function parseArgs(argv) {
    const get = (k, d) => {
        const i = argv.indexOf(k);
        return i >= 0 ? argv[i + 1] : d;
    };
    return {
        home: get("--home", ""),
        block: get("--block", ""),
        secs: Number(get("--secs", 150)),
        keysPerSec: Number(get("--keys-per-sec", DEFAULT_KEYS_PER_SEC)),
        list: argv.includes("--list"),
        hold: argv.includes("--hold"),
        probe: get("--probe", "").split(",").map(Number).filter((n) => n > 0),
        holdSecs: Number(get("--hold-secs", 20)),
        restSecs: Number(get("--rest-secs", 5)),
        hz: Number(get("--hz", 30)),
    };
}

/**
 * A held key into a composer (a textarea picked by `sel`): `io` is { send(method, params), evaluate(expr) }, a CDP session's own.
 * Bursts of `holdSecs` with `restSecs` between, for `windowSecs`. Returns { keys, samples, bursts, lagMax, catchUpMax }:
 * a sample is { t, sent, acked, chars } once a second (`chars` is the composer's text length, which equals `sent` when it keeps up);
 * a burst is { sent, catchUpMs } (ms from the last key sent until the composer showed every key, null if it did not within 15 s).
 * `guard` (async) is called every second and may throw to stop the typing.
 */
export async function typeHeld(io, { sel, windowSecs, holdSecs = 20, restSecs = 5, hz = 30, repeatDelayMs = 500, guard }) {
    const q = JSON.stringify(sel);
    const readChars = () => io.evaluate(`(document.querySelector(${q}) ?? {}).value?.length ?? -1`);
    await io.evaluate(`(() => { const el = document.querySelector(${q}); el.focus(); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`);
    const key = "a";
    const base = { key, code: "KeyA", windowsVirtualKeyCode: 65, nativeVirtualKeyCode: 65 };
    const t0 = Date.now();
    const end = t0 + windowSecs * 1000;
    const period = 1000 / hz;
    let sent = 0;
    let acked = 0;
    let stop = null;
    let holding = false;
    const samples = [];
    const bursts = [];
    const fire = (autoRepeat) => {
        sent++;
        io.send("Input.dispatchKeyEvent", { type: "keyDown", ...base, text: key, unmodifiedText: key, autoRepeat }).then(() => void acked++, () => {});
    };
    const sampler = (async () => {
        while (!stop && Date.now() < end + 1000) {
            await sleep(1000);
            if (!holding) continue;
            const chars = await readChars().catch(() => -1);
            samples.push({ t: Date.now() - t0, sent, acked, chars });
            try {
                await guard?.();
            } catch (e) {
                stop = e;
            }
        }
    })();
    while (!stop && Date.now() < end) {
        const burstStart = Date.now();
        const holdEnd = Math.min(burstStart + holdSecs * 1000, end);
        const sentBefore = sent;
        holding = true;
        fire(false);
        let next = burstStart + repeatDelayMs;
        while (!stop && Date.now() < holdEnd) {
            const now = Date.now();
            // The repeats due since the last turn of the loop go out together (a timer tick is coarser than the repeat period at a high rate); a loop that stalled for over 250 ms drops what it missed, as a keyboard would not queue it.
            for (let burst = 0; now >= next && burst < 50; burst++) {
                fire(true);
                next += period;
            }
            if (now - next > 250) next = now + period;
            await sleep(1);
        }
        io.send("Input.dispatchKeyEvent", { type: "keyUp", ...base }).catch(() => {});
        const lastKeyAt = Date.now();
        let catchUpMs = null;
        for (let waited = 0; waited <= 15000; waited += 50) {
            if ((await readChars().catch(() => -1)) >= sent) {
                catchUpMs = Date.now() - lastKeyAt;
                break;
            }
            await sleep(50);
        }
        bursts.push({ sent: sent - sentBefore, catchUpMs });
        holding = false;
        if (Date.now() + restSecs * 1000 < end) await sleep(restSecs * 1000);
        else break;
    }
    stop ??= null;
    await sampler;
    await io.evaluate(`(() => { const el = document.querySelector(${q}); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`).catch(() => {});
    if (stop) throw stop;
    const lagMax = samples.reduce((m, x) => Math.max(m, x.chars >= 0 ? x.sent - x.chars : 0), 0);
    const catchUpMax = bursts.reduce((m, b) => Math.max(m, b.catchUpMs ?? 15000), 0);
    return { keys: sent, samples, bursts, lagMax, catchUpMax };
}

/** The gap between keys, in ms, for a pace in keys a second. */
export const gapMs = (keysPerSec) => Math.round(1000 / keysPerSec);

async function main() {
    const args = parseArgs(process.argv.slice(2));
    if (!args.home) throw new Error("--home <dev home> is required");
    const port = findInstancePort(args.home);
    if (!port) throw new Error(`no running dev build is using ${args.home}`);
    const target = await findMainTarget(port);
    if (new URL(target.url).hostname !== "localhost") throw new Error(`the window on port ${port} is not a dev build: not typing into it`);
    const session = await CdpSession.connect(target.webSocketDebuggerUrl);
    try {
        if (args.list) {
            const panes = await session.evaluate(`[...document.querySelectorAll('[data-role="pane"][data-blockid]')].map((p) => p.getAttribute("data-blockid"))`);
            console.log(panes.join("\n"));
            return;
        }
        if (!args.block) throw new Error("--block <block id> is required (see --list)");
        if ((await session.evaluate("document.visibilityState")) !== "visible") throw new Error("the window is hidden (minimized or covered): it paints no frames");
        const sel = `[data-role="pane"][data-blockid="${args.block}"] .agent-input`;
        if (!(await session.evaluate(`!!document.querySelector(${JSON.stringify(sel)})`))) throw new Error("that pane's composer is not on the screen");
        await session.evaluate(`document.querySelector(${JSON.stringify(sel)}).focus()`);
        if (args.probe.length > 0) {
            // 10 s at each rate: how many of the keys sent the composer shows, and how long it takes to show them all.
            const rows = [];
            for (const hz of args.probe) {
                const r = await typeHeld(session, { sel, windowSecs: 10, holdSecs: 10, restSecs: 0, hz, repeatDelayMs: 0 });
                rows.push({ hz, sent: r.keys, catchUpMs: r.bursts[0]?.catchUpMs ?? null, lagMax: r.lagMax });
                await sleep(3000);
            }
            console.log(JSON.stringify({ block: args.block, mode: "probe", rows }));
            return;
        }
        if (args.hold) {
            const startedAt = Date.now();
            const r = await typeHeld(session, { sel, windowSecs: args.secs, holdSecs: args.holdSecs, restSecs: args.restSecs, hz: args.hz });
            console.log(JSON.stringify({ block: args.block, mode: "held", startedAt, endedAt: Date.now(), keys: r.keys, lagMax: r.lagMax, catchUpMax: r.catchUpMax, bursts: r.bursts, samples: r.samples }));
            return;
        }
        const startedAt = Date.now();
        const r = await typeAtRate(session, { sel, secs: args.secs, hz: args.keysPerSec });
        const n = r.keys;
        console.log(JSON.stringify({ block: args.block, mode: "steady", asked: args.keysPerSec, keys: n, composerChars: r.finalChars, catchUpMs: r.catchUpMs, startedAt, endedAt: Date.now() }));
    } finally {
        session.close();
    }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    main().catch((e) => {
        console.error(e.message ?? e);
        process.exit(1);
    });
}
