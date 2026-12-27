// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { filterPeople, initialOf, personName, shareKey, trustChips, type Person, type Share } from "./people-model";

describe("people-model", () => {
    describe("personName", () => {
        it("returns nickname when present", () => {
            expect(personName({ name: "Robert", nickname: "Bob" })).toBe("Bob");
        });

        it("falls back to machine name when nickname is empty or whitespace", () => {
            expect(personName({ name: "Alice", nickname: "" })).toBe("Alice");
            expect(personName({ name: "Alice", nickname: "   " })).toBe("Alice");
        });

        it("preserves names with spaces", () => {
            expect(personName({ name: "Jane Doe", nickname: "" })).toBe("Jane Doe");
            expect(personName({ name: "Jane Doe", nickname: "Janie D" })).toBe("Janie D");
        });
    });

    describe("initialOf", () => {
        it("returns uppercase first character of name", () => {
            expect(initialOf({ name: "alice", nickname: "" })).toBe("A");
            expect(initialOf({ name: "Robert", nickname: "bob" })).toBe("B");
        });

        it("handles leading whitespace in names", () => {
            expect(initialOf({ name: "  Charlie", nickname: "" })).toBe("C");
        });

        it("handles emoji faces correctly", () => {
            expect(initialOf({ name: "👩‍💻 Developer", nickname: "" })).toBe("👩");
            expect(initialOf({ name: "Dev", nickname: "🚀 Rocket" })).toBe("🚀");
        });

        it("returns question mark for empty or whitespace names", () => {
            expect(initialOf({ name: "", nickname: "" })).toBe("?");
            expect(initialOf({ name: "   ", nickname: " " })).toBe("?");
        });
    });

    describe("trustChips", () => {
        it("maps lan to paired and cloud to teammate", () => {
            expect(trustChips({ sources: ["lan"] })).toEqual(["paired"]);
            expect(trustChips({ sources: ["cloud"] })).toEqual(["teammate"]);
            expect(trustChips({ sources: ["lan", "cloud"] })).toEqual(["paired", "teammate"]);
            expect(trustChips({ sources: ["cloud", "lan"] })).toEqual(["paired", "teammate"]);
        });

        it("returns empty array when sources contains neither", () => {
            expect(trustChips({ sources: [] })).toEqual([]);
            expect(trustChips({ sources: ["wan", "other"] })).toEqual([]);
        });
    });

    describe("shareKey", () => {
        it("joins personId, kind and ref with null bytes", () => {
            const share: Pick<Share, "kind" | "ref"> = { kind: "kanban_board", ref: "board-123" };
            expect(shareKey("acct:alice", share)).toBe("acct:alice\u0000kanban_board\u0000board-123");
        });
    });

    describe("filterPeople", () => {
        const p1: Person = {
            person_id: "acct:carol",
            name: "Carol Machine",
            nickname: "Carol",
            sources: ["cloud"],
            added_ms: 100,
            you_share: 1,
        };
        const p2: Person = {
            person_id: "loc:bob-lan",
            name: "Robert",
            nickname: "Bob",
            sources: ["lan"],
            added_ms: 200,
            you_share: 0,
        };
        const p3: Person = {
            person_id: "acct:alice",
            name: "Alice",
            nickname: "",
            sources: ["lan", "cloud"],
            added_ms: 300,
            you_share: 3,
        };

        it("sorts all people by effective name when query is empty or whitespace", () => {
            const result = filterPeople([p1, p2, p3], "");
            expect(result.map((p) => personName(p))).toEqual(["Alice", "Bob", "Carol"]);

            const whitespaceResult = filterPeople([p1, p2, p3], "   ");
            expect(whitespaceResult.map((p) => personName(p))).toEqual(["Alice", "Bob", "Carol"]);
        });

        it("matches against nickname, name, or person_id case-insensitively", () => {
            expect(filterPeople([p1, p2, p3], "bob")).toEqual([p2]);
            expect(filterPeople([p1, p2, p3], "ROBERT")).toEqual([p2]);
            expect(filterPeople([p1, p2, p3], "loc:bob")).toEqual([p2]);
            expect(filterPeople([p1, p2, p3], "carol")).toEqual([p1]);
            expect(filterPeople([p1, p2, p3], "acct:")).toEqual([p3, p1]); // Alice then Carol
        });

        it("returns empty array when query matches nobody", () => {
            expect(filterPeople([p1, p2, p3], "nonexistent")).toEqual([]);
        });

        it("does not mutate the original people array", () => {
            const original = [p1, p2, p3];
            const copy = [...original];
            filterPeople(original, "");
            expect(original).toEqual(copy);
        });
    });
});
