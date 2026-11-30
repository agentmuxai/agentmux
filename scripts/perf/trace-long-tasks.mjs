#!/usr/bin/env node
// What the long tasks of a busy page hold: style recalculations, layouts, paints, script, DOM mutations by pane.
//
//   node trace-frames.mjs --port 9223 --secs 20            trace the dev build's app page now (type into a pane meanwhile)
//   node trace-frames.mjs --file trace.json                analyse a saved trace (and mutation marks inside it)
//   node trace-frames.mjs --self-test
//
// It attaches over CDP to the page that has `[data-blockid]` panes, installs a MutationObserver that writes one
// `performance.mark("mut:<records>:<pane>=<n>,...")` per batch (pane = first 8 characters of the block id), traces
// the main thread for --secs seconds, then prints: how many main-thread tasks ran 100 ms / 250 ms or more, and for the
// --top longest the time by event kind (script, style recalculation, layout, paint) with counts, the dirty-object
// counts of each layout, the script that ran longest, and the mutations that landed in the task. Never prints page text.
import fs from "node:fs";

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i < 0 ? dflt : process.argv[i + 1];
};
const has = (name) => process.argv.includes(`--${name}`);

const ms = (us) => Math.round(us / 100) / 10;

/** The events of the busiest renderer main thread. */
export function mainThreadEvents(events) {
  const names = new Map();
  for (const e of events) if (e.ph === "M" && e.name === "thread_name") names.set(`${e.pid}:${e.tid}`, e.args?.name);
  const load = new Map();
  for (const e of events) {
    if (e.ph !== "X" || e.name !== "RunTask") continue;
    const k = `${e.pid}:${e.tid}`;
    if (names.get(k) === "CrRendererMain") load.set(k, (load.get(k) ?? 0) + (e.dur ?? 0));
  }
  const best = [...load.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
  return best ? events.filter((e) => `${e.pid}:${e.tid}` === best) : [];
}

const KINDS = {
  UpdateLayoutTree: "style",
  RecalculateStyles: "style",
  Layout: "layout",
  PrePaint: "prepaint",
  Paint: "paint",
  Layerize: "layerize",
  Commit: "commit",
  FunctionCall: "script",
  EvaluateScript: "script",
  FireAnimationFrame: "raf",
  TimerFire: "timer",
  MajorGC: "gc",
  MinorGC: "gc",
};

/** One task's breakdown. `inside` are the complete events within the task's span. */
export function breakdown(task, inside) {
  const by = {};
  const layouts = [];
  const scripts = new Map();
  const events = new Map();
  let styleElements = 0;
  for (const e of inside) {
    const kind = KINDS[e.name];
    if (e.name === "EventDispatch") events.set(e.args?.data?.type ?? "?", (events.get(e.args?.data?.type ?? "?") ?? 0) + (e.dur ?? 0));
    if (!kind) continue;
    const row = (by[kind] ??= { n: 0, us: 0 });
    row.n++;
    row.us += e.dur ?? 0;
    if (e.name === "UpdateLayoutTree" || e.name === "RecalculateStyles") styleElements += e.args?.elementCount ?? 0;
    if (e.name === "Layout") layouts.push({ us: e.dur ?? 0, dirty: e.args?.beginData?.dirtyObjects ?? 0, total: e.args?.beginData?.totalObjects ?? 0 });
    if (e.name === "FunctionCall") {
      const d = e.args?.data ?? {};
      const key = `${d.functionName || "(anonymous)"} ${String(d.url ?? "").split("/").slice(-2).join("/")}:${d.lineNumber ?? ""}`;
      scripts.set(key, (scripts.get(key) ?? 0) + (e.dur ?? 0));
    }
  }
  return {
    ms: ms(task.dur),
    by: Object.fromEntries(Object.entries(by).map(([k, v]) => [k, { n: v.n, ms: ms(v.us) }])),
    styleElements,
    layouts: layouts.map((l) => ({ ms: ms(l.us), dirty: l.dirty, total: l.total })),
    topScripts: [...scripts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 5).map(([k, v]) => `${ms(v)}ms ${k}`),
    topEvents: [...events.entries()].sort((a, b) => b[1] - a[1]).slice(0, 4).map(([k, v]) => `${k} ${ms(v)}ms`),
  };
}

/** What invalidated style in a span: the trace's invalidation-tracking events, counted by reason and what changed. */
export function invalidationsIn(all, from, to, top = 8) {
  const counts = new Map();
  for (const e of all) {
    if (e.ts < from || e.ts > to) continue;
    if (e.name !== "StyleRecalcInvalidationTracking" && e.name !== "StyleInvalidatorInvalidationTracking") continue;
    const d = e.args?.data ?? {};
    const what = d.extraData ?? d.selectorPart ?? d.invalidationSet ?? "";
    const key = `${d.reason ?? e.name} | ${String(what).slice(0, 60)} | ${String(d.nodeName ?? "").slice(0, 24)}`;
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  return [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, top).map(([k, n]) => `${n}x ${k}`);
}

/** The mutation marks (`mut:<records>:<pane>=<n>,...`) whose time falls in [from, to]. */
export function mutationsIn(marks, from, to) {
  const panes = {};
  let records = 0;
  let batches = 0;
  for (const m of marks) {
    if (m.ts < from || m.ts > to) continue;
    const [, n, rest] = m.name.split(":");
    records += Number(n) || 0;
    batches++;
    for (const part of (rest ?? "").split(",")) {
      const [pane, c] = part.split("=");
      if (pane) panes[pane] = (panes[pane] ?? 0) + (Number(c) || 0);
    }
  }
  return { batches, records, panes };
}

export function analyse(all, top = 3) {
  const main = mainThreadEvents(all);
  const tasks = main.filter((e) => e.ph === "X" && e.name === "RunTask").sort((a, b) => b.dur - a.dur);
  const marks = all.filter((e) => e.name?.startsWith("mut:")).map((e) => ({ ts: e.ts, name: e.name }));
  const out = {
    tasks: tasks.length,
    over100: tasks.filter((t) => t.dur >= 100_000).length,
    over250: tasks.filter((t) => t.dur >= 250_000).length,
    longest: [],
  };
  for (const t of tasks.slice(0, top)) {
    const inside = main.filter((e) => e !== t && e.ph === "X" && e.ts >= t.ts && e.ts + (e.dur ?? 0) <= t.ts + t.dur);
    out.longest.push({
      ...breakdown(t, inside),
      mutations: mutationsIn(marks, t.ts - 20_000, t.ts + t.dur),
      styleInvalidatedBy: invalidationsIn(all, t.ts, t.ts + t.dur),
    });
  }
  const long = tasks.filter((t) => t.dur >= 250_000);
  const sum = { style: 0, layout: 0, paint: 0, script: 0 };
  const count = { style: 0, layout: 0, paint: 0 };
  for (const t of long) {
    const inside = main.filter((e) => e !== t && e.ph === "X" && e.ts >= t.ts && e.ts + (e.dur ?? 0) <= t.ts + t.dur);
    const b = breakdown(t, inside).by;
    for (const k of Object.keys(sum)) sum[k] += b[k]?.ms ?? 0;
    for (const k of Object.keys(count)) count[k] += b[k]?.n ?? 0;
  }
  out.over250Totals = { tasks: long.length, ms: sum, count };
  return out;
}

const OBSERVER = `(() => {
  if (window.__mutProbe) return "already";
  const pane = (n) => (n.nodeType === 1 ? n : n.parentElement)?.closest?.("[data-blockid]")?.getAttribute("data-blockid")?.slice(0, 8) ?? "-";
  const obs = new MutationObserver((records) => {
    const by = {};
    for (const r of records) { const p = pane(r.target); by[p] = (by[p] ?? 0) + 1; }
    performance.mark("mut:" + records.length + ":" + Object.entries(by).map(([k, v]) => k + "=" + v).join(","));
  });
  obs.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
  window.__mutProbe = obs;
  return document.querySelectorAll("[data-blockid]").length + " panes";
})()`;

async function capture(port, secs) {
  const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const all = list.filter((t) => t.type === "page" && t.webSocketDebuggerUrl);
  // The app also keeps hidden pool windows (`pool=1` in the URL): they have no panes, so never trace one.
  const pages = all.some((t) => !/pool=1/.test(t.url)) ? all.filter((t) => !/pool=1/.test(t.url)) : all;
  if (pages.length === 0) throw new Error("no page target");
  const ws = new WebSocket((pages.find((p) => /agentmux|localhost|127\.0\.0\.1/i.test(p.url)) ?? pages[0]).webSocketDebuggerUrl);
  await new Promise((res, rej) => ((ws.onopen = res), (ws.onerror = rej)));
  let id = 0;
  const waiting = new Map();
  const events = [];
  let done;
  const finished = new Promise((r) => (done = r));
  ws.onmessage = (m) => {
    const j = JSON.parse(m.data);
    if (j.id && waiting.has(j.id)) return waiting.get(j.id)(j);
    if (j.method === "Tracing.dataCollected") events.push(...j.params.value);
    if (j.method === "Tracing.tracingComplete") done();
  };
  const call = (method, params = {}) => new Promise((res) => {
    const n = ++id;
    waiting.set(n, res);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
  console.log("observer:", (await call("Runtime.evaluate", { expression: OBSERVER, returnByValue: true })).result?.result?.value);
  await call("Tracing.start", {
    categories:
      "devtools.timeline,disabled-by-default-devtools.timeline,disabled-by-default-devtools.timeline.invalidationTracking,v8.execute,blink.user_timing",
    transferMode: "ReportEvents",
  });
  console.log(`tracing ${secs}s: type into a pane now`);
  await new Promise((r) => setTimeout(r, secs * 1000));
  await call("Tracing.end");
  await finished;
  await call("Runtime.evaluate", { expression: "window.__mutProbe?.disconnect(); delete window.__mutProbe; 1" });
  ws.close();
  return events;
}

function selfTest() {
  const ev = (name, ts, dur, args = {}, tid = 1) => ({ pid: 1, tid, ph: "X", name, ts, dur, args });
  const all = [
    { pid: 1, tid: 1, ph: "M", name: "thread_name", args: { name: "CrRendererMain" } },
    ev("RunTask", 0, 300_000),
    ev("FunctionCall", 1000, 100_000, { data: { functionName: "runFrame", url: "x/agent/stream-scheduler.ts", lineNumber: 5 } }),
    ev("UpdateLayoutTree", 110_000, 40_000, { elementCount: 900 }),
    ev("Layout", 150_000, 60_000, { beginData: { dirtyObjects: 120, totalObjects: 9000 } }),
    ev("Layout", 215_000, 30_000, { beginData: { dirtyObjects: 40, totalObjects: 9000 } }),
    ev("Paint", 250_000, 20_000),
    ev("RunTask", 400_000, 120_000),
    ev("RunTask", 600_000, 10_000),
    { pid: 1, tid: 1, ph: "R", name: "mut:30:aaaaaaaa=20,bbbbbbbb=10", ts: 50_000 },
    { pid: 1, tid: 1, ph: "R", name: "mut:5:aaaaaaaa=5", ts: 405_000 },
    ev("RunTask", 0, 999_000, {}, 9),
    { pid: 1, tid: 1, ph: "I", name: "StyleRecalcInvalidationTracking", ts: 120_000, args: { data: { reason: "Attribute", extraData: "data-state", nodeName: "DIV" } } },
    { pid: 1, tid: 1, ph: "I", name: "StyleRecalcInvalidationTracking", ts: 130_000, args: { data: { reason: "Attribute", extraData: "data-state", nodeName: "DIV" } } },
    { pid: 1, tid: 1, ph: "I", name: "StyleInvalidatorInvalidationTracking", ts: 140_000, args: { data: { reason: "Class", selectorPart: ".streaming", nodeName: "SECTION" } } },
    { pid: 1, tid: 1, ph: "I", name: "StyleRecalcInvalidationTracking", ts: 450_000, args: { data: { reason: "Other", nodeName: "P" } } },
  ];
  const r = analyse(all, 2);
  const ok =
    r.tasks === 3 && r.over100 === 2 && r.over250 === 1 &&
    r.longest[0].by.layout.n === 2 && r.longest[0].by.style.n === 1 && r.longest[0].styleElements === 900 &&
    r.longest[0].layouts[0].dirty === 120 && r.longest[0].mutations.records === 30 &&
    r.longest[0].mutations.panes.aaaaaaaa === 20 && r.longest[0].topScripts[0].includes("runFrame") &&
    r.longest[0].styleInvalidatedBy[0] === "2x Attribute | data-state | DIV" && r.longest[0].styleInvalidatedBy.length === 2;
  console.log(ok ? "self-test ok" : "self-test FAILED " + JSON.stringify(r));
  process.exit(ok ? 0 : 1);
}

if (has("self-test")) selfTest();
else {
  const events = has("file") ? JSON.parse(fs.readFileSync(arg("file"), "utf8")).traceEvents ?? JSON.parse(fs.readFileSync(arg("file"), "utf8")) : await capture(arg("port", "9223"), Number(arg("secs", "20")));
  console.log(JSON.stringify(analyse(events, Number(arg("top", "3"))), null, 1));
}
