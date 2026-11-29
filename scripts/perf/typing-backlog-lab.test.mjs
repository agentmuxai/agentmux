// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import assert from "node:assert/strict";
import test from "node:test";
import { median, summarizeBusy, summarizeTyping, tableOf } from "./typing-backlog-lab.mjs";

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
