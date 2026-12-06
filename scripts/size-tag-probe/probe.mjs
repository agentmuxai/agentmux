#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// Pixel probe, step 2: drive one splitter drag in a dev build and count the frames where the Browser pane is wrong.
// Spec: docs/specs/SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md, sections 9.3 and 10 (phase 0). See STEPS.md.
//
//   node probe.mjs --cdp 9223 --block <blockId> [--seconds 6] [--fps 60] [--out DIR] [--label main-100] [--shot] [--grow] [--pause 1500] [--list]
//
// It serves one flat red page on 127.0.0.1 (open it in the pane first: the URL is printed), paints the size tag green
// with an injected style (the page's own copy of the tag copies the computed colours), drags the splitter next to the
// pane out and back with synthetic DevTools input (no real mouse or keyboard), records the window's client area with
// ffmpeg gdigrab, and classifies every frame (analyze.mjs). The window must be visible and uncovered while it runs.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { spawn } from "node:child_process";

import { classifyFrame, summarize } from "./analyze.mjs";

export function parseArgs(argv) {
    const o = {};
    for (let i = 0; i < argv.length; i++) {
        if (!argv[i].startsWith("--")) continue;
        const next = argv[i + 1];
        if (next === undefined || next.startsWith("--")) o[argv[i].slice(2)] = true;
        else { o[argv[i].slice(2)] = next; i++; }
    }
    return o;
}

/** Cuts a byte stream into frames of `frameBytes` and hands each to `onFrame`; returns the push function. */
export function frameCutter(frameBytes, onFrame) {
    let buf = Buffer.alloc(0);
    return (chunk) => {
        buf = Buffer.concat([buf, chunk]);
        while (buf.length >= frameBytes) {
            onFrame(buf.subarray(0, frameBytes));
            buf = buf.subarray(frameBytes);
        }
    };
}

/** Of the page's rect log ([ms, x, y, w, h] rows, ms from the log's start), the rect in force at `ms`. */
export function rectAt(rows, ms) {
    let best = null;
    for (const r of rows) if (r[0] <= ms) best = r;
    return best && { x: best[1], y: best[2], w: best[3], h: best[4] };
}

async function main() {
    const { default: WebSocket } = await import("ws");
    const args = parseArgs(process.argv.slice(2));
    const cdpPort = Number(args.cdp ?? 9223), seconds = Number(args.seconds ?? 6), fps = Number(args.fps ?? 60);
    const out = path.resolve(String(args.out ?? "probe-out")), label = String(args.label ?? "run");
    fs.mkdirSync(out, { recursive: true });

    // 1. the page
    let hit = false;
    const server = http.createServer((_, res) => {
        hit = true;
        res.setHeader("content-type", "text/html");
        res.end("<!doctype html><title>probe</title><body style='margin:0;background:#f00'><div style='position:fixed;inset:0;background:#f00'></div>");
    });
    await new Promise((r) => server.listen(0, "0.0.0.0", r));
    console.log(`page: http://${args.host ?? "127.0.0.1"}:${server.address().port}/ (open a Browser pane on it next to another pane)`);

    // The run starts when the pane has asked for the page (up to two minutes).
    for (let i = 0; i < 240 && !hit && !args.list; i++) await new Promise((r) => setTimeout(r, 500));
    if (!hit && !args.list) { console.error("no pane opened the page within two minutes"); process.exit(2); }
    await new Promise((r) => setTimeout(r, 1500));

    // 2. DevTools
    const targets = await (await fetch(`http://127.0.0.1:${cdpPort}/json`)).json();
    let pages = targets.filter((t) => t.type === "page");
    // a dev build also holds hidden pre-warmed windows: keep the one real app window ("<TITLE> - Tab N - AgentMux")
    if (pages.length > 1) pages = pages.filter((t) => / - Tab \d+ - AgentMux$/.test(t.title));
    if (pages.length !== 1) { console.error(`${pages.length} pages on port ${cdpPort}; close all but the one app window`); process.exit(2); }
    const ws = new WebSocket(pages[0].webSocketDebuggerUrl, { perMessageDeflate: false });
    await new Promise((r, e) => { ws.once("open", r); ws.once("error", e); });
    let nid = 0;
    const pending = new Map();
    ws.on("message", (m) => { const j = JSON.parse(m); pending.get(j.id)?.(j); pending.delete(j.id); });
    const send = (method, params = {}) => new Promise((res, rej) => {
        const id = ++nid;
        pending.set(id, (j) => (j.error ? rej(new Error(`${method}: ${j.error.message}`)) : res(j.result)));
        ws.send(JSON.stringify({ id, method, params }));
    });
    const evalJs = async (expression) => {
        const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
        if (r.exceptionDetails) throw new Error(r.exceptionDetails.text);
        return r.result.value;
    };

    if (args.list) {
        console.log(await evalJs(`JSON.stringify([...document.querySelectorAll("[data-blockid]")].map((e) => { const r = e.getBoundingClientRect(); return { block: e.dataset.blockid, x: r.x, y: r.y, w: r.width, h: r.height }; }))`));
        process.exit(0);
    }
    const block = args.block;
    if (!block) { console.error("--block <blockId> is required (use --list)"); process.exit(2); }

    // 3. geometry: the window's client area on screen, the scale, the pane, and the splitter beside it
    const geo = JSON.parse(await evalJs(`JSON.stringify({ sx: window.screenX, sy: window.screenY, ox: window.outerWidth - window.innerWidth, oy: window.outerHeight - window.innerHeight, w: innerWidth, h: innerHeight, dpr: devicePixelRatio })`));
    const paneRect = JSON.parse(await evalJs(`(() => { const e = document.querySelector('[data-blockid="${block}"]'); if (!e) return "null"; const r = e.getBoundingClientRect(); return JSON.stringify({ x: r.x, y: r.y, w: r.width, h: r.height }); })()`));
    if (!paneRect) { console.error(`no pane with data-blockid ${block}`); process.exit(2); }
    const handles = JSON.parse(await evalJs(`JSON.stringify([...document.querySelectorAll(".resize-handle")].map((e) => { const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, row: e.classList.contains("flex-row"), w: r.width, h: r.height }; }).filter((h) => h.w > 0 && h.h > 0))`));
    const dist = (h) => (h.row ? Math.min(Math.abs(h.x - paneRect.x), Math.abs(h.x - paneRect.x - paneRect.w)) : Math.min(Math.abs(h.y - paneRect.y), Math.abs(h.y - paneRect.y - paneRect.h)));
    const handle = handles.sort((a, b) => dist(a) - dist(b))[0];
    if (!handle || dist(handle) > 12) { console.error("no splitter beside the pane: put another pane next to it"); process.exit(2); }

    // 4. the tag is painted green, and the pane's rect is logged each frame
    await evalJs(`(() => { const s = document.createElement("style"); s.id = "probe-tag"; s.textContent = ".pane-size-badge{color:#00ff00!important;background:#00ff00!important;border-color:#00ff00!important}"; document.head.append(s);
      window.__probeLog = []; const e = document.querySelector('[data-blockid="${block}"]'); const t0 = performance.now();
      const tick = () => { const r = e.getBoundingClientRect(); window.__probeLog.push([performance.now() - t0, r.x, r.y, r.width, r.height]); if (window.__probeRun) requestAnimationFrame(tick); };
      window.__probeRun = true; requestAnimationFrame(tick); })()`);

    // 5. capture the client area (screen pixels)
    const px = (v) => Math.round(v * geo.dpr);
    const region = { x: px(geo.sx + geo.ox / 2), y: px(geo.sy + geo.oy - geo.ox / 2), w: px(geo.w) & ~1, h: px(geo.h) & ~1 };
    const ff = spawn(process.env.FFMPEG ?? "ffmpeg", ["-hide_banner", "-loglevel", "error", "-f", "gdigrab", "-framerate", String(fps), "-offset_x", String(region.x), "-offset_y", String(region.y), "-video_size", `${region.w}x${region.h}`, "-draw_mouse", "0", "-i", "desktop", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], { stdio: ["pipe", "pipe", "inherit"] });
    const frames = [];
    ff.stdout.on("data", frameCutter(region.w * region.h * 3, (rgb) => frames.push(classifyFrame(rgb, region.w, region.h))));
    await new Promise((r) => setTimeout(r, 800));

    // 6. one drag out and back, in small fast steps (the stress case: a quick drag, not a slow one)
    const mouse = (type, x, y) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
    // --grow: move the splitter the way that makes the pane bigger (a splitter on the pane's far side moves away from
    // it, one on its near side moves back); without it the drag goes in the positive direction as before.
    const dir = args.grow ? ((handle.row ? handle.x > paneRect.x + paneRect.w / 2 : handle.y > paneRect.y + paneRect.h / 2) ? 1 : -1) : 1;
    const room = Math.max(40, Math.min(160, (handle.row ? geo.w - handle.x : geo.h - handle.y) * 0.4));
    const at = (i, steps) => (handle.row ? [handle.x + (dir * room * i) / steps, handle.y] : [handle.x, handle.y + (dir * room * i) / steps]);
    const t0 = Date.now();
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: handle.x, y: handle.y });
    await mouse("mousePressed", handle.x, handle.y);
    const steps = 30;
    for (let i = 1; i <= steps; i++) await mouse("mouseMoved", ...at(i, steps));
    // --pause <ms>: hold at the far end, button down and pointer still, as a person does when thinking
    if (args.pause) await new Promise((r) => setTimeout(r, Number(args.pause)));
    // --shot: one picture of the window at the drag's far end (the pane at its most changed, the tag showing)
    if (args.shot) await new Promise((r) => spawn(process.env.FFMPEG ?? "ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", "-f", "gdigrab", "-offset_x", String(region.x), "-offset_y", String(region.y), "-video_size", `${region.w}x${region.h}`, "-draw_mouse", "0", "-i", "desktop", "-frames:v", "1", path.join(out, `${label}-peak.png`)], { stdio: "inherit" }).once("close", r));
    for (let i = steps; i >= 0; i--) await mouse("mouseMoved", ...at(i, steps));
    await mouse("mouseReleased", handle.x, handle.y);
    const dragMs = Date.now() - t0;
    await new Promise((r) => setTimeout(r, Math.max(500, seconds * 1000 - dragMs)));
    ff.stdin.write("q");
    await new Promise((r) => ff.once("close", r));
    const rows = JSON.parse(await evalJs(`(window.__probeRun = false, JSON.stringify(window.__probeLog))`));
    await evalJs(`document.getElementById("probe-tag")?.remove()`);

    // 7. verdicts: the pane's rect per frame (the page's log, lined up by trying shifts), then the counts
    let best = null;
    for (let shift = -6; shift <= 6; shift++) {
        const rects = frames.map((_, i) => {
            const r = rectAt(rows, (i + shift) * (1000 / fps));
            return r && { x: px(r.x), y: px(r.y), w: px(r.w), h: px(r.h) };
        });
        // the block's rect holds the pane's own chrome (header, URL bar) above the page: take the page's box as the
        // pane's rect minus that constant margin, measured on the first (idle) frame
        const f0 = frames[0].page, r0 = rects[0];
        const dw = r0 && f0.n ? Math.max(0, r0.w - (f0.x1 - f0.x0 + 1)) : 0;
        const dh = r0 && f0.n ? Math.max(0, r0.h - (f0.y1 - f0.y0 + 1)) : 0;
        const pageRects = rects.map((r) => r && { ...r, w: r.w - dw, h: r.h - dh });
        const s = { shift, chromeW: dw, chromeH: dh, ...summarize(frames, pageRects) };
        if (!best || s.shortFrames < best.shortFrames) best = s;
    }
    const result = { label, dpr: geo.dpr, region, splitter: handle.row ? "column" : "row", dragMs, ...best, note: "shift = frames the page log was moved to line up with the capture; shortFrames is rough (+-1 frame)" };
    fs.writeFileSync(path.join(out, `${label}.json`), JSON.stringify({ result, perFrame: frames.map((f, i) => ({ i, page: f.page.n, tag: f.tag.n, holes: f.holes })) }));
    console.log(JSON.stringify(result));
    server.close();
    ws.close();
}

if (import.meta.url === new URL(`file:///${process.argv[1].replace(/\\/g, "/")}`).href) await main();
