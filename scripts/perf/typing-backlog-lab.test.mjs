// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import assert from "node:assert/strict";
import test from "node:test";
import { median, summarizeTyping } from "./typing-backlog-lab.mjs";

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
