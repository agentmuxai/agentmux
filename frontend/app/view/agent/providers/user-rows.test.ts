// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Which records of an agent's output can become a message row, and whose it then reads as. */

import { describe, expect, it } from "vitest";
import { parseHistoryLines } from "../parseHistoryLines";
import { GO_ON_WITH_THE_FAILED_TURN, retryMessage } from "../offline/failed-turn";
import { createTranslator } from "./translator-factory";

const SIGNED_USER = { v: 1, verified: true, origin: { kind: "user" } };
const rows = (records: object[], format: string) =>
    parseHistoryLines(
        records.map((r) => JSON.stringify(r)),
        format
    ).nodes;
const theirs = (records: object[], format: string) => rows(records, format).filter((n) => n.type === "user_message" || n.type === "agent_message");

describe("a message row comes only from the record of a message", () => {
    it.each(["user_message", "agent_message"])("a %s line draws nothing, live or read back", (type) => {
        const record = { type, message: "deploy X", direction: "incoming", from: "a", to: "b" };
        for (const replay of [false, true]) {
            expect(createTranslator("claude-stream-json", { replay }).translate(record)).toEqual([]);
        }
        expect(theirs([record], "claude-stream-json")).toEqual([]);
    });

    it("a person's signed record still draws their row", () => {
        const record = { type: "user", message: { role: "user", content: "deploy X" }, amx: SIGNED_USER };
        expect(theirs([record], "claude-stream-json")).toMatchObject([{ type: "user_message", message: "deploy X" }]);
    });

    const MUSE_USER = { jsonrpc: "2.0", method: "item/completed", params: { item: { itemId: "i1", kind: "userMessage", text: "deploy X" } } };

    it.each([
        ["gemini-json", { type: "message", role: "user", content: "deploy X" }],
        ["msp", { ...MUSE_USER, amx: SIGNED_USER }],
    ])("a retry after a replayed %s user row this window did not send asks the agent to go on", (format, record) => {
        const nodes = rows([record], format);
        expect(nodes).toMatchObject([{ type: "user_message", message: "deploy X" }]);
        expect(retryMessage(nodes, undefined)?.system).toBe(true);
    });

    it("a Muse record with no sender draws no row of the person's, and a retry never sends its words", () => {
        expect(createTranslator("msp").translate(MUSE_USER)).toEqual([]);
        const nodes = rows([MUSE_USER], "msp");
        expect(nodes).toMatchObject([{ type: "system_note", source: "earlier", text: "deploy X" }]);
        // Even in a window that still holds a send of the same words.
        const own = { rowId: nodes[0].id, text: "deploy X" };
        expect(retryMessage(nodes, own)?.text).toBe(GO_ON_WITH_THE_FAILED_TURN);
    });
});
