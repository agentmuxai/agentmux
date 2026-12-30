// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Driving a page in a real headless browser over the DevTools protocol, for tests that need the engine's own
 * input handling (a selection drag, which jsdom cannot do). The sibling of `layout-browser.ts`, which only
 * measures. Used by `*.layout.test.ts` that skip with no usable browser.
 *
 * The browser is started with its own profile and a debugging port it picks, and is stopped by its own PID.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";
import { answered, evaluate, waitForDrawnPage, type Send } from "./layout-browser-cdp";
import { browserSpawnOptions, stopBrowserTree, trackBrowserProcess } from "./layout-browser-process";

export interface DrivenPage {
    /** Evaluate an expression in the page and return its value. */
    eval<T>(expression: string): Promise<T>;
    /** Dispatch a primary-button mouse event at page coordinates. */
    mouse(type: "mouseMoved" | "mousePressed" | "mouseReleased", x: number, y: number, opts?: { clickCount?: number; modifiers?: number }): Promise<void>;
    /** A key press (down and up) with CDP modifier bits (2 Ctrl, 8 Shift) and, for a selection key, the editing commands it runs. */
    key(key: string, code: string, vk: number, modifiers?: number, commands?: string[]): Promise<void>;
}

/** A page with `html` loaded in `browser`; `run` drives it, then the browser is stopped. */
export async function driveInBrowser<T>(
    browser: string,
    html: string,
    size: { width: number; height: number },
    run: (page: DrivenPage) => Promise<T>
): Promise<T> {
    const dir = mkdtempSync(join(tmpdir(), "agentmux-drive-"));
    const file = join(dir, "fixture.html");
    writeFileSync(file, html);
    const child = spawn(
        browser,
        [
            ...(basename(browser).startsWith("chrome-headless-shell") ? [] : ["--headless=new"]),
            "--disable-gpu",
            "--no-sandbox",
            "--no-first-run",
            "--hide-scrollbars",
            "--remote-debugging-port=0",
            `--user-data-dir=${join(dir, "profile")}`,
            `--window-size=${size.width},${size.height}`,
            pathToFileURL(file).href,
        ],
        browserSpawnOptions()
    );
    trackBrowserProcess(child);
    try {
        const port = await debuggingPort(child);
        const ws = await openPageSocket(port);
        try {
            const send = answered(sendOver(ws));
            await readyForInput(send);
            return await run(pageOver(send));
        } finally {
            ws.close();
        }
    } finally {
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

function debuggingPort(child: ChildProcess): Promise<number> {
    return new Promise((resolve, reject) => {
        let seen = "";
        const timer = setTimeout(() => reject(new Error(`no debugging port:\n${seen.slice(0, 1000)}`)), 30_000);
        child.stderr!.setEncoding("utf8");
        child.stderr!.on("data", (chunk: string) => {
            seen += chunk;
            const m = /DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//.exec(seen);
            if (m) {
                clearTimeout(timer);
                resolve(Number(m[1]));
            }
        });
        child.on("error", reject);
    });
}

async function openPageSocket(port: number): Promise<WebSocket> {
    for (let i = 0; i < 60; i++) {
        const list = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as Array<{ type: string; url: string; webSocketDebuggerUrl: string }>;
        const page = list.find((t) => t.type === "page" && t.url.startsWith("file:"));
        if (page) {
            return await new Promise<WebSocket>((resolve, reject) => {
                const ws = new WebSocket(page.webSocketDebuggerUrl);
                ws.addEventListener("open", () => resolve(ws));
                ws.addEventListener("error", () => reject(new Error("the page's debugging socket failed")));
            });
        }
        await new Promise((r) => setTimeout(r, 250));
    }
    throw new Error("the fixture page never appeared");
}

/**
 * Wait until the fixture itself is loaded, drawn and focused, so its first key or press lands in it. The browser lists
 * the page under the fixture's address while it is still the blank page it starts with, and that one is `complete` and
 * focused too: a Tab sent to it reaches nothing. A page that never gets there is an error that says what it was.
 */
async function readyForInput(send: Send): Promise<void> {
    await waitForDrawnPage(send);
    // The page has the keyboard focus whatever the browser's window has.
    await send("Emulation.setFocusEmulationEnabled", { enabled: true });
    const was = await evaluate<{ url: string; state: string; focused: boolean }>(
        send,
        "({ url: location.href, state: document.readyState, focused: document.hasFocus() })"
    );
    if (!was.url.startsWith("file:") || was.state !== "complete" || !was.focused) {
        throw new Error(`the fixture page was not ready for input: ${JSON.stringify(was)}`);
    }
}

function sendOver(ws: WebSocket): Send {
    let id = 0;
    return (method, params = {}) =>
        new Promise((resolve, reject) => {
            const mine = ++id;
            const onMessage = (ev: MessageEvent) => {
                const msg = JSON.parse(String(ev.data));
                if (msg.id !== mine) return;
                ws.removeEventListener("message", onMessage);
                if (msg.error) reject(new Error(JSON.stringify(msg.error)));
                else resolve(msg.result);
            };
            ws.addEventListener("message", onMessage);
            ws.send(JSON.stringify({ id: mine, method, params }));
        });
}

function pageOver(send: Send): DrivenPage {
    return {
        eval: <T>(expression: string) => evaluate<T>(send, expression),
        async mouse(type, x, y, opts) {
            await send("Input.dispatchMouseEvent", {
                type,
                x,
                y,
                button: "left",
                buttons: type === "mouseReleased" ? 0 : 1,
                clickCount: opts?.clickCount ?? 1,
                modifiers: opts?.modifiers ?? 0,
            });
        },
        async key(key, code, vk, modifiers = 0, commands) {
            const ev = { key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk, modifiers, ...(commands ? { commands } : {}) };
            await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...ev });
            await send("Input.dispatchKeyEvent", { type: "keyUp", ...ev });
        },
    };
}
