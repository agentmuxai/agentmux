// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Starting a headless browser on a fixture page and talking to it over the DevTools protocol: a port the browser picks
 * on loopback, the page's target, and `Runtime.evaluate`. `layout-browser.ts` waits for a page to write its measurements
 * this way; `layout-browser-input.ts` sends a page real input.
 *
 * The browser is started with a port of its own choosing (`--remote-debugging-port=0`) and reports it on stderr; it is
 * stopped by its own PID, never by name. Its stderr is kept, so a browser that never starts, or dies, says why.
 */

import { spawn, type ChildProcess } from "node:child_process";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";
import { vi } from "vitest";
// Work in every test environment: vitest aliases this to ws's Node build (vitest.config.ts), because its browser build
// cannot reach a browser's loopback port, and Node's own WebSocket (undici) mis-dispatches events under vitest's jsdom.
import WebSocket from "ws";
import { browserSpawnOptions, trackBrowserProcess } from "./layout-browser-process";

/** How to talk to one page: a DevTools protocol method and its parameters. */
export type Send = (method: string, params?: object) => Promise<unknown>;

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

// Every test that starts a browser loads this module, through whichever helper it uses, so the limit is set here for
// all of them: on a busy CI runner a browser can take longer than vitest's 5 s to start and draw. It is longer than
// ANSWER_MS, so a browser that hangs still fails with the helpers' words. A limit a test gives itself still wins.
const BROWSER_TEST_MS = 90_000;
vi.setConfig({ testTimeout: BROWSER_TEST_MS, hookTimeout: BROWSER_TEST_MS });

const ANSWER_MS = 60_000;

/** `send`, but a command the browser never answers rejects and names it. */
export function answered(send: Send, ms: number = ANSWER_MS): Send {
    return async (method, params) => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const silent = new Promise<never>((_, reject) => {
            timer = setTimeout(() => reject(new Error(`the browser did not answer ${method} within ${ms} ms`)), ms);
        });
        try {
            return await Promise.race([send(method, params), silent]);
        } finally {
            clearTimeout(timer);
        }
    };
}

/** A browser that is starting: its process, the DevTools port once known, and what it has said on stderr. */
interface BrowserHandle {
    child: ChildProcess;
    /** The DevTools port. Rejects with the browser's stderr when it never starts listening, or exits first. */
    port: Promise<number>;
    /** Everything the browser has written on stderr so far. */
    stderr: () => string;
}

const DEVTOOLS_LINE = /DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//;

/**
 * Start `browser` on `file` with a DevTools port of its own choosing, and resolve with that port. `extraArgs` are the
 * caller's switches: the input path disables smooth scrolling, and a measurement hides scrollbars (they would change the
 * widths it reads).
 */
export function startBrowser(
    browser: string,
    file: string,
    dir: string,
    size: { width: number; height: number },
    timeoutMs: number,
    extraArgs: string[] = []
): BrowserHandle {
    const child = spawn(
        browser,
        [
            ...(basename(browser).startsWith("chrome-headless-shell") ? [] : ["--headless=new"]),
            "--disable-gpu",
            // CI's Linux containers give Chrome 64 MB of /dev/shm; without this it can hang or crash on a large
            // page (the CI shard-2 layout flake, Kanban #49705).
            "--disable-dev-shm-usage",
            "--no-sandbox",
            "--no-first-run",
            ...extraArgs,
            "--remote-debugging-port=0",
            `--user-data-dir=${join(dir, "profile")}`,
            `--window-size=${size.width},${size.height}`,
            pathToFileURL(file).href,
        ],
        browserSpawnOptions()
    );
    trackBrowserProcess(child);
    let err = "";
    child.stderr!.setEncoding("utf8");
    const port = new Promise<number>((resolve, reject) => {
        let settled = false;
        const done = (finish: () => void) => {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            finish();
        };
        const timer = setTimeout(
            () => done(() => reject(new Error(`the browser did not start listening:\n${err}`))),
            timeoutMs
        );
        child.stderr!.on("data", (chunk: string) => {
            err += chunk;
            const m = DEVTOOLS_LINE.exec(err);
            if (m) done(() => resolve(Number(m[1])));
        });
        child.on("error", (e) => done(() => reject(e)));
        child.on("close", () => done(() => reject(new Error(`the browser exited before it listened:\n${err}`))));
    });
    return { child, port, stderr: () => err };
}

/** A page's connection: the protocol `send` and a way to close it. */
interface PageConnection {
    send: Send;
    close: () => void;
}

/** Connect to the browser's page and return the protocol `send` and a way to close it. */
export async function connectPage(port: number, timeoutMs = 5000): Promise<PageConnection> {
    let target: { type: string; webSocketDebuggerUrl: string } | undefined;
    const deadline = Date.now() + timeoutMs;
    while (!target && Date.now() < deadline) {
        const list = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as {
            type: string;
            webSocketDebuggerUrl: string;
        }[];
        target = list.find((t) => t?.type === "page");
        if (!target) await sleep(50);
    }
    if (!target) throw new Error(`the browser opened no page within ${timeoutMs} ms`);
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise<void>((resolve, reject) => {
        socket.addEventListener("open", () => resolve(), { once: true });
        socket.addEventListener("error", () => reject(new Error("could not connect to the page")), { once: true });
    });
    let nextId = 0;
    // A list, scanned by id, rather than a map from the page's ids: the page's message is untrusted input, and a map
    // lookup by it is exactly the shape of an unvalidated dynamic method call.
    const pending: { id: number; done: (m: { result?: unknown; error?: { message: string } }) => void }[] = [];
    socket.addEventListener("message", (e) => {
        const m = JSON.parse(String(e.data));
        const at = pending.findIndex((p) => p.id === m.id);
        if (at < 0) return;
        const [p] = pending.splice(at, 1);
        p.done(m);
    });
    // A page that goes away rejects what is waiting instead of leaving a caller to its own timeout.
    const gone = new Error("the browser's page closed");
    socket.addEventListener("close", () => {
        for (const p of pending) p.done({ error: { message: gone.message } });
        pending.length = 0;
    });
    const send: Send = (method, params = {}) =>
        new Promise((resolve, reject) => {
            if (socket.readyState !== WebSocket.OPEN) {
                reject(gone);
                return;
            }
            const id = ++nextId;
            pending.push({
                id,
                done: (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)),
            });
            socket.send(JSON.stringify({ id, method, params }));
        });
    return { send: answered(send), close: () => socket.close() };
}

/** Evaluate `expression` in the page and return its JSON value (a promise is awaited); a page exception is an error. */
export async function evaluate<T>(send: Send, expression: string): Promise<T> {
    const r = (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })) as {
        result: { value: T };
        exceptionDetails?: { text?: string; exception?: { description?: string } };
    };
    if (r.exceptionDetails) {
        const detail =
            r.exceptionDetails.exception?.description ?? r.exceptionDetails.text ?? JSON.stringify(r.exceptionDetails);
        throw new Error(`in the page: ${detail.slice(0, 600)}`);
    }
    return r.result.value;
}

/**
 * Wait until the fixture is loaded and drawn: `complete`, then two animation frames. Loaded is not yet drawn — a cold
 * browser on a busy machine takes a frame or two before a page's first frame, and the input path drops a wheel notch
 * sent before it (seen once on CI); a ResizeObserver first fires at a frame too.
 */
export async function waitForDrawnPage(send: Send): Promise<void> {
    for (let i = 0; i < 400; i++) {
        if (await evaluate<boolean>(send, "location.protocol === 'file:' && document.readyState === 'complete'")) break;
        await sleep(25);
    }
    await evaluate<boolean>(
        send,
        "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(true))))"
    );
}

/**
 * The text of the page's `<pre id="result">`, waiting for the page to write it. A page may fill it from a
 * ResizeObserver or a load handler, after its first frames, so it is waited for rather than read at a guessed moment.
 * `null` when it is still absent after `timeoutMs`.
 */
export function waitForResult(send: Send, timeoutMs: number): Promise<string | null> {
    const limit = Math.max(0, Math.floor(timeoutMs));
    return evaluate<string | null>(
        send,
        `new Promise((resolve) => {
            const pick = () => document.querySelector("#result")?.textContent ?? null;
            const seen = pick();
            if (seen !== null) { resolve(seen); return; }
            const observer = new MutationObserver(() => {
                const text = pick();
                if (text !== null) { observer.disconnect(); resolve(text); }
            });
            observer.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
            setTimeout(() => { observer.disconnect(); resolve(pick()); }, ${limit});
        })`
    );
}
