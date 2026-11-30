// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The re-run census: what runs again and again per keystroke while one pane is typed into and the others stream. A lab, not shipped.
// It COUNTS, it does not time: the page script wraps hot paths (rAF, WebSocket handlers, layout readers, every DOM mutation) and
// slows the page, so a census run is never also a p99 run.
//
// Page side: CENSUS_INIT is installed before the page's own scripts (Page.addScriptToEvaluateOnNewDocument), next to the lab's INIT; it
// makes `window.__census` and counts, per phase (the lab's `__typeLab.phase`): rAF callbacks by caller, WebSocket message handlers,
// layout-forcing reads by caller (every call, not only the slow ones), DOM mutation records by node class and by pane, and frames.
// The reactive side (Solid computations re-executed, signal writes) needs the lab-only module in census/lab-census.ts in the tree
// (census/install.mjs puts it there and takes it out again); without it those rows are absent and the report says so.
// Style recalculations and layouts come from the browser's own counters (Performance.getMetrics), read by the lab around the phase.
//
// summarizeCensus(raw, phase, { keys, panes }) ranks every counted thing by count per key per pane (a thing that ran more than once
// per key per pane is a suspect) and keeps the top ten.

export const CENSUS_INIT = `(() => {
  if (window.__census) return;
  const NL = String.fromCharCode(10);
  const c = (window.__census = { counts: {}, frames: {}, on: true });
  const phase = () => (window.__typeLab && window.__typeLab.phase) || "load";
  c.bump = (group, key, n) => {
    const ph = (c.counts[phase()] = c.counts[phase()] || {});
    const g = (ph[group] = ph[group] || {});
    g[key] = (g[key] || 0) + (n || 1);
  };
  const where = (skip) => {
    const f = (new Error().stack || "").split(NL).slice(1).map((l) => l.trim()).filter((l) => !/__census|at where|at bumpCaller|at note/.test(l))[skip || 0] || "?";
    return f.replace(/^at /, "").replace(/https?:[/][/][^/]*/, "").slice(-90);
  };
  const bumpCaller = (group, name) => c.bump(group, name + " <- " + where(0));
  const rafOrig = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (cb) => {
    const site = cb && cb.name ? cb.name : where(0);
    return rafOrig((t) => { c.bump("raf", site); return cb(t); });
  };
  const frame = () => { const p = phase(); c.frames[p] = (c.frames[p] || 0) + 1; rafOrig(frame); };
  rafOrig(frame);
  try {
    const proto = WebSocket.prototype;
    const add = proto.addEventListener;
    proto.addEventListener = function (type, fn, opts) {
      if (type !== "message" || typeof fn !== "function") return add.call(this, type, fn, opts);
      const name = "ws message handler " + (fn.name || where(0));
      return add.call(this, type, function () { c.bump("ws", name); return fn.apply(this, arguments); }, opts);
    };
    const d = Object.getOwnPropertyDescriptor(proto, "onmessage");
    if (d && d.set) {
      Object.defineProperty(proto, "onmessage", {
        configurable: true, enumerable: d.enumerable, get: d.get,
        set(fn) { const name = "ws onmessage " + ((fn && fn.name) || where(0)); d.set.call(this, typeof fn === "function" ? function () { c.bump("ws", name); return fn.apply(this, arguments); } : fn); },
      });
    }
  } catch {}
  const readers = [["clientHeight", "clientWidth", "clientTop", "clientLeft", "scrollHeight", "scrollWidth", "scrollLeft", "scrollTop"], ["offsetHeight", "offsetWidth", "offsetTop", "offsetLeft", "innerText"]];
  const wrapGetter = (proto, name) => {
    const desc = Object.getOwnPropertyDescriptor(proto, name);
    if (!desc || !desc.get) return;
    const get = desc.get;
    Object.defineProperty(proto, name, { configurable: true, enumerable: desc.enumerable, set: desc.set, get() { bumpCaller("read", name); return get.call(this); } });
  };
  const wrapMethod = (proto, name) => {
    const orig = proto[name];
    if (typeof orig === "function") proto[name] = function () { bumpCaller("read", name + "()"); return orig.apply(this, arguments); };
  };
  for (const n of readers[0]) wrapGetter(Element.prototype, n);
  for (const n of readers[1]) wrapGetter(HTMLElement.prototype, n);
  for (const n of ["getBoundingClientRect", "getClientRects"]) wrapMethod(Element.prototype, n);
  // Inline style writes: who writes a style declaration, on which element, from where. An element style object is remembered by its
  // owner when the page asks for it, so a write through it can be put to the element (the declaration itself does not say).
  try {
    const owners = new WeakMap();
    const host = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "style") ? HTMLElement.prototype : Element.prototype;
    const sd = Object.getOwnPropertyDescriptor(host, "style");
    if (sd && sd.get) Object.defineProperty(host, "style", { configurable: true, enumerable: sd.enumerable, set: sd.set, get() { const st = sd.get.call(this); owners.set(st, this); return st; } });
    const tag = (el) => (el ? el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + (typeof el.className === "string" && el.className.trim() ? "." + el.className.trim().split(/\\s+/)[0] : "") : "(unknown element)");
    const note = (st, prop) => c.bump("style", "style write " + tag(owners.get(st)) + " " + prop + " <- " + where(0));
    const sp = CSSStyleDeclaration.prototype;
    for (const name of ["setProperty", "removeProperty"]) { const orig = sp[name]; sp[name] = function (p) { note(this, String(p)); return orig.apply(this, arguments); }; }
    for (const name of Object.getOwnPropertyNames(sp)) {
      const d = Object.getOwnPropertyDescriptor(sp, name);
      if (!d || !d.set || !d.configurable) continue;
      Object.defineProperty(sp, name, { configurable: true, enumerable: d.enumerable, get: d.get, set(v) { note(this, name); d.set.call(this, v); } });
    }
  } catch {}
  c.describe = (selector) => {
    const out = [];
    for (const el of Array.from(document.querySelectorAll(selector)).slice(0, 3)) {
      const chain = [];
      for (let p = el, i = 0; p && i < 6; p = p.parentElement, i++) chain.push(p.tagName.toLowerCase() + (p.id ? "#" + p.id : "") + (typeof p.className === "string" && p.className.trim() ? "." + p.className.trim().split(/\\s+/).join(".") : ""));
      out.push({ chain, style: (el.getAttribute("style") || "").slice(0, 200), children: el.children.length });
    }
    return { selector, count: document.querySelectorAll(selector).length, first: out };
  };
  // ResizeObserver: which elements are reported resized, by tag and first class (an element that resizes on every key is the source of a callback per key).
  try {
    const RO = window.ResizeObserver;
    if (RO) window.ResizeObserver = class extends RO {
      constructor(cb) {
        super((entries, obs) => {
          for (const e of entries) { const t = e.target; c.bump("ro", t.tagName.toLowerCase() + (typeof t.className === "string" && t.className.trim() ? "." + t.className.trim().split(/\\s+/)[0] : "")); }
          return cb(entries, obs);
        });
      }
    };
  } catch {}
  const klass = (n) => {
    const el = n && n.nodeType === 1 ? n : n && n.parentElement;
    if (!el) return "(detached)";
    const cl = (typeof el.className === "string" ? el.className : "").trim().split(/\\s+/)[0];
    return cl || el.tagName.toLowerCase();
  };
  const watch = () => {
    new MutationObserver((records) => {
      for (const r of records) {
        c.bump("mut", r.type + " " + klass(r.target) + (r.type === "attributes" ? " [" + r.attributeName + "]" : ""));
        const el = r.target.nodeType === 1 ? r.target : r.target.parentElement;
        const pane = el && el.closest ? el.closest('[data-role="pane"]') : null;
        c.bump("pane", pane ? pane.getAttribute("data-blockid") || "?" : "(outside a pane)");
      }
    }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, characterData: true });
  };
  if (document.documentElement) watch(); else document.addEventListener("DOMContentLoaded", watch);
})()
//# sourceURL=__census.js`;

/** What the census counted for one phase, as rows: { group, key, count, perKey, perKeyPane, suspect }. */
export function censusRows(raw, phase, { keys, panes }) {
  const groups = raw?.counts?.[phase] ?? {};
  const rows = [];
  for (const group of ["solidRerun", "solidWrite", "raf", "ws", "read", "mut", "style", "ro"]) {
    for (const [key, count] of Object.entries(groups[group] ?? {})) {
      if (!(count > 0)) continue;
      const perKey = keys > 0 ? count / keys : 0;
      const perKeyPane = panes > 0 ? perKey / panes : perKey;
      rows.push({ group, key, count, perKey, perKeyPane, suspect: perKeyPane > 1 });
    }
  }
  return rows.sort((a, b) => b.count - a.count);
}

/**
 * The verdict's census section: the top ten by count per key per pane, the suspects among everything counted, the groups that were not
 * counted at all, and the browser's own style recalculation and layout counters per key (`metrics`: { styleRecalcs, layouts }).
 */
export function summarizeCensus(raw, phase, { keys, panes, metrics }) {
  const rows = censusRows(raw, phase, { keys, panes });
  const have = new Set(rows.map((r) => r.group));
  const frames = raw?.frames?.[phase] ?? 0;
  const round = (x) => Math.round(x * 100) / 100;
  return {
    keys,
    panes,
    frames,
    top: rows.slice(0, 10).map((r) => ({ group: r.group, key: r.key, count: r.count, perKey: round(r.perKey), perKeyPane: round(r.perKeyPane), suspect: r.suspect })),
    suspects: rows.filter((r) => r.suspect).length,
    notCounted: ["solidRerun", "solidWrite", "raf", "ws", "read", "mut", "style", "ro"].filter((g) => !have.has(g)),
    perKey: metrics && keys > 0 ? { styleRecalcs: round(metrics.styleRecalcs / keys), layouts: round(metrics.layouts / keys) } : null,
    perFrame: frames > 0 ? { raf: round(rows.filter((r) => r.group === "raf").reduce((n, r) => n + r.count, 0) / frames) } : null,
    panesMutated: Object.entries(groupsOf(raw, phase).pane ?? {}).sort((a, b) => b[1] - a[1]).slice(0, 8),
  };
}

function groupsOf(raw, phase) {
  return raw?.counts?.[phase] ?? {};
}

/** Lines for the log: one per top row. */
export function formatCensus(s) {
  const out = [`  census: ${s.keys} keys, ${s.panes} panes, ${s.frames} frames; ${s.suspects} things ran more than once per key per pane`];
  if (s.perKey) out.push(`  census: style recalculations ${s.perKey.styleRecalcs} a key, layouts ${s.perKey.layouts} a key`);
  if (s.notCounted.length) out.push(`  census: not counted (no hook in the page or the tree): ${s.notCounted.join(", ")}`);
  for (const r of s.top) out.push(`  census ${r.suspect ? "SUSPECT" : "       "} ${String(r.count).padStart(8)}  ${String(r.perKey).padStart(7)}/key  ${String(r.perKeyPane).padStart(7)}/key/pane  [${r.group}] ${r.key}`);
  return out;
}

/**
 * The page's composited layers, from the DevTools LayerTree domain: `layers` is [{ width, height, reasons: [..], node: "div.class" }]. Every
 * layer is paint work the compositor re-plans each frame (the trace's Layerize), so the count and what promotes them (a scroller, a mask, will-change,
 * an animation) say where it comes from. Returns the layer count, the count by compositing reason, and the biggest layers by area.
 */
export function summarizeLayers(layers, top = 12) {
  const byReason = {};
  for (const l of layers) for (const r of l.reasons?.length ? l.reasons : ["(none reported)"]) byReason[r] = (byReason[r] ?? 0) + 1;
  const area = (l) => (l.width ?? 0) * (l.height ?? 0);
  const byNode = {};
  for (const l of layers) byNode[l.node ?? "(no node)"] = (byNode[l.node ?? "(no node)"] ?? 0) + 1;
  return {
    count: layers.length,
    byReason: Object.entries(byReason).sort((a, b) => b[1] - a[1]).slice(0, 12),
    byNode: Object.entries(byNode).sort((a, b) => b[1] - a[1]).slice(0, top),
    biggest: [...layers].sort((a, b) => area(b) - area(a)).slice(0, top).map((l) => ({ size: `${Math.round(l.width ?? 0)}x${Math.round(l.height ?? 0)}`, node: l.node ?? "(no node)", reasons: l.reasons ?? [] })),
  };
}
