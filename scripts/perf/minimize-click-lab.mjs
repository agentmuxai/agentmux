#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pane-minimize click lab: where the time goes between a click on a pane's Minimize button and the frame that shows
// the result, in a window of many agent panes, with and without agents streaming, before and after a change.
//
//   node scripts/perf/minimize-click-lab.mjs --home .dev-home/5302 [--patch <change.patch>] [--agents 12]
//        [--repeat 4] [--merge-repeat 2] [--max-repeat 4] [--restore-repeat 4] [--close-repeat 2] [--streaming 4]
//        [--lines 1500] [--out DIR]
//
// Drives a `task dev` build on its own isolated home over CDP (never the machine's own instance), as tab-switch-lab.mjs
// does: one window tab of --agents scripted agents, each given a transcript of --lines lines. A measurement is one real
// mouse click (CDP `Input.dispatchMouseEvent`, so the browser times it as input) on a pane's Minimize button, with
//   - the Event Timing entry of the click (input delay: the click waited behind other work; processing: the handler;
//     presentation: from the handler's end to the next paint),
//   - the first animation frame in which the pane has changed on screen (its element gone for a merge, its height cut
//     for a header chip),
//   - for every control: the first transition or animation the page starts on a tile or a ghost after the press
//     (`moveAfter`, the `transitionrun` / `animationstart` event) and the first frame after it (`movedFrameAfter`): when the
//     pane's motion visibly begins, with no style read of the page's own to find it,
//   - the long tasks and the slowest frame gap in the 3 s after, and
//   - a CPU profile of the same 3 s, reduced to the functions with the most self time.
// Cases: `chip` (Shift + click: the pane becomes a header chip, restored by the next click) and `merge` (a plain click:
// the pane's tabs move into a neighbour, which cannot be restored, so each merge uses a pane of its own), each idle and
// `busy` (--streaming agents are given a turn just before the click, so their panes are mid-stream). `maximize` clicks the
// pane's Magnify button and `restore` clicks it again from the maximized state (each maximized first, not counted): the
// restore is where a tab's other panes come back, so its number is the one to read for a pane that was maximized.
// With --patch (a patch of the frontend that Vite serves from the clone) the lab applies it and takes it off between
// measurements, as tab-switch-lab.mjs does, so before and after are measured in one session on the same transcripts; the
// tree must start with the patch NOT applied and ends as it started.
//
// Every merge and every close takes a pane of its own, in both the idle and the busy pass, and a run keeps the chip pane
// and one neighbour for a merge to move its tabs into: --agents is raised when the repeats ask for more panes than it
// allows (a --patch comparison with the default repeats needs 18, more than the default 12), so the command above runs as
// documented. `--rounds` multiplies that, as it alternates before and after.
//
// A click is measured only when it lands on the control: just before the press (and again after the pointer's rest) the lab asks
// the page what is at the click point (`document.elementFromPoint`), and when it is not the button or inside it (a notice
// such as "restarted its window" covering the pane) the case reports `skipped: "another element covers the control: ..."`
// instead of a measurement taken from the covering element's click. A cover that appears between that look and the press is
// not seen (after the press the button may legitimately be gone).
//
// A click that puts a pane back (restore a chip, toggle maximize back, the measured restore) must land too: it is tried up to
// RESTORE_TRIES times, and when it never lands the run stops before measuring more (a pane left minimized or maximized would
// skew every later case), keeps what it has measured, names the case as `stopped` in the JSON and the log, and exits 1.
//
// A lab: it takes the screen of the machine it runs on. The window it drives must be visible (a hidden page paints no
// frames). Not for narko without the operator's yes.

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { findInstancePort } from "../dev-seed.mjs";
import { generateConversation } from "./memory-lab/lib/conversation.mjs";
import { connect, installScript } from "./memory-lab/lib/driver.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const WATCH_MS = 3000;
const SHIFT = 8; // CDP's modifier bit for Shift

/**
 * The in-page probe. `__minLab.arm(blockId, watchLeave)` records, until `read()`: the Event Timing entries of the click, the long
 * tasks, every animation frame's time, and the first frame in which the pane has changed (see `changed`).
 */
export const PROBE = `(() => {
  const lab = (window.__minLab = {});
  lab.arm = (blockId, watchLeave) => {
    lab.stop && lab.stop();
    const sel = '[data-role="pane"][data-blockid="' + blockId + '"]';
    const events = [];
    const longTasks = [];
    const frames = [];
    // The probe adds no work of its own to the click it measures: the pane is found once, nothing is read from the page
    // before the press, and a size change is seen by a ResizeObserver (its callback runs after layout, so its read is
    // free). A first run read the pane's rectangle in every frame, which forced a layout each time and made up most of the
    // long tasks it reported.
    const paneEl = document.querySelector(sel);
    const before = paneEl ? paneEl.getBoundingClientRect().height : null;
    const obs = new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.entryType === "event") events.push({ name: e.name, start: e.startTime, procStart: e.processingStart, procEnd: e.processingEnd, dur: e.duration });
        else longTasks.push({ start: e.startTime, ms: e.duration });
      }
    });
    try { obs.observe({ type: "event", durationThreshold: 16 }); } catch {}
    try { obs.observe({ type: "longtask" }); } catch {}
    let downAt = null;
    // What the page already shows when the press lands: a ghost still fading from an earlier close, or a tile already
    // dimmed, is not this click's animation (a first run read those and called the animation "started" before the click).
    let ghostsAtDown = 0;
    let opacityAtDown = 1;
    const tileEl = paneEl ? paneEl.closest(".tile-node") || paneEl : null;
    const tileOf = () => (paneEl && paneEl.isConnected ? tileEl : null);
    const onDown = (e) => {
      if (downAt !== null) return;
      downAt = e.timeStamp;
      ghostsAtDown = document.querySelectorAll(".tile-ghost").length;
      const tile = tileOf();
      opacityAtDown = tile ? parseFloat(getComputedStyle(tile).opacity) : 1;
    };
    window.addEventListener("pointerdown", onDown, true);
    // The first motion the page starts on a tile or a ghost after the press (a glide, a fade, a ghost's fade): an event, so
    // nothing is read from the page to find it. A close's own fade and a minimize's glide both show here; so does a maximize
    // that animates. Whatever the layout starts first is the motion the person sees first.
    let moveAt = null;
    const onMove = (e) => {
      if (downAt === null || moveAt !== null || e.timeStamp < downAt) return;
      const t = e.target;
      // The tile's or ghost's own motion only: not a descendant's (a status flash, a spinner) or a pseudo-element's.
      if (t && t.classList && (t.classList.contains("tile-node") || t.classList.contains("tile-ghost")) && !e.pseudoElement) moveAt = e.timeStamp;
    };
    window.addEventListener("transitionrun", onMove, true);
    window.addEventListener("animationstart", onMove, true);
    let changedAt = null;
    const ro = paneEl && typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => {
      if (downAt !== null && changedAt === null && before !== null && Math.abs(paneEl.getBoundingClientRect().height - before) > 40) changedAt = performance.now();
    }) : null;
    if (ro && paneEl) ro.observe(paneEl);
    // The first frame in which the pane is visibly leaving: its own fade has begun (computed opacity below what it was
    // at the press), or a new frame ghost is up, or it is gone. For a close this is where the animation starts;
    // changedAt is the layout's.
    let animAt = null;
    const animStarted = () => {
      const tile = tileOf();
      if (!tile) return true;
      return parseFloat(getComputedStyle(tile).opacity) < opacityAtDown - 0.01 || document.querySelectorAll(".tile-ghost").length > ghostsAtDown;
    };
    let live = true;
    const tick = (t) => {
      if (!live) return;
      frames.push(t);
      if (downAt === null) { requestAnimationFrame(tick); return; }
      // The time the page really looks: t is the frame start, which a long click handler leaves in the past, so a
      // frame that runs after an 80 ms handler would be dated before the handler began (a first run read an animation
      // "starting" ahead of its own click that way).
      const now = performance.now();
      if (changedAt === null && paneEl && !paneEl.isConnected) changedAt = now; // gone from the page
      if (watchLeave && animAt === null && animStarted()) animAt = now; // only a close leaves: a style read per frame is not free
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    lab.stop = () => { live = false; obs.disconnect(); if (ro) ro.disconnect(); window.removeEventListener("pointerdown", onDown, true); window.removeEventListener("transitionrun", onMove, true); window.removeEventListener("animationstart", onMove, true); };
    lab.read = () => { lab.stop(); return { events, longTasks, frames, downAt, changedAt, animAt, moveAt, before, after: paneEl && paneEl.isConnected ? paneEl.getBoundingClientRect().height : null }; };
    return before !== null;
  };
  return true;
})()`;

/** The first frame after the last slow frame (a gap over 32 ms) that began at or after the press, in ms from the press. */
function settledFrame(frames, t0) {
  if (t0 == null) return null;
  const after = (frames ?? []).filter((f) => f >= t0);
  let settled = null;
  for (let i = 1; i < after.length; i++) if (after[i] - after[i - 1] > 32) settled = after[i];
  return settled == null ? null : Math.round(settled - t0);
}

/** The first frame that starts after the motion's event, in ms from the press; null when no motion was seen or no frame followed. */
function movedFrame(raw, t0) {
  if (raw.moveAt == null || t0 == null) return null;
  const next = (raw.frames ?? []).find((f) => f > raw.moveAt);
  return next == null ? null : Math.round(next - t0);
}

/** Reduces what the probe read to the numbers a click is judged by (all in ms; null when not seen). */
export function summarizeClick(raw) {
  const click = (raw.events ?? []).filter((e) => e.name === "click").sort((a, b) => b.dur - a.dur)[0];
  const t0 = raw.downAt ?? click?.start ?? null;
  const gaps = [];
  for (let i = 1; i < (raw.frames ?? []).length; i++) if (raw.downAt == null || raw.frames[i] >= raw.downAt) gaps.push(raw.frames[i] - raw.frames[i - 1]);
  const tasks = (raw.longTasks ?? []).filter((t) => t.start + t.ms >= (t0 ?? 0));
  return {
    seen: !!click,
    inputDelay: click ? Math.round(click.procStart - click.start) : null,
    processing: click ? Math.round(click.procEnd - click.procStart) : null,
    presentation: click ? Math.round(click.start + click.dur - click.procEnd) : null,
    clickMs: click ? Math.round(click.dur) : null,
    changedAfter: raw.changedAt != null && t0 != null ? Math.round(raw.changedAt - t0) : null,
    // From the press to the first frame after the last slow frame (a gap over 32 ms) that began after the press: when the
    // page has stopped paying for the click and is drawing again. Null when no frame after the press was slow.
    settledAfter: settledFrame(raw.frames, t0),
    // From the press to the first frame in which the pane is visibly leaving (a close's fade, or its ghost).
    animAfter: raw.animAt != null && t0 != null ? Math.round(raw.animAt - t0) : null,
    // From the press to the first transition or animation the page starts on a tile or a ghost (any control), and to the
    // first frame after it, in which the motion has taken its first step: the answer to "does it move in the next frame".
    moveAfter: raw.moveAt != null && t0 != null ? Math.round(raw.moveAt - t0) : null,
    movedFrameAfter: movedFrame(raw, t0),
    // From the press to its release (the click event): how much of the wait is the person's own finger.
    pressMs: click && raw.downAt != null ? Math.round(click.start - raw.downAt) : null,
    longTaskCount: tasks.length,
    longTaskMs: Math.round(tasks.reduce((a, t) => a + t.ms, 0)),
    worstFrameMs: gaps.length ? Math.round(Math.max(...gaps)) : null,
  };
}

/** The `n` functions with the most self time (ms) in a cpuprofile of the Chrome DevTools protocol. */
export function topSelf(profile, n = 12) {
  const nodes = new Map((profile?.nodes ?? []).map((x) => [x.id, x]));
  const self = new Map();
  const samples = profile?.samples ?? [];
  const deltas = profile?.timeDeltas ?? [];
  for (let i = 0; i < samples.length; i++) self.set(samples[i], (self.get(samples[i]) ?? 0) + (deltas[i] ?? 0));
  const byFn = new Map();
  for (const [id, us] of self) {
    const f = nodes.get(id)?.callFrame;
    if (!f) continue;
    const name = f.functionName || "(anonymous)";
    if (name === "(idle)" || name === "(program)") continue;
    const key = `${name} ${(f.url || "").split("/").slice(-2).join("/")}:${(f.lineNumber ?? 0) + 1}`;
    byFn.set(key, (byFn.get(key) ?? 0) + us / 1000);
  }
  return [...byFn].sort((a, b) => b[1] - a[1]).slice(0, n).map(([fn, ms]) => ({ fn, ms: Math.round(ms * 10) / 10 }));
}

/** Layout and style reads: the native calls that force the page to compute before they answer. */
const READS = new Set(["getBoundingClientRect", "getPropertyValue", "getComputedStyle", "getClientRects", "checkVisibility", "querySelector", "querySelectorAll", "scrollIntoView", "focus", "getBBox", "elementFromPoint"]);
const NOT_A_CALLER = new Set(["(root)", "(program)", "(idle)", "(garbage collector)"]);
const fnKey = (f) => `${f.functionName || "(anonymous)"} ${(f.url || "").split("/").slice(-2).join("/")}:${(f.lineNumber ?? 0) + 1}`;

/**
 * Where the main thread's time goes by caller, from a cpuprofile of the Chrome DevTools protocol. `topSelf` says which
 * function had the time; this says who was on the stack.
 *   inclusive: per function, the ms in which it was anywhere on the stack (a function counts once per sample, however
 *     often it recurs), the `n` largest. A function the page's own code calls shows here with everything below it.
 *   readers: per layout or style read (getBoundingClientRect and the like), the nearest caller that has a script file, with
 *     the self ms of the read, the `n` largest. This is what attributes a read to the code that asked for it.
 * `windowMs` keeps only the samples in the first windowMs of the profile (the click and what follows at once).
 */
export function callersOf(profile, { n = 12, windowMs = Infinity } = {}) {
  const nodes = new Map((profile?.nodes ?? []).map((x) => [x.id, x]));
  const parent = new Map();
  for (const x of nodes.values()) for (const c of x.children ?? []) parent.set(c, x.id);
  const inclusive = new Map();
  const readers = new Map();
  const samples = profile?.samples ?? [];
  const deltas = profile?.timeDeltas ?? [];
  let at = 0;
  for (let i = 0; i < samples.length; i++) {
    const us = deltas[i] ?? 0;
    at += us;
    if (at / 1000 > windowMs) break;
    const stack = [];
    for (let id = samples[i]; id !== undefined; id = parent.get(id)) {
      const f = nodes.get(id)?.callFrame;
      if (f) stack.push(f);
    }
    if (!stack.length || NOT_A_CALLER.has(stack[0].functionName)) continue;
    const seen = new Set();
    for (const f of stack) {
      if (NOT_A_CALLER.has(f.functionName)) continue;
      const k = fnKey(f);
      if (seen.has(k)) continue;
      seen.add(k);
      inclusive.set(k, (inclusive.get(k) ?? 0) + us / 1000);
    }
    if (READS.has(stack[0].functionName)) {
      const caller = stack.slice(1).find((f) => f.url);
      const k = `${stack[0].functionName} <- ${caller ? fnKey(caller) : "(no script caller)"}`;
      readers.set(k, (readers.get(k) ?? 0) + us / 1000);
    }
  }
  const top = (m) => [...m].sort((a, b) => b[1] - a[1]).slice(0, n);
  return {
    inclusive: top(inclusive).map(([fn, ms]) => ({ fn, ms: Math.round(ms * 10) / 10 })),
    readers: top(readers).map(([read, ms]) => ({ read, ms: Math.round(ms * 10) / 10 })),
  };
}

const median = (xs) => {
  const v = xs.filter((x) => x != null).sort((a, b) => a - b);
  return v.length ? v[Math.floor(v.length / 2)] : null;
};

/** One line per variant and case: the median over the valid runs. */
export function tableOf(results) {
  const rows = [];
  for (const [variant, byCase] of Object.entries(results)) {
    for (const [name, all] of Object.entries(byCase)) {
      const runs = all.filter((r) => r.click.seen);
      const per = (key) => median(runs.map((r) => r.click[key]));
      rows.push({
        variant,
        case: name,
        runs: `${runs.length}/${all.length}`,
        inputDelay: per("inputDelay"),
        processing: per("processing"),
        presentation: per("presentation"),
        clickMs: per("clickMs"),
        changedAfter: per("changedAfter"),
        animAfter: per("animAfter"),
        moveAfter: per("moveAfter"),
        movedFrameAfter: per("movedFrameAfter"),
        pressMs: per("pressMs"),
        longTaskMs: per("longTaskMs"),
        worstFrameMs: per("worstFrameMs"),
      });
    }
  }
  return rows;
}

// ---- driving ----

/** The panes the runs spend on their own: a merge and a close each take one, in the idle and the busy pass, for every variant. */
export function panesSpent({ mergeRepeat, closeRepeat, variantCount }) {
  return 2 * (mergeRepeat + closeRepeat) * variantCount;
}

/** The panes a run needs: one per merge and close, the chip pane (minimized and restored) and one neighbour a merge moves its tabs into. */
export function paneBudget(opts) {
  return panesSpent(opts) + 2;
}

/** The panes to run with: `agents`, or the budget the repeats ask for when that is larger. */
export function withPaneBudget(agents, opts) {
  return Math.max(agents, paneBudget(opts));
}

function parseArgs(argv) {
  const get = (k, d) => {
    const i = argv.indexOf(k);
    return i >= 0 ? argv[i + 1] : d;
  };
  return {
    home: resolve(get("--home", "")),
    patch: get("--patch", "") ? resolve(get("--patch", "")) : "",
    out: resolve(get("--out", `minimize-click-lab-${new Date().toISOString().replace(/[:.]/g, "-")}`)),
    agents: Number(get("--agents", 12)),
    repeat: Number(get("--repeat", 4)),
    mergeRepeat: Number(get("--merge-repeat", 2)),
    streaming: Number(get("--streaming", 4)),
    lines: Number(get("--lines", 1500)),
    restMs: Number(get("--rest-ms", 0)),
    rounds: Number(get("--rounds", 1)),
    // Maximize (the pane's Magnify button; restored by a second click, which is not counted) and Close (a pane of its own
    // each, as for a merge). 0 leaves them out; by default all four controls are measured (a run with the defaults once
    // left Maximize and Close out and answered nothing about them). Restore clicks the Magnify button again from the
    // maximized state, which is the click that brings the tab's other panes back.
    maxRepeat: Number(get("--max-repeat", 4)),
    closeRepeat: Number(get("--close-repeat", 2)),
    restoreRepeat: Number(get("--restore-repeat", 4)),
  };
}

export const git = (args) => execFileSync("git", args, { encoding: "utf8" });

export async function pageReady(d) {
  for (let waited = 0; !(await d.eval(`typeof TabRpcClient === "object" && !!document.querySelector(".tab[data-tab-id]")`).catch(() => false)); waited += 1000) {
    if (waited > 180000) throw new Error("the page had no RPC client and tabs after 3 minutes");
    await sleep(1000);
  }
}

async function lineCount(d, blockId) {
  const r = await d.eval(`RpcApi.BlockfileLineCountCommand(TabRpcClient, { block_id: ${JSON.stringify(blockId)}, filename: "output" })`);
  return Number(r?.count ?? 0);
}

const SETTLE_POLL_MS = 2000;
const SETTLE_POLLS = 3;
export async function fillTranscripts(d, lines) {
  for (let round = 1; round <= 40; round++) {
    const counts = await Promise.all(d.agents.map((a) => lineCount(d, a.blockId)));
    console.log(`  transcripts: ${counts.join(" ")} lines`);
    if (Math.min(...counts) >= lines) return counts;
    await d.send(d.agents.map((a) => a.blockId), { staggerMs: 300 });
    let last = counts.join();
    // Settled when the counts have not moved for SETTLE_POLLS polls: a scripted turn writes steadily (a tool takes 2.5 s at most), and
    // 4 polls of 5 s made every one of the 40 rounds wait 20 s after the turn ended.
    for (let still = 0; still < SETTLE_POLLS; ) {
      await sleep(SETTLE_POLL_MS);
      const now = (await Promise.all(d.agents.map((a) => lineCount(d, a.blockId)))).join();
      still = now === last ? still + 1 : 0;
      last = now;
    }
  }
  throw new Error("the transcripts did not reach the size asked for in 40 rounds");
}

/** The page-side look at what is at (`x`, `y`): whether that is the control `button` or inside it, and what else if not. */
export function hitScript(button, x, y) {
  return `(() => { const el = document.querySelector(${JSON.stringify(button)}); const hit = document.elementFromPoint(${x}, ${y}); return { onButton: !!el && !!hit && (hit === el || el.contains(hit)), tag: hit ? hit.tagName : null, cls: hit ? hit.getAttribute("class") : null }; })()`;
}

/** What covers the control, as text, or null when the click point is on the control. `hit` is what [hitScript] returned. */
export function coveredBy(hit) {
  if (!hit || hit.onButton) return null;
  if (!hit.tag) return "nothing is there";
  const cls = (hit.cls ?? "").trim().split(/\s+/).filter(Boolean).slice(0, 3).join(".");
  return `${hit.tag.toLowerCase()}${cls ? `.${cls}` : ""}`;
}

const coverSkip = (hit) => ({ skipped: `another element covers the control: ${coveredBy(hit)}` });

/** How many times a restoring click is tried before the lab stops. */
export const RESTORE_TRIES = 3;

/** Raised when a restoring click cannot be done: what follows would be measured on a pane in the wrong state. */
export class LabStopped extends Error {}

/**
 * Runs `click` until it lands (its answer has no `skipped`), at most `tries` times, `waitMs` apart (a notice that covered the
 * control may be gone by then). Answers `{ result, tries }`, with `result` null and `skipped` set when every try was skipped.
 */
export async function clickUntilDone(click, { tries = RESTORE_TRIES, waitMs = 1000, wait = sleep } = {}) {
  let last = null;
  for (let n = 1; n <= tries; n++) {
    last = await click();
    if (!last.skipped) return { result: last, tries: n };
    if (n < tries) await wait(waitMs);
  }
  return { result: null, tries, skipped: last?.skipped ?? "no try was made" };
}

/**
 * A click that puts a pane back as it was (restore a chip, toggle maximize back): it must land, or every later case runs on a
 * pane in the wrong state. Tries it again; when it still does not land, stops the sequence with `LabStopped` naming `what`.
 */
export async function restoreOrStop(what, click, opts) {
  const done = await clickUntilDone(click, opts);
  if (!done.result) throw new LabStopped(`${what}: the restoring click was skipped ${done.tries} times (${done.skipped}); stopped before measuring more`);
  return done.result;
}

/** One measurement: a click on the Minimize (or Restore) button of the pane `blockId`. */
async function clickOnce(d, blockId, chip, restMs = 0, control = ".block-frame-minimize") {
  if ((await d.eval("document.visibilityState")) !== "visible") throw new Error("the lab window is hidden (minimized or covered): it paints no frames, so nothing can be measured");
  await d.eval(PROBE);
  const button = `[data-role="pane"][data-blockid="${blockId}"] ${control}`;
  const where = await d.eval(`(() => { const el = document.querySelector(${JSON.stringify(button)}); if (!el) return null; const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  if (!where) return { skipped: `the pane has no ${control} button` };
  const firstLook = await d.eval(hitScript(button, where.x, where.y));
  if (coveredBy(firstLook)) return coverSkip(firstLook);
  if (!(await d.eval(`window.__minLab.arm(${JSON.stringify(blockId)}, ${control.includes("close")})`))) return { skipped: "the pane is not on screen" };
  await d.session.send("Profiler.enable");
  await d.session.send("Profiler.setSamplingInterval", { interval: 250 });
  await d.session.send("Profiler.start");
  const modifiers = chip ? SHIFT : 0;
  await d.session.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: where.x, y: where.y });
  // A person rests the pointer on the button before the click; a pane's drag picture starts after 250 ms of rest.
  if (restMs > 0) await sleep(restMs);
  // A notice can appear while the pointer rests: look again at the click point before the press.
  const lastLook = await d.eval(hitScript(button, where.x, where.y));
  if (coveredBy(lastLook)) {
    await d.session.send("Profiler.stop").catch(() => {});
    await d.eval(`window.__minLab && window.__minLab.stop()`).catch(() => {}); // the armed probe would run through every later measurement
    return coverSkip(lastLook);
  }
  await d.session.send("Input.dispatchMouseEvent", { type: "mousePressed", x: where.x, y: where.y, button: "left", clickCount: 1, modifiers });
  await d.session.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: where.x, y: where.y, button: "left", clickCount: 1, modifiers });
  await sleep(WATCH_MS);
  const { profile } = await d.session.send("Profiler.stop");
  const raw = await d.eval(`window.__minLab.read()`);
  // What the app says about this same click, when the build carries the control timing line (controlTiming.ts): its `ms`
  // is the click to the frame after the one that shows the result, which the page's own Event Timing cannot see.
  const controlLine = await d.eval(`typeof __controlTrace === "function" ? (__controlTrace().slice(-1)[0] ?? null) : null`).catch(() => null);
  return { click: summarizeClick(raw), controlLine, top: topSelf(profile), callers: callersOf(profile, { n: 15 }), callers1s: callersOf(profile, { n: 15, windowMs: 1000 }) };
}

/** Gives `n` agents a turn and lets their panes start streaming. */
export async function startStreaming(d, panes, n) {
  await d.send(panes.slice(0, n).map((a) => a.blockId));
  await sleep(1500);
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  mkdirSync(args.out, { recursive: true });
  const port = findInstancePort(args.home);
  if (!port) throw new Error(`no running dev build is using ${args.home}`);
  // --rounds N alternates before, after, before, after ... (N times each), so a drift in the machine does not read as a gain.
  const variants = args.patch ? Array.from({ length: args.rounds }, (_, r) => ["before", "after"].map((v) => ({ v, key: args.rounds > 1 ? `${v}-${r + 1}` : v }))).flat() : [{ v: "before", key: "before" }];
  if (args.patch && !existsSync(args.patch)) throw new Error("--patch must name the change as a patch of the tree (git diff base..change -- frontend)");
  // A merge and a close cannot be undone, so each takes a pane of its own; the chip pane and one neighbour a merge moves
  // into stay. Raise a window too small for the repeats rather than refuse to measure: the repeats are the sample size.
  const repeats = { mergeRepeat: args.mergeRepeat, closeRepeat: args.closeRepeat, variantCount: variants.length };
  const budget = withPaneBudget(args.agents, repeats);
  if (budget !== args.agents) {
    console.log(`--agents ${args.agents} leaves too few panes for ${panesSpent(repeats)} merges and closes: using ${budget}`);
    args.agents = budget;
  }
  const script = join(args.home, "min-lab-conversation.json");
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

  let applied = false;
  const setVariant = async (variant) => {
    const want = variant === "after";
    if (want !== applied) {
      git(want ? ["apply", args.patch] : ["apply", "-R", args.patch]);
      applied = want;
      await sleep(6000); // Vite picks the files up
      await d.eval(`location.reload()`).catch(() => {});
      await sleep(4000);
      await d.reconnect();
      await pageReady(d);
      await sleep(20000);
    }
  };

  const panes = [...d.agents];
  let next = 0; // the next pane a merge may use
  const results = {};
  let stopped = null; // set when a restoring click cannot be done: the measurements so far are kept, the rest is not taken
  try {
    try {
      for (const { v: variant, key } of variants) {
        await setVariant(variant);
        results[key] = {};
        for (const [busy, label] of [[false, "idle"], [true, "busy"]]) {
          // chip: minimize and restore the same pane, so it is repeatable
          const chipPane = panes[panes.length - 1];
          for (let i = 0; i < args.repeat; i++) {
            if (busy) await startStreaming(d, panes, args.streaming);
            const down = await clickOnce(d, chipPane.blockId, true, args.restMs);
            if (!down.skipped) (results[key][`chip-${label}`] ??= []).push(down);
            else console.log(`  chip-${label}: ${down.skipped}`);
            await sleep(1500);
            // A skipped minimize left the pane as it was: a plain "restore" click on it would merge it into a neighbour.
            if (down.skipped) continue;
            await restoreOrStop(`chip-${label}`, () => clickOnce(d, chipPane.blockId, false)); // restore, not counted
            await sleep(1500);
          }
          for (let i = 0; i < args.mergeRepeat; i++) {
            if (busy) await startStreaming(d, panes, args.streaming);
            const pane = panes[next++];
            const r = await clickOnce(d, pane.blockId, false, args.restMs);
            if (!r.skipped) (results[key][`merge-${label}`] ??= []).push(r);
            else console.log(`  merge-${label}: ${r.skipped}`);
            await sleep(2000);
          }
          // maximize: the same pane each time (the last), restored by a second click, which is not counted
          for (let i = 0; i < args.maxRepeat; i++) {
            if (busy) await startStreaming(d, panes, args.streaming);
            const up = await clickOnce(d, chipPane.blockId, false, args.restMs, ".block-frame-magnify");
            if (!up.skipped) (results[key][`maximize-${label}`] ??= []).push(up);
            else console.log(`  maximize-${label}: ${up.skipped}`);
            await sleep(1500);
            // A skipped maximize left the pane as it was: the second toggle would maximize it, not restore it.
            if (up.skipped) continue;
            await restoreOrStop(`maximize-${label}`, () => clickOnce(d, chipPane.blockId, false, 0, ".block-frame-magnify"));
            await sleep(1500);
          }
          // restore: maximize first (not counted), then click the same button from the maximized state and measure that
          // click, which is the one that brings the tab's other panes back.
          for (let i = 0; i < args.restoreRepeat; i++) {
            if (busy) await startStreaming(d, panes, args.streaming);
            const up = await clickOnce(d, chipPane.blockId, false, 0, ".block-frame-magnify");
            if (up.skipped) {
              console.log(`  restore-${label}: ${up.skipped}`);
              break;
            }
            await sleep(1500);
            // The measured click is also the one that puts the pane back: if it were skipped, the pane would stay maximized.
            const r = await restoreOrStop(`restore-${label}`, () => clickOnce(d, chipPane.blockId, false, args.restMs, ".block-frame-magnify"));
            (results[key][`restore-${label}`] ??= []).push(r);
            await sleep(1500);
          }
          // close: a pane of its own each time, which cannot be brought back
          for (let i = 0; i < args.closeRepeat; i++) {
            if (busy) await startStreaming(d, panes, args.streaming);
            const pane = panes[next++];
            const r = await clickOnce(d, pane.blockId, false, args.restMs, ".block-frame-default-close");
            if (!r.skipped) (results[key][`close-${label}`] ??= []).push(r);
            else console.log(`  close-${label}: ${r.skipped}`);
            await sleep(2000);
          }
          console.log(`${key} ${label} done`);
          writeFileSync(join(args.out, "minimize-click-lab.json"), JSON.stringify({ args, port, results }, null, 1));
        }
      }
    } catch (e) {
      if (!(e instanceof LabStopped)) throw e;
      stopped = e.message;
      process.exitCode = 1;
      console.log(`STOPPED: ${stopped}`);
    }
    const table = tableOf(results);
    writeFileSync(join(args.out, "minimize-click-lab.json"), JSON.stringify({ args, port, results, table, stopped }, null, 1));
    console.table(table);
    for (const [variant, byCase] of Object.entries(results)) {
      for (const [name, runs] of Object.entries(byCase)) console.log(`${variant} ${name}: top self time of the first run`, JSON.stringify(runs[0]?.top?.slice(0, 6)));
    }
  } finally {
    await setVariant("before").catch(() => {}); // the tree ends as it started: the patch not applied
    d.session.close();
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main().catch((e) => {
    console.error(e.message);
    process.exit(1);
  });
}
