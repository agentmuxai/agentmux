// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { createWalkBack, type EarlierMessages, type JumpPhase, type Reach } from "./walk-back";

describe("presses made while the step goes on elsewhere", () => {
    it("are told to who opens it: all but the one that opened it, and none once the person moved on", async () => {
        await createRoot(async (dispose) => {
            let further: () => number = () => -1;
            const walk = createWalkBack({
                earlier: { may: () => true, reading: () => false, reach: (_tries, _stopped, more) => ((further = more), new Promise<Reach>(() => {})) },
                messages: () => [{ id: "m1" }],
                land: () => {},
                phase: () => {},
            });
            walk.press("m1");
            await Promise.resolve();
            expect(further()).toBe(0);
            walk.press("m1");
            walk.press("m1");
            expect(further()).toBe(2);
            walk.stop();
            expect(further()).toBe(0);
            dispose();
        });
    });
});

describe("a step back that breaks", () => {
    it("counts as a read that failed, and the next press tries again", async () => {
        await createRoot(async (dispose) => {
            const phases: JumpPhase[] = [];
            const reach = vi.fn<EarlierMessages["reach"]>(async () => {
                throw new Error("the tab could not be opened");
            });
            const walk = createWalkBack({
                earlier: { may: () => true, reading: () => false, reach },
                messages: () => [{ id: "m1" }],
                land: () => {},
                phase: (phase) => phases.push(phase),
            });
            walk.press("m1");
            await vi.waitFor(() => expect(phases).toEqual(["looking", "failed"]));
            expect(walk.running()).toBe(false);
            walk.press("m1");
            expect(reach).toHaveBeenCalledTimes(2);
            dispose();
        });
    });

    it("says nothing when the person had moved on by then", async () => {
        await createRoot(async (dispose) => {
            const phases: JumpPhase[] = [];
            let fail: (why: Error) => void = () => {};
            const walk = createWalkBack({
                earlier: { may: () => true, reading: () => false, reach: () => new Promise<Reach>((_, reject) => (fail = reject)) },
                messages: () => [{ id: "m1" }],
                land: () => {},
                phase: (phase) => phases.push(phase),
            });
            walk.press("m1");
            await Promise.resolve();
            walk.stop();
            fail(new Error("too late"));
            await new Promise((r) => setTimeout(r, 0));
            expect(phases).toEqual(["looking"]);
            dispose();
        });
    });
});
