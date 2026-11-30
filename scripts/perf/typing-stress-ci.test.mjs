// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { framesOver250, phasesOf, summaryMarkdown } from "./typing-stress-ci.mjs";

const phase = (over) => ({ slowKeys: 900, delayP95: 220, presentP95: 260, loafOver100: 40, loafOver250: 3, loafMax: 700, slowFlushes: 5, busyMedian: 95, valid: 1, recalcsPerKey: 1.4, layoutsPerKey: 1.2, ...over });
const result = (visible, held) => ({ results: { before: [{ visible, held }] } });

describe("typing-stress-ci", () => {
    it("takes the two phases from the lab's result, and none from an empty one", () => {
        const phases = phasesOf(result(phase(), phase({ lagMax: 12, catchUpMax: 800 })));
        expect(phases.visible.loafOver250).toBe(3);
        expect(phases.held.lagMax).toBe(12);
        expect(phasesOf({ results: { before: [{}] } })).toBeNull();
        expect(phasesOf(null)).toBeNull();
    });

    it("counts the frames over 250 ms across both phases", () => {
        expect(framesOver250({ visible: phase({ loafOver250: 3 }), held: phase({ loafOver250: 4 }) })).toBe(7);
        expect(framesOver250({ visible: phase({ loafOver250: 3 }), held: null })).toBe(3);
        expect(framesOver250({ visible: null, held: null })).toBe(0);
    });

    it("writes the headline and a row per phase", () => {
        const md = summaryMarkdown({ phases: phasesOf(result(phase(), phase({ loafOver250: 1, lagMax: 12, catchUpMax: 800 }))), build: "run 42" });
        expect(md).toContain("### Typing stress run (report only): run 42");
        expect(md).toContain("**Frames over 250 ms: 4**");
        expect(md).toContain("| typing 100 keys/s | 900 | 220 | 260 | 40 | 3 | 700 | 5 | 95 | yes |");
        expect(md).toContain("| held key |");
        expect(md).toContain("Style recalculations per key 1.4, layouts per key 1.2.");
        expect(md).toContain("the composer lagged at most 12 keys, catching up in at most 800 ms");
    });

    it("calls a run whose panes were not busy enough void, not a result", () => {
        const md = summaryMarkdown({ phases: phasesOf(result(phase({ valid: 0, busyMedian: 40 }), phase({ valid: 0 }))) });
        expect(md).toContain("**Void:");
        expect(md).not.toContain("**Frames over 250 ms");
        expect(md).toContain("| void, not counted |");
    });

    it("leaves a void phase out of the count and says so, when the other phase counts", () => {
        const phases = phasesOf(result(phase({ loafOver250: 34 }), phase({ loafOver250: 11, valid: 0, busyMedian: 80 })));
        expect(framesOver250(phases)).toBe(34);
        const md = summaryMarkdown({ phases });
        expect(md).toContain("**Frames over 250 ms: 34** (the phase marked void is not counted)");
        expect(md).not.toContain("**Void:");
    });

    it("says why when no run could be made", () => {
        const md = summaryMarkdown({ phases: null, problem: "no portable build at x" });
        expect(md).toContain("The run could not be made: no portable build at x. Nothing is judged from it.");
    });
});
