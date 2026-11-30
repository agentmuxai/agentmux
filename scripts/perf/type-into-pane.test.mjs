// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import assert from "node:assert/strict";
import test from "node:test";
import { DEFAULT_KEYS_PER_SEC, gapMs, keysDue, typeAtRate, typeHeld } from "./type-into-pane.mjs";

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

test("every run types at 100 keys a second unless it asks for another pace", () => {
  assert.equal(DEFAULT_KEYS_PER_SEC, 100);
  assert.equal(gapMs(DEFAULT_KEYS_PER_SEC), 10);
});

test("keysDue: the keys due on the clock at a rate, the first at 0 ms", () => {
  assert.equal(keysDue(0, 100), 1);
  assert.equal(keysDue(9, 100), 1);
  assert.equal(keysDue(10, 100), 2);
  assert.equal(keysDue(1000, 100), 101);
  // A loop turn 15 ms late owes every key that fell due meanwhile.
  assert.equal(keysDue(25, 100) - keysDue(10, 100), 1);
  assert.equal(keysDue(-5, 100), 1);
});

test("typing at a rate sends about that many keys a second, none waiting on the page, and the composer shows them all", async () => {
  const io = fakeIo();
  const r = await typeAtRate(io, { sel: ".x", secs: 0.6, hz: 100 });
  assert.ok(r.keys >= 50 && r.keys <= 65, `sent ${r.keys}`);
  assert.equal(io.sent, r.keys);
  assert.ok(r.catchUpMs !== null && r.catchUpMs < 200);
});

test("a guard that throws stops typing at a rate", async () => {
  const io = fakeIo();
  await assert.rejects(typeAtRate(io, { sel: ".x", secs: 5, hz: 100, guard: async () => { throw new Error("idle"); } }), /idle/);
});
