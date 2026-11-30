// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { checkValue, noticeOf, planUndo, rangeOf, undoable, UNDO_MS, UndoLedger, type ZoomChange } from "./zoom-agent-core";

const pane = (before: number, after: number, block = "b1"): ZoomChange => ({ target: "pane", block, before, after });

describe("checkValue", () => {
    const range = rangeOf("pane");

    it("refuses a value outside the range instead of clamping it, and says the range", () => {
        for (const v of [0.49, 2.01, 0, -1]) {
            expect(checkValue(v, range)).toMatchObject({ ok: false, error: "out_of_range", min: 0.5, max: 2 });
        }
    });

    it("takes the ends and rounds to 0.01 like the person's own write", () => {
        expect(checkValue(0.5, range)).toBe(0.5);
        expect(checkValue(2, range)).toBe(2);
        expect(checkValue(0.835, range)).toBe(0.84);
        expect(checkValue(0.8349, range)).toBe(0.83);
    });

    it("refuses what is not a number", () => {
        for (const v of ["0.8", null, undefined, NaN, Infinity]) {
            expect(checkValue(v, range)).toMatchObject({ error: "out_of_range" });
        }
    });

    it("lets a pane with a higher top (a PDF) go as far as its own top", () => {
        expect(checkValue(5, rangeOf("pane", 15))).toBe(5);
        expect(checkValue(5, range)).toMatchObject({ error: "out_of_range" });
    });
});

describe("UndoLedger", () => {
    const make = () => {
        let t = 1000;
        let n = 0;
        const ledger = new UndoLedger(
            () => t,
            () => `zoom-${++n}`
        );
        return { ledger, advance: (ms: number) => (t += ms) };
    };

    it("gives a token that undoes the call once, to the agent it was made for", () => {
        const { ledger } = make();
        const token = ledger.add("opaz", [pane(1, 0.8)]);
        expect(ledger.take("opaz", token)).toEqual([pane(1, 0.8)]);
        expect(ledger.take("opaz", token)).toMatchObject({ error: "not_found" });
    });

    it("refuses another agent's token as not found, and leaves it usable by its owner", () => {
        const { ledger } = make();
        const token = ledger.add("opaz", [pane(1, 0.8)]);
        expect(ledger.take("loap", token)).toMatchObject({ error: "not_found" });
        expect(ledger.take("opaz", token)).toEqual([pane(1, 0.8)]);
    });

    it("refuses an unknown token and a token that is not text", () => {
        const { ledger } = make();
        expect(ledger.take("opaz", "zoom-nope")).toMatchObject({ error: "not_found" });
        expect(ledger.take("opaz", undefined)).toMatchObject({ error: "not_found" });
    });

    it("expires a token after the notice's 60 seconds", () => {
        const { ledger, advance } = make();
        const token = ledger.add("opaz", [pane(1, 0.8)]);
        advance(UNDO_MS + 1);
        expect(ledger.take("opaz", token)).toMatchObject({ error: "undo_expired" });
    });

    it("gives each call its own token", () => {
        const { ledger } = make();
        expect(ledger.add("opaz", [])).not.toBe(ledger.add("opaz", []));
    });

    it("draws real tokens at random", () => {
        const a = new UndoLedger().add("opaz", []);
        const b = new UndoLedger().add("opaz", []);
        expect(a).toMatch(/^zoom-[0-9a-f]{24}$/);
        expect(a).not.toBe(b);
    });
});

describe("planUndo", () => {
    it("restores what is as the call left it and names what the person changed since", () => {
        const now: Record<string, number> = { b1: 0.8, b2: 1.3 };
        const plan = planUndo([pane(1, 0.8, "b1"), pane(1, 0.9, "b2"), { target: "chrome", before: 1, after: 0.9 }], (c) => (c.target === "chrome" ? 0.9 : now[c.block ?? ""]));
        expect(plan.restore.map((c) => c.block ?? "chrome")).toEqual(["b1", "chrome"]);
        expect(plan.left).toEqual([{ target: "pane", block: "b2", reason: "changed_since" }]);
    });

    it("leaves a pane that has left the caller's tab, naming why, and still restores the chrome", () => {
        const plan = planUndo(
            [pane(1, 0.8, "b1"), pane(1, 0.8, "moved"), { target: "chrome", before: 1, after: 0.8 }],
            () => 0.8,
            (c) => c.target === "chrome" || c.block === "b1"
        );
        expect(plan.restore.map((c) => c.block ?? "chrome")).toEqual(["b1", "chrome"]);
        expect(plan.left).toEqual([{ target: "pane", block: "moved", reason: "not_in_your_tab" }]);
    });

    it("leaves a pane that is gone", () => {
        expect(planUndo([pane(1, 0.8)], () => undefined).left).toHaveLength(1);
    });
});

describe("undoable", () => {
    it("is true for the notice's 60 seconds and false after", () => {
        expect(undoable(1000, 1000 + UNDO_MS)).toBe(true);
        expect(undoable(1000, 1000 + UNDO_MS + 1)).toBe(false);
    });
});

describe("noticeOf", () => {
    const name = (b: string) => (b === "b1" ? "Kanban" : "Pane");

    it("says who set which zoom from what to what", () => {
        expect(noticeOf("Opaz", [pane(1, 0.83)], name).message).toBe("Opaz set Kanban zoom 100% to 83%");
        expect(noticeOf("Opaz", [{ target: "chrome", before: 1, after: 0.9 }], name).message).toBe("Opaz set window zoom 100% to 90%");
    });

    it("is one notice for a change of several", () => {
        const n = noticeOf("Opaz", [pane(1, 0.8, "b1"), pane(1, 0.8, "b2")], name);
        expect(n.title).toBe("Opaz changed 2 zooms");
    });
});
