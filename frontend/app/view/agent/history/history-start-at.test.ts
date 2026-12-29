// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { makeHistoryAt, parseHistoryAt } from "./history-start-at";

describe("history start-at requests", () => {
    it("reads what makeHistoryAt wrote, byte and zone kept", () => {
        const at = makeHistoryAt({ at_ms: 5, at_byte: 99, zone: "agent:x:archive:7" });
        expect(parseHistoryAt(JSON.parse(JSON.stringify(at)))).toEqual(at);
    });

    it("reads a request for the message before a line, and before an archive's end", () => {
        const line = makeHistoryAt({ prompt: "before", at_line: 0 });
        expect(parseHistoryAt(JSON.parse(JSON.stringify(line)))).toEqual(line);
        const end = makeHistoryAt({ prompt: "before", zone: "agent:x:archive:7" });
        expect(parseHistoryAt(JSON.parse(JSON.stringify(end)))).toEqual(end);
    });

    it("tells two requests made in the same moment apart", () => {
        const [a, b] = [makeHistoryAt({ at_byte: 1 }), makeHistoryAt({ at_byte: 2 })];
        expect(b.n).toBeGreaterThan(a.n);
    });

    it("ignores anything without a position", () => {
        expect(parseHistoryAt(null)).toBeNull();
        expect(parseHistoryAt("x")).toBeNull();
        expect(parseHistoryAt({ n: 3 })).toBeNull();
        expect(parseHistoryAt({ at_ms: "5" })).toBeNull();
    });
});
