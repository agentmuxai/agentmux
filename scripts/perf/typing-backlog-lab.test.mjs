// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { assert, test } from "./lib/node-test-shim.mjs";
import { median, noteInvalidation, noteSelectors, topOf, summarizeBusy, summarizeReads, summarizeScripts, summarizeTrace, summarizeTyping, tableOf } from "./typing-backlog-lab.mjs";

const raw = {
  events: [
    { phase: "load", start: 100, procStart: 130, procEnd: 132, dur: 60 }, // delay 30, presentation 28
    { phase: "load", start: 200, procStart: 1200, procEnd: 1203, dur: 1020 }, // delay 1000, presentation 17
    { phase: "steady", start: 5000, procStart: 5002, procEnd: 5004, dur: 20 },
  ],
  loaf: [
    { phase: "load", start: 90, ms: 400 },
    { phase: "load", start: 500, ms: 50 },
    { phase: "steady", start: 5000, ms: 30 },
  ],
  slow: [
    { phase: "load", text: "[perf] slow-flush block=01234567 11557ms" },
    { phase: "load", text: "[perf] slow-flush block=01234567 20ms slice=2 more=1" },
    { phase: "steady", text: "[perf] slow-flush block=89abcdef 40ms" },
  ],
};

test("summarizes a phase: delays, presentation, long frames and slow flushes", () => {
  assert.deepEqual(summarizeTyping(raw, "load"), {
    slowKeys: 2,
    delayP95: 1000,
    delayMax: 1000,
    presentP95: 28,
    presentMax: 28,
    loafOver100: 1,
    loafOver250: 1,
    loafMax: 400,
    slowFlushes: 2,
    slowFlushMax: 11557,
  });
});

test("keeps the phases apart, and an empty phase is zeros, not an error", () => {
  const steady = summarizeTyping(raw, "steady");
  assert.equal(steady.slowKeys, 1);
  assert.equal(steady.loafOver100, 0);
  assert.equal(steady.slowFlushMax, 40);
  const none = summarizeTyping({ events: [], loaf: [], slow: [] }, "load");
  assert.equal(none.delayMax, 0);
  assert.equal(none.slowFlushes, 0);
});

test("median of nothing is null, of some is a middle value", () => {
  assert.equal(median([]), null);
  assert.equal(median([5, 1, 9]), 5);
});


test("busy summary: valid only when nearly every key saw nearly every pane busy and no 5 s stretch was quiet", () => {
  const keysBusy = Array.from({ length: 10 }, (_, i) => ({ phase: "visible", t: i * 200, busy: 6, total: 6 }));
  const samples = Array.from({ length: 10 }, (_, i) => ({ phase: "visible", t: i * 500, busy: 6, total: 6 }));
  assert.deepEqual(summarizeBusy({ keysBusy, samples }, "visible", 90), { busyMedian: 100, busyP10: 100, quietGapMax: 0, valid: 1 });
  const half = keysBusy.map((k) => ({ ...k, busy: 3 }));
  assert.equal(summarizeBusy({ keysBusy: half, samples }, "visible", 90).valid, 0); // half busy is not enough for the visible-tab bar
  assert.equal(summarizeBusy({ keysBusy: half, samples }, "visible", 50).valid, 1); // but is for the lower bar
  const quiet = Array.from({ length: 14 }, (_, i) => ({ phase: "visible", t: i * 500, busy: 0, total: 6 }));
  assert.equal(summarizeBusy({ keysBusy, samples: quiet }, "visible", 90).valid, 0); // 6.5 s with no pane busy
  assert.equal(summarizeBusy({ keysBusy: [], samples: [] }, "visible", 90).valid, 0); // no keystroke recorded
});

test("the table averages only the valid runs and says how many there were", () => {
  const row = (delayP95, valid) => ({ visible: { delayP95, valid, busyMedian: valid ? 100 : 10 } });
  const rows = tableOf({ before: [row(10, 1), row(30, 1), row(999, 0)], after: [row(5, 0)] });
  assert.deepEqual(rows["before visible"], { runs: 3, valid: 2, delayP95: 10, busyMedian: 100 });
  assert.deepEqual(rows["after visible"], { runs: 1, valid: 0, delayP95: null, busyMedian: null });
});


test("long-frame scripts: totals and the top scripts by time, only for frames that carry scripts", () => {
  const raw = {
    loaf: [
      { phase: "visible", start: 0, ms: 300, renderMs: 40, scripts: [{ t: "event-listener", i: "WebSocket.onmessage", f: "onmessage", u: "src/ws.ts", d: 200, fl: 0 }, { t: "resize-observer", i: "ResizeObserver", f: "", u: "src/flow.ts", d: 30, fl: 25 }] },
      { phase: "visible", start: 500, ms: 100, renderMs: 10, scripts: [{ t: "event-listener", i: "WebSocket.onmessage", f: "onmessage", u: "src/ws.ts", d: 50, fl: 0 }] },
      { phase: "visible", start: 900, ms: 20 }, // under 100 ms: carries no scripts, not counted
      { phase: "other", start: 0, ms: 400, scripts: [{ t: "x", i: "", f: "", u: "", d: 400, fl: 0 }] },
    ],
  };
  const r = summarizeScripts(raw, "visible", 2);
  assert.equal(r.frames, 2);
  assert.equal(r.frameMs, 400);
  assert.equal(r.scriptMs, 280);
  assert.equal(r.forcedMs, 25);
  assert.equal(r.renderMs, 50);
  assert.deepEqual(r.top[0], { key: "event-listener:WebSocket.onmessage onmessage@src/ws.ts", ms: 250, forcedMs: 0, calls: 2, share: 63 });
  assert.equal(r.top[1].ms, 30);
});


test("layout reads: a slow call is kept by its caller per phase, a fast one is not", async () => {
  const { INIT } = await import("./typing-backlog-lab.mjs");
  const spin = (ms) => { const t = performance.now(); while (performance.now() - t < ms); };
  let slow = true;
  class Element {
    get clientHeight() { if (slow) spin(2); return 5; }
    getBoundingClientRect() { if (slow) spin(2); return {}; }
  }
  class HTMLElement extends Element {}
  class Range {}
  const saved = { window: globalThis.window, Element: globalThis.Element, HTMLElement: globalThis.HTMLElement, Range: globalThis.Range };
  Object.assign(globalThis, { window: globalThis, Element, HTMLElement, Range });
  try {
    new Function(INIT)();
    const lab = globalThis.__typeLab;
    lab.setPhase("held");
    const el = new HTMLElement();
    function renderRow() { return el.clientHeight; }
    renderRow();
    renderRow();
    el.getBoundingClientRect();
    slow = false;
    renderRow(); // fast: not kept
    const r = summarizeReads(lab.read(), "held");
    assert.equal(r.calls, 3);
    assert.ok(r.totalMs >= 5);
    const heights = r.top.filter((x) => x.key.startsWith("clientHeight <- "));
    assert.equal(heights.reduce((a, x) => a + x.n, 0), 2, JSON.stringify(r.top));
    assert.ok(heights.every((x) => x.key.includes("renderRow@")), heights[0]?.key); // the caller's frame names the function that asked
    assert.deepEqual(summarizeReads(lab.read(), "other"), { totalMs: 0, calls: 0, top: [] });
  } finally {
    for (const [k, v] of Object.entries(saved)) if (v === undefined) delete globalThis[k]; else globalThis[k] = v;
    delete globalThis.__typeLab;
  }
});


test("trace summary: the renderer main thread's layout, style and paint, by count, time and tree size", () => {
  const meta = (pid, tid, name) => ({ ph: "M", name: "thread_name", pid, tid, args: { name } });
  const x = (pid, tid, name, durMs, args = {}) => ({ ph: "X", pid, tid, name, dur: durMs * 1000, args });
  const events = [
    meta(1, 10, "CrRendererMain"),
    meta(1, 11, "Compositor"),
    x(1, 10, "RunTask", 30),
    x(1, 10, "Layout", 12, { beginData: { dirtyObjects: 40, totalObjects: 9000, partialLayout: true } }),
    x(1, 10, "Layout", 2, { beginData: { dirtyObjects: 5, totalObjects: 9000, partialLayout: false } }),
    x(1, 10, "UpdateLayoutTree", 6, { elementCount: 300 }),
    x(1, 10, "Paint", 4),
    x(1, 11, "Layout", 99, { beginData: { dirtyObjects: 1, totalObjects: 1 } }), // another thread: not counted
  ];
  const r = summarizeTrace(events);
  assert.equal(r.threads, 1);
  assert.deepEqual(r.by.Layout, { count: 2, ms: 14, max: 12 });
  assert.equal(r.by.RunTask.ms, 30);
  assert.equal(r.by.UpdateLayoutTree.count, 1);
  assert.equal(r.styleElements, 300);
  assert.equal(r.layout.dirty, 45);
  assert.equal(r.layout.total, 18000);
  assert.equal(r.layout.partial, 1);
  assert.deepEqual(r.layout.over5ms, [{ ms: 12, dirty: 40, total: 9000, partial: 1 }]);
});


test("trace deep: invalidations are counted by cause, selectors by match time", () => {
  const inval = new Map();
  const ev = (name, data) => ({ name, args: { data } });
  noteInvalidation(inval, ev("StyleRecalcInvalidationTracking", { reason: "Class changed", changedClass: "streaming", nodeName: "DIV" }));
  noteInvalidation(inval, ev("StyleRecalcInvalidationTracking", { reason: "Class changed", changedClass: "streaming", nodeName: "DIV" }));
  noteInvalidation(inval, ev("StyleInvalidatorInvalidationTracking", { reason: "Attribute", changedAttribute: "style", nodeName: "SPAN" }));
  const top = topOf(inval, 5, (x) => x.count);
  assert.deepEqual(top[0], { key: "StyleRecalc Class changed class:streaming <DIV>", count: 2 });
  assert.equal(top.length, 2);
  const sel = new Map();
  noteSelectors(sel, [{ selector: ".a .b", elapsed: 3_000_000, match_attempts: 10, match_count: 2 }, { selector: ".a .b", elapsed: 1_000_000, match_attempts: 5, match_count: 1 }, { selector: "x", elapsed: 100, match_attempts: 1, match_count: 0 }]);
  const tops = topOf(sel, 5, (x) => x.ms);
  assert.deepEqual(tops[0], { key: ".a .b", ms: 4, attempts: 15, matches: 3 });
});

test("with only --home the run is the stress run: 10 streaming panes, 100 keys a second, a held key, the census on", async () => {
  const { parseArgs } = await import("./typing-backlog-lab.mjs");
  const a = parseArgs(["--home", "h"]);
  assert.equal(a.stress, true);
  assert.equal(a.agents, 10);
  assert.equal(a.streaming, 10);
  assert.equal(a.keysPerSec, 100);
  assert.equal(a.visibleSecs, 20);
  assert.equal(a.heldSecs, 10);
  assert.equal(a.rounds, 1);
  assert.equal(a.census, true);
});

test("naming a trial runs only that trial, with the older defaults", async () => {
  const { parseArgs } = await import("./typing-backlog-lab.mjs");
  const a = parseArgs(["--home", "h", "--hold-secs", "60"]);
  assert.equal(a.stress, false);
  assert.equal(a.streaming, 4);
  assert.equal(a.rounds, 3);
  assert.equal(a.visibleSecs, 0);
  assert.equal(a.heldSecs, 0);
  assert.equal(a.census, false);
  assert.equal(parseArgs(["--home", "h", "--visible-secs", "30", "--keys-per-sec", "50"]).visibleSecs, 30);
  assert.equal(parseArgs(["--home", "h", "--visible-secs", "30", "--keys-per-sec", "50"]).keysPerSec, 50);
});

test("--setting-writes-per-sec: off unless asked, and every write is a change of the launcher's order", async () => {
  const { parseArgs, settingWriteExpr } = await import("./typing-backlog-lab.mjs");
  assert.equal(parseArgs(["--home", "h"]).settingWritesPerSec, 0);
  assert.equal(parseArgs(["--home", "h", "--setting-writes-per-sec", "2"]).settingWritesPerSec, 2);
  assert.equal(parseArgs(["--home", "h", "--setting-writes-per-sec", "2"]).stress, true);
  assert.equal(parseArgs(["--home", "h", "--setting-writes-per-sec", "-1"]).settingWritesPerSec, 0);
  assert.equal(parseArgs(["--home", "h", "--setting-writes-per-sec", "x"]).settingWritesPerSec, 0);
  assert.ok(settingWriteExpr(0) !== settingWriteExpr(1));
  assert.equal(settingWriteExpr(0), settingWriteExpr(2));
  assert.ok(settingWriteExpr(0).includes(`RpcApi.SetConfigCommand(TabRpcClient, {"launcher:recent":["defwidget@agent","defwidget@terminal"]})`));
});
