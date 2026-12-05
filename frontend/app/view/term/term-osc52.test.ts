// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { handleOsc52Command, OSC52_MAX_BASE64, parseOsc52, terminalHasKeyboard } from "./term-osc52";

const b64 = (s: string) => Buffer.from(s, "utf8").toString("base64");

describe("parseOsc52", () => {
    it("reads what tmux sends: an empty or named selection, then base64", () => {
        expect(parseOsc52(`;${b64("hello")}`)).toEqual({ kind: "write", text: "hello" });
        expect(parseOsc52(`c;${b64("hello")}`)).toEqual({ kind: "write", text: "hello" });
        expect(parseOsc52(`pc;${b64("hello")}`)).toEqual({ kind: "write", text: "hello" });
    });

    it("keeps multi-byte text, newlines and tabs", () => {
        const text = "naïve café ☕ 日本語\n\tline two";
        expect(parseOsc52(`c;${b64(text)}`)).toEqual({ kind: "write", text });
    });

    it("never answers a query for the clipboard", () => {
        const r = parseOsc52("c;?");
        expect(r.kind).toBe("ignore");
        expect(parseOsc52(";?").kind).toBe("ignore");
    });

    it("ignores an empty payload, a missing data part, and text that is not base64", () => {
        expect(parseOsc52("c;").kind).toBe("ignore");
        expect(parseOsc52("c").kind).toBe("ignore");
        expect(parseOsc52("c;not base64!").kind).toBe("ignore");
        expect(parseOsc52("c;a=b=").kind).toBe("ignore");
        expect(parseOsc52("c;A").kind).toBe("ignore");
    });

    it("drops a request larger than the cap and accepts one at it", () => {
        expect(parseOsc52(`c;${"A".repeat(OSC52_MAX_BASE64 + 4)}`).kind).toBe("ignore");
        const big = "x".repeat(300_000);
        expect(parseOsc52(`c;${b64(big)}`)).toEqual({ kind: "write", text: big });
    });
});

describe("handleOsc52Command", () => {
    const sequence = `c;${b64("copied")}`;

    it("writes the clipboard for a live request from the focused pane", () => {
        const write = vi.fn().mockResolvedValue(undefined);
        expect(handleOsc52Command(sequence, true, true, write)).toBe(true);
        expect(write).toHaveBeenCalledWith("copied");
    });

    it("does not write while the pane replays its saved output", () => {
        const write = vi.fn().mockResolvedValue(undefined);
        expect(handleOsc52Command(sequence, false, true, write)).toBe(true);
        expect(write).not.toHaveBeenCalled();
    });

    it("does not write from a pane the person is not typing in", () => {
        const write = vi.fn().mockResolvedValue(undefined);
        expect(handleOsc52Command(sequence, true, false, write)).toBe(true);
        expect(write).not.toHaveBeenCalled();
    });

    it("owns the sequence whatever it asked, and a query writes nothing", () => {
        const write = vi.fn().mockResolvedValue(undefined);
        const log = vi.fn();
        expect(handleOsc52Command("c;?", true, true, write, log)).toBe(true);
        expect(write).not.toHaveBeenCalled();
        expect(log).toHaveBeenCalledWith(expect.stringContaining("never answered"));
    });

    it("a failed clipboard write is logged, not thrown", async () => {
        const log = vi.fn();
        const write = vi.fn().mockRejectedValue(new Error("denied"));
        expect(handleOsc52Command(sequence, true, true, write, log)).toBe(true);
        await Promise.resolve();
        await Promise.resolve();
        expect(log).toHaveBeenCalledWith(expect.stringContaining("clipboard write failed"));
    });
});

describe("terminalHasKeyboard", () => {
    const textarea = { name: "this terminal" } as unknown as Element;
    const other = { name: "another element" } as unknown as Element;

    it("is true only for the active element in a page that has focus", () => {
        expect(terminalHasKeyboard(textarea, { activeElement: textarea, hasFocus: () => true })).toBe(true);
    });

    it("is false when the person has switched to another window or application, although the element is still active", () => {
        expect(terminalHasKeyboard(textarea, { activeElement: textarea, hasFocus: () => false })).toBe(false);
    });

    it("is false for another element and for a terminal that has no input element yet", () => {
        expect(terminalHasKeyboard(textarea, { activeElement: other, hasFocus: () => true })).toBe(false);
        expect(terminalHasKeyboard(undefined, { activeElement: other, hasFocus: () => true })).toBe(false);
        expect(terminalHasKeyboard(null, { activeElement: null, hasFocus: () => true })).toBe(false);
    });
});
