// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const listen = vi.fn();
const focusWindow = vi.fn(async (_label: string) => undefined);
const pushNotification = vi.fn();
vi.mock("@/store/global", () => ({
    getApi: () => ({ listen, focusWindow }),
    pushNotification: (n: unknown) => pushNotification(n),
}));
let unsaved: string[] = [];
vi.mock("./editor-unsaved", () => ({ unsavedBlocks: () => unsaved }));
let linux = false;
vi.mock("@/util/platformutil", () => ({ isLinux: () => linux }));

import { watchQuitHeld } from "./editor-quit-held";

/** The host saying a Quit was held, to the window labelled `label`. */
function held(label: string): void {
    watchQuitHeld(label);
    const [event, callback] = listen.mock.calls[0];
    expect(event).toBe("quit:held");
    callback({});
}

describe("a Quit held with nobody asked", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        unsaved = [];
        linux = false;
    });

    it("brings a window holding unsaved files forward and says why", () => {
        unsaved = ["block-1"];
        held("window-2");
        expect(focusWindow).toHaveBeenCalledWith("window-2");
        expect(pushNotification).toHaveBeenCalledTimes(1);
        expect(pushNotification.mock.calls[0][0]).toMatchObject({ persistent: true, title: "AgentMux is still running" });
    });

    it("names what to install on Linux only", () => {
        unsaved = ["block-1"];
        linux = true;
        held("main");
        expect(pushNotification.mock.calls[0][0].message).toContain("install zenity or kdialog");
    });

    it("says nothing about Linux or its tools on another system", () => {
        unsaved = ["block-1"];
        held("main");
        expect(pushNotification.mock.calls[0][0].message).toContain("quit again");
        expect(pushNotification.mock.calls[0][0].message).not.toMatch(/Linux|zenity|kdialog/);
    });

    it("leaves a window with nothing unsaved alone", () => {
        held("main");
        expect(focusWindow).not.toHaveBeenCalled();
        expect(pushNotification).not.toHaveBeenCalled();
    });
});
