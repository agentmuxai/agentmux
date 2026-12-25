// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { withEvent } from "./sensitive-unknown";

const event = (request_id: string, open = true, text = `about ${request_id}`) => ({ request_id, text, open });

describe("the notes about operations that may have happened or not", () => {
    it("adds each once and takes it away when it is no longer open", () => {
        const two = [event("a"), event("b"), event("a")].reduce(withEvent, []);
        expect(two).toEqual([{ request_id: "a", text: "about a" }, { request_id: "b", text: "about b" }]);
        expect(withEvent(two, event("a", false)).map((n) => n.request_id)).toEqual(["b"]);
        expect(withEvent(two, event("c", false))).toBe(two);
    });

    it("leaves the notes as they are for anything it can't read", () => {
        const one = withEvent([], event("a"));
        for (const odd of [null, "x", {}, { request_id: 1, text: "t", open: true }, { request_id: "b", open: true }, { request_id: "b", text: "", open: true }, { request_id: "a", text: "t" }]) {
            expect(withEvent(one, odd)).toBe(one);
        }
    });
});
