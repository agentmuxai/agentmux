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
//   node scripts/perf/type-into-pane.mjs --home <dev home> --list      (the agent panes in the window, to pick --block from)
//
// A lab: it types for real into the window and takes its focus. The window must be visible. Not for narko without the operator's yes.

import { pathToFileURL } from "node:url";
import { findInstancePort } from "../dev-seed.mjs";
import { CdpSession, findMainTarget } from "../ui-screenshots/lib/session.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export function parseArgs(argv) {
    const get = (k, d) => {
        const i = argv.indexOf(k);
        return i >= 0 ? argv[i + 1] : d;
    };
    return {
        home: get("--home", ""),
        block: get("--block", ""),
        secs: Number(get("--secs", 150)),
        keysPerSec: Number(get("--keys-per-sec", 5)),
        list: argv.includes("--list"),
    };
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
        const startedAt = Date.now();
        const end = startedAt + args.secs * 1000;
        let n = 0;
        while (Date.now() < end) {
            const key = "abcdefghij"[n++ % 10];
            const base = { key, code: `Key${key.toUpperCase()}`, windowsVirtualKeyCode: key.toUpperCase().charCodeAt(0), nativeVirtualKeyCode: key.toUpperCase().charCodeAt(0) };
            await session.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base, text: key, unmodifiedText: key });
            await session.send("Input.dispatchKeyEvent", { type: "char", key, code: base.code, text: key, unmodifiedText: key });
            await session.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
            await sleep(gapMs(args.keysPerSec));
        }
        await session.evaluate(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`);
        console.log(JSON.stringify({ block: args.block, keys: n, startedAt, endedAt: Date.now() }));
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
