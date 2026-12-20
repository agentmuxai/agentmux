// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two person-message shortcuts through the real dispatcher: they run in an agent pane's
 * transcript and only where the composer flags allow, never in a terminal, another view, an empty
 * selection edge that is not the first/last line, or while IME/slash completion owns the key.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({ viewType: "" }));

vi.mock("@/app/store/global", () => ({
    atoms: { modalOpen: () => false },
    getApi: () => ({
        listen: () => Promise.resolve(() => {}),
        reclaimWindowFocus: () => Promise.resolve(),
    }),
    setControlShiftDelayAtom: vi.fn(),
}));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({
        focusedNode: () => (state.viewType ? { data: { blockId: "b1" } } : null),
    }),
}));
vi.mock("@/app/store/block-component-registry", () => ({
    getBlockComponentModel: (id: string) => (state.viewType && id === "b1" ? { viewModel: { viewType: state.viewType } } : null),
    getFocusedBlockId: () => "b1",
}));
vi.mock("@/app/store/command-registry", () => ({
    commandRegistry: { run: vi.fn(() => false), register: vi.fn(() => () => {}) },
}));

import { appHandleKeyDown, keyCommands } from "./keymodel-dispatch";
import { registerMessageJumpCommands } from "@/app/view/agent/message-jump-commands";
import { adaptFromReactOrNativeKeyEvent, setKeyUtilPlatform } from "@/util/keyutil";
import { setPlatform } from "@/util/platformutil";

const prev = vi.fn(() => true);
const next = vi.fn(() => true);

function press(key: "ArrowUp" | "ArrowDown", init: KeyboardEventInit = {}): boolean {
    const ev = new KeyboardEvent("keydown", { key, code: key, altKey: true, bubbles: true, cancelable: true, ...init });
    return appHandleKeyDown(adaptFromReactOrNativeKeyEvent(ev));
}

let region: HTMLDivElement;
let composer: HTMLTextAreaElement;

function mountComposer(value = "", start = 0, end = start): void {
    document.body.querySelector(".agent-composer-region")?.remove();
    region = document.createElement("div");
    region.className = "agent-composer-region";
    composer = document.createElement("textarea");
    composer.className = "agent-input";
    composer.value = value;
    region.appendChild(composer);
    document.body.appendChild(region);
    composer.focus();
    composer.selectionStart = start;
    composer.selectionEnd = end;
}

beforeEach(() => {
    state.viewType = "";
    setKeyUtilPlatform("win32");
    setPlatform("win32");
    keyCommands.clear();
    prev.mockClear();
    next.mockClear();
    keyCommands.set("agent:message:previous", prev);
    keyCommands.set("agent:message:next", next);
    document.body.innerHTML = "";
});

afterEach(() => {
    document.body.innerHTML = "";
    keyCommands.clear();
    setPlatform("darwin");
    setKeyUtilPlatform("darwin");
});

describe("agent person-message shortcuts in the dispatcher", () => {
    it("run in the agent transcript and not in another view or a terminal", () => {
        state.viewType = "agent";
        expect(press("ArrowUp")).toBe(true);
        expect(press("ArrowDown")).toBe(true);
        expect(prev).toHaveBeenCalledTimes(1);
        expect(next).toHaveBeenCalledTimes(1);

        state.viewType = "term";
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(1);
        expect(next).toHaveBeenCalledTimes(1);
    });

    it("follow the composer's logical lines and selection, and leave autocomplete/IME keys alone", () => {
        state.viewType = "agent";
        mountComposer("one\ntwo\nthree", 2);
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(1); // first logical line
        expect(next).toHaveBeenCalledTimes(0);

        mountComposer("one\ntwo\nthree", 6);
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(1); // middle line
        expect(next).toHaveBeenCalledTimes(0);

        mountComposer("one\ntwo\nthree", 10);
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(1);
        expect(next).toHaveBeenCalledTimes(1); // last logical line

        mountComposer("one\ntwo", 0, 3);
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(1); // selection keeps both
        expect(next).toHaveBeenCalledTimes(1);

        mountComposer("single line", 4);
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).toHaveBeenCalledTimes(2); // single-line draft counts for both
        expect(next).toHaveBeenCalledTimes(2);

        mountComposer("", 0);
        const ac = document.createElement("div");
        ac.className = "slash-autocomplete";
        region.appendChild(ac);
        press("ArrowUp");
        expect(prev).toHaveBeenCalledTimes(2);

        ac.remove();
        press("ArrowUp", { isComposing: true });
        expect(prev).toHaveBeenCalledTimes(2);
    });

    it("consumes the keys in an agent pane with no person message instead of page-scrolling", () => {
        keyCommands.clear();
        const off = registerMessageJumpCommands();
        try {
            state.viewType = "agent";
            expect(press("ArrowUp")).toBe(true);
            expect(press("ArrowDown")).toBe(true);
        } finally {
            off();
        }
    });

    it("leave a terminal's Alt+Up/Down to the shell", () => {
        state.viewType = "agent";
        const term = document.createElement("textarea");
        term.className = "xterm-helper-textarea";
        document.body.appendChild(term);
        term.focus();
        press("ArrowUp");
        press("ArrowDown");
        expect(prev).not.toHaveBeenCalled();
        expect(next).not.toHaveBeenCalled();
    });
});
