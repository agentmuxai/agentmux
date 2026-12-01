#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The typing-under-backlog lab, and the stress driver every typing run uses: how long a key waits, with many agent panes
// loading big transcripts and streaming, before and after a change.
//
// With only --home (and --out) it is the STRESS RUN, the one run a typing candidate is judged on: 10 agents, every one of them
// streaming, one window tab with all the panes visible; 20 s of typing at 100 keys a second into the first pane, then a held
// key (repeat bursts) for 10 s, with the re-run census on (what ran how often per key: resize reports, style writes, DOM
// changes, handlers). It prints one verdict row: the delay and presentation of a key, the long frames, the slow flushes, the
// browser's style recalculations and layouts per key, the census top rows, and whether the panes were busy enough for the
// run to count (a busy median under 90 voids it). A fast rate on purpose: a slow one shows only what already works.
//   node scripts/perf/typing-backlog-lab.mjs --home .dev-home/5302 --out <dir>
// Name a trial flag (--visible-secs, --held-secs, --hold-secs, --load-secs, --steady-secs) and only that trial runs, with the
// older defaults (--agents 10, --streaming 4, --rounds 3).
// --service-writes-per-sec N (stress run and --visible-secs/--held-secs trials): the window also makes N service calls a second
// while the keys are typed, each a meta write on the last pane's block, so srv sends every window a batched object update
// (`waveobj:batchedupdates`) each time, as it does for any service call that changes objects. For a change to what such a
// frame costs: without the flag a typing run may see none.
//
// The older trials, for the A/B of a patch:
//   node scripts/perf/typing-backlog-lab.mjs --home .dev-home/5302 [--patch <change.patch>] [--agents 12]
//        [--lines 1400] [--streaming 4] [--rounds 3] [--load-secs 20] [--steady-secs 10] [--out DIR]
//   node scripts/perf/typing-backlog-lab.mjs --home .dev-home/5302 --hold-secs 60 [--reveal-secs 15] [--patch ...] [...]
//
// Drives a `task dev` build on its own isolated home over CDP (never the machine's own instance), as
// minimize-click-lab.mjs does: one window tab of --agents scripted agents, each given a transcript of --lines lines. A trial:
//   1. reload the page (every pane replays its transcript: the backlog), with the probe installed before the page's own
//      scripts, and type at --keys-per-sec (Input.dispatchKeyEvent, so the browser times each as input) for --load-secs;
//   2. wait for the replay to settle, give --streaming agents a turn, and type again for --steady-secs.
// (The typing pace of every phase is --keys-per-sec, 100 by default.)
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

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { findInstancePort } from "../dev-seed.mjs";
import { DEFAULT_KEYS_PER_SEC, typeAtRate, typeHeld } from "./type-into-pane.mjs";
import { CENSUS_INIT, formatCensus, summarizeCensus, summarizeLayers } from "./rerun-census.mjs";
import { generateConversation } from "./memory-lab/lib/conversation.mjs";
import { connect, installScript, layoutFor } from "./memory-lab/lib/driver.mjs";
import { fillTranscripts, git, pageReady, startStreaming } from "./minimize-click-lab.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// The typing pace of every phase is --keys-per-sec, 100 by default (type-into-pane.mjs says why: a fast rate exposes the bottleneck, a slow one hides it).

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
      for (const e of list.getEntries()) {
        const row = { phase: lab.phase, start: e.startTime, ms: e.duration };
        if (e.duration > 100) {
          row.renderMs = e.renderStart ? Math.max(0, e.startTime + e.duration - e.renderStart) : 0;
          row.styleMs = e.styleAndLayoutStart ? Math.max(0, e.startTime + e.duration - e.styleAndLayoutStart) : 0;
          row.scripts = (e.scripts ?? []).map((x) => ({ t: x.invokerType, i: x.invoker, f: x.sourceFunctionName, u: String(x.sourceURL ?? "").split("/").slice(-2).join("/").slice(0, 80), d: Math.round(x.duration), fl: Math.round(x.forcedStyleAndLayoutDuration ?? 0) }));
        }
        lab.loaf.push(row);
      }
    }).observe({ type: "long-animation-frame", buffered: true });
  } catch {}
  const warn = console.warn.bind(console);
  console.warn = (...a) => {
    const s = String(a[0] ?? "");
    if (s.includes("[perf] slow-flush")) lab.slow.push({ phase: lab.phase, text: s });
    return warn(...a);
  };
  lab.setPhase = (p) => { lab.phase = p; };
  lab.nodes = {};
  lab.countNodes = () => {
    const kind = (n) => (n.nodeType === 3 ? "text" : n.nodeType === 1 ? (n.classList && n.classList.contains("sh-tok") ? "sh-tok" : "element") : "other");
    new MutationObserver((records) => {
      const ph = (lab.nodes[lab.phase] = lab.nodes[lab.phase] || {});
      for (const r of records) {
        for (const n of r.addedNodes) { const k = "added " + kind(n); ph[k] = (ph[k] || 0) + 1; }
        for (const n of r.removedNodes) { const k = "removed " + kind(n); ph[k] = (ph[k] || 0) + 1; }
      }
    }).observe(document.documentElement, { childList: true, subtree: true });
  };
  // Layout reads: every call that can force a layout is timed, and one that took 1 ms or more is kept by its caller (the two
  // frames above the wrapper), per phase. A call that finds the layout current is cheap and not kept.
  lab.reads = {};
  const note = (name, d) => {
    const frames = (new Error().stack || "").split(String.fromCharCode(10)).slice(1).filter((l) => !/__probe|at note/.test(l)).slice(0, 2).map((l) => { const t = l.trim().replace(/^at /, ""); const i = t.indexOf(" ("); const fn = i > 0 ? t.slice(0, i) : ""; const loc = (i > 0 ? t.slice(i + 2) : t).replace(/[)]$/, "").replace(/https?:[/][/][^/]*/, ""); return (fn ? fn + "@" : "") + loc.slice(-70); });
    const key = name + " <- " + frames.join(" | ");
    const ph = (lab.reads[lab.phase] = lab.reads[lab.phase] || {});
    const c = (ph[key] = ph[key] || { ms: 0, n: 0, worst: 0 });
    c.ms += d; c.n++; c.worst = Math.max(c.worst, d);
  };
  const wrapMethod = (proto, name) => {
    const orig = proto[name];
    if (typeof orig !== "function") return;
    proto[name] = function __probe() { const t = performance.now(); try { return orig.apply(this, arguments); } finally { const d = performance.now() - t; if (d >= 1) note(name + "()", d); } };
  };
  const wrapGetter = (proto, name, alsoSet) => {
    const desc = Object.getOwnPropertyDescriptor(proto, name);
    if (!desc || !desc.get) return;
    const get = desc.get, set = desc.set;
    Object.defineProperty(proto, name, {
      configurable: true, enumerable: desc.enumerable,
      get: function __probe() { const t = performance.now(); try { return get.call(this); } finally { const d = performance.now() - t; if (d >= 1) note(name, d); } },
      set: set && alsoSet ? function __probe(v) { const t = performance.now(); try { set.call(this, v); } finally { const d = performance.now() - t; if (d >= 1) note(name + "=", d); } } : set,
    });
  };
  if (!window.__noReadProbe) {
    for (const n of ["clientHeight", "clientWidth", "clientTop", "clientLeft", "scrollHeight", "scrollWidth", "scrollLeft"]) wrapGetter(Element.prototype, n);
    wrapGetter(Element.prototype, "scrollTop", true);
    for (const n of ["offsetHeight", "offsetWidth", "offsetTop", "offsetLeft", "innerText"]) wrapGetter(HTMLElement.prototype, n);
    for (const n of ["getBoundingClientRect", "getClientRects", "scrollIntoView"]) wrapMethod(Element.prototype, n);
    wrapMethod(HTMLElement.prototype, "focus");
    wrapMethod(Range.prototype, "getBoundingClientRect");
  }
  // Busy sampler: a pane is busy when its DOM changed (outside the composer) in the last 2 s.
  lab.last = {}; lab.els = {}; lab.watched = []; lab.keysBusy = []; lab.samples = [];
  const BUSY_MS = 2000;
  const busyNow = () => { const t = performance.now(); return lab.watched.filter((id) => t - (lab.last[id] ?? -1e9) < BUSY_MS).length; };
  lab.quiet = (ms) => { const t = performance.now(); return lab.watched.filter((id) => t - (lab.last[id] ?? -1e9) >= ms); };
  lab.busyNow = busyNow;
  lab.idleFor = (ms) => { const t = performance.now(); const recent = lab.samples.filter((x) => t - x.t <= ms); return recent.length >= 2 && recent.every((x) => x.busy * 2 < x.total); };
  lab.watch = (ids) => {
    lab.watched = ids;
    const attach = () => {
      for (const id of ids) {
        const el = document.querySelector('[data-role="pane"][data-blockid="' + id + '"]');
        if (!el || lab.els[id] === el) continue;
        lab.els[id] = el;
        new MutationObserver((muts) => {
          for (const m of muts) {
            const node = m.target.nodeType === 1 ? m.target : m.target.parentElement;
            if (node && node.closest && node.closest(".agent-input")) continue;
            lab.last[id] = performance.now();
            break;
          }
        }).observe(el, { childList: true, subtree: true, characterData: true });
      }
    };
    attach();
    setInterval(attach, 500);
    setInterval(() => lab.samples.push({ phase: lab.phase, t: performance.now(), busy: busyNow(), total: ids.length }), 500);
    window.addEventListener("keydown", () => lab.keysBusy.push({ phase: lab.phase, t: performance.now(), busy: busyNow(), total: ids.length }), true);
  };
  lab.read = () => ({ events: lab.events, loaf: lab.loaf, slow: lab.slow, keys: lab.keys ?? { load: 0, steady: 0 }, keysBusy: lab.keysBusy, samples: lab.samples, reads: lab.reads, nodes: lab.nodes });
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
    loafOver250: loaf.filter((m) => m > 250).length,
    loafMax: pct(loaf, 100) ?? 0,
    slowFlushes: slow.length,
    slowFlushMax: pct(slow, 100) ?? 0,
  };
}

/** Busy panes' share of the watched ones, per keystroke (percent), and the longest stretch with no pane busy (ms). A phase is valid when the median keystroke saw at least half busy and no 5 s stretch was quiet. */
export const MIN_BUSY_MEDIAN = 50;
/** The visible-tab trial (all panes side by side on the typed pane's tab): nearly all busy at nearly every key. */
export const MIN_BUSY_MEDIAN_VISIBLE = 90;
export const MAX_QUIET_GAP_MS = 5000;
/** An arm whose held phase had a busy median under this percent saw an idle page: the run stops (the streamer has died). */
export const IDLE_STOP_BUSY = 50;
export function summarizeBusy(raw, phase, minMedian = MIN_BUSY_MEDIAN) {
  const keys = (raw.keysBusy ?? []).filter((k) => k.phase === phase);
  const share = keys.map((k) => (k.total > 0 ? (100 * k.busy) / k.total : 0));
  const samples = (raw.samples ?? []).filter((x) => x.phase === phase).sort((a, b) => a.t - b.t);
  let gap = 0;
  let from = null;
  for (const x of samples) {
    if (x.busy === 0) {
      from ??= x.t;
      gap = Math.max(gap, x.t - from);
    } else from = null;
  }
  const busyMedian = pct(share, 50) ?? 0;
  const busyP10 = pct(share, 10) ?? 0;
  const valid = keys.length > 0 && busyMedian >= minMedian && gap < MAX_QUIET_GAP_MS ? 1 : 0;
  return { busyMedian, busyP10, quietGapMax: Math.round(gap), valid };
}

/**
 * What ran inside a phase's long frames (over 100 ms): the totals (frame, script, forced style and layout, render) and the
 * scripts by total ms ("type:invoker function@file"), the top `n` with their share of the frames' time.
 */
export function summarizeScripts(raw, phase, n = 5) {
  const frames = raw.loaf.filter((x) => x.phase === phase && x.scripts);
  const byKey = new Map();
  let frameMs = 0;
  let scriptMs = 0;
  let forcedMs = 0;
  let renderMs = 0;
  for (const fr of frames) {
    frameMs += fr.ms;
    renderMs += fr.renderMs ?? 0;
    for (const x of fr.scripts) {
      scriptMs += x.d;
      forcedMs += x.fl;
      const key = `${x.t}:${x.i || "-"} ${x.f || "-"}@${x.u || "-"}`;
      const cur = byKey.get(key) ?? { key, ms: 0, forcedMs: 0, calls: 0 };
      cur.ms += x.d;
      cur.forcedMs += x.fl;
      cur.calls++;
      byKey.set(key, cur);
    }
  }
  const top = [...byKey.values()]
    .sort((a, b) => b.ms - a.ms)
    .slice(0, n)
    .map((x) => ({ ...x, share: frameMs > 0 ? Math.round((100 * x.ms) / frameMs) : 0 }));
  return { frames: frames.length, frameMs: Math.round(frameMs), scriptMs, forcedMs, renderMs: Math.round(renderMs), top };
}

/** The slow layout reads of a phase, by caller: the top `n` by total ms, each { key, ms, n, worst }, with the phase's total. */
export function summarizeReads(raw, phase, n = 8) {
  const rows = Object.entries(raw.reads?.[phase] ?? {}).map(([key, v]) => ({ key, ms: Math.round(v.ms), n: v.n, worst: Math.round(v.worst) }));
  rows.sort((a, b) => b.ms - a.ms);
  return { totalMs: rows.reduce((a, r) => a + r.ms, 0), calls: rows.reduce((a, r) => a + r.n, 0), top: rows.slice(0, n) };
}

/**
 * The renderer main thread's rendering work in a DevTools trace: for each of Layout, UpdateLayoutTree, PrePaint, Paint, Layerize,
 * UpdateLayer and Commit the count, total ms and longest ms; for Layout also how much of the tree it laid out (dirty objects
 * against all objects, and how many were partial); for UpdateLayoutTree the elements it recalculated; and RunTask in all
 * (the main thread's busy time). `events` is the trace's event list.
 */
export function summarizeTrace(events) {
  const mainTids = new Set();
  for (const e of events) if (e.ph === "M" && e.name === "thread_name" && e.args?.name === "CrRendererMain") mainTids.add(e.pid + ":" + e.tid);
  const NAMES = ["RunTask", "Layout", "UpdateLayoutTree", "PrePaint", "Paint", "Layerize", "UpdateLayer", "Commit"];
  const by = Object.fromEntries(NAMES.map((n) => [n, { count: 0, ms: 0, max: 0 }]));
  const layout = { dirty: 0, total: 0, partial: 0, over5ms: [] };
  let styleElements = 0;
  for (const e of events) {
    if (e.ph !== "X" || !by[e.name] || !mainTids.has(e.pid + ":" + e.tid)) continue;
    const ms = (e.dur ?? 0) / 1000;
    const row = by[e.name];
    row.count++;
    row.ms += ms;
    row.max = Math.max(row.max, ms);
    if (e.name === "Layout") {
      const b = e.args?.beginData ?? {};
      layout.dirty += b.dirtyObjects ?? 0;
      layout.total += b.totalObjects ?? 0;
      if (b.partialLayout) layout.partial++;
      if (ms >= 5) layout.over5ms.push({ ms: Math.round(ms), dirty: b.dirtyObjects ?? 0, total: b.totalObjects ?? 0, partial: b.partialLayout ? 1 : 0 });
    }
    if (e.name === "UpdateLayoutTree") styleElements += e.args?.elementCount ?? 0;
  }
  for (const r of Object.values(by)) {
    r.ms = Math.round(r.ms);
    r.max = Math.round(r.max);
  }
  layout.over5ms.sort((a, b) => b.ms - a.ms);
  return { threads: mainTids.size, by, layout: { ...layout, over5ms: layout.over5ms.slice(0, 10) }, styleElements };
}

/** What made the browser recalculate style, from the trace's invalidation events: counted by event, reason, what changed (class, attribute, id, pseudo) and element name. */
export function noteInvalidation(map, e) {
  if (map.size > 5000 && !map.has("")) return;
  const d = e.args?.data ?? {};
  const what = d.changedClass ? "class:" + d.changedClass : d.changedAttribute ? "attr:" + d.changedAttribute : d.changedId ? "id:" + d.changedId : d.changedPseudo ? "pseudo:" + d.changedPseudo : d.extraData ? String(d.extraData).slice(0, 60) : "";
  const key = `${String(e.name).replace("InvalidationTracking", "")} ${d.reason ?? "-"} ${what} <${d.nodeName ?? ""}>`;
  map.set(key, (map.get(key) ?? 0) + 1);
}

/** Per selector: the time spent matching it and the attempts (the trace's selector stats, elapsed in ns). */
export function noteSelectors(map, timings) {
  for (const t of timings) {
    const key = String(t.selector ?? "?").slice(0, 140);
    const cur = map.get(key) ?? { ms: 0, attempts: 0, matches: 0 };
    cur.ms += (t.elapsed ?? 0) / 1e6;
    cur.attempts += t.match_attempts ?? 0;
    cur.matches += t.match_count ?? 0;
    map.set(key, cur);
  }
}

export function topOf(map, n, by) {
  return [...map.entries()].map(([key, v]) => (typeof v === "number" ? { key, count: v } : { key, ...v, ms: Math.round(v.ms) })).sort((a, b) => (by(b) - by(a))).slice(0, n);
}

/** The page's composited layers right now (DevTools LayerTree): size, what promoted each, and its element. Empty when the browser does not answer. */
async function layerInventory(d) {
  const layers = await new Promise((resolve) => {
    const done = (v) => { d.session.off("LayerTree.layerTreeDidChange", on); resolve(v); };
    const on = (p) => { if (Array.isArray(p.layers)) done(p.layers); };
    d.session.on("LayerTree.layerTreeDidChange", on);
    d.session.send("LayerTree.enable").catch(() => done([]));
    setTimeout(() => done([]), 8000);
  });
  const out = [];
  for (const l of layers.slice(0, 600)) {
    let reasons = [];
    let node;
    try { reasons = (await d.session.send("LayerTree.compositingReasons", { layerId: l.layerId })).compositingReasons ?? []; } catch {}
    try {
      if (l.backendNodeId) {
        const n = (await d.session.send("DOM.describeNode", { backendNodeId: l.backendNodeId })).node;
        const cls = (n.attributes ?? []).find((x, i, a) => a[i - 1] === "class");
        node = n.nodeName.toLowerCase() + (cls ? "." + cls.trim().split(/s+/)[0] : "");
      }
    } catch {}
    out.push({ width: l.width, height: l.height, reasons, node });
  }
  await d.session.send("LayerTree.disable").catch(() => {});
  return out;
}

/** Records a DevTools trace of the timeline while `work` runs and returns `summarizeTrace` of it (events are summed as they arrive, not kept). */
async function traceWhile(d, work, deep = false) {
  const events = [];
  const inval = new Map();
  const selectors = new Map();
  const onData = (p) => {
    for (const e of p.value ?? []) {
      if (e.ph === "M" || (e.ph === "X" && (e.dur ?? 0) >= 100)) events.push(e);
      if (deep && /InvalidationTracking$/.test(e.name ?? "")) noteInvalidation(inval, e);
      const st = e.args?.selector_stats?.selector_timings;
      if (deep && Array.isArray(st)) noteSelectors(selectors, st);
    }
  };
  d.session.on("Tracing.dataCollected", onData);
  const complete = new Promise((resolve) => d.session.on("Tracing.tracingComplete", resolve));
  await d.session.send("Tracing.start", { traceConfig: { recordMode: "recordContinuously", includedCategories: ["devtools.timeline", "disabled-by-default-devtools.timeline", ...(deep ? ["disabled-by-default-devtools.timeline.invalidationTracking", "disabled-by-default-blink.debug"] : [])] }, transferMode: "ReportEvents" });
  let result;
  try {
    result = await work();
  } finally {
    await d.session.send("Tracing.end");
    await complete;
    d.session.off("Tracing.dataCollected", onData);
  }
  const trace = summarizeTrace(events);
  if (deep) trace.deep = { invalidations: topOf(inval, 25, (x) => x.count), invalidationKinds: inval.size, selectors: topOf(selectors, 20, (x) => x.ms), selectorsSeen: selectors.size };
  return { result, trace };
}

export function median(xs) {
  return pct(xs, 50);
}

/** Flags that choose a trial of their own; without any of them the run is the stress run (see the header). */
const TRIAL_FLAGS = ["--visible-secs", "--held-secs", "--hold-secs", "--load-secs", "--steady-secs"];

export function parseArgs(argv) {
  const get = (k, d) => {
    const i = argv.indexOf(k);
    return i >= 0 ? argv[i + 1] : d;
  };
  const stress = !TRIAL_FLAGS.some((k) => argv.includes(k));
  const agents = Number(get("--agents", 10));
  return {
    home: resolve(get("--home", "")),
    patch: get("--patch", "") ? resolve(get("--patch", "")) : "",
    out: resolve(get("--out", `typing-backlog-lab-${new Date().toISOString().replace(/[:.]/g, "-")}`)),
    agents,
    lines: Number(get("--lines", 1400)),
    streaming: Number(get("--streaming", stress ? agents : 4)),
    rounds: Number(get("--rounds", stress ? 1 : 3)),
    stress,
    loadSecs: Number(get("--load-secs", 20)),
    steadySecs: Number(get("--steady-secs", 10)),
    holdSecs: Number(get("--hold-secs", 0)),
    visibleSecs: Number(get("--visible-secs", stress ? 20 : 0)),
    heldSecs: Number(get("--held-secs", stress ? 10 : 0)),
    countNodes: argv.includes("--count-nodes"),
    cssFiles: get("--css-files", "").split(",").filter(Boolean).map((p) => resolve(p)),
    trace: argv.includes("--trace") || argv.includes("--trace-deep"),
    traceDeep: argv.includes("--trace-deep"),
    probeRates: get("--probe-rates", "").split(",").map(Number).filter((n) => n > 0),
    revealSecs: Number(get("--reveal-secs", 15)),
    keysPerSec: Number(get("--keys-per-sec", DEFAULT_KEYS_PER_SEC)),
    port: Number(get("--port", 0)),
    claudeVersion: get("--claude-version", ""),
    census: stress || argv.includes("--census"),
    idleAbortMs: Number(get("--idle-abort-ms", 5000)),
    traceVisible: argv.includes("--trace-visible"),
    noStream: argv.includes("--no-stream"),
    layers: argv.includes("--layers"),
    serviceWritesPerSec: Math.max(0, Number(get("--service-writes-per-sec", 0)) || 0),
  };
}

/** The page expression of the `n`th service write: a meta write on `blockId`'s block, a new value each time, sent and not waited for. */
export function serviceWriteExpr(n, blockId) {
  const args = ["block:" + blockId, { "lab:tick": n }];
  return `(void MOS.callBackendService("object", "UpdateObjectMeta", ${JSON.stringify(args)}).catch(() => {}), 1)`;
}

/**
 * Types at `hz` keys a second for `secs` on the clock (type-into-pane.mjs's typeAtRate) and returns the keys sent. `idleAbort` (ms): stop
 * typing, with an error, when no more than half the watched panes were busy for that long. `proof`, when given, gets the composer's length
 * once a second and what the driver did: { asked, sent, acked, secs, catchUpMs }, to be set against what the page received.
 */
async function typeFor(d, blockId, secs, hz, idleAbort = 0, proof = null) {
  const sel = `[data-role="pane"][data-blockid="${blockId}"] .agent-input`;
  for (let waited = 0; !(await d.eval(`!!document.querySelector(${JSON.stringify(sel)})`)); waited += 250) {
    if (waited > 60000) throw new Error("the first pane's composer never appeared");
    await sleep(250);
  }
  const p = proof ?? { chars: [] };
  const io = { send: (m, params) => d.session.send(m, params), evaluate: (e) => d.eval(e) };
  const r = await typeAtRate(io, {
    sel,
    secs,
    hz,
    guard: async (sample) => {
      p.chars.push({ keys: sample.sent, chars: sample.chars });
      if (p.shot && !p.shotTaken && sample.sent >= 100) {
        p.shotTaken = true;
        const { data } = await d.session.send("Page.captureScreenshot", { format: "png" });
        writeFileSync(p.shot, Buffer.from(data, "base64"));
      }
      if (idleAbort > 0 && (await d.eval(`window.__typeLab.idleFor(${idleAbort})`))) {
        throw new Error(`the panes went idle for ${idleAbort} ms: typing stopped, this run is not valid`);
      }
    },
  });
  p.chars.push({ keys: r.keys, chars: r.finalChars });
  p.rate = { asked: hz, sent: r.keys, acked: r.acked, secs, catchUpMs: r.catchUpMs };
  return r.keys;
}

async function trial(d, args, panes) {
  await d.session.send("Page.enable");
  const { identifier } = await d.session.send("Page.addScriptToEvaluateOnNewDocument", { source: INIT });
  await d.eval(`location.reload()`).catch(() => {});
  await sleep(1500);
  await d.reconnect();
  await pageReady(d);
  const first = panes[0].blockId;
  const keysLoad = await typeFor(d, first, args.loadSecs, args.keysPerSec);
  await sleep(20000);
  await d.eval(`window.__typeLab.setPhase("steady")`);
  await startStreaming(d, panes, args.streaming);
  const keysSteady = await typeFor(d, first, args.steadySecs, args.keysPerSec);
  const raw = await d.eval(`window.__typeLab.read()`);
  await d.session.send("Page.removeScriptToEvaluateOnNewDocument", { identifier }).catch(() => {});
  return { keys: { load: keysLoad, steady: keysSteady }, load: summarizeTyping(raw, "load"), steady: summarizeTyping(raw, "steady") };
}

function reportReads(label, reads) {
  console.log(`  ${label}: slow layout reads (1 ms or more): ${reads.calls} calls, ${reads.totalMs} ms; by caller:`);
  for (const x of reads.top.slice(0, 5)) console.log(`    ${x.ms} ms x${x.n} (worst ${x.worst})  ${x.key}`);
}

function reportScripts(label, scripts) {
  console.log(`  ${label}: long frames over 100 ms: ${scripts.frames}, ${scripts.frameMs} ms in all: scripts ${scripts.scriptMs} ms (forced layout ${scripts.forcedMs}), render ${scripts.renderMs} ms`);
  for (const x of scripts.top.slice(0, 3)) console.log(`    ${x.ms} ms (${x.share}%) x${x.calls}  ${x.key}`);
}


/**
 * The held-pane trial (see the header): every pane streams all the time, the shown tab's and the hidden tabs', the typed pane included.
 * A pane whose turn went quiet is sent the next message at once (the streamer), so there is no burst and then quiet. Typing starts only
 * once half the panes are busy, runs at five keys a second for the whole phase, and each keystroke records how many panes were busy.
 * Then a hidden tab is shown (the streamer still running) and a key is typed into it.
 */
async function holdTrial(d, args, css = null) {
  const tabs = [...new Set(d.agents.map((a) => a.tabId))];
  const visible = args.visibleSecs > 0 || args.heldSecs > 0;
  if (!visible && tabs.length < 2) throw new Error("the held-pane trial needs agents on at least two tabs");
  const shown = d.agents.find((a) => a.tabId === tabs[0]);
  const reveal = visible ? undefined : d.agents.find((a) => a.tabId === tabs[1]);
  const need = visible ? Math.ceil((MIN_BUSY_MEDIAN_VISIBLE / 100) * d.agents.length) : Math.ceil(d.agents.length / 2);
  const all = d.agents.map((a) => a.blockId);
  await d.session.send("Page.enable");
  const { identifier } = await d.session.send("Page.addScriptToEvaluateOnNewDocument", { source: INIT });
  const censusScript = args.census ? (await d.session.send("Page.addScriptToEvaluateOnNewDocument", { source: CENSUS_INIT })).identifier : null;
  await d.eval(`location.reload()`).catch(() => {});
  await sleep(1500);
  await d.reconnect();
  await pageReady(d);
  await d.eval(`document.querySelector('.tab[data-tab-id="${tabs[0]}"]').click()`);
  await sleep(2000);
  await d.eval(`window.__typeLab.watch(${JSON.stringify(all)})`);
  if (args.countNodes) await d.eval(`window.__typeLab.countNodes()`);
  if (css) await d.eval(`(() => { const el = document.createElement("style"); el.id = "lab-css"; el.textContent = ${JSON.stringify(css)}; document.head.appendChild(el); })()`);
  const lastSent = {};
  // --no-stream: the control run. Every pane is loaded and idle; typing starts at once and nothing stops it for idleness.
  let streaming = !args.noStream;
  const streamer = (async () => {
    while (streaming) {
      const quiet = await d.eval(`window.__typeLab.quiet(3000)`).catch(() => []);
      const due = quiet.filter((id) => Date.now() - (lastSent[id] ?? 0) > 6000);
      for (const id of due) lastSent[id] = Date.now();
      if (due.length) await d.send(due, { staggerMs: 100 }).catch(() => {});
      await sleep(500);
    }
  })();
  // --service-writes-per-sec: started with the typing, stopped with the run.
  let writing = false;
  let serviceWrites = 0;
  let writer = Promise.resolve();
  const startServiceWrites = () => {
    if (!(args.serviceWritesPerSec > 0) || writing) return;
    writing = true;
    writer = (async () => {
      while (writing) {
        await d.eval(serviceWriteExpr(serviceWrites++, d.agents.at(-1).blockId)).catch(() => {});
        await sleep(1000 / args.serviceWritesPerSec);
      }
    })();
  };
  try {
    // The precondition: typing waits until at least half the panes are busy, and the run fails if they never are.
    let steady = args.noStream ? 3 : 0;
    for (let waited = 0; steady < 3; waited += 500) {
      if (waited > 60000) throw new Error(`fewer than ${need} of ${all.length} panes were busy after 60 s: the stream did not start, no typing was done`);
      const busy = await d.eval(`window.__typeLab.busyNow()`);
      if (waited % 5000 === 0) console.log(`  waiting for ${need} of ${all.length} panes to be busy: ${busy} are (${Math.round(waited / 1000)} s)`);
      steady = busy >= need ? steady + 1 : 0;
      await sleep(500);
    }
    // The control run's precondition, the mirror of the one above: every pane IDLE (no DOM change outside the composer) for 10 s
    // before typing, or the run fails. Without it a pane still finishing the fill's turn reads as a typing cost.
    if (args.noStream) {
      let quiet = 0;
      for (let waited = 0; quiet < 20; waited += 500) {
        if (waited > 180000) throw new Error("the panes were still busy after 180 s: no idle control could be run, no typing was done");
        const busy = await d.eval(`window.__typeLab.busyNow()`);
        if (waited % 10000 === 0) console.log(`  waiting for every pane to be idle: ${busy} of ${all.length} are busy (${Math.round(waited / 1000)} s)`);
        quiet = busy === 0 ? quiet + 1 : 0;
        await sleep(500);
      }
      console.log("  all panes idle for 10 s: typing starts");
    }
    if (args.layers) {
      const inv = summarizeLayers(await layerInventory(d));
      console.log(`  layers: ${inv.count} composited layers; by reason: ${inv.byReason.map(([r, n]) => `${r} ${n}`).join(", ")}`);
      console.log(`  layers by element: ${inv.byNode.map(([k, n]) => `${k} ${n}`).join("; ")}`);
      for (const b of inv.biggest) console.log(`    ${b.size}  ${b.node}  ${b.reasons.join(",")}`);
    }
    if (visible) {
      const out = { keys: {}, proof: {}, scripts: {} };
      startServiceWrites();
      const sel = `[data-role="pane"][data-blockid="${shown.blockId}"] .agent-input`;
      if (args.visibleSecs > 0) {
        await d.eval(`window.__typeLab.setPhase("visible")`);
        const proof = { chars: [], shot: join(args.out, `typing-${Date.now()}.png`) };
        const counters = async () => {
          const { metrics } = await d.session.send("Performance.getMetrics");
          const m = Object.fromEntries(metrics.map((x) => [x.name, x.value]));
          return { styleRecalcs: m.RecalcStyleCount ?? 0, layouts: m.LayoutCount ?? 0 };
        };
        await d.session.send("Performance.enable");
        const before = await counters();
        let keys;
        if (args.traceVisible) {
          // A DevTools trace of the typing itself (keep --visible-secs short: the trace of a busy window is large).
          const t = await traceWhile(d, () => typeFor(d, shown.blockId, args.visibleSecs, args.keysPerSec, args.noStream ? 0 : args.idleAbortMs, proof), args.traceDeep);
          keys = t.result;
          out.trace = t.trace;
          console.log(`  steady trace: main thread ${JSON.stringify(t.trace.by)}; layout laid out ${t.trace.layout.dirty} of ${t.trace.layout.total} objects; style recalculated ${t.trace.styleElements} elements`);
          if (t.trace.deep) {
            console.log(`  style invalidations by cause (${t.trace.deep.invalidationKinds} kinds):`);
            for (const x of t.trace.deep.invalidations.slice(0, 15)) console.log(`    x${x.count}  ${x.key}`);
            console.log(`  selectors by match time (${t.trace.deep.selectorsSeen} seen):`);
            for (const x of t.trace.deep.selectors.slice(0, 15)) console.log(`    ${x.ms} ms  ${x.attempts} attempts  ${x.matches} matches  ${x.key}`);
          }
        } else keys = await typeFor(d, shown.blockId, args.visibleSecs, args.keysPerSec, args.noStream ? 0 : args.idleAbortMs, proof);
        const after = await counters();
        const perKey = (n) => (keys > 0 ? Math.round((n / keys) * 100) / 100 : 0);
        const recalcsPerKey = perKey(after.styleRecalcs - before.styleRecalcs);
        const layoutsPerKey = perKey(after.layouts - before.layouts);
        console.log(`  browser counters over the typing: ${after.styleRecalcs - before.styleRecalcs} style recalculations (${recalcsPerKey} a key), ${after.layouts - before.layouts} layouts (${layoutsPerKey} a key)`);
        const raw = await d.eval(`window.__typeLab.read()`);
        if (args.census) {
          const census = await d.eval(`JSON.stringify(window.__census ?? null)`).then((j) => JSON.parse(j));
          const sum = summarizeCensus(census, "visible", { keys, panes: d.agents.length, metrics: { styleRecalcs: after.styleRecalcs - before.styleRecalcs, layouts: after.layouts - before.layouts } });
          for (const line of formatCensus(sum)) console.log(line);
          const ph = await d.eval(`JSON.stringify(window.__census.describe ? window.__census.describe("#placeholder") : null)`).then((j) => JSON.parse(j)).catch(() => null);
          if (ph) console.log(`  census: #placeholder elements: ${ph.count}; first: ${JSON.stringify(ph.first)}`);
          writeFileSync(join(args.out, `census-${Date.now()}.json`), JSON.stringify({ census, summary: sum }, null, 1));
        }
        const grew = proof.chars.length > 1 && proof.chars.at(-1).chars > proof.chars[0].chars ? 1 : 0;
        const received = (raw.keysBusy ?? []).filter((k) => k.phase === "visible").length;
        if (proof.rate) {
          const per = (n) => Math.round(n / args.visibleSecs);
          const r = proof.rate;
          console.log(`  driver: asked ${r.asked} keys a second; sent ${r.sent} (${per(r.sent)} a second), the page received ${received} keydown events (${per(received)} a second), ${r.acked} acknowledged, composer showed all of them ${r.catchUpMs ?? "never"} ms after the last key${received < 0.9 * r.sent ? "; THE PAGE RECEIVED UNDER 90% OF WHAT WAS SENT: the rate is not valid" : ""}`);
          proof.received = received;
        }
        console.log(`  steady (${args.keysPerSec} keys a second): typed ${keys} keys; the composer held ${proof.chars.at(-1)?.chars ?? "?"} characters at the last probe; screenshot ${proof.shot}`);
        const busy = summarizeBusy(raw, "visible", MIN_BUSY_MEDIAN_VISIBLE);
        out.keys.visible = keys;
        out.proof.visible = proof.chars;
        out.scripts.visible = summarizeScripts(raw, "visible");
        out.reads = { ...out.reads, visible: summarizeReads(raw, "visible") };
        reportReads("steady", out.reads.visible);
        out.visible = { ...summarizeTyping(raw, "visible"), ...busy, recalcsPerKey, layoutsPerKey, valid: busy.valid && grew };
        reportScripts("steady", out.scripts.visible);
      }
      if (args.heldSecs > 0) {
        await d.eval(`window.__typeLab.setPhase("held")`);
        const io = { send: (m, p) => d.session.send(m, p), evaluate: (e) => d.eval(e) };
        const guard = async () => {
          if (await d.eval(`window.__typeLab.idleFor(5000)`)) throw new Error("the panes went idle for 5000 ms: typing stopped, this run is not valid");
        };
        let held;
        if (args.trace) {
          const t = await traceWhile(d, () => typeHeld(io, { sel, windowSecs: args.heldSecs, guard }), args.traceDeep);
          held = t.result;
          out.trace = t.trace;
          console.log(`  held trace: main thread ${JSON.stringify(t.trace.by)}; layout laid out ${t.trace.layout.dirty} of ${t.trace.layout.total} objects, ${t.trace.layout.partial} of ${t.trace.by.Layout.count} partial; style recalculated ${t.trace.styleElements} elements`);
          if (t.trace.deep) {
            console.log(`  style invalidations by cause (${t.trace.deep.invalidationKinds} kinds):`);
            for (const x of t.trace.deep.invalidations.slice(0, 8)) console.log(`    x${x.count}  ${x.key}`);
            console.log(`  selectors by match time (${t.trace.deep.selectorsSeen} seen):`);
            for (const x of t.trace.deep.selectors.slice(0, 8)) console.log(`    ${x.ms} ms  ${x.attempts} attempts  ${x.key}`);
          }
        } else held = await typeHeld(io, { sel, windowSecs: args.heldSecs, guard });
        const shot = join(args.out, `held-${Date.now()}.png`);
        const { data } = await d.session.send("Page.captureScreenshot", { format: "png" });
        writeFileSync(shot, Buffer.from(data, "base64"));
        const raw = await d.eval(`window.__typeLab.read()`);
        const busy = summarizeBusy(raw, "held", MIN_BUSY_MEDIAN_VISIBLE);
        const grew = held.samples.length > 1 && held.samples.at(-1).chars > held.samples[0].chars ? 1 : 0;
        console.log(`  held key: sent ${held.keys} keys in bursts ${held.bursts.map((x) => `${x.sent} (catch-up ${x.catchUpMs ?? "never"} ms)`).join(", ")}; composer lag at most ${held.lagMax} keys; screenshot ${shot}`);
        out.keys.held = held.keys;
        out.proof.held = { samples: held.samples, bursts: held.bursts };
        out.scripts.held = summarizeScripts(raw, "held");
        out.reads = { ...out.reads, held: summarizeReads(raw, "held") };
        reportReads("held", out.reads.held);
        if (args.countNodes) {
          out.nodes = raw.nodes?.held ?? {};
          console.log(`  held DOM nodes: ${JSON.stringify(out.nodes)}`);
        }
        out.held = { ...summarizeTyping(raw, "held"), ...busy, lagMax: held.lagMax, catchUpMax: held.catchUpMax, valid: busy.valid && grew };
        // The streamer has stopped feeding the panes (a few kept moving, so the 5 s guard did not fire): the arms after this one would measure an idle page, so the run stops here with what it has.
        if (busy.busyMedian < IDLE_STOP_BUSY) throw new Error(`the panes were mostly idle in this arm (busy median ${busy.busyMedian}%): the streamer has stopped, so the run stops here and the arms after it would not be valid`);
        reportScripts("held", out.scripts.held);
      }
      if (args.probeRates.length > 0) {
        // The MAX arm: 10 s at each rate, the panes still streaming; the break point is the highest rate whose every key reached the composer.
        await d.eval(`window.__typeLab.setPhase("max")`);
        const io = { send: (m, p) => d.session.send(m, p), evaluate: (e) => d.eval(e) };
        const rows = [];
        for (const hz of args.probeRates) {
          const r = await typeHeld(io, { sel, windowSecs: 10, holdSecs: 10, restSecs: 0, hz, repeatDelayMs: 0 });
          rows.push({ hz, sent: r.keys, catchUpMs: r.bursts[0]?.catchUpMs ?? null, all: r.bursts[0]?.catchUpMs != null ? 1 : 0, lagMax: r.lagMax });
          console.log(`  max probe ${hz} keys/s: sent ${r.keys}, every key shown after ${r.bursts[0]?.catchUpMs ?? "never"} ms, composer lag at most ${r.lagMax}`);
          await sleep(3000);
        }
        out.max = { rows, breakHz: rows.filter((x) => x.all).reduce((m, x) => Math.max(m, x.hz), 0) };
      }
      if (args.serviceWritesPerSec > 0) {
        out.serviceWrites = serviceWrites;
        console.log(`  service writes while typing: ${serviceWrites} (${args.serviceWritesPerSec} a second asked)`);
      }
      return out;
    }
    await d.eval(`window.__typeLab.setPhase("hold")`);
    const keysHold = await typeFor(d, shown.blockId, args.holdSecs, args.keysPerSec, args.idleAbortMs);
    await d.eval(`window.__typeLab.setPhase("reveal")`);
    const pill = `.tab[data-tab-id="${tabs[1]}"]`;
    const where = await d.eval(`(() => { const r = document.querySelector(${JSON.stringify(pill)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
    await d.session.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: where.x, y: where.y });
    await d.session.send("Input.dispatchMouseEvent", { type: "mousePressed", x: where.x, y: where.y, button: "left", clickCount: 1 });
    await d.session.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: where.x, y: where.y, button: "left", clickCount: 1 });
    const keysReveal = await typeFor(d, reveal.blockId, args.revealSecs, args.keysPerSec, args.idleAbortMs);
    const raw = await d.eval(`window.__typeLab.read()`);
    return {
      keys: { hold: keysHold, reveal: keysReveal },
      hold: { ...summarizeTyping(raw, "hold"), ...summarizeBusy(raw, "hold") },
      reveal: { ...summarizeTyping(raw, "reveal"), ...summarizeBusy(raw, "reveal") },
    };
  } finally {
    streaming = false;
    await streamer;
    writing = false;
    await writer;
    // The block ends without the key the writes set.
    if (serviceWrites > 0) await d.eval(`MOS.callBackendService("object", "UpdateObjectMeta", ${JSON.stringify(["block:" + d.agents.at(-1).blockId, { "lab:tick": null }])})`).catch(() => {});
    await d.session.send("Page.removeScriptToEvaluateOnNewDocument", { identifier }).catch(() => {});
    if (censusScript) await d.session.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: censusScript }).catch(() => {});
  }
}

/** One row per variant and phase: the median over the runs whose phase was valid (busy panes at the keystrokes); `runs` and `valid` count them. */
export function tableOf(results) {
  const rows = {};
  for (const [variant, trials] of Object.entries(results)) {
    for (const phase of ["load", "steady", "visible", "held", "hold", "reveal"].filter((p) => trials[0][p])) {
      const cols = Object.keys(trials[0][phase]).filter((c) => c !== "valid");
      const checked = "valid" in trials[0][phase];
      const used = checked ? trials.filter((t) => t[phase].valid === 1) : trials;
      rows[`${variant} ${phase}`] = {
        runs: trials.length,
        ...(checked ? { valid: used.length } : {}),
        ...Object.fromEntries(cols.map((c) => [c, used.length ? median(used.map((t) => t[phase][c])) : null])),
      };
    }
  }
  return rows;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  mkdirSync(args.out, { recursive: true });
  // --port: an instance the caller started (a nightly's portable, typing-stress-ci.mjs); otherwise a dev build running on --home.
  const port = args.port || findInstancePort(args.home);
  if (!port) throw new Error(`no running dev build is using ${args.home}`);
  if (args.patch && !existsSync(args.patch)) throw new Error("--patch must name the change as a patch of the tree (git diff base..change -- frontend)");
  const cssByName = Object.fromEntries(args.cssFiles.map((p) => [basename(p, ".css"), readFileSync(p, "utf8")]));
  const variants = args.cssFiles.length
    ? Array.from({ length: args.rounds }, () => Object.keys(cssByName).flatMap((n) => ["before", n])).flat()
    : args.patch
      ? Array.from({ length: args.rounds }, () => ["before", "after"]).flat()
      : Array.from({ length: args.rounds }, () => "before");
  const script = join(args.home, "typing-lab-conversation.json");
  writeFileSync(script, JSON.stringify(generateConversation({ turns: 40, seed: 1, realistic: true })));
  installScript(args.home, script, args.claudeVersion || undefined);
  const d = await connect(port, args.home, join(args.home, "lab-work"));
  await pageReady(d);
  await d.setupAccount();
  await pageReady(d);
  await d.build(args.holdSecs > 0 && !(args.visibleSecs > 0 || args.heldSecs > 0) ? layoutFor(args.agents) : [args.agents]);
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
      const t = args.holdSecs > 0 || args.visibleSecs > 0 || args.heldSecs > 0 ? await holdTrial(d, args, cssByName[variant] ?? null) : await trial(d, args, panes);
      (results[variant] ??= []).push(t);
      console.log(variant, JSON.stringify(args.visibleSecs > 0 || args.heldSecs > 0 ? { visible: t.visible, held: t.held } : args.holdSecs > 0 ? { hold: t.hold, reveal: t.reveal } : { load: t.load, steady: t.steady }));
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
