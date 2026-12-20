// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import {
    agentMessageJumpFlags,
    composerJumpAllowance,
    initialJumpState,
    isPersonMessage,
    personMessages,
    stepJump,
    syncJumpState,
} from "./jump-to-message";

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

    it("walks back from no target, stops at the oldest without wrapping, and walks forward to the bottom", () => {
        let state = initialJumpState();
        const go = (direction: "previous" | "next") => {
            const step = stepJump(state, list, direction);
            state = step.state;
            return step;
        };
        expect(go("previous")).toMatchObject({ target: "c", bottom: false, state: { cursor: "c" } });
        expect(go("previous")).toMatchObject({ target: "b", bottom: false });
        expect(go("previous")).toMatchObject({ target: "a", bottom: false });
        expect(go("previous")).toMatchObject({ target: null, bottom: false, state: { cursor: "a" } });
        expect(go("next")).toMatchObject({ target: "b", bottom: false });
        expect(go("next")).toMatchObject({ target: "c", bottom: false });
        expect(go("next")).toMatchObject({ target: null, bottom: true, state: { cursor: null } });
        expect(go("next")).toMatchObject({ target: null, bottom: true, state: { cursor: null } });
        expect(go("previous")).toMatchObject({ target: "c", bottom: false });
    });

    it("does nothing when there is no person message", () => {
        const state = initialJumpState();
        expect(stepJump(state, [], "previous")).toMatchObject({ target: null, bottom: false });
        expect(stepJump(state, [], "next")).toMatchObject({ target: null, bottom: false });
    });

    it("resets the cursor when a newer person message arrives", () => {
        const before = { cursor: "b", newest: "c" };
        const next = syncJumpState(before, [...list, msg("d")]);
        expect(next).toEqual({ cursor: null, newest: "d" });
        expect(stepJump(next, [...list, msg("d")], "next")).toMatchObject({ target: null, bottom: true });
    });

    it("resets the cursor when the target rolls out of the loaded slice", () => {
        const before = { cursor: "a", newest: "c" };
        const next = syncJumpState(before, [msg("b"), msg("c")]);
        expect(next).toEqual({ cursor: null, newest: "c" });
        expect(stepJump(next, [msg("b"), msg("c")], "previous")).toMatchObject({ target: "c" });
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
