// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BEHIND_FRAME_MS, DEFAULT_DRAG_REFRESH_MS, HEAVY_FRAME_MS, MEDIUM_PACE_MS, STARVED_ROUNDS, DRAG_PAUSE_MS, dragRefreshMs, dragRefreshTick, splitterDragActive, usePaneBodyHold } from "./pane-body-hold";

const KEY = "agentmux:pane-drag-refresh-ms";

/** A `.block-content` whose frame size the test can change, counting how often its width is measured. */
function frame(size: { w: number; h: number }) {
    const el = document.createElement("div");
    el.className = "block-content";
    const reads = { n: 0 };
    Object.defineProperty(el, "clientWidth", { get: () => (reads.n++, size.w) });
    Object.defineProperty(el, "clientHeight", { get: () => size.h });
    document.body.append(el);
    return { el, size, reads };
}

function mount(dragging: () => boolean, el: HTMLElement, view: string | undefined = "term") {
    let hold!: ReturnType<typeof usePaneBodyHold>;
    const dispose = createRoot((d) => {
        hold = usePaneBodyHold(dragging, () => el, () => view);
        return d;
    });
    return { hold, dispose };
}

describe("usePaneBodyHold during a drag", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        localStorage.clear();
    });
    afterEach(() => {
        vi.useRealTimers();
        document.body.replaceChildren();
        localStorage.clear();
    });

    it("holds the size at the start, and nothing before or after", () => {
        const f = frame({ w: 400, h: 300 });
        const [dragging, setDragging] = createSignal(false);
        const { hold, dispose } = mount(dragging, f.el);
        expect(hold()).toBeNull();
        setDragging(true);
        expect(hold()).toEqual({ width: 400, height: 300 });
        setDragging(false);
        expect(hold()).toBeNull();
        dispose();
    });

    it("lays the body out again at the frame's new size on each refresh, not on every pointer move", () => {
        const f = frame({ w: 400, h: 300 });
        const [dragging, setDragging] = createSignal(true);
        const { hold, dispose } = mount(dragging, f.el);
        f.size.w = 450; // the frame follows the pointer; the body does not, until the next refresh
        expect(hold()).toEqual({ width: 400, height: 300 });
        vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS);
        expect(hold()).toEqual({ width: 450, height: 300 });
        setDragging(false);
        dispose();
    });

    it("does not write a new hold when the frame's size has not changed", () => {
        const f = frame({ w: 400, h: 300 });
        const [dragging] = createSignal(true);
        const { hold, dispose } = mount(dragging, f.el);
        const first = hold();
        f.size.w = 400.4; // under a pixel: not a change
        vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS * 3);
        expect(hold()).toBe(first);
        dispose();
    });

    it("runs one clock for every held pane, and stops it with the last", () => {
        const a = frame({ w: 400, h: 300 });
        const b = frame({ w: 200, h: 300 });
        const [dragging, setDragging] = createSignal(true);
        const m1 = mount(dragging, a.el);
        const m2 = mount(dragging, b.el);
        expect(vi.getTimerCount()).toBe(1);
        setDragging(false);
        expect(vi.getTimerCount()).toBe(0);
        m1.dispose();
        m2.dispose();
    });


    describe("the catch-up clock", () => {
        // A pointer move stamped with the fake clock the catch-up clock reads (jsdom stamps events with the real one).
        const move = () => {
            const e = new Event("pointermove");
            Object.defineProperty(e, "timeStamp", { value: performance.now() });
            window.dispatchEvent(e);
        };
        // A frame is 16 ms on the fake clock.
        const frames = (n: number) => vi.advanceTimersByTime(16 * n);

        // A frame that begins 26 ms after the one before it: not late (BEHIND_FRAME_MS), but a catch-up before it was not cheap.
        const slowFrames = () => {
            const spy = vi
                .spyOn(window, "requestAnimationFrame")
                .mockImplementation((cb) => window.setTimeout(() => cb(performance.now()), 26) as unknown as number);
            const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
            return () => {
                spy.mockRestore();
                cancel.mockRestore();
            };
        };

        it("waits while the pointer keeps moving, and catches up when it pauses (a heavy body)", () => {
            const f = frame({ w: 400, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const { hold, dispose } = mount(dragging, f.el, "agent");
            f.size.w = 450;
            for (let t = 0; t < DEFAULT_DRAG_REFRESH_MS - 100; t += 16) {
                move();
                frames(1);
            }
            expect(hold()).toEqual({ width: 400, height: 300 });
            vi.advanceTimersByTime(DRAG_PAUSE_MS + 32);
            expect(hold()).toEqual({ width: 450, height: 300 });
            setDragging(false);
            dispose();
        });

        it("catches up at the latest after the pace even while the pointer keeps moving (a body that is not cheap)", () => {
            const restore = slowFrames();
            const f = frame({ w: 400, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const { hold, dispose } = mount(dragging, f.el);
            f.size.w = 450;
            for (let t = 0; t < DEFAULT_DRAG_REFRESH_MS + 128; t += 26) {
                move();
                vi.advanceTimersByTime(26);
            }
            expect(hold()).toEqual({ width: 450, height: 300 });
            setDragging(false);
            dispose();
            restore();
        });

        describe("a body that is cheap follows its frame", () => {
            it("on every frame its size changes, while the pointer keeps moving, and tries a body once to know", () => {
                const f = frame({ w: 400, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const { hold, dispose } = mount(dragging, f.el);
                for (let i = 1; i <= 12; i++) {
                    f.size.w = 400 + i * 10;
                    move();
                    frames(1);
                    // The body is at most a frame behind its frame, not a pace.
                    expect(hold()!.width).toBeGreaterThanOrEqual(400 + (i - 1) * 10);
                }
                expect(hold()!.width).toBeGreaterThanOrEqual(500);
                setDragging(false);
                dispose();
            });

            it("is not a reason for the pace's round or the browser pages' clock to run", () => {
                const f = frame({ w: 400, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const { dispose } = mount(dragging, f.el);
                const before = dragRefreshTick();
                for (let i = 1; i <= 12; i++) {
                    f.size.w = 400 + i * 10;
                    move();
                    frames(1);
                }
                expect(dragRefreshTick()).toBe(before);
                setDragging(false);
                dispose();
            });

            it("goes to the medium pace when a catch-up costs the next frame more than a frame", () => {
                const restore = slowFrames();
                const f = frame({ w: 400, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const { hold, dispose } = mount(dragging, f.el);
                for (let i = 1; i <= 8; i++) {
                    f.size.w = 400 + i * 10;
                    move();
                    vi.advanceTimersByTime(26);
                }
                // It was tried once (the first frame), found not cheap, and then catches up on MEDIUM_PACE_MS, not on every
                // frame: 8 frames of change (208 ms), the try and one pace.
                expect(hold()!.width).toBeGreaterThan(400 + 3 * 10);
                expect(hold()!.width).toBeLessThan(400 + 7 * 10);
                setDragging(false);
                dispose();
                restore();
            });

            // A frame whose delay is `late` ms after a catch-up and 16 ms otherwise: what an editor (32 ms) or a transcript (70 ms) costs.
            const costing = (late: number, ran: () => number) =>
                vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
                    const delay = ran() > 0 ? late : 16;
                    return window.setTimeout(() => cb(performance.now()), delay) as unknown as number;
                });

            it("follows a medium body (an editor, 32 ms a catch-up) every MEDIUM_PACE_MS while the pointer moves, not only at a pause", () => {
                const f = frame({ w: 400, h: 300 });
                // A catch-up reads the size once; the frame after one that read it begins 32 ms late.
                let seen = 0;
                const spy = costing(32, () => {
                    const n = f.reads.n - seen;
                    seen = f.reads.n;
                    return n;
                });
                const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
                const [dragging, setDragging] = createSignal(true);
                const { hold, dispose } = mount(dragging, f.el, "editor");
                const widths: number[] = [];
                for (let t = 0; t < 1200; t += 16) {
                    f.size.w = 400 + t;
                    move();
                    vi.advanceTimersByTime(16);
                    widths.push(hold()!.width);
                }
                // About one catch-up per pace: from the second on, never more than a pace and a few frames behind.
                const lastWidth = widths.at(-1)!;
                expect(lastWidth).toBeGreaterThan(400 + 1200 - (MEDIUM_PACE_MS + 6 * 16));
                const changes = widths.filter((w, i) => i > 0 && w !== widths[i - 1]).length;
                expect(changes).toBeLessThanOrEqual(Math.ceil(1200 / MEDIUM_PACE_MS) + 1);
                setDragging(false);
                dispose();
                spy.mockRestore();
                cancel.mockRestore();
            });

            it("serves only one medium body per pace, whatever their number", () => {
                const frs = [0, 1, 2].map((k) => frame({ w: 300 + k * 100, h: 300 }));
                let seen = 0;
                const total = () => frs.reduce((n, fr) => n + fr.reads.n, 0);
                const spy = costing(36, () => {
                    const n = total() - seen;
                    seen = total();
                    return n;
                });
                const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
                const [dragging, setDragging] = createSignal(true);
                const ms = frs.map((fr) => mount(dragging, fr.el, "editor"));
                const changedAt: number[] = [];
                let last = ms.map((m) => m.hold()!.width);
                for (let t = 0; t < 1500; t += 16) {
                    frs.forEach((fr, k) => (fr.size.w = 300 + k * 100 + t));
                    move();
                    vi.advanceTimersByTime(16);
                    const now = ms.map((m) => m.hold()!.width);
                    changedAt.push(now.filter((w, k) => w !== last[k]).length);
                    last = now;
                }
                // Once each has been tried alone, no frame lays out two of them, and the late frames are a pace apart.
                expect(Math.max(...changedAt.slice(12))).toBeLessThanOrEqual(1);
                expect(changedAt.slice(12).filter((n) => n > 0).length).toBeLessThanOrEqual(Math.ceil((1500 - 192) / MEDIUM_PACE_MS) + 1);
                setDragging(false);
                ms.forEach((m) => m.dispose());
                spy.mockRestore();
                cancel.mockRestore();
            });

            it("keeps a body whose catch-up costs more than HEAVY_FRAME_MS for a pause, as before", () => {
                const f = frame({ w: 400, h: 300 });
                let seen = 0;
                const spy = costing(HEAVY_FRAME_MS + 20, () => {
                    const n = f.reads.n - seen;
                    seen = f.reads.n;
                    return n;
                });
                const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
                const [dragging, setDragging] = createSignal(true);
                const { hold, dispose } = mount(dragging, f.el, "term");
                for (let t = 0; t < 900; t += 16) {
                    f.size.w = 400 + t;
                    move();
                    vi.advanceTimersByTime(16);
                }
                // The try at the start made a very late frame: heavy. Moving for 900 ms moves it by nothing since.
                expect(hold()!.width).toBeLessThan(400 + 100);
                vi.advanceTimersByTime(DRAG_PAUSE_MS + 100);
                expect(hold()!.width).toBeGreaterThan(400 + 800);
                setDragging(false);
                dispose();
                spy.mockRestore();
                cancel.mockRestore();
            });

            it("share a frame when they cost it nothing: six light panes are not six frames behind", () => {
                const frs = [0, 1, 2, 3, 4, 5].map((i) => frame({ w: 200 + i * 10, h: 300 }));
                const [dragging, setDragging] = createSignal(true);
                const ms = frs.map((fr) => mount(dragging, fr.el));
                let worst = 0;
                for (let i = 1; i <= 40; i++) {
                    frs.forEach((fr, k) => (fr.size.w = 200 + k * 10 + i * 10));
                    move();
                    frames(1);
                    if (i > 12) {
                        const behind = Math.max(...ms.map((m, k) => (200 + k * 10 + i * 10 - m.hold()!.width) / 10));
                        worst = Math.max(worst, behind);
                    }
                }
                // Once each has been tried (one a frame), the bodies are at most two frames behind, not six.
                expect(worst).toBeLessThanOrEqual(2);
                setDragging(false);
                ms.forEach((m) => m.dispose());
            });

            it("lays a body of unknown cost out alone, even when the budget is up from the bodies before it", () => {
                const a = frame({ w: 400, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const ma = mount(dragging, a.el);
                for (let i = 1; i <= 12; i++) {
                    a.size.w = 400 + i * 10;
                    move();
                    frames(1); // A is tried, found cheap, and the shared frame is up to several
                }
                const b = frame({ w: 200, h: 300 });
                const c = frame({ w: 300, h: 300 });
                const mb = mount(dragging, b.el);
                const mc = mount(dragging, c.el);
                b.size.w = 250;
                c.size.w = 350;
                const moved = () => [mb, mc].filter((m, i) => m.hold()!.width !== [200, 300][i]).length;
                let most = 0;
                for (let i = 0; i < 6; i++) {
                    const before = moved();
                    frames(1);
                    most = Math.max(most, moved() - before);
                }
                // B and C have no known cost: each is laid out in a frame of its own, not the two in one.
                expect(most).toBe(1);
                expect(moved()).toBe(2);
                setDragging(false);
                [ma, mb, mc].forEach((m) => m.dispose());
            });

            it("do not grow again at once after a late shared frame: bodies that are cheap alone and dear together stall the border rarely", () => {
                const frs = [0, 1, 2, 3].map((i) => frame({ w: 200 + i * 10, h: 300 }));
                const [dragging, setDragging] = createSignal(true);
                const ms = frs.map((fr) => mount(dragging, fr.el));
                // A frame in which two or more bodies caught up makes the next frame begin 40 ms late; one body, or none, 16 ms.
                let seen = ms.map((m) => m.hold()!.width);
                let late = 0;
                const spy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
                    const now = ms.map((m) => m.hold()!.width);
                    const caught = now.filter((w, i) => w !== seen[i]).length;
                    seen = now;
                    if (caught >= 2) late++;
                    return window.setTimeout(() => cb(performance.now()), caught >= 2 ? 40 : 16) as unknown as number;
                });
                const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
                for (let i = 1; i <= 60; i++) {
                    frs.forEach((fr, k) => (fr.size.w = 200 + k * 10 + i * 10));
                    move();
                    vi.advanceTimersByTime(16);
                }
                // Over about a second: a late frame when it grows again, once a pace (500 ms), not every other frame.
                expect(late).toBeLessThanOrEqual(4);
                setDragging(false);
                ms.forEach((m) => m.dispose());
                spy.mockRestore();
                cancel.mockRestore();
            });

            it("share fewer when the shared frame is late, down to one, and none is called heavy for it", () => {
                const restore = slowFrames();
                const frs = [0, 1, 2, 3].map((i) => frame({ w: 200 + i * 10, h: 300 }));
                const [dragging, setDragging] = createSignal(true);
                const ms = frs.map((fr) => mount(dragging, fr.el));
                for (let i = 1; i <= 30; i++) {
                    frs.forEach((fr, k) => (fr.size.w = 200 + k * 10 + i * 10));
                    move();
                    vi.advanceTimersByTime(26);
                }
                // Each frame costs more than a frame, so each catch-up runs alone, on the pace: nobody runs every frame.
                expect(ms.some((m, k) => 200 + k * 10 + 30 * 10 - m.hold()!.width >= 50)).toBe(true);
                setDragging(false);
                ms.forEach((m) => m.dispose());
                restore();
            });

            it("is cheap again after one late frame, once a quiet catch-up shows it is (a body is not heavy for the rest of the drag)", () => {
                const delays = [16, 70]; // the frame after its first catch-up begins very late: the body is called heavy
                const spy = vi
                    .spyOn(window, "requestAnimationFrame")
                    .mockImplementation((cb) => window.setTimeout(() => cb(performance.now()), delays.shift() ?? 16) as unknown as number);
                const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
                const f = frame({ w: 400, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const { hold, dispose } = mount(dragging, f.el);
                f.size.w = 410;
                vi.advanceTimersByTime(16 + 70); // caught up in frame 1, found heavy in frame 2
                f.size.w = 500;
                for (let i = 0; i < 6; i++) {
                    move();
                    vi.advanceTimersByTime(16);
                }
                expect(hold()!.width).toBe(410); // heavy: it waits for a pause
                vi.advanceTimersByTime(DRAG_PAUSE_MS + 48); // the pause: it catches up, and the frame after it is quiet
                expect(hold()!.width).toBe(500);
                for (let i = 1; i <= 8; i++) {
                    f.size.w = 500 + i * 10;
                    move();
                    vi.advanceTimersByTime(16);
                }
                expect(hold()!.width).toBeGreaterThanOrEqual(500 + 6 * 10); // cheap again: within a frame or two
                setDragging(false);
                dispose();
                spy.mockRestore();
                cancel.mockRestore();
            });

            it("is not made to wait by a heavy body, and a heavy body is not made to run by it", () => {
                const agent = frame({ w: 400, h: 300 });
                const term = frame({ w: 200, h: 300 });
                const [dragging, setDragging] = createSignal(true);
                const a = mount(dragging, agent.el, "agent");
                const t = mount(dragging, term.el, "term");
                for (let i = 1; i <= 12; i++) {
                    agent.size.w = 400 + i * 10;
                    term.size.w = 200 + i * 10;
                    move();
                    frames(1);
                }
                expect(t.hold()!.width).toBeGreaterThanOrEqual(200 + 11 * 10);
                expect(a.hold()).toEqual({ width: 400, height: 300 });
                setDragging(false);
                a.dispose();
                t.dispose();
            });
        });

        it("lays out one body in a frame, not all of them in one, while their costs are not known", () => {
            const a = frame({ w: 400, h: 300 });
            const b = frame({ w: 200, h: 300 });
            const c = frame({ w: 300, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const holds = [mount(dragging, a.el), mount(dragging, b.el), mount(dragging, c.el)];
            for (const fr of [a, b, c]) fr.size.w += 50;
            const changed = () => holds.filter((m, i) => m.hold()!.width !== [400, 200, 300][i]).length;
            let most = 0;
            for (let i = 0; i < 8; i++) {
                const before = changed();
                frames(1);
                most = Math.max(most, changed() - before);
            }
            // A body whose cost is not known is laid out alone in its frame.
            expect(most).toBe(1);
            expect(changed()).toBe(3);
            setDragging(false);
            holds.forEach((m) => m.dispose());
        });


        it("keeps a transcript (a heavy body) for a pause while the pointer keeps moving, however long; a terminal catches up at the pace", () => {
            const agent = frame({ w: 400, h: 300 });
            const term = frame({ w: 200, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const a = mount(dragging, agent.el, "agent");
            const t = mount(dragging, term.el, "term");
            agent.size.w = 450;
            term.size.w = 250;
            for (let ms = 0; ms < DEFAULT_DRAG_REFRESH_MS + 100; ms += 16) {
                move();
                frames(1);
            }
            expect(t.hold()).toEqual({ width: 250, height: 300 });
            expect(a.hold()).toEqual({ width: 400, height: 300 });
            for (let ms = 0; ms < DEFAULT_DRAG_REFRESH_MS * 8; ms += 16) {
                move();
                frames(1);
            }
            expect(a.hold()).toEqual({ width: 400, height: 300 });
            setDragging(false);
            a.dispose();
            t.dispose();
        });

        it("catches a transcript up when the pointer pauses", () => {
            const agent = frame({ w: 400, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const a = mount(dragging, agent.el, "agent");
            agent.size.w = 450;
            vi.advanceTimersByTime(DRAG_PAUSE_MS + 48);
            expect(a.hold()).toEqual({ width: 450, height: 300 });
            setDragging(false);
            a.dispose();
        });

        it("does not lay out a body in a frame that began late: the page is behind", () => {
            // Every frame comes later than BEHIND_FRAME_MS after the one before it.
            const spy = vi
                .spyOn(window, "requestAnimationFrame")
                .mockImplementation((cb) => window.setTimeout(() => cb(performance.now()), BEHIND_FRAME_MS + 20) as unknown as number);
            const cancel = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => window.clearTimeout(id));
            const f = frame({ w: 400, h: 300 });
            const [dragging, setDragging] = createSignal(true);
            const { hold, dispose } = mount(dragging, f.el);
            vi.advanceTimersByTime(BEHIND_FRAME_MS + 20); // the first frame has none before it to be late after
            f.size.w = 450;
            vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS * (STARVED_ROUNDS - 1));
            expect(hold()).toEqual({ width: 400, height: 300 });
            // ... but not for ever: a display that only ever draws late still catches up, at a bounded wait.
            vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS * 2);
            expect(hold()).toEqual({ width: 450, height: 300 });
            setDragging(false);
            dispose();
            spy.mockRestore();
            cancel.mockRestore();
        });

        it("ticks the browser panes' clock once a round, and says a drag is on only while it is", () => {
            const f = frame({ w: 400, h: 300 });
            const [dragging, setDragging] = createSignal(false);
            const { dispose } = mount(dragging, f.el);
            expect(splitterDragActive()).toBe(false);
            setDragging(true);
            expect(splitterDragActive()).toBe(true);
            const before = dragRefreshTick();
            f.size.w = 450;
            vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS);
            expect(dragRefreshTick()).toBeGreaterThan(before);
            setDragging(false);
            expect(splitterDragActive()).toBe(false);
            dispose();
        });
    });

    describe("with a ResizeObserver", () => {
        // The module keeps one observer for the page, made by the first pane that mounts with a ResizeObserver
        // to hand: every fake shares one registry, so the test can report sizes whichever test made it.
        const observed = new Set<Element>();
        let callback: ResizeObserverCallback | undefined;
        class FakeObserver {
            constructor(c: ResizeObserverCallback) {
                callback = c;
            }
            observe(el: Element) {
                observed.add(el);
            }
            unobserve(el: Element) {
                observed.delete(el);
            }
            disconnect() {}
        }
        const report = (el: Element, w: number, h: number) =>
            callback?.(
                [{ target: el, contentBoxSize: [{ inlineSize: w, blockSize: h }], contentRect: { width: w, height: h } } as unknown as ResizeObserverEntry],
                {} as ResizeObserver,
            );

        beforeEach(() => {
            vi.stubGlobal("ResizeObserver", FakeObserver);
        });
        afterEach(() => {
            vi.unstubAllGlobals();
            observed.clear();
        });

        it("holds the size the observer last reported, without asking the page to lay out", () => {
            const f = frame({ w: 1, h: 1 });
            const [dragging, setDragging] = createSignal(false);
            const { hold, dispose } = mount(dragging, f.el);
            expect(observed.has(f.el)).toBe(true);
            report(f.el, 640, 360);
            f.reads.n = 0;
            setDragging(true);
            expect(hold()).toEqual({ width: 640, height: 360 });
            report(f.el, 700, 360); // the frame follows the pointer; the body does not, until the next refresh
            expect(hold()).toEqual({ width: 640, height: 360 });
            vi.advanceTimersByTime(DEFAULT_DRAG_REFRESH_MS);
            expect(hold()).toEqual({ width: 700, height: 360 });
            expect(f.reads.n).toBe(0);
            setDragging(false);
            dispose();
            expect(observed.has(f.el)).toBe(false);
        });

        it("measures when the observer has not reported yet", () => {
            const f = frame({ w: 320, h: 200 });
            const [dragging] = createSignal(true);
            const { hold, dispose } = mount(dragging, f.el);
            expect(hold()).toEqual({ width: 320, height: 200 });
            dispose();
        });
    });

    it("repaints only on release when the refresh pace is 0", () => {
        localStorage.setItem(KEY, "0");
        const f = frame({ w: 400, h: 300 });
        const [dragging] = createSignal(true);
        const timersBefore = vi.getTimerCount(); // storage itself may hold a timer
        const { hold, dispose } = mount(dragging, f.el);
        expect(vi.getTimerCount()).toBe(timersBefore);
        f.size.w = 500;
        vi.advanceTimersByTime(5000);
        expect(hold()).toEqual({ width: 400, height: 300 });
        dispose();
    });

    it("never holds a browser pane", () => {
        const f = frame({ w: 400, h: 300 });
        const [dragging] = createSignal(true);
        const { hold, dispose } = mount(dragging, f.el, "browser");
        expect(hold()).toBeNull();
        dispose();
    });
});

describe("dragRefreshMs", () => {
    afterEach(() => localStorage.clear());

    it("is the default, or the stored pace, 0 included; a bad value is the default", () => {
        expect(dragRefreshMs()).toBe(DEFAULT_DRAG_REFRESH_MS);
        localStorage.setItem(KEY, "60");
        expect(dragRefreshMs()).toBe(60);
        localStorage.setItem(KEY, "0");
        expect(dragRefreshMs()).toBe(0);
        localStorage.setItem(KEY, "fast");
        expect(dragRefreshMs()).toBe(DEFAULT_DRAG_REFRESH_MS);
        localStorage.setItem(KEY, "-5");
        expect(dragRefreshMs()).toBe(DEFAULT_DRAG_REFRESH_MS);
    });
});
