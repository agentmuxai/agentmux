// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
    FIT_ATTR,
    FIT_EDGE_VAR,
    FIT_H_VAR,
    FIT_RING_VAR,
    FIT_W_VAR,
    fitFloaterRoot,
    installFloaterRingFit,
    refitFloater,
    type FloaterWindowSize,
} from "./floater-ring-fit";
import { HOLD_ATTR } from "./floater-edge-hold";

const read = (root: HTMLElement, name: string): number => parseFloat(root.style.getPropertyValue(name));

describe("fitFloaterRoot", () => {
    it.each([1, 1.25, 1.5, 1.75, 2])("fits the page inside the window's border at scale %s, on whole device pixels", (dpr) => {
        const root = document.createElement("div");
        fitFloaterRoot(root, { width: 753, height: 883, border: 1 }, dpr);
        expect(read(root, FIT_EDGE_VAR) * dpr).toBeCloseTo(1);
        expect(read(root, FIT_W_VAR) * dpr).toBeCloseTo(751);
        expect(read(root, FIT_H_VAR) * dpr).toBeCloseTo(881);
        const ring = read(root, FIT_RING_VAR) * dpr;
        expect(ring).toBeCloseTo(Math.round(2 * dpr));
        expect(root.hasAttribute(FIT_ATTR)).toBe(true);
    });

    it("takes the whole window where no border is drawn", () => {
        const root = document.createElement("div");
        fitFloaterRoot(root, { width: 753, height: 883 }, 1.25);
        expect(read(root, FIT_EDGE_VAR)).toBe(0);
        expect(read(root, FIT_W_VAR)).toBeCloseTo(602.4);
    });

    it("leaves the page as it was for a size that says nothing", () => {
        const root = document.createElement("div");
        fitFloaterRoot(root, { width: 0, height: 0 }, 1.25);
        expect(root.hasAttribute(FIT_ATTR)).toBe(false);
    });
});

describe("installFloaterRingFit", () => {
    afterEach(() => {
        document.body.innerHTML = "";
    });

    const root = (): HTMLElement => {
        const el = document.createElement("div");
        el.className = "floating-pane-workspace";
        document.body.appendChild(el);
        return el;
    };

    it("fits at once and after a resize, asking the host once more for resizes heard while it was asked", async () => {
        const el = root();
        let width = 600;
        let answer: () => void = () => {};
        const windowSize = vi.fn(
            () =>
                new Promise<FloaterWindowSize>((done) => {
                    const at = width;
                    answer = () => done({ width: at, height: 400 });
                })
        );
        const stop = installFloaterRingFit(windowSize);
        width = 700;
        window.dispatchEvent(new Event("resize"));
        window.dispatchEvent(new Event("resize"));
        expect(windowSize).toHaveBeenCalledTimes(1);
        answer();
        await vi.waitFor(() => expect(windowSize).toHaveBeenCalledTimes(2));
        answer();
        await vi.waitFor(() => expect(read(el, FIT_W_VAR) * window.devicePixelRatio).toBeCloseTo(700));
        stop();
        window.dispatchEvent(new Event("resize"));
        expect(windowSize).toHaveBeenCalledTimes(2);
    });

    it("fits again when asked: a change of a device pixel fires no resize", async () => {
        const el = root();
        let width = 903;
        const windowSize = vi.fn(async () => ({ width, height: 400 }));
        const wide = () => read(el, FIT_W_VAR) * window.devicePixelRatio;
        const stop = installFloaterRingFit(windowSize);
        await vi.waitFor(() => expect(wide()).toBeCloseTo(903));
        width = 902;
        refitFloater();
        await vi.waitFor(() => expect(wide()).toBeCloseTo(902));
        stop();
        refitFloater();
        expect(windowSize).toHaveBeenCalledTimes(2);
    });

    it("asks and writes nothing while an edge drag holds the page, and fits at the release", async () => {
        const el = root();
        let answer: () => void = () => {};
        const windowSize = vi.fn(
            () =>
                new Promise<FloaterWindowSize>((done) => {
                    answer = () => done({ width: 600, height: 400 });
                })
        );
        const stop = installFloaterRingFit(windowSize);
        // The drag starts before the host answers.
        el.setAttribute(HOLD_ATTR, "");
        answer();
        await new Promise((done) => setTimeout(done, 0));
        window.dispatchEvent(new Event("resize"));
        expect(windowSize).toHaveBeenCalledTimes(1);
        expect(el.hasAttribute(FIT_ATTR)).toBe(false);
        el.removeAttribute(HOLD_ATTR);
        refitFloater();
        answer();
        await vi.waitFor(() => expect(el.hasAttribute(FIT_ATTR)).toBe(true));
        stop();
    });

    it("leaves the page alone when the host can't say", async () => {
        const el = root();
        const windowSize = vi.fn(() => Promise.reject(new Error("no window")));
        const stop = installFloaterRingFit(windowSize);
        await vi.waitFor(() => expect(windowSize).toHaveBeenCalled());
        expect(el.hasAttribute(FIT_ATTR)).toBe(false);
        stop();
    });
});

describe("the fitted page's style", () => {
    it("sizes the page by the fit, keeps the tiles inside it, and lets an edge drag's hold decide the size", () => {
        const css = readFileSync(resolve(__dirname, "floating-pane-workspace.scss"), "utf8");
        const fit = css.indexOf(`[${FIT_ATTR}]`);
        expect(fit).toBeGreaterThan(-1);
        // The hold comes later with the same weight, so its width and height win during a drag.
        expect(css.indexOf("[data-floater-hold] {")).toBeGreaterThan(fit);
        for (const name of [FIT_EDGE_VAR, FIT_W_VAR, FIT_H_VAR, FIT_RING_VAR]) expect(css).toContain(`var(${name})`);
        expect(css).toContain("max-width: 100%");
    });
});
