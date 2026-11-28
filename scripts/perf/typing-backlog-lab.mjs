#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The typing-under-backlog lab: how long a key waits, with many agent panes loading big transcripts and streaming, before
// and after a change.
//
//   node scripts/perf/typing-backlog-lab.mjs --home .dev-home/5302 [--patch <change.patch>] [--agents 12]
//        [--lines 1400] [--streaming 4] [--rounds 3] [--load-secs 20] [--steady-secs 10] [--out DIR]
//   node scripts/perf/typing-backlog-lab.mjs --home .dev-home/5302 --hold-secs 60 [--reveal-secs 15] [--patch ...] [...]
//
// Drives a `task dev` build on its own isolated home over CDP (never the machine's own instance), as
// minimize-click-lab.mjs does: one window tab of --agents scripted agents, each given a transcript of --lines lines. A trial:
//   1. reload the page (every pane replays its transcript: the backlog), with the probe installed before the page's own
//      scripts, and type one key every 50 ms (Input.dispatchKeyEvent, so the browser times each as input) for --load-secs;
//   2. wait for the replay to settle, give --streaming agents a turn, and type again for --steady-secs.
// Each key is judged by the Event Timing entry of its keydown (input delay, processing, presentation), the longest animation
// frames and `[perf] slow-flush` lines in the same window. With --patch the lab applies it and takes it off between trials
// (as minimize-click-lab.mjs does), alternating before, after, before, after ... over --rounds, so a drift of the machine
// does not read as a gain. The tree must start with the patch NOT applied and ends as it started.
//
// With --hold-secs N the trial is the held-pane case instead: the agents are spread over window tabs (4, 2, 4, 2), the page is
// reloaded and settled, and for N seconds the agents on the tabs that are not shown stream (a turn every 12 s, so their
// panes are held: hidden, taking the slow rate, their messages kept) while the first pane of the shown tab is typed into;
// then the second tab is shown (a real click on its pill) and a key is typed into its first pane for --reveal-secs. Phases
// "hold" and "reveal".
//
// A lab: it takes the screen of the machine it runs on. The window it drives must be visible (a hidden page paints no
// frames). Not for narko without the operator's yes.

import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { findInstancePort } from "../dev-seed.mjs";
import { generateConversation } from "./memory-lab/lib/conversation.mjs";
import { connect, installScript, layoutFor } from "./memory-lab/lib/driver.mjs";
import { fillTranscripts, git, pageReady, startStreaming } from "./minimize-click-lab.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const KEY_EVERY_MS = 50;

/** Installed before the page's own scripts on every load: records what typing is judged by. */
export const INIT = `(() => {
  const lab = (window.__typeLab = { events: [], loaf: [], slow: [], marks: [], phase: "load" });
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) if (e.name === "keydown") lab.events.push({ phase: lab.phase, start: e.startTime, procStart: e.processingStart, procEnd: e.processingEnd, dur: e.duration });
    }).observe({ type: "event", durationThreshold: 16, buffered: true });
  } catch {}
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) lab.loaf.push({ phase: lab.phase, start: e.startTime, ms: e.duration });
    }).observe({ type: "long-animation-frame", buffered: true });
  } catch {}
  const warn = console.warn.bind(console);
  console.warn = (...a) => {
    const s = String(a[0] ?? "");
    if (s.includes("[perf] slow-flush")) lab.slow.push({ phase: lab.phase, text: s });
    return warn(...a);
  };
  lab.setPhase = (p) => { lab.phase = p; };
  lab.read = () => ({ events: lab.events, loaf: lab.loaf, slow: lab.slow, keys: lab.keys ?? { load: 0, steady: 0 } });
  lab.keysTyped = { load: 0, steady: 0 };
})()`;

const pct = (xs, p) => {
  if (xs.length === 0) return null;
  const s = [...xs].sort((a, b) => a - b);
  return Math.round(s[Math.min(s.length - 1, Math.ceil((p / 100) * s.length) - 1)]);
};

/** What the probe read, for one phase, as the numbers a typing trial is judged by (ms). Keys under 16 ms are not reported by Event Timing, so they count as 0. */
export function summarizeTyping(raw, phase) {
  const ev = raw.events.filter((e) => e.phase === phase);
  const delay = ev.map((e) => e.procStart - e.start);
  const present = ev.map((e) => e.start + e.dur - e.procEnd);
  const loaf = raw.loaf.filter((f) => f.phase === phase).map((f) => f.ms);
  const slow = raw.slow.filter((s) => s.phase === phase).map((s) => Number(/slow-flush block=\w+ (\d+)ms/.exec(s.text)?.[1] ?? 0));
  return {
    slowKeys: ev.length,
    delayP95: pct(delay, 95) ?? 0,
    delayMax: pct(delay, 100) ?? 0,
    presentP95: pct(present, 95) ?? 0,
    presentMax: pct(present, 100) ?? 0,
    loafOver100: loaf.filter((m) => m > 100).length,
    loafMax: pct(loaf, 100) ?? 0,
    slowFlushes: slow.length,
    slowFlushMax: pct(slow, 100) ?? 0,
  };
}

export function median(xs) {
  return pct(xs, 50);
}

function parseArgs(argv) {
  const get = (k, d) => {
    const i = argv.indexOf(k);
    return i >= 0 ? argv[i + 1] : d;
  };
  return {
    home: resolve(get("--home", "")),
    patch: get("--patch", "") ? resolve(get("--patch", "")) : "",
    out: resolve(get("--out", `typing-backlog-lab-${new Date().toISOString().replace(/[:.]/g, "-")}`)),
    agents: Number(get("--agents", 12)),
    lines: Number(get("--lines", 1400)),
    streaming: Number(get("--streaming", 4)),
    rounds: Number(get("--rounds", 3)),
    loadSecs: Number(get("--load-secs", 20)),
    steadySecs: Number(get("--steady-secs", 10)),
    holdSecs: Number(get("--hold-secs", 0)),
    revealSecs: Number(get("--reveal-secs", 15)),
  };
}

async function typeFor(d, blockId, secs) {
  const sel = `[data-role="pane"][data-blockid="${blockId}"] .agent-input`;
  for (let waited = 0; !(await d.eval(`!!document.querySelector(${JSON.stringify(sel)})`)); waited += 250) {
    if (waited > 60000) throw new Error("the first pane's composer never appeared");
    await sleep(250);
  }
  await d.eval(`document.querySelector(${JSON.stringify(sel)}).focus()`);
  const end = Date.now() + secs * 1000;
  let n = 0;
  while (Date.now() < end) {
    const key = "abcdefghij"[n++ % 10];
    const base = { key, code: `Key${key.toUpperCase()}`, windowsVirtualKeyCode: key.toUpperCase().charCodeAt(0), nativeVirtualKeyCode: key.toUpperCase().charCodeAt(0) };
    await d.session.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base, text: key, unmodifiedText: key });
    await d.session.send("Input.dispatchKeyEvent", { type: "char", key, code: base.code, text: key, unmodifiedText: key });
    await d.session.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
    await sleep(KEY_EVERY_MS);
  }
  await d.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ""; el.dispatchEvent(new InputEvent("input", { bubbles: true })); })()`);
  return n;
}

async function trial(d, args, panes) {
  await d.session.send("Page.enable");
  const { identifier } = await d.session.send("Page.addScriptToEvaluateOnNewDocument", { source: INIT });
  await d.eval(`location.reload()`).catch(() => {});
  await sleep(1500);
  await d.reconnect();
  await pageReady(d);
  const first = panes[0].blockId;
  const keysLoad = await typeFor(d, first, args.loadSecs);
  await sleep(20000);
  await d.eval(`window.__typeLab.setPhase("steady")`);
  await startStreaming(d, panes, args.streaming);
  const keysSteady = await typeFor(d, first, args.steadySecs);
  const raw = await d.eval(`window.__typeLab.read()`);
  await d.session.send("Page.removeScriptToEvaluateOnNewDocument", { identifier }).catch(() => {});
  return { keys: { load: keysLoad, steady: keysSteady }, load: summarizeTyping(raw, "load"), steady: summarizeTyping(raw, "steady") };
}

/** The held-pane trial (see the header): hidden tabs stream while one pane is typed into, then a hidden tab is revealed. */
async function holdTrial(d, args) {
  const tabs = [...new Set(d.agents.map((a) => a.tabId))];
  if (tabs.length < 2) throw new Error("the held-pane trial needs agents on at least two tabs");
  const shown = d.agents.find((a) => a.tabId === tabs[0]);
  const hidden = d.agents.filter((a) => a.tabId !== tabs[0]);
  const reveal = d.agents.find((a) => a.tabId === tabs[1]);
  await d.session.send("Page.enable");
  const { identifier } = await d.session.send("Page.addScriptToEvaluateOnNewDocument", { source: INIT });
  await d.eval(`location.reload()`).catch(() => {});
  await sleep(1500);
  await d.reconnect();
  await pageReady(d);
  await d.eval(`document.querySelector('.tab[data-tab-id="${tabs[0]}"]').click()`);
  await sleep(20000);
  await d.eval(`window.__typeLab.setPhase("hold")`);
  let typing = true;
  const streamer = (async () => {
    while (typing) {
      await d.send(hidden.map((a) => a.blockId), { staggerMs: 200 }).catch(() => {});
      await sleep(12000);
    }
  })();
  const keysHold = await typeFor(d, shown.blockId, args.holdSecs);
  typing = false;
  await d.eval(`window.__typeLab.setPhase("reveal")`);
  const pill = `.tab[data-tab-id="${tabs[1]}"]`;
  const where = await d.eval(`(() => { const r = document.querySelector(${JSON.stringify(pill)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  await d.session.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: where.x, y: where.y });
  await d.session.send("Input.dispatchMouseEvent", { type: "mousePressed", x: where.x, y: where.y, button: "left", clickCount: 1 });
  await d.session.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: where.x, y: where.y, button: "left", clickCount: 1 });
  const keysReveal = await typeFor(d, reveal.blockId, args.revealSecs);
  await streamer;
  const raw = await d.eval(`window.__typeLab.read()`);
  await d.session.send("Page.removeScriptToEvaluateOnNewDocument", { identifier }).catch(() => {});
  return { keys: { hold: keysHold, reveal: keysReveal }, hold: summarizeTyping(raw, "hold"), reveal: summarizeTyping(raw, "reveal") };
}

function tableOf(results) {
  const rows = {};
  for (const [variant, trials] of Object.entries(results)) {
    for (const phase of ["load", "steady", "hold", "reveal"].filter((p) => trials[0][p])) {
      const cols = Object.keys(trials[0][phase]);
      rows[`${variant} ${phase}`] = Object.fromEntries(cols.map((c) => [c, median(trials.map((t) => t[phase][c]))]));
    }
  }
  return rows;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  mkdirSync(args.out, { recursive: true });
  const port = findInstancePort(args.home);
  if (!port) throw new Error(`no running dev build is using ${args.home}`);
  if (args.patch && !existsSync(args.patch)) throw new Error("--patch must name the change as a patch of the tree (git diff base..change -- frontend)");
  const variants = args.patch ? Array.from({ length: args.rounds }, () => ["before", "after"]).flat() : Array.from({ length: args.rounds }, () => "before");
  const script = join(args.home, "typing-lab-conversation.json");
  writeFileSync(script, JSON.stringify(generateConversation({ turns: 40, seed: 1, realistic: true })));
  installScript(args.home, script);
  const d = await connect(port, args.home, join(args.home, "lab-work"));
  await pageReady(d);
  await d.setupAccount();
  await pageReady(d);
  await d.build(args.holdSecs > 0 ? layoutFor(args.agents) : [args.agents]);
  console.log(`dev build on port ${port}, ${d.agents.length} agents`);
  await fillTranscripts(d, args.lines);
  const panes = [...d.agents];

  let applied = false;
  const setVariant = async (variant) => {
    const want = variant === "after";
    if (want !== applied) {
      git(want ? ["apply", args.patch] : ["apply", "-R", args.patch]);
      applied = want;
      await sleep(6000); // Vite picks the files up
    }
  };

  const results = {};
  try {
    for (const variant of variants) {
      await setVariant(variant);
      if ((await d.eval("document.visibilityState")) !== "visible") throw new Error("the lab window is hidden (minimized or covered): it paints no frames");
      const t = args.holdSecs > 0 ? await holdTrial(d, args) : await trial(d, args, panes);
      (results[variant] ??= []).push(t);
      console.log(variant, JSON.stringify(args.holdSecs > 0 ? { hold: t.hold, reveal: t.reveal } : { load: t.load, steady: t.steady }));
      writeFileSync(join(args.out, "typing-backlog-lab.json"), JSON.stringify({ args, port, results }, null, 1));
    }
    const table = tableOf(results);
    writeFileSync(join(args.out, "typing-backlog-lab.json"), JSON.stringify({ args, port, results, table }, null, 1));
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
