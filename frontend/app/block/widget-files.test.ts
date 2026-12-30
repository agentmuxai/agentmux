// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A widget's Save. In the desktop app the host asks and writes, so the page's own picker (which Chromium titles "Warning:
 * this site can see edits you make") never opens; in AgentMux Web the browser's picker answers, else the file downloads.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";
import { ERR } from "./widget-bridge";
import { saveFile } from "./widget-files";

const bytes = new Uint8Array([104, 105]);
const picker = vi.fn();
const w = window as unknown as { api?: AppApi; showSaveFilePicker?: unknown };
let isActive = true;

beforeEach(() => {
    isActive = true;
    Object.defineProperty(navigator, "userActivation", { configurable: true, value: { get isActive() { return isActive; } } });
    w.showSaveFilePicker = picker;
});
afterEach(() => {
    vi.restoreAllMocks();
    picker.mockReset();
    delete w.api;
    delete w.showSaveFilePicker;
    delete (navigator as { userActivation?: unknown }).userActivation;
});

/** The desktop app, whose Save ends as `save` says. */
function desktop(save: (name: string, data: Uint8Array) => Promise<boolean>) {
    const hostSave = vi.fn(save);
    w.api = makeTestHostApi({ saveFile: hostSave }, { nativeDialogs: true });
    return hostSave;
}

describe("a widget's Save in the desktop app", () => {
    it("asks with the host's dialog, never the page's, and says saved once the host has written the file", async () => {
        let written!: (saved: boolean) => void;
        const hostSave = desktop(() => new Promise((resolve) => (written = resolve)));
        let answer: boolean | undefined;
        const saving = saveFile("notes.json", "application/json", bytes).then((saved) => (answer = saved));
        await Promise.resolve();
        expect(hostSave).toHaveBeenCalledWith("notes.json", bytes);
        expect(answer).toBeUndefined();
        written(true);
        await saving;
        expect(answer).toBe(true);
        expect(picker).not.toHaveBeenCalled();
    });

    it("answers false when the person cancels", async () => {
        desktop(async () => false);
        expect(await saveFile("notes.json", "", bytes)).toBe(false);
        expect(picker).not.toHaveBeenCalled();
    });

    it("rejects when the file can't be written, and doesn't ask a second time another way", async () => {
        desktop(async () => {
            throw new Error("the file could not be written: Access is denied. (os error 5)");
        });
        await expect(saveFile("notes.json", "", bytes)).rejects.toMatchObject({ code: ERR.INTERNAL, message: expect.stringContaining("could not be written") });
        expect(picker).not.toHaveBeenCalled();
    });

    it("opens nothing without the person's click", async () => {
        const hostSave = desktop(async () => true);
        isActive = false;
        await expect(saveFile("notes.json", "", bytes)).rejects.toMatchObject({ code: ERR.UNAVAILABLE });
        expect(hostSave).not.toHaveBeenCalled();
    });
});

describe("a widget's Save in AgentMux Web", () => {
    beforeEach(() => {
        w.api = makeTestHostApi();
    });

    it("asks with the browser's dialog: saved, cancelled and failed stay three answers", async () => {
        const writable = { write: vi.fn(async () => {}), close: vi.fn(async () => {}) };
        picker.mockResolvedValueOnce({ createWritable: async () => writable });
        expect(await saveFile("notes.json", "", bytes)).toBe(true);
        expect(picker).toHaveBeenCalledWith({ suggestedName: "notes.json" });
        expect(writable.write).toHaveBeenCalledWith(bytes);
        expect(writable.close).toHaveBeenCalled();

        picker.mockRejectedValueOnce(new DOMException("The user aborted a request.", "AbortError"));
        expect(await saveFile("notes.json", "", bytes)).toBe(false);

        writable.close.mockRejectedValueOnce(new Error("disk full"));
        picker.mockResolvedValueOnce({ createWritable: async () => writable });
        await expect(saveFile("notes.json", "", bytes)).rejects.toMatchObject({ code: ERR.INTERNAL, message: "disk full" });
    });

    it("downloads the file in a browser with no save dialog", async () => {
        delete w.showSaveFilePicker;
        vi.useFakeTimers();
        const made = vi.fn(() => "blob:x");
        const dropped = vi.fn();
        Object.assign(URL, { createObjectURL: made, revokeObjectURL: dropped });
        const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
            expect([this.download, this.href]).toEqual(["notes.json", "blob:x"]);
        });
        expect(await saveFile("notes.json", "text/plain", bytes)).toBe(true);
        expect(click).toHaveBeenCalledTimes(1);
        vi.runAllTimers();
        expect(dropped).toHaveBeenCalledWith("blob:x");
        vi.useRealTimers();
    });
});
