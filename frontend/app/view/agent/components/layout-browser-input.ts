// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Driving a page in a real headless browser with real input, for tests that need the browser's own hit testing and
 * scrolling (a wheel notch, a pointer move) and not only its layout. `layout-browser.ts` waits for a page's
 * measurements and closes it; this keeps the page open and sends it input through the DevTools protocol
 * (`Input.dispatchMouseEvent`), which goes through the same pipeline as a mouse: hit test, wheel scrolling, hover.
 *
 * The browser is stopped by its own PID when the callback returns or throws. It listens on a port the browser picks,
 * on the loopback address only.
 */

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { connectPage, evaluate, sleep, startBrowser, waitForDrawnPage, type Send } from "./layout-browser-cdp";
import { stopBrowserTree } from "./layout-browser-process";

export interface InputPage {
    /** Evaluate an expression in the page and return its JSON value (a promise is awaited). */
    evaluate<T>(expression: string): Promise<T>;
    /** One wheel notch of `deltaY` px with the pointer at (x, y), in CSS px of the window. */
    wheel(x: number, y: number, deltaY: number): Promise<void>;
    /**
     * A wheel notch that is sent again, after a short wait, until `moved()` says it took effect or `tries` notches have
     * been sent; resolves with how many were sent. A notch sent before the browser has built its scroll tree is dropped
     * (a cold start on a busy machine, seen on the nightly's runner), and a dropped notch leaves nothing to add up.
     * A notch the page did receive (it counts its wheel events) is waited for about 3 s and not sent again, so a slow
     * runner never adds a second notch to the first.
     */
    wheelUntil(x: number, y: number, deltaY: number, moved: () => Promise<boolean>, tries?: number): Promise<number>;
    /** Move the pointer to (x, y). */
    move(x: number, y: number): Promise<void>;
}

function inputPage(send: Send): InputPage {
    const page: InputPage = {
        async evaluate<V>(expression: string): Promise<V> {
            return evaluate<V>(send, expression);
        },
        async wheel(x, y, deltaY) {
            await send("Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: 0, deltaY });
        },
        async wheelUntil(x, y, deltaY, moved, tries = 8) {
            // The page counts the wheel events it receives, so a notch that is only slow (a loaded runner) is told
            // from one that was dropped: the slow one is waited for, never sent again, because a second notch on
            // top of it adds up to a scroll of twice the amount.
            await page.evaluate<boolean>(
                `(() => { if (window.__wheelSeen === undefined) { window.__wheelSeen = 0;
                  addEventListener('wheel', () => { window.__wheelSeen++; }, { capture: true, passive: true }); } return true; })()`
            );
            const seen = () => page.evaluate<number>("window.__wheelSeen");
            const waitFor = async (polls: number) => {
                for (let i = 0; i < polls; i++) {
                    await sleep(50);
                    if (await moved()) return true;
                }
                return false;
            };
            for (let sent = 1; ; sent++) {
                const before = await seen();
                await page.wheel(x, y, deltaY);
                // Give a notch that was taken time to show; one that was dropped never does.
                if (await waitFor(8)) return sent;
                // The page got it but has not scrolled yet: wait longer (about 3 s) before sending another.
                if ((await seen()) > before && (await waitFor(60))) return sent;
                if (sent >= tries) return sent;
            }
        },
        async move(x, y) {
            await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
        },
    };
    return page;
}

/** Open `html` in `browser`, run `fn` with a page that takes real input, and stop the browser. */
export async function withInputPage<T>(
    browser: string,
    html: string,
    opts: { width: number; height: number; timeoutMs?: number },
    fn: (page: InputPage) => Promise<T>
): Promise<T> {
    const dir = mkdtempSync(join(tmpdir(), "agentmux-input-"));
    const file = join(dir, "fixture.html");
    writeFileSync(file, html);
    const { child, port } = startBrowser(browser, file, dir, opts, opts.timeoutMs ?? 60_000, [
        "--disable-smooth-scrolling",
    ]);
    let close: (() => void) | undefined;
    try {
        const conn = await connectPage(await port, opts.timeoutMs ?? 60_000);
        close = conn.close;
        const page = inputPage(conn.send);
        // Loaded is not yet drawn: input sent before the page's first frames reaches a page whose scroller the
        // compositor does not know yet, and a wheel notch then does nothing (seen once on CI, a cold browser start).
        await waitForDrawnPage(conn.send);
        return await fn(page);
    } finally {
        close?.();
        try {
            await stopBrowserTree(child);
        } finally {
            try {
                rmSync(dir, { recursive: true, force: true });
            } catch {
                // the profile can still be locked for a moment on Windows
            }
        }
    }
}
