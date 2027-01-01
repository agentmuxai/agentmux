// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { agentMessageJumpFlags, composerJumpAllowance, initialJumpState, isPersonMessage, personMessages, stepJump, syncJumpState, earlierPosition, hasGap, sameMessage, transcriptLineOf } from "./jump-to-message";

const msg = (id: string, over: Record<string, unknown> = {}) =>
    ({ id, type: "user_message", message: id, timestamp: 1, ...over }) as any;

describe("person messages", () => {
    it("keeps the person's messages and excludes start-up, system and Supervisor rows", () => {
        const nodes = [
            msg("startup", { isStartup: true }),
            msg("a"),
            msg("system", { system: true }),
            msg("b", { fromDevice: true }),
            msg("supervisor", { supervisor: true }),
            msg("c", { attachmentsOnly: true, message: "" }),
            { id: "agent", type: "agent_message", message: "hi", timestamp: 2 },
        ] as any[];
        expect(nodes.filter(isPersonMessage).map((n) => n.id)).toEqual(["a", "b", "c"]);
        expect(personMessages(nodes).map((n) => n.id)).toEqual(["a", "b", "c"]);
    });
});

describe("stepJump", () => {
    const list = [msg("a"), msg("b"), msg("c")];

    it("marks the newest before any click, then each Up moves to the next earlier message", () => {
        let state = syncJumpState(initialJumpState(), list);
        expect(state).toEqual({ cursor: "c", newest: "c" });
        const go = (direction: "previous" | "next") => {
            const step = stepJump(state, list, direction);
            state = step.state.cursor === null ? syncJumpState(step.state, list) : step.state;
            return step;
        };
        // The newest is already the marked one, including when it is on screen, so the first Up leaves it.
        expect(go("previous")).toMatchObject({ target: "b", bottom: false, state: { cursor: "b" } });
        expect(go("previous")).toMatchObject({ target: "a", bottom: false });
        // A second Up in the same turn still steps; the oldest stays put.
        expect(go("previous")).toMatchObject({ target: null, bottom: false, state: { cursor: "a" } });
        expect(go("previous")).toMatchObject({ target: null, bottom: false, state: { cursor: "a" } });
        expect(go("next")).toMatchObject({ target: "b", bottom: false });
        expect(go("next")).toMatchObject({ target: "c", bottom: false });
        expect(go("next")).toMatchObject({ target: null, bottom: true, state: { cursor: null } });
        expect(state).toEqual({ cursor: "c", newest: "c" });
        expect(go("previous")).toMatchObject({ target: "b", bottom: false });
    });

    it("does nothing when there is no person message", () => {
        const state = initialJumpState();
        expect(stepJump(state, [], "previous")).toMatchObject({ target: null, bottom: false });
        expect(stepJump(state, [], "next")).toMatchObject({ target: null, bottom: false });
    });

    it("moves the mark to a newer person message that arrives during a jump, then Up leaves that one", () => {
        const before = { cursor: "b", newest: "c" };
        const next = syncJumpState(before, [...list, msg("d")]);
        expect(next).toEqual({ cursor: "d", newest: "d" });
        expect(stepJump(next, [...list, msg("d")], "previous")).toMatchObject({ target: "c", state: { cursor: "c" } });
        expect(stepJump(next, [...list, msg("d")], "next")).toMatchObject({ target: null, bottom: true });
    });

    it("marks the newest when the held target rolls out of the loaded slice", () => {
        const before = { cursor: "a", newest: "c" };
        const next = syncJumpState(before, [msg("b"), msg("c")]);
        expect(next).toEqual({ cursor: "c", newest: "c" });
        expect(stepJump(next, [msg("b"), msg("c")], "previous")).toMatchObject({ target: "b" });
    });
});

describe("composerJumpAllowance", () => {
    it("allows both keys in an empty draft or on a single line", () => {
        expect(composerJumpAllowance({ value: "", selectionStart: 0, selectionEnd: 0 })).toEqual({ previous: true, next: true });
        expect(composerJumpAllowance({ value: "hello", selectionStart: 2, selectionEnd: 2 })).toEqual({ previous: true, next: true });
    });

    it("allows Up only on the first logical line and Down only on the last", () => {
        const value = "one\ntwo\nthree";
        expect(composerJumpAllowance({ value, selectionStart: 0, selectionEnd: 0 })).toEqual({ previous: true, next: false });
        expect(composerJumpAllowance({ value, selectionStart: 1, selectionEnd: 1 })).toEqual({ previous: true, next: false });
        expect(composerJumpAllowance({ value, selectionStart: 3, selectionEnd: 3 })).toEqual({ previous: true, next: false });
        expect(composerJumpAllowance({ value, selectionStart: 4, selectionEnd: 4 })).toEqual({ previous: false, next: false });
        expect(composerJumpAllowance({ value, selectionStart: 7, selectionEnd: 7 })).toEqual({ previous: false, next: false });
        expect(composerJumpAllowance({ value, selectionStart: 8, selectionEnd: 8 })).toEqual({ previous: false, next: true });
        expect(composerJumpAllowance({ value, selectionStart: value.length, selectionEnd: value.length })).toEqual({
            previous: false,
            next: true,
        });
    });

    it("keeps both keys for a selection", () => {
        expect(composerJumpAllowance({ value: "hello", selectionStart: 0, selectionEnd: 3 })).toEqual({ previous: false, next: false });
        expect(composerJumpAllowance({ value: "one\ntwo", selectionStart: 0, selectionEnd: 4 })).toEqual({ previous: false, next: false });
    });
});

describe("agentMessageJumpFlags", () => {
    const mount = (value = "", selectionStart = 0, selectionEnd = selectionStart) => {
        const region = document.createElement("div");
        region.className = "agent-composer-region";
        const ta = document.createElement("textarea");
        ta.className = "agent-input";
        ta.value = value;
        ta.selectionStart = selectionStart;
        ta.selectionEnd = selectionEnd;
        region.appendChild(ta);
        document.body.appendChild(region);
        return { region, ta };
    };

    afterEach(() => {
        document.body.innerHTML = "";
    });

    it("allows both in the transcript and other non-text controls of an agent pane only", () => {
        expect(agentMessageJumpFlags({ viewType: "agent", active: document.body, terminalFocus: false, textInputFocus: false })).toEqual({
            up: true,
            down: true,
        });
        expect(agentMessageJumpFlags({ viewType: "term", active: document.body, terminalFocus: false, textInputFocus: false })).toEqual({
            up: false,
            down: false,
        });
        expect(agentMessageJumpFlags({ viewType: "agent", active: document.body, terminalFocus: true, textInputFocus: false })).toEqual({
            up: false,
            down: false,
        });
    });

    it("in the composer follows the caret lines, and leaves other text fields alone", () => {
        const { ta } = mount("one\ntwo", 1);
        expect(agentMessageJumpFlags({ viewType: "agent", active: ta, terminalFocus: false, textInputFocus: true })).toEqual({
            up: true,
            down: false,
        });
        ta.selectionStart = ta.selectionEnd = 6;
        expect(agentMessageJumpFlags({ viewType: "agent", active: ta, terminalFocus: false, textInputFocus: true })).toEqual({
            up: false,
            down: true,
        });
        const other = document.createElement("input");
        document.body.appendChild(other);
        expect(agentMessageJumpFlags({ viewType: "agent", active: other, terminalFocus: false, textInputFocus: true })).toEqual({
            up: false,
            down: false,
        });
    });

    it("keeps both keys while slash autocomplete or the command picker is open", () => {
        const { region, ta } = mount("");
        const autocomplete = document.createElement("div");
        autocomplete.className = "slash-autocomplete";
        region.appendChild(autocomplete);
        expect(agentMessageJumpFlags({ viewType: "agent", active: ta, terminalFocus: false, textInputFocus: true })).toEqual({
            up: false,
            down: false,
        });
        autocomplete.className = "slash-picker";
        expect(agentMessageJumpFlags({ viewType: "agent", active: ta, terminalFocus: false, textInputFocus: true })).toEqual({
            up: false,
            down: false,
        });
    });
});

describe("walking back", () => {
    const user = (id: string) => ({ id, type: "user_message", message: "m" }) as any;
    const gap = { id: "history-gap:z", type: "history_link", gap: true } as any;

    it("counts an Earlier message, not a CLI note", () => {
        const earlier = { id: "note_L3_0", type: "system_note", source: "earlier", text: "t" } as any;
        const cli = { id: "note_L4_0", type: "system_note", source: "cli", text: "t" } as any;
        expect(personMessages([earlier, cli, user("user_L5_0")]).map((n) => n.id)).toEqual(["note_L3_0", "user_L5_0"]);
    });

    it("walks only what follows the last gap", () => {
        const nodes = [user("a"), gap, user("b")];
        expect(hasGap(nodes)).toBe(true);
        expect(hasGap([user("a")])).toBe(false);
        expect(personMessages(nodes).map((n) => n.id)).toEqual(["b"]);
    });

    it("reads the line from an id, with or without a generation", () => {
        expect(transcriptLineOf("user_abcd1234_L57_0")).toBe(57);
        expect(transcriptLineOf("note_L0_2")).toBe(0);
        expect(transcriptLineOf("user_3")).toBeNull();
    });

    it("asks from the oldest message's line, else any row's, else just before its time", () => {
        const answer = { id: "node_L2_0", type: "markdown", content: "x" } as any;
        expect(earlierPosition([answer, user("user_L9_0")])).toEqual({ at_line: 9 });
        expect(earlierPosition([answer])).toEqual({ at_line: 2 });
        expect(earlierPosition([{ ...user("user_3"), timestamp: 100 }])).toEqual({ at_ms: 99 });
        expect(earlierPosition([])).toBeNull();
    });
});

describe("sameMessage", () => {
    it("finds the message on the same transcript line, whatever else its id says", () => {
        const list = [msg("user_ab_L4_0"), msg("user_ab_L40_0"), msg("user_L9_0")];
        expect(sameMessage(list, msg("user_L4_0"))?.id).toBe("user_ab_L4_0");
        expect(sameMessage(list, msg("user_L9_0"))?.id).toBe("user_L9_0");
        expect(sameMessage(list, msg("user_L5_0"))).toBeUndefined();
    });

    it("knows one that has no line yet by its words, the nearest in time of several", () => {
        const list = [msg("s1", { message: "go on", timestamp: 1_000 }), msg("s2", { message: "go on ", timestamp: 9_000 }), msg("s3", { message: "stop", timestamp: 9_100 })];
        expect(sameMessage(list, msg("user_L5_0", { message: "go on", timestamp: 8_800 }))?.id).toBe("s2");
        // Said again long after: the messages between the two would be passed over.
        expect(sameMessage(list, msg("user_L5_0", { message: "go on", timestamp: 9_000 - 10 * 60_000 }))).toBeUndefined();
        expect(sameMessage(list, msg("user_L5_0", { message: "go on", timestamp: 0 }))).toBeUndefined();
        // The same words on another line are another message.
        expect(sameMessage([msg("user_ab_L4_0", { message: "go on" })], msg("user_L5_0", { message: "go on" }))).toBeUndefined();
    });
});
