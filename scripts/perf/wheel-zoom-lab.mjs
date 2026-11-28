#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Ctrl+wheel zoom lab: what a run of zoom ticks costs the page, before and after a change (#48684).
//
//   node scripts/perf/wheel-zoom-lab.mjs --home .dev-home/5302 [--patch <change.patch> [--patch2 <on-top.patch>]] [--agents 12] [--ticks 6]
//        [--tick-ms 120] [--repeat 4] [--streaming 4] [--lines 1400] [--rounds 1] [--out DIR]
//
// Drives a `task dev` build on its own isolated home over CDP, as minimize-click-lab.mjs does (same setup: one window tab
// of --agents scripted agents with --lines lines of transcript each). A run is one real Ctrl+wheel gesture by CDP input
// (`Input.dispatchMouseEvent` type mouseWheel with Ctrl held) over the middle of an agent pane's body: --ticks ticks in,
// --tick-ms apart, then the same number out, so the zoom ends where it began. It reads, from the page's long animation
// frames (`long-animation-frame`, the entries the app's own `[perf] long-frame` lines come from):
//   - the number of long frames, and their total length and blocking time in the gesture and the second after,
//   - the forced style and layout time in them, and the part of it, and of the script time, that is in a `wheel` listener,
//   - the slowest frame gap (animation frames), and
//   - a CPU profile of the same stretch, by caller (`callersOf`): the script functions behind the layout reads.
// Cases: `idle` (no agent is streaming) and `busy` (--streaming agents are given a turn just before the gesture).
// With --patch (a patch of the frontend that Vite serves from the clone) the lab applies it and takes it off between runs
// (--rounds N alternates before, after, before, after ...), so before and after are measured in one session on the same
// transcripts; the tree must start with the patch NOT applied and ends as it started. --patch2 is a second change on top of
// the first (a patch from the first change's tree to the second's): a third variant, `after2`, in each round.
//
// A lab: it takes the screen of the machine it runs on. The window it drives must be visible (a hidden page paints no
// frames). Not for narko without the operator's yes.
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { findInstancePort } from "../dev-seed.mjs";
import { generateConversation } from "./memory-lab/lib/conversation.mjs";
import { connect, installScript } from "./memory-lab/lib/driver.mjs";
import { callersOf, fillTranscripts, git, pageReady, startStreaming } from "./minimize-click-lab.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const CTRL = 2; // CDP's modifier bit for Ctrl
const SETTLE_MS = 1500;

/** The in-page probe: `__wheelLab.arm()` records the long animation frames and every frame's time until `read()`. */
export const PROBE = `(() => {
  const lab = (window.__wheelLab = {});
  lab.arm = () => {
    lab.stop && lab.stop();
    const loaf = [];
    const frames = [];
    const obs = new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        loaf.push({
          start: e.startTime,
          duration: e.duration,
          blocking: e.blockingDuration ?? 0,
          scripts: (e.scripts ?? []).map((s) => ({ invoker: s.invoker ?? "", type: s.invokerType ?? "", duration: s.duration, forced: s.forcedStyleAndLayoutDuration ?? 0 })),
        });
      }
    });
    let supported = true;
    try { obs.observe({ type: "long-animation-frame", buffered: false }); } catch { supported = false; }
    let live = true;
    const tick = (t) => { if (!live) return; frames.push(t); requestAnimationFrame(tick); };
    requestAnimationFrame(tick);
    lab.stop = () => { live = false; obs.disconnect(); };
    lab.read = () => { lab.stop(); return { loaf, frames, supported }; };
    return supported;
  };
  return true;
})()`;

/** Reduces what the probe read to the numbers a gesture is judged by (ms; counts are counts). */
export function summarizeWheel(raw) {
  const loaf = raw.loaf ?? [];
  const scripts = loaf.flatMap((f) => f.scripts ?? []);
  const wheel = scripts.filter((s) => /wheel/i.test(s.invoker));
  const sum = (xs, k) => xs.reduce((a, x) => a + (x[k] ?? 0), 0);
  const gaps = [];
  for (let i = 1; i < (raw.frames ?? []).length; i++) gaps.push(raw.frames[i] - raw.frames[i - 1]);
  return {
    supported: raw.supported !== false,
    longFrames: loaf.length,
    longFrameMs: Math.round(sum(loaf, "duration")),
    blockingMs: Math.round(sum(loaf, "blocking")),
    scriptMs: Math.round(sum(scripts, "duration")),
    forcedMs: Math.round(sum(scripts, "forced")),
    wheelListeners: wheel.length,
    wheelListenerMs: Math.round(sum(wheel, "duration")),
    wheelForcedMs: Math.round(sum(wheel, "forced")),
    worstFrameMs: gaps.length ? Math.round(Math.max(...gaps)) : null,
  };
}

const median = (xs) => {
  const v = xs.filter((x) => x != null).sort((a, b) => a - b);
  return v.length ? v[Math.floor(v.length / 2)] : null;
};

/** One line per variant and case: the median over the runs. */
export function tableOf(results) {
  const rows = [];
  for (const [variant, byCase] of Object.entries(results)) {
    for (const [name, runs] of Object.entries(byCase)) {
      const per = (key) => median(runs.map((r) => r.wheel[key]));
      rows.push({
        variant,
        case: name,
        runs: runs.length,
        longFrames: per("longFrames"),
        longFrameMs: per("longFrameMs"),
        blockingMs: per("blockingMs"),
        scriptMs: per("scriptMs"),
        forcedMs: per("forcedMs"),
        wheelListeners: per("wheelListeners"),
        wheelListenerMs: per("wheelListenerMs"),
        wheelForcedMs: per("wheelForcedMs"),
        worstFrameMs: per("worstFrameMs"),
      });
    }
  }
  return rows;
}

function parseArgs(argv) {
  const get = (k, d) => {
    const i = argv.indexOf(k);
    return i >= 0 ? argv[i + 1] : d;
  };
  return {
    home: resolve(get("--home", "")),
    patch: get("--patch", "") ? resolve(get("--patch", "")) : "",
    // A second change on top of the first (a patch from the first's tree to the second's): the variant `after2`.
    patch2: get("--patch2", "") ? resolve(get("--patch2", "")) : "",
    out: resolve(get("--out", `wheel-zoom-lab-${new Date().toISOString().replace(/[:.]/g, "-")}`)),
    agents: Number(get("--agents", 12)),
    ticks: Number(get("--ticks", 6)),
    tickMs: Number(get("--tick-ms", 120)),
    repeat: Number(get("--repeat", 4)),
    streaming: Number(get("--streaming", 4)),
    lines: Number(get("--lines", 1400)),
    rounds: Number(get("--rounds", 1)),
  };
}

/** One gesture over the middle of the pane `blockId`'s body: `ticks` in, then `ticks` out. */
async function gestureOnce(d, blockId, args) {
  if ((await d.eval("document.visibilityState")) !== "visible") throw new Error("the lab window is hidden (minimized or covered): it paints no frames, so nothing can be measured");
  await d.eval(PROBE);
  const sel = `[data-role="pane"][data-blockid="${blockId}"]`;
  const where = await d.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return null; const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height * 0.6 }; })()`);
  if (!where) return { skipped: "the pane is not on screen" };
  if (!(await d.eval(`window.__wheelLab.arm()`))) return { skipped: "the page reports no long animation frames" };
  await d.session.send("Profiler.enable");
  await d.session.send("Profiler.setSamplingInterval", { interval: 250 });
  await d.session.send("Profiler.start");
  await d.session.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: where.x, y: where.y });
  await sleep(300);
  for (const deltaY of [-100, 100]) {
    for (let i = 0; i < args.ticks; i++) {
      await d.session.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: where.x, y: where.y, deltaX: 0, deltaY, modifiers: CTRL });
      await sleep(args.tickMs);
    }
    await sleep(400);
  }
  await sleep(SETTLE_MS);
  const { profile } = await d.session.send("Profiler.stop");
  const raw = await d.eval(`window.__wheelLab.read()`);
  return { wheel: summarizeWheel(raw), callers: callersOf(profile, { n: 15 }) };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  mkdirSync(args.out, { recursive: true });
  const port = findInstancePort(args.home);
  if (!port) throw new Error(`no running dev build is using ${args.home}`);
  const variants = args.patch ? Array.from({ length: args.rounds }, (_, r) => (args.patch2 ? ["before", "after", "after2"] : ["before", "after"]).map((v) => ({ v, key: args.rounds > 1 ? `${v}-${r + 1}` : v }))).flat() : [{ v: "before", key: "before" }];
  if (args.patch2 && (!args.patch || !existsSync(args.patch2))) throw new Error("--patch2 needs --patch and must name a patch that applies on top of it");
  if (args.patch && !existsSync(args.patch)) throw new Error("--patch must name the change as a patch of the tree (git diff base..change -- frontend)");
  const script = join(args.home, "wheel-lab-conversation.json");
  writeFileSync(script, JSON.stringify(generateConversation({ turns: 40, seed: 1, realistic: true })));
  installScript(args.home, script);
  const d = await connect(port, args.home, join(args.home, "lab-work"));
  await pageReady(d);
  await d.setupAccount();
  await pageReady(d);
  await d.build([args.agents]);
  console.log(`dev build on port ${port}, ${d.agents.length} agents`);
  await fillTranscripts(d, args.lines);
  await d.eval(`location.reload()`).catch(() => {});
  await sleep(4000);
  await d.reconnect();
  await pageReady(d);
  await sleep(30000);

  const patches = [args.patch, args.patch2].filter(Boolean);
  const levelOf = { before: 0, after: 1, after2: 2 };
  let level = 0; // how many of the patches are on the tree
  const setVariant = async (variant) => {
    const want = levelOf[variant];
    if (want !== level) {
      while (level < want) git(["apply", patches[level++]]);
      while (level > want) git(["apply", "-R", patches[--level]]);
      await sleep(6000); // Vite picks the files up
      await d.eval(`location.reload()`).catch(() => {});
      await sleep(4000);
      await d.reconnect();
      await pageReady(d);
      await sleep(20000);
    }
  };

  const panes = [...d.agents];
  const target = panes[panes.length - 1]; // the same pane every run, so the gesture is the same work
  const results = {};
  try {
    for (const { v: variant, key } of variants) {
      await setVariant(variant);
      results[key] = {};
      for (const [busy, label] of [[false, "idle"], [true, "busy"]]) {
        for (let i = 0; i < args.repeat; i++) {
          if (busy) await startStreaming(d, panes.slice(0, -1), args.streaming);
          const r = await gestureOnce(d, target.blockId, args);
          if (!r.skipped) (results[key][label] ??= []).push(r);
          else console.log(`  ${label}: ${r.skipped}`);
          await sleep(2000);
        }
        console.log(`${key} ${label} done`);
        writeFileSync(join(args.out, "wheel-zoom-lab.json"), JSON.stringify({ args, port, results }, null, 1));
      }
    }
    const table = tableOf(results);
    writeFileSync(join(args.out, "wheel-zoom-lab.json"), JSON.stringify({ args, port, results, table }, null, 1));
    console.table(table);
  } finally {
    await setVariant("before").catch(() => {}); // the tree ends as it started: the patch not applied
    d.session.close();
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main().catch((e) => {
    console.error(e);
    process.exit(1);
  });
}
