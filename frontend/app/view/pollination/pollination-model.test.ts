// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { canUndo, hasPointer, INTENTS, isWaiting, parseOffers, parseProposals, PROPOSAL_STATES, receiptFile, STATES, summary, type OfferRow } from "./pollination-model";

function row(over: Partial<OfferRow> = {}): OfferRow {
    return {
        id: "o1", source_agent: "a", source_name: "Korp", receiver_agent: "b", receiver_name: "Rafe", source_note: "cache.md", kind: "fact",
        intent: "share", reason: "", text: "", state: "offered", outcome_reason: "", receipt: "", receiver_dream_id: "", receiver_op_id: "",
        pointer_dream_id: "", pointer_op_id: "", created_at_ms: 1, decided_at_ms: 0, expires_at_ms: 2, ...over,
    };
}

describe("parseOffers", () => {
    it("reads what srv sent and leaves out anything that is not an offer", () => {
        const rows = parseOffers({ offers: [{ id: "o1", source_agent: "a", receiver_agent: "b", state: "accepted", created_at_ms: 5 }, { nope: 1 }, null, { id: "" }] });
        expect(rows).toHaveLength(1);
        // A name srv did not send is the agent's id.
        expect(rows[0]).toMatchObject({ id: "o1", source_name: "a", receiver_name: "b", state: "accepted", created_at_ms: 5, text: "", decided_at_ms: 0 });
    });

    it("reads an answer that is not a list as no offers", () => {
        expect(parseOffers(undefined)).toEqual([]);
        expect(parseOffers({ offers: "x" })).toEqual([]);
        expect(parseOffers(null)).toEqual([]);
    });
});

describe("what an offer allows", () => {
    it("can be undone only after a receiver kept or merged it by an operation of its own", () => {
        const done = { receiver_dream_id: "d1", receiver_op_id: "d1-op0" };
        expect(canUndo(row({ state: "accepted", ...done }))).toBe(true);
        expect(canUndo(row({ state: "merged", ...done }))).toBe(true);
        expect(canUndo(row({ state: "accepted" }))).toBe(false);
        expect(canUndo(row({ state: "declined", ...done }))).toBe(false);
        expect(canUndo(row({ state: "undone", ...done }))).toBe(false);
    });

    it("has a pointer once its source wrote one", () => {
        expect(hasPointer(row())).toBe(false);
        expect(hasPointer(row({ pointer_op_id: "d2-op0" }))).toBe(true);
    });
});

describe("receiptFile and summary", () => {
    it("names the receiver's note from its receipt", () => {
        expect(receiptFile("build-kept.md:abc")).toBe("build-kept.md");
        expect(receiptFile("")).toBe("");
        expect(receiptFile(":abc")).toBe("");
    });

    it("counts the open, kept and declined offers", () => {
        const rows = [row(), row({ state: "accepted" }), row({ state: "merged" }), row({ state: "declined" }), row({ state: "expired" })];
        expect(summary(rows)).toEqual({ total: 5, open: 1, kept: 2, declined: 1 });
        expect(summary([])).toEqual({ total: 0, open: 0, kept: 0, declined: 0 });
    });
});

describe("the tables", () => {
    it("name every state and intent srv writes, each once", () => {
        expect(STATES.map((s) => s.id)).toEqual(["offered", "accepted", "merged", "declined", "expired", "withdrawn", "undone"]);
        expect(INTENTS.map((i) => i.id)).toEqual(["share", "hand_over"]);
    });
});

describe("proposed entries", () => {
    it("reads what srv sent and leaves out what has no dream and operation", () => {
        const rows = parseProposals({
            proposals: [{ dream_id: "d1", op_id: "d1-op0", title: "T", text: "# T", reason: "why", state: "ready", created_at_ms: 5 }, { dream_id: "d2" }, null, {}],
        });
        expect(rows).toEqual([{ dream_id: "d1", op_id: "d1-op0", title: "T", text: "# T", reason: "why", state: "ready", created_at_ms: 5 }]);
        expect(parseProposals(undefined)).toEqual([]);
        expect(parseProposals({ proposals: "x" })).toEqual([]);
    });

    it("waits for the person only while its dream is ready", () => {
        const p = parseProposals({ proposals: [{ dream_id: "d", op_id: "o", state: "ready" }] })[0];
        expect(isWaiting(p)).toBe(true);
        expect(isWaiting({ ...p, state: "applied" })).toBe(false);
        expect(PROPOSAL_STATES.map((s) => s.id)).toEqual(["ready", "applied", "partly_applied", "rejected", "reverted"]);
    });
});
