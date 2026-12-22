// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

import { createPreviewFollow, scrollPreviewTo } from "./preview-follow";

/** A scroller with the three geometry reads counted and a settable position. */
function box(scrollHeight: number, clientHeight: number, scrollTop = 0) {
    const el = document.createElement("div");
    document.body.appendChild(el);
    const reads = { scrollTop: 0, scrollHeight: 0, clientHeight: 0 };
    let top = scrollTop;
    Object.defineProperty(el, "scrollTop", {
        get: () => (reads.scrollTop++, top),
        set: (v: number) => {
            top = Math.min(v, Math.max(0, scrollHeight - clientHeight));
        },
    });
    Object.defineProperty(el, "scrollHeight", { get: () => (reads.scrollHeight++, scrollHeight) });
    Object.defineProperty(el, "clientHeight", { get: () => (reads.clientHeight++, clientHeight) });
    return { el, reads, top: () => top };
}

function follow(el: HTMLElement, following = true) {
    vi.spyOn(console, "info").mockImplementation(() => {});
    const f = createPreviewFollow({ el: () => el, hidden: () => false, tag: () => "t", following });
    f.attach(el);
    return f;
}

describe("a preview's resize, in two halves for a batch of callbacks", () => {
    it("measures the geometry, and pins to the bottom reading no layout at all", () => {
        const { el, reads, top } = box(1000, 200);
        const f = follow(el);
        const geo = f.measureResize();
        expect(geo).toEqual({ scrollTop: 0, scrollHeight: 1000, clientHeight: 200 });
        const before = { ...reads };
        f.applyResize(geo);
        expect(top()).toBe(800);
        expect(reads).toEqual(before);
    });

    it("does what resized() did: the same pin, the same follow state", () => {
        const one = box(1000, 200);
        const two = box(1000, 200);
        const a = follow(one.el);
        const b = follow(two.el);
        a.resized();
        b.applyResize(b.measureResize());
        expect(one.top()).toBe(two.top());
        expect(a.following()).toBe(b.following());
    });

    it("measures nothing for a preview that is hidden, detached or not yet bound, and applies nothing for that", () => {
        const { el, top } = box(1000, 200);
        const hidden = createPreviewFollow({ el: () => el, hidden: () => true, tag: () => "t", following: true });
        hidden.attach(el);
        expect(hidden.measureResize()).toBeNull();
        hidden.applyResize(null);
        expect(top()).toBe(0);
        const unbound = createPreviewFollow({ el: () => el, hidden: () => false, tag: () => "t", following: true });
        expect(unbound.measureResize()).toBeNull();
        const gone = box(1000, 200);
        const f = follow(gone.el);
        gone.el.remove();
        expect(f.measureResize()).toBeNull();
    });

    it("only tracks the geometry of a preview that starts at the top, and does not pin it", () => {
        const { el, top } = box(1000, 200);
        const f = follow(el, false);
        f.applyResize(f.measureResize());
        expect(top()).toBe(0);
    });

    it("a search reveal detaches first, so the next streamed chunk does not pin back over the match", () => {
        const { el, top } = box(1000, 200);
        const f = follow(el);
        f.resized();
        expect(top()).toBe(800);
        f.revealTo(120);
        expect(top()).toBe(120);
        expect(f.following()).toBe(false);
        // The next chunk lands: a resize while following would pin to the new bottom (1200 - 200).
        f.applyResize({ scrollTop: 120, scrollHeight: 1200, clientHeight: 200 });
        expect(top()).toBe(120);
        expect(f.following()).toBe(false);
    });

    it("a search reveal of a preview that starts at the top is a deliberate jump, not the default", () => {
        const { el, top } = box(1000, 200);
        const f = follow(el, false);
        expect(f.detachedByDefault()).toBe(true);
        f.revealTo(100);
        expect(top()).toBe(100);
        expect(f.detachedByDefault()).toBe(false);
        // Still streaming must not follow it again (streamingStarted checks detachedByDefault), and a
        // resize of overflowing content leaves the revealed position alone either way.
        f.applyResize({ scrollTop: 100, scrollHeight: 1200, clientHeight: 200 });
        expect(top()).toBe(100);
    });

    it("scrollPreviewTo routes through the bound controller, and writes any other box directly", () => {
        const { el, top } = box(1000, 200);
        const f = follow(el);
        scrollPreviewTo(el, 150);
        expect(top()).toBe(150);
        expect(f.following()).toBe(false);
        f.applyResize({ scrollTop: 150, scrollHeight: 1200, clientHeight: 200 });
        expect(top()).toBe(150);
        const bare = box(1000, 200);
        scrollPreviewTo(bare.el, 300);
        expect(bare.top()).toBe(300);
    });

    it("a rAF pin still reads the box itself (it has no geometry from a callback)", () => {
        const { el, reads, top } = box(1000, 200);
        const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => (cb(0), 1));
        const f = follow(el);
        f.pin();
        expect(top()).toBe(800);
        expect(reads.scrollHeight).toBeGreaterThan(0);
        raf.mockRestore();
    });
});
