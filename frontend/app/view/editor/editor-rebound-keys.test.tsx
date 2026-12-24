// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An Editor command rebound to a digit, a punctuation mark, an F-key or an Alt key fires from that key.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/util/platformutil", () => ({ isMacOS: () => false, isLinux: () => false }));

import { codeMirrorKeys } from "@/app/keybindings";
import { setUserKeybindings } from "@/app/keybindings/registry";
import { useEditorKeys } from "./editor-commands";

afterEach(() => {
    cleanup();
    setUserKeybindings([]);
});

const bind = (command: string, key: string) => setUserKeybindings([{ command, key, platform: "other" }]);

function editor(run: (command: string) => boolean) {
    let root: HTMLDivElement | undefined;
    function Host() {
        useEditorKeys(() => root, {} as never, run);
        return (
            <div ref={root}>
                <div class="cm-content" />
            </div>
        );
    }
    render(() => <Host />);
    return (init: KeyboardEventInit) => {
        const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
        document.querySelector(".cm-content")!.dispatchEvent(e);
        return e;
    };
}

describe("rebound Editor keys", () => {
    it.each([
        ["ctrl+;", "Ctrl-;"],
        ["ctrl+1", "Ctrl-1"],
        ["ctrl+shift+[", "Ctrl-Shift-["],
        ["F3", "F3"],
        ["alt+p", "Alt-p"],
    ])("gives CodeMirror the name it knows for %s", (key, name) => {
        bind("editor:save", key);
        expect(codeMirrorKeys("editor:save")).toContain(name);
    });

    it.each([
        ["editor:find", "F3", { key: "F3", code: "F3" }],
        ["editor:togglePreview", "alt+p", { key: "p", code: "KeyP", altKey: true }],
        ["editor:focusTree", "ctrl+1", { key: "1", code: "Digit1", ctrlKey: true }],
    ])("runs %s from %s", (command, key, init) => {
        bind(command, key);
        const run = vi.fn(() => true);
        const press = editor(run);
        const e = press(init);
        expect(run).toHaveBeenCalledWith(command);
        expect(e.defaultPrevented).toBe(true);
    });

    it("leaves a typed character alone", () => {
        const run = vi.fn(() => true);
        const press = editor(run);
        expect(press({ key: "p", code: "KeyP" }).defaultPrevented).toBe(false);
        expect(run).not.toHaveBeenCalled();
    });
});
