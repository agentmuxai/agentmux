// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it } from "vitest";
import { dirtyAtClick, noteSwitchActivity, resetSwitchActivity } from "./switch-activity";

describe("switch-activity", () => {
    beforeEach(() => resetSwitchActivity());

    it("counts what arrived in the second before the click, most frequent first", () => {
        noteSwitchActivity("waveobj:update", 300);
        noteSwitchActivity("waveobj:update", 400);
        noteSwitchActivity("blockfile", 500);
        noteSwitchActivity("vault_op", 50);
        noteSwitchActivity("sysinfo", 1700);
        const dirty = dirtyAtClick(1200);
        expect(dirty.total).toBe(3);
        expect(dirty.mix).toBe("waveobj:update:2,blockfile:1");
    });

    it("keeps the right counts through a burst of more than 512 events in the window", () => {
        for (let i = 0; i < 700; i++) noteSwitchActivity("waveobj:update", 300 + (i % 100));
        for (let i = 0; i < 600; i++) noteSwitchActivity("blockfile", 700 + (i % 100));
        const dirty = dirtyAtClick(1200);
        expect(dirty.total).toBe(1300);
        expect(dirty.mix).toBe("waveobj:update:700,blockfile:600");
    });

    it("forgets what is older than the window, and keeps no more than a few seconds of buckets", () => {
        for (let t = 0; t < 60_000; t += 50) noteSwitchActivity("blockfile", t);
        expect(dirtyAtClick(60_000).total).toBeLessThanOrEqual(22);
        expect(dirtyAtClick(5000).total).toBe(0);
    });

    it("says nothing when nothing arrived", () => {
        expect(dirtyAtClick(5000)).toEqual({ total: 0, mix: "" });
    });
});
