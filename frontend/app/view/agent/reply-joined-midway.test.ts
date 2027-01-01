// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane that joins a reply part way (a window reloaded mid-reply) gets only the fragments sent from then on: the
 * transcript it loads has no fragments of the reply in progress. The complete line, when it lands, has all of it.
 */

import { describe, expect, it } from "vitest";
import { ClaudeTranslator } from "./providers/claude-translator";
import { ClaudeCodeStreamParser } from "./stream-parser";

const delta = (text: string) => ({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text } } });
const thought = (thinking: string) => ({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "thinking_delta", thinking } } });
const start = (type: "text" | "thinking") => ({ type: "stream_event", event: { type: "content_block_start", content_block: { type } } });
const complete = (...content: object[]) => ({ type: "assistant", message: { id: "m1", content, stop_reason: "end_turn" } });
/** A block's complete line with more of the message to come: it does not end the turn, so the row stays open. */
const midTurn = (...content: object[]) => ({ type: "assistant", message: { id: "m1", content, stop_reason: "tool_use" } });
const text = (value: string) => ({ type: "text", text: value });

/** The rows a pane shows after these records: each row's last content, in the order the rows were made. */
function rows(...records: object[]): string[] {
    const translator = new ClaudeTranslator();
    const parser = new ClaudeCodeStreamParser();
    const shown = new Map<string, string>();
    for (const record of records) {
        for (const event of translator.translate(record)) {
            const node = parser.parseLine(JSON.stringify(event));
            if (node?.type === "markdown") shown.set(node.id, node.content);
        }
    }
    return [...shown.values()];
}

describe("a reply joined part way", () => {
    it("shows the whole reply once its complete line lands", () => {
        expect(rows(delta("three "), delta("four"), complete(text("one two three four")))).toEqual(["one two three four"]);
    });

    it("shows the whole of the thinking too", () => {
        expect(rows(thought("then b"), complete({ type: "thinking", thinking: "first a, then b" }))).toEqual(["first a, then b"]);
    });

    it("completes a reply that lost fragments in the middle", () => {
        expect(rows(start("text"), delta("one "), delta("four"), complete(text("one two three four")))).toEqual(["one two three four"]);
    });

    it("keeps the text of an earlier block in the same row", () => {
        expect(rows(start("text"), delta("Alpha. "), midTurn(text("Alpha. ")), delta("gamma."), complete(text("Beta and gamma.")))).toEqual([
            "Alpha. Beta and gamma.",
        ]);
    });

    // After lines are lost, an older reply's complete line can be read after a newer reply's fragments.
    it("shows an older reply's words above the newer ones, without overwriting or doubling either", () => {
        const older = { type: "assistant", message: { id: "m0", content: [text("I will run the build first.")], stop_reason: "tool_use" } };
        const olderCall = { type: "assistant", message: { id: "m0", content: [{ type: "tool_use", id: "t1", name: "Bash", input: {} }], stop_reason: "tool_use" } };
        const both = ["I will run the build first.", "The build is green."];
        expect(rows(delta("The build "), delta("is green."), older, complete(text("The build is green.")))).toEqual(both);
        expect(rows(delta("is green."), older, complete(text("The build is green.")))).toEqual(both);
        // After the older call closed the open row, the words come late rather than not at all.
        expect(rows(delta("The build is green."), olderCall, older, complete(text("The build is green.")))).toEqual([...both].reverse());
        expect(rows(delta("The build is green."), olderCall, complete(text("The build is green.")))).toEqual(["The build is green."]);
    });

    // m0 was drawn from its own fragments, a tool call closed its row, m1 is streaming, and only then is m0's complete
    // line read (lost at first, read again from the transcript).
    const begin = (id: string) => ({ type: "stream_event", event: { type: "message_start", message: { id, role: "assistant" } } });
    const line = (id: string, stop_reason: string, ...content: object[]) => ({ type: "assistant", message: { id, content, stop_reason } });
    const call = line("m0", "tool_use", { type: "tool_use", id: "t1", name: "Bash", input: {} });
    const late = (of: (value: string) => object, block: (value: string) => object) => [
        begin("m0"), of("I will run the build first."), call, begin("m1"), of("The build is green."),
        line("m0", "tool_use", block("I will run the build first.")), line("m1", "end_turn", block("The build is green.")),
    ];
    const thinking = (value: string) => ({ type: "thinking", thinking: value });
    const twice = ["I will run the build first.", "The build is green."];

    it("does not draw an older reply again when its own fragments already did, in text", () => {
        expect(rows(...late(delta, text))).toEqual(twice);
    });

    it("does not draw it again in thinking either", () => {
        expect(rows(...late(thought, thinking))).toEqual(twice);
    });

    it("still shows above an older reply that had no fragments, and replaces one that shares the open row", () => {
        const older = line("m0", "tool_use", text("I will run the build first."));
        const newer = line("m1", "end_turn", text("The build is green."));
        expect(rows(begin("m1"), delta("The build is green."), older, newer)).toEqual(twice);
        expect(rows(begin("m0"), delta("I will run "), begin("m1"), delta("The build is green."), older, newer)).toEqual(twice);
    });

    it("shows the CLI's own error line, and the reply after it that comes only as a complete line", () => {
        const error = { type: "assistant", isApiErrorMessage: true, message: { id: "e1", model: "<synthetic>", content: [text("API Error: overloaded")], stop_reason: "stop_sequence" } };
        const next = { type: "assistant", message: { id: "m2", content: [text("Trying again: it is green.")], stop_reason: "end_turn" } };
        expect(rows(delta("The build "), error, next)).toEqual(["The build ", "API Error: overloaded", "Trying again: it is green."]);
    });

    it("leaves a reply that arrived whole alone", () => {
        expect(rows(start("text"), delta("one "), delta("two"), complete(text("one two")))).toEqual(["one two"]);
    });

    it("does not take an older reply's line for the newer one's because both start with the same words", () => {
        const newer = line("m1", "end_turn", text("Let me check the log."));
        const older = line("m0", "tool_use", text("Let me run the build first."));
        expect(rows(begin("m1"), delta("Let me "), older, delta("check the log."), newer)).toEqual([
            "Let me run the build first.",
            "Let me check the log.",
        ]);
        const oneWord = line("m0", "tool_use", text("I will run it."));
        expect(rows(begin("m1"), delta("I "), oneWord, delta("am done."), line("m1", "end_turn", text("I am done.")))).toEqual([
            "I will run it.",
            "I am done.",
        ]);
        const thoughtFirst = line("m0", "tool_use", thinking("Let me run the build first."));
        expect(rows(begin("m1"), thought("Let me "), thoughtFirst, thought("check the log."), line("m1", "end_turn", thinking("Let me check the log.")))).toEqual([
            "Let me run the build first.",
            "Let me check the log.",
        ]);
    });

    // The next reply's message_start was lost, so the last id seen is not the fragments' own.
    it("does not hold a reply to the last id once that message's line was read, or it stopped", () => {
        const next = line("m2", "end_turn", text("Now it passes."));
        const first = line("m1", "tool_use", text("Alpha. "));
        expect(rows(begin("m1"), delta("Alpha. "), first, delta("Now "), next)).toEqual(["Alpha. Now it passes."]);
        const stopped = { type: "stream_event", event: { type: "message_stop" } };
        expect(rows(begin("m1"), stopped, delta("Now "), next)).toEqual(["Now it passes."]);
    });

    // After a reconnect the line count can be answered ahead of the events for the lines it counted, so a reply's
    // complete line can be read from the transcript before the fragments of it arrive.
    it("does not draw a reply again from fragments that arrive after its complete line", () => {
        const whole = "The build is green.";
        const done = line("m1", "end_turn", text(whole));
        expect(rows(done, begin("m1"), delta("The build "), delta("is green."))).toEqual([whole]);
        expect(rows(line("m1", "tool_use", text(whole)), delta("is green."))).toEqual([whole]);
        expect(rows(begin("m1"), delta("The build "), done, delta("is green."))).toEqual([whole]);
        const thoughtDone = line("m1", "end_turn", thinking(whole));
        expect(rows(thoughtDone, begin("m1"), thought("The build "), thought("is green."))).toEqual([whole]);
        const result = { type: "result", subtype: "success" };
        expect(rows(done, result, delta("is green."))).toEqual([whole]);
    });

    it("still draws the fragments of the next reply, and of one whose start was lost", () => {
        const first = line("m1", "tool_use", text("Let me run it."));
        const next = line("m2", "end_turn", text("Let me run it."));
        expect(rows(first, begin("m2"), delta("Let me "), delta("run it."), next)).toEqual(["Let me run it.Let me run it."]);
        const other = line("m2", "end_turn", text("Let me look."));
        expect(rows(first, delta("Let me "), delta("look."), other)).toEqual(["Let me run it.Let me look."]);
    });

    // A block's fragments carry its place in the message.
    const piece = (index: number, value: string) => ({
        type: "stream_event", event: { type: "content_block_delta", index, delta: { type: "text_delta", text: value } },
    });

    it("draws a later block of the same message whose words the earlier one already holds", () => {
        const first = line("m1", "tool_use", text("Hello world. "));
        const second = line("m1", "end_turn", text("Hello"));
        expect(rows(begin("m1"), piece(0, "Hello"), first, piece(1, "Hello"), second)).toEqual(["Hello world. Hello"]);
    });

    // The first block's own fragments were lost, so its line is tied to no block when the second one starts.
    it("draws a later block whole when the earlier one's fragments never arrived", () => {
        const first = line("m1", "tool_use", text("Hello world. "));
        const short = line("m1", "end_turn", text("Hello"));
        expect(rows(begin("m1"), first, piece(1, "Hello"), short)).toEqual(["Hello world. Hello"]);
        const long = line("m1", "end_turn", text("Hello there"));
        expect(rows(begin("m1"), first, piece(1, "Hello"), piece(1, " there"), long)).toEqual(["Hello world. Hello there"]);
    });

    it("does not draw two blocks again from fragments that arrive after both their lines", () => {
        const first = line("m1", "tool_use", text("One. "));
        const second = line("m1", "end_turn", text("Two."));
        expect(rows(first, second, begin("m1"), piece(0, "One. "), piece(2, "Two."))).toEqual(["One. Two."]);
    });

    it("does not guess when a line holds several text blocks", () => {
        expect(rows(delta("one "), delta("two"), complete(text("one "), text("two")))).toEqual(["one two"]);
        // Joined inside the second block: its own tail stays as it arrived rather than taking the first block's words.
        expect(rows(delta("wo"), complete(text("the first block"), text("two")))).toEqual(["wo"]);
    });

    it("does not carry an earlier message's fragments into the next one", () => {
        const next = { type: "stream_event", event: { type: "message_start", message: { id: "m2", role: "assistant" } } };
        expect(rows(delta("cut off"), next, delta("short"), line("m2", "end_turn", text("short")))).toEqual(["cut offshort"]);
    });
});
