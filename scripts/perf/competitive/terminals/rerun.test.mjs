// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { changeLines, otherHost } from "./rerun.mjs";

const run = (kind, result, extra = {}) => ({ product: "agentmux", kind, result, ...extra });
const typed = (...ms) => ms.map((typedMs, i) => run("warm", { typedMs }, { seq: i + 1 }));

describe("changeLines", () => {
    it("calls a change only when the ranges part and the medians differ by a tenth", () => {
        const [faster] = changeLines(typed(900, 1000, 1100), typed(1900, 2000, 2100));
        expect(faster).toBe("First typed letter shown, s | agentmux: 1.00 (0.90 to 1.10, n=3), was 2.00 (n=3), -50%");
        const [noisy] = changeLines(typed(900, 1000, 2100), typed(1900, 2000, 2100));
        expect(noisy).toContain("-50% (no clear change)");
        const [short] = changeLines(typed(1096, 1096, 1096), typed(1000, 1000, 1000));
        expect(short).toContain("+10% (no clear change)");
        const [once] = changeLines(typed(900, 1000, 1100), typed(2000));
        expect(once).toContain("was 2.00 (n=1), -50% (too few runs to call)");
    });

    it("leaves out the warm-up start and failed runs, and says when there is nothing to compare with", () => {
        const now = [...typed(1000), run("warm", { typedMs: 9000 }, { seq: 0 }), run("warm", { typedMs: 5000, error: "x" }, { seq: 2 })];
        expect(changeLines(now, [])[0]).toBe("First typed letter shown, s | agentmux: 1.00 (1.00 to 1.00, n=1), no earlier figure");
        expect(changeLines(now, [])[4]).toBe("Printing 1 MB of text, s | agentmux: not measured");
    });

    it("warns when the last time is another computer's", () => {
        const on = (id) => [run("host", { id })];
        expect(otherHost(on("a"), on("b"))).toContain("from b, this run from a");
        expect(otherHost(on("a"), on("a"))).toBeNull();
    });
});
