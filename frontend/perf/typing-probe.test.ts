// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { classifyFrame, hadLongTask, pageState, type LongFrame } from "./long-frames";
import {
    BUDGET_P99_MS,
    createTypingProbe,
    isTypingKey,
    percentile,
    startTypingProbe,
    surfaceOf,
    WINDOW_MS,
} from "./typing-probe";

afterEach(() => {
    document.body.innerHTML = "";
    vi.restoreAllMocks();
});

const html = (markup: string): Element => {
    document.body.innerHTML = markup;
    return document.body.firstElementChild as Element;
};

describe("which surface a key is typed on", () => {
    it("names each surface from the field it lands in", () => {
        expect(surfaceOf(html('<textarea class="agent-input"></textarea>'))).toBe("composer");
        expect(surfaceOf(html('<div class="xterm"><textarea class="xterm-helper-textarea"></textarea></div>').querySelector("textarea"))).toBe("terminal");
        expect(surfaceOf(html('<div class="cm-editor"><div class="cm-content" contenteditable="true"></div></div>').querySelector(".cm-content"))).toBe("editor");
        expect(surfaceOf(html('<input class="command-palette-input" />'))).toBe("palette");
        expect(surfaceOf(html('<input class="browser-address-bar" />'))).toBe("address-bar");
        expect(surfaceOf(html("<input />"))).toBe("input");
        expect(surfaceOf(html('<input type="search" />'))).toBe("input");
        expect(surfaceOf(html("<textarea></textarea>"))).toBe("input");
        expect(surfaceOf(html('<div contenteditable="true"><span id="x"></span></div>').querySelector("#x"))).toBe("text");
    });

    it("ignores what is not a text field", () => {
        expect(surfaceOf(html("<button>go</button>"))).toBeNull();
        expect(surfaceOf(html('<input type="checkbox" />'))).toBeNull();
        expect(surfaceOf(html('<div contenteditable="false"></div>'))).toBeNull();
        expect(surfaceOf(null)).toBeNull();
    });
});

describe("which keys are timed", () => {
    const key = (over: Partial<KeyboardEvent> & { key: string }) => ({ ctrlKey: false, metaKey: false, altKey: false, isComposing: false, ...over });
    it("takes a character, Backspace and Delete", () => {
        expect(isTypingKey(key({ key: "a" }))).toBe(true);
        expect(isTypingKey(key({ key: " " }))).toBe(true);
        expect(isTypingKey(key({ key: "Backspace" }))).toBe(true);
        expect(isTypingKey(key({ key: "Delete" }))).toBe(true);
    });
    it("leaves out shortcuts, Enter, arrows and composition", () => {
        expect(isTypingKey(key({ key: "c", ctrlKey: true }))).toBe(false);
        expect(isTypingKey(key({ key: "k", metaKey: true }))).toBe(false);
        expect(isTypingKey(key({ key: "Enter" }))).toBe(false);
        expect(isTypingKey(key({ key: "ArrowUp" }))).toBe(false);
        expect(isTypingKey(key({ key: "a", isComposing: true }))).toBe(false);
    });
});

describe("percentiles", () => {
    it("takes the nearest rank", () => {
        const v = Array.from({ length: 100 }, (_, i) => i + 1);
        expect(percentile(v, 50)).toBe(50);
        expect(percentile(v, 95)).toBe(95);
        expect(percentile(v, 99)).toBe(99);
        expect(percentile(v, 100)).toBe(100);
        expect(percentile([], 99)).toBe(0);
        expect(percentile([7], 99)).toBe(7);
    });
});

// A clock and a frame the test advances by hand.
function rig() {
    let t = 1000;
    const lines: string[] = [];
    const scheduled: { atFrame: () => void; afterPaint: () => void; called: boolean }[] = [];
    const probe = createTypingProbe({
        log: (l) => lines.push(l),
        now: () => t,
        nextPaint: (atFrame, afterPaint) => scheduled.push({ atFrame, afterPaint, called: false }),
    });
    return {
        probe,
        lines,
        at: (ms: number) => void (t = ms),
        /** The frame callback and the message after the rendering, for every frame asked for so far. */
        frame: () => {
            for (const e of scheduled.splice(0)) {
                e.atFrame();
                e.afterPaint();
            }
        },
        /** Only the oldest frame's callback: the rendering has not ended yet. */
        frameCallback: () => {
            const e = scheduled.find((x) => !x.called);
            if (!e) throw new Error("no frame asked for");
            e.called = true;
            e.atFrame();
        },
        /** The message after the oldest frame's rendering. */
        paint: () => scheduled.shift()?.afterPaint(),
        pendingFrames: () => scheduled.length,
    };
}

describe("the key-to-paint line", () => {
    it("times each key from its start to the frame that follows, per surface", () => {
        const r = rig();
        r.probe.key("composer", 1000);
        r.at(1010);
        r.frame();
        r.probe.key("composer", 1020);
        r.probe.key("terminal", 1021);
        r.at(1070);
        r.frame();
        r.probe.flush();
        expect(r.lines).toHaveLength(2);
        const composer = r.lines.find((l) => l.includes("surface=composer"))!;
        expect(composer).toContain("keys=2");
        expect(composer).toContain("worst=50ms");
        expect(composer).toContain("window=60s");
        expect(r.lines.find((l) => l.includes("surface=terminal"))).toContain("keys=1");
    });

    it("asks for one frame for all the keys pressed before it, however many", () => {
        const r = rig();
        for (let i = 0; i < 20; i++) r.probe.key("composer", 1000 + i);
        expect(r.pendingFrames()).toBe(1);
        r.at(1030);
        r.frame();
        r.probe.key("composer", 1031);
        expect(r.pendingFrames()).toBe(1);
    });

    it("times a key pressed after the frame callback against the next frame, not the one before it", () => {
        const r = rig();
        r.probe.key("composer", 1000);
        r.at(1010);
        r.frameCallback();
        // Between the frame callback and the end of its rendering.
        r.probe.key("composer", 1012);
        expect(r.pendingFrames()).toBe(2);
        r.at(1020);
        r.paint();
        r.at(1050);
        r.frameCallback();
        r.paint();
        r.probe.flush();
        const line = r.lines[0];
        expect(line).toContain("keys=2");
        // 20 ms for the first key; the second waited for the following frame: 1050 - 1012.
        expect(line).toContain("worst=38ms");
    });

    it("counts stalls and freezes, and marks a minute over the budget", () => {
        const r = rig();
        r.probe.key("composer", 1000);
        r.at(1120);
        r.frame();
        r.probe.key("composer", 1200);
        r.at(1500);
        r.frame();
        r.probe.flush();
        const line = r.lines[0];
        expect(line).toContain("stalls100=2");
        expect(line).toContain("stalls250=1");
        expect(line).toContain("OVER-BUDGET");
    });

    it("is not marked when the 99th percentile is inside the budget", () => {
        const r = rig();
        for (let i = 0; i < 50; i++) {
            r.probe.key("composer", 1000);
            r.at(1000 + BUDGET_P99_MS - 2);
            r.frame();
        }
        r.probe.flush();
        expect(r.lines[0]).not.toContain("OVER-BUDGET");
        expect(r.lines[0]).toContain("stalls100=0");
        expect(r.lines[0]).not.toContain("causes=");
    });

    it("says what a stall was by the long frame it overlapped, and unknown when none did", () => {
        const r = rig();
        const frame = (startTime: number, duration: number, scripts: LongFrame["scripts"]): LongFrame => ({ startTime, duration, scripts });
        r.probe.frame(frame(1010, 300, [{ duration: 280, invokerType: "event-listener", invoker: "DOMWebSocket.onmessage" }]));
        r.probe.key("composer", 1000);
        r.at(1400);
        r.frame();
        r.probe.key("composer", 5000);
        r.at(5200);
        r.frame();
        r.probe.flush();
        const line = r.lines[0];
        expect(line).toContain("causes=");
        expect(line).toContain("ws-message:1");
        expect(line).toContain("unknown:1");
    });

    it("writes nothing for a minute with no keys, and starts the next minute clean", () => {
        const r = rig();
        r.probe.flush();
        expect(r.lines).toEqual([]);
        r.probe.key("input", 1000);
        r.at(1008);
        r.frame();
        r.probe.flush();
        r.probe.flush();
        expect(r.lines).toHaveLength(1);
    });

    it("reports what the probe itself cost per key", () => {
        const r = rig();
        r.probe.key("composer", 1000);
        r.probe.addCost(0.05);
        r.at(1010);
        r.frame();
        r.probe.flush();
        expect(r.lines[0]).toMatch(/probe=0\.0[0-9]{2}ms\/key/);
    });

    it("never writes a key or what was typed", () => {
        const r = rig();
        r.probe.key("composer", 1000);
        r.at(1010);
        r.frame();
        r.probe.flush();
        expect(r.lines[0]).toMatch(/^\[perf\] typing key-to-paint /);
        expect(r.lines[0]).not.toMatch(/key=|text=|value=/);
    });
});

describe("classifying a long frame", () => {
    const script = (over: Partial<NonNullable<LongFrame["scripts"]>[number]>) => ({ duration: 100, ...over });
    it("calls a frame that was mostly neither script nor rendering by whether a long task was in it", () => {
        // A long task in it: the thread was busy with something the page's script did not do.
        expect(classifyFrame({ startTime: 0, duration: 800, blockingDuration: 700, scripts: [] })).toBe("other-task");
        // None: the frame was produced late.
        expect(classifyFrame({ startTime: 0, duration: 800, scripts: [] })).toBe("late-frame");
        expect(classifyFrame({ startTime: 0, duration: 800 })).toBe("late-frame");
    });
    it("does not take a blocking figure that only the rendering time made positive for a long task", () => {
        // Four tasks of 20 ms, none listed, then 40 ms of rendering: the browser adds the rendering to the longest task
        // (20 + 40 - 50 = 10), and no task was long.
        const shortTasks: LongFrame = { startTime: 0, duration: 120, blockingDuration: 10, renderStart: 80, scripts: [] };
        expect(hadLongTask(shortTasks)).toBe(false);
        expect(classifyFrame(shortTasks)).toBe("late-frame");
        // The same frame with one task of 70 ms: its 20 ms over, and the rendering on top.
        const oneLong: LongFrame = { startTime: 0, duration: 120, blockingDuration: 60, renderStart: 80, scripts: [] };
        expect(hadLongTask(oneLong)).toBe(true);
        expect(classifyFrame(oneLong)).toBe("other-task");
        // A task of exactly 50 ms adds nothing of its own: the figure is the rendering time, and that is a long task.
        expect(hadLongTask({ startTime: 0, duration: 90, blockingDuration: 40, renderStart: 50 })).toBe(true);
        // A frame that never rendered: any blocking is a task's own.
        expect(hadLongTask({ startTime: 0, duration: 90, blockingDuration: 1 })).toBe(true);
        expect(hadLongTask({ startTime: 0, duration: 90 })).toBe(false);
    });
    it("does not name such a frame after a small script that happens to be in it", () => {
        // 7 ms of websocket handling in a 118 ms frame with 7 ms of rendering: the message is not what was slow.
        const ws = script({ startTime: 0, duration: 7, invokerType: "event-listener", invoker: "DOMWebSocket.onmessage" });
        expect(classifyFrame({ startTime: 0, duration: 118, blockingDuration: 46, renderStart: 111, scripts: [ws] })).toBe("other-task");
        const tick = script({ startTime: 0, duration: 6, invokerType: "user-callback", invoker: "TimerHandler:setInterval" });
        expect(classifyFrame({ startTime: 0, duration: 70, blockingDuration: 16, renderStart: 65, scripts: [tick] })).toBe("other-task");
    });
    it("calls a frame whose rendering outweighs its scripts rendering", () => {
        expect(classifyFrame({ startTime: 0, duration: 180, renderStart: 10, styleAndLayoutStart: 20 })).toBe("render");
        const ws = script({ startTime: 0, duration: 20, invokerType: "event-listener", invoker: "DOMWebSocket.onmessage" });
        expect(classifyFrame({ startTime: 0, duration: 180, renderStart: 25, scripts: [ws] })).toBe("render");
    });
    it("counts a frame callback that ran inside the rendering steps as script, not as rendering", () => {
        const raf = script({ startTime: 12, duration: 80, invokerType: "user-callback", invoker: "FrameRequestCallback" });
        expect(classifyFrame({ startTime: 0, duration: 100, renderStart: 10, scripts: [raf] })).toBe("frame-callback");
    });
    it("calls a frame whose scripts mostly waited for layout forced layout", () => {
        expect(classifyFrame({ startTime: 0, duration: 500, scripts: [script({ duration: 400, forcedStyleAndLayoutDuration: 300, invoker: "DOMWindow.onwheel", invokerType: "event-listener" })] })).toBe("forced-layout");
    });
    it("otherwise goes by what invoked the slowest script", () => {
        expect(classifyFrame({ startTime: 0, duration: 200, scripts: [script({ invokerType: "event-listener", invoker: "DOMWebSocket.onmessage" })] })).toBe("ws-message");
        expect(classifyFrame({ startTime: 0, duration: 200, scripts: [script({ invokerType: "user-callback", invoker: "FrameRequestCallback" })] })).toBe("frame-callback");
        expect(classifyFrame({ startTime: 0, duration: 200, scripts: [script({ invokerType: "user-callback", invoker: "TimerHandler:setTimeout" })] })).toBe("script");
    });
});

describe("the state of the page when a long frame is written", () => {
    const setVisibility = (state: DocumentVisibilityState) => vi.spyOn(document, "visibilityState", "get").mockReturnValue(state);
    it("says nothing when the page is in view and focused", () => {
        setVisibility("visible");
        vi.spyOn(document, "hasFocus").mockReturnValue(true);
        expect(pageState()).toBe("");
    });
    it("says when the page is hidden, or visible but not focused", () => {
        setVisibility("hidden");
        expect(pageState()).toBe(" [page hidden]");
        setVisibility("visible");
        vi.spyOn(document, "hasFocus").mockReturnValue(false);
        expect(pageState()).toBe(" [window not focused]");
    });
});

describe("on the page", () => {
    it("times a key pressed in a field and ignores one that is not typing", async () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => setTimeout(() => cb(0), 16));
        // A channel the fake clock can drive: a message is a timer, so it arrives after the frame callback that posted it.
        vi.stubGlobal(
            "MessageChannel",
            class {
                port1: { onmessage: (() => void) | null; close: () => void } = { onmessage: null, close: () => {} };
                port2 = { postMessage: () => void setTimeout(() => this.port1.onmessage?.(), 0) };
            }
        );
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const stop = startTypingProbe();
        expect(stop).not.toBeNull();
        const field = html('<textarea class="agent-input"></textarea>') as HTMLTextAreaElement;
        field.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }));
        field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "b", bubbles: true }));
        await vi.advanceTimersByTimeAsync(WINDOW_MS + 100);
        const lines = warn.mock.calls.map((c) => String(c[0])).filter((l) => l.includes("typing key-to-paint"));
        stop!();
        vi.useRealTimers();
        vi.unstubAllGlobals();
        expect(lines).toHaveLength(1);
        expect(lines[0]).toContain("surface=composer");
        expect(lines[0]).toContain("keys=1");
    });
});
