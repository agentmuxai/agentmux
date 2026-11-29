// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import assert from "node:assert/strict";
import test from "node:test";
import { gapMs, typeHeld } from "./type-into-pane.mjs";

/** A composer that shows each key `lagMs` after it was sent. */
function fakeIo(lagMs = 0) {
  const shown = [];
  const io = {
    sent: 0,
    guardCalls: 0,
    async send(method, params) {
      if (method !== "Input.dispatchKeyEvent" || params.type !== "keyDown") return;
      io.sent++;
      shown.push(Date.now() + lagMs);
    },
    async evaluate(expr) {
      if (expr.includes("value?.length")) return shown.filter((t) => t <= Date.now()).length;
      return undefined;
    },
  };
  return io;
}

test("a pace in keys a second is a gap in ms", () => {
  assert.equal(gapMs(5), 200);
  assert.equal(gapMs(30), 33);
});

test("a held key sends about the rate it was asked for and the composer shows them all", async () => {
  const io = fakeIo();
  const r = await typeHeld(io, { sel: ".x", windowSecs: 0.6, holdSecs: 0.6, restSecs: 0, hz: 100, repeatDelayMs: 0 });
  assert.ok(r.keys >= 40 && r.keys <= 75, `sent ${r.keys}`);
  assert.equal(r.bursts.length, 1);
  assert.ok(r.bursts[0].catchUpMs !== null && r.bursts[0].catchUpMs < 200);
});

test("a composer that shows keys late has a catch-up time", async () => {
  const io = fakeIo(400);
  const r = await typeHeld(io, { sel: ".x", windowSecs: 0.5, holdSecs: 0.5, restSecs: 0, hz: 100, repeatDelayMs: 0 });
  assert.ok(r.bursts[0].catchUpMs >= 300, `catch-up ${r.bursts[0].catchUpMs}`);
});

test("the first key goes at once and the repeats wait for the repeat delay", async () => {
  const io = fakeIo();
  const r = await typeHeld(io, { sel: ".x", windowSecs: 0.3, holdSecs: 0.3, restSecs: 0, hz: 100, repeatDelayMs: 1000 });
  assert.equal(r.keys, 1);
});

test("a guard that throws stops the typing with that error", async () => {
  const io = fakeIo();
  await assert.rejects(
    typeHeld(io, {
      sel: ".x",
      windowSecs: 5,
      holdSecs: 5,
      restSecs: 0,
      hz: 30,
      repeatDelayMs: 0,
      guard: async () => {
        throw new Error("idle");
      },
    }),
    /idle/,
  );
});
