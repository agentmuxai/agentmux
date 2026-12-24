// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The sign-in listener keeps watching its page: a change to the page starts a timer. A test that ends while one is
// waiting has it fire after its page is gone ("document is not defined"), which fails a run whose tests all passed.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { runPageScript, stopPageScripts } from "./run_page_script.mjs";

const NOTICE = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "signin_notice.js"), "utf8");

// The observer reports a change to the page in a microtask.
const observed = () => Promise.resolve();

function standIn() {
    const extra = { addEventListener: () => {}, agentmuxSignIn: () => {} };
    return new Proxy(window, {
        get: (target, key) => (key in extra ? extra[key] : typeof target[key] === "function" ? target[key].bind(target) : target[key]),
        set: (target, key, value) => ((extra[key] = value), true),
    });
}

afterEach(() => {
    stopPageScripts();
    vi.useRealTimers();
    document.body.innerHTML = "";
});

describe("a page script run in a test", () => {
    it("leaves no timer behind once stopped, also when the page changes afterwards", async () => {
        vi.useFakeTimers();
        runPageScript(NOTICE, standIn());
        document.body.innerHTML = "<p>loading</p>";
        await observed();
        expect(vi.getTimerCount()).toBeGreaterThan(0);

        stopPageScripts();
        expect(vi.getTimerCount()).toBe(0);
        document.body.innerHTML = "";
        await observed();
        expect(vi.getTimerCount()).toBe(0);
    });
});
