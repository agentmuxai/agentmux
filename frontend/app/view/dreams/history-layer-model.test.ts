// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { blockerOf, entriesOf, kindLabelKey, parseLayer, rangeText, topicName } from "./history-layer-model";

const raw = {
    agent: { id: "a", name: "Elm" },
    history_on: true,
    lessons_on: true,
    dreams_on: true,
    route_ready: true,
    topics: [{ id: "t1", name: "Dreams", description: "the nightly passes", last_seen_ms: 5, entries: 2 }],
    entries: [
        { id: "e1", topic_id: "t1", kind: "decision", text: "Skip on battery.", session_id: "s1", first_pos: 0, last_pos: 2, quote: "skip it", pass_id: "p1", created_at_ms: 9 },
        { id: "e2", topic_id: "t2", kind: "fact", text: "Other.", session_id: "s2", first_pos: 4, last_pos: 4, quote: "other", pass_id: "p1", created_at_ms: 8 },
    ],
    entries_total: 2,
    passes: [{ pass_id: "p1", at_ms: 10, chunks: 3, done: 2, failed: 1, held: 0, entries: 2, dropped: 1, input_tokens: 100, output_tokens: 10, sessions: ["s1", "s2"], undone: true }],
};

describe("parseLayer", () => {
    it("reads the answer's fields", () => {
        const a = parseLayer(raw);
        expect(a.agent).toEqual({ id: "a", name: "Elm" });
        expect([a.history_on, a.lessons_on, a.dreams_on, a.route_ready, a.entries_total]).toEqual([true, true, true, true, 2]);
        expect(a.topics[0]).toMatchObject({ name: "Dreams", entries: 2 });
        expect(a.entries[0]).toMatchObject({ kind: "decision", first_pos: 0, last_pos: 2, quote: "skip it" });
        expect(a.passes[0]).toMatchObject({ chunks: 3, failed: 1, sessions: ["s1", "s2"], undone: true });
    });

    it("reads a missing or wrong field as zero, false or empty, so a newer or older srv still draws", () => {
        const a = parseLayer({ history_on: "yes", topics: "none", entries: [null, { id: 7 }], passes: [{}] });
        expect(a.history_on).toBe(false);
        expect(a.topics).toEqual([]);
        expect(a.entries).toHaveLength(1);
        expect(a.entries[0]).toMatchObject({ id: "7", first_pos: 0, quote: "" });
        expect(a.passes[0]).toMatchObject({ chunks: 0, sessions: [], undone: false });
        expect(a.agent).toEqual({ id: "", name: "" });
    });
});

describe("blockerOf", () => {
    it("names what stops it, Dreams first and then the route", () => {
        const a = parseLayer(raw);
        expect(blockerOf(a)).toBeNull();
        expect(blockerOf({ ...a, route_ready: false })).toBe("route");
        expect(blockerOf({ ...a, dreams_on: false, route_ready: false })).toBe("dreams");
    });
});

describe("entries and links", () => {
    it("filters the entries by topic, and shows all when none is chosen", () => {
        const a = parseLayer(raw);
        expect(entriesOf(a, null)).toHaveLength(2);
        expect(entriesOf(a, "t1").map((e) => e.id)).toEqual(["e1"]);
    });

    it("numbers messages from one, and shows one number for a single message", () => {
        expect(rangeText({ first_pos: 0, last_pos: 2 })).toBe("1–3");
        expect(rangeText({ first_pos: 4, last_pos: 4 })).toBe("5");
    });

    it("names a topic by id, and nothing for one that is gone", () => {
        const a = parseLayer(raw);
        expect(topicName(a, "t1")).toBe("Dreams");
        expect(topicName(a, "t2")).toBe("");
    });

    it("names each kind, and a kind it does not know as other", () => {
        expect(kindLabelKey("open_question")).toBe("memory.history.kind.openQuestion");
        expect(kindLabelKey("surprise")).toBe("memory.history.kind.other");
    });
});
