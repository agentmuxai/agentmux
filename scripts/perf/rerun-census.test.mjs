// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { CENSUS_INIT, censusRows, formatCensus, summarizeCensus, summarizeLayers } from "./rerun-census.mjs";
import { withImport, withoutImport } from "./census/install.mjs";

const raw = {
  counts: {
    visible: {
      solidRerun: { "effect@ToolBlock a()": 12000, "memo@Pane b()": 100 },
      solidWrite: { "signal@Pane": 36000 },
      raf: { flush: 1500 },
      read: { "scrollHeight <- follow.pin": 24000 },
      mut: { "childList sh-tok": 3000000 },
      pane: { p1: 2000000, p2: 1000000 },
    },
  },
  frames: { visible: 750 },
};

test("rows are ranked by count and a thing that ran more than once per key per pane is a suspect", () => {
  // 12000 keys, 6 panes: 12000 runs is 1 a key, 1 a pane-key divided by 6.
  const rows = censusRows(raw, "visible", { keys: 12000, panes: 6 });
  assert.equal(rows[0].key, "childList sh-tok");
  assert.equal(rows[0].perKey, 250);
  assert.equal(rows[0].suspect, true);
  const effect = rows.find((r) => r.key === "effect@ToolBlock a()");
  assert.equal(effect.perKey, 1);
  assert.equal(effect.suspect, false);
  assert.equal(rows.find((r) => r.key === "signal@Pane").perKeyPane, 0.5);
});

test("the summary keeps ten, says what was not counted, and gives the browser's counters per key", () => {
  const s = summarizeCensus(raw, "visible", { keys: 12000, panes: 6, metrics: { styleRecalcs: 24000, layouts: 6000 } });
  assert.equal(s.top.length, 6);
  assert.deepEqual(s.notCounted, ["ws", "style", "ro"]);
  assert.deepEqual(s.perKey, { styleRecalcs: 2, layouts: 0.5 });
  assert.equal(s.perFrame.raf, 2);
  assert.equal(s.panesMutated[0][0], "p1");
  const lines = formatCensus(s);
  assert.ok(lines.some((l) => l.includes("SUSPECT") && l.includes("sh-tok")));
  assert.ok(lines.some((l) => l.includes("not counted") && l.includes("ws")));
});

test("a phase nothing counted gives no rows and no error", () => {
  assert.deepEqual(censusRows({}, "visible", { keys: 10, panes: 2 }), []);
  assert.equal(summarizeCensus(null, "visible", { keys: 0, panes: 0 }).top.length, 0);
});

test("the page script makes window.__census, counts by phase, and counts the rAF callbacks it wraps", () => {
  const queued = [];
  const win = {
    requestAnimationFrame: (cb) => queued.push(cb),
    __typeLab: { phase: "visible" },
    addEventListener() {},
  };
  class Element {}
  class HTMLElement extends Element {}
  class WebSocket {}
  const ctx = vm.createContext({
    window: win,
    Element,
    HTMLElement,
    WebSocket,
    MutationObserver: class { observe() {} },
    Error,
    Object,
    String,
    document: { documentElement: {}, addEventListener() {} },
  });
  vm.runInContext(CENSUS_INIT, ctx);
  assert.ok(win.__census);
  win.__census.bump("raf", "x", 3);
  assert.equal(win.__census.counts.visible.raf.x, 3);
  function flush() {}
  win.requestAnimationFrame(flush);
  // queued[0] is the census's own frame counter, queued[1] the wrapped callback.
  queued.splice(0).forEach((cb) => cb(0));
  assert.equal(win.__census.counts.visible.raf.flush, 1);
  assert.equal(win.__census.frames.visible, 1);
});

test("an inline style write is put to the element that owns the declaration, by property and caller", () => {
  class CSSStyleDeclaration {
    setProperty() {}
    removeProperty() {}
    get height() { return ""; }
    set height(v) {}
  }
  class Element {}
  class HTMLElement extends Element {
    constructor() { super(); this.id = "placeholder"; this.className = "a b"; this.tagName = "DIV"; this._s = new CSSStyleDeclaration(); }
    get style() { return this._s; }
  }
  const queued = [];
  const win = { requestAnimationFrame: (cb) => queued.push(cb), __typeLab: { phase: "visible" }, addEventListener() {} };
  const ctx = vm.createContext({ window: win, Element, HTMLElement, CSSStyleDeclaration, WebSocket: class {}, MutationObserver: class { observe() {} }, Error, Object, String, document: { documentElement: {}, addEventListener() {} } });
  vm.runInContext(CENSUS_INIT, ctx);
  const el = new HTMLElement();
  el.style.height = "10px";
  el.style.setProperty("transform", "none");
  const style = win.__census.counts.visible.style;
  const keys = Object.keys(style);
  assert.equal(keys.length, 2);
  assert.ok(keys.some((k) => k.startsWith("style write div#placeholder.a height <- ")), keys.join(" | "));
  assert.ok(keys.some((k) => k.startsWith("style write div#placeholder.a transform <- ")));
});

test("install puts the census import first, once, and takes it out again", () => {
  const text = 'import { x } from "y";\n';
  const on = withImport(text);
  assert.equal(on, 'import "./lab-census";\n' + text);
  assert.equal(withImport(on), on);
  assert.equal(withoutImport(on), text);
});

test("the layer inventory counts layers, by what promoted them and by element, and lists the biggest", () => {
  const layers = [
    { width: 800, height: 600, reasons: ["scroller", "will-change:transform"], node: "div.agent-pane" },
    { width: 100, height: 20, reasons: ["scroller"], node: "div.agent-pane" },
    { width: 50, height: 50, reasons: [], node: undefined },
  ];
  const s = summarizeLayers(layers, 2);
  assert.equal(s.count, 3);
  assert.deepEqual(s.byReason[0], ["scroller", 2]);
  assert.ok(s.byReason.some(([r]) => r === "(none reported)"));
  assert.deepEqual(s.byNode[0], ["div.agent-pane", 2]);
  assert.equal(s.biggest.length, 2);
  assert.equal(s.biggest[0].size, "800x600");
});
